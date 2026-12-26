use super::helpers::{
    empty_track, premiere_channel_type_and_layout, premiere_working_color_space_json,
    video_time_display_format,
};
use super::{
    COLOR_MGMT_SEQ, COLOR_SPACE_709_8BIT, EDITING_MODE_GUID, LAYOUT_MONO, LAYOUT_STEREO,
    MEDIA_TYPE_AUDIO, MEDIA_TYPE_DATA, MEDIA_TYPE_VIDEO, PrprojBuilder, START_KF_SENTINEL,
    SeqHandle, TICKS_PER_48KHZ_SAMPLE,
};
use nle_core::{
    ADOBE_TICKS_PER_SECOND, ConversionReport, Marker, Rational, Sequence, Track, TrackKind,
    xml_escape,
};
use std::collections::{BTreeMap, HashMap, HashSet};
use uuid::Uuid;

impl<'a> PrprojBuilder<'a> {
    pub(super) fn emit_sequence(
        &mut self,
        seq: &Sequence,
        seq_handle: &SeqHandle,
        report: &mut ConversionReport,
    ) {
        let seq_handle = seq_handle.clone();
        let fps = if seq.frame_rate.num > 0 && seq.frame_rate.den > 0 {
            seq.frame_rate
        } else {
            Rational::FPS_25
        };
        let frame_ticks = fps.frames_to_adobe_ticks(1);
        let dur_frames = seq.computed_duration_frames().max(1);
        let dur_ticks = fps.frames_to_adobe_ticks(dur_frames);
        let zero_point_ticks = fps.frames_to_adobe_ticks(seq.start_tc_frame.max(0));
        let w = seq.width.max(16);
        let h = seq.height.max(16);
        let td = video_time_display_format(fps, seq.drop_frame());
        let escaped_name = xml_escape(&seq.name);

        // Collect links by group_id across all video + audio track items in this sequence
        let mut link_groups: BTreeMap<String, Vec<u64>> = BTreeMap::new();

        // Video tracks (ensure at least 1 track so Premiere opens cleanly)
        let default_vtracks;
        let vtracks: &[Track] = if seq.video_tracks.is_empty() {
            default_vtracks = vec![empty_track(1, TrackKind::Video, "V1")];
            &default_vtracks
        } else {
            &seq.video_tracks
        };

        let mut vtrack_uids = Vec::with_capacity(vtracks.len());
        for (idx, track) in vtracks.iter().enumerate() {
            let uid = self.emit_video_track(track, idx, seq, fps, w, h, &mut link_groups, report);
            vtrack_uids.push(uid);
        }

        // Audio tracks (ensure at least 1 track so AudioMixTrack has an active source)
        let default_atracks;
        let atracks: &[Track] = if seq.audio_tracks.is_empty() {
            default_atracks = vec![empty_track(1, TrackKind::Audio, "A1")];
            &default_atracks
        } else {
            &seq.audio_tracks
        };

        // Plan Master + SubMixTrack IDs before emitting AudioClipTracks so each track knows its <Assign> target.
        let main_bus = seq
            .audio_buses
            .iter()
            .find(|b| b.is_main)
            .or_else(|| seq.audio_buses.iter().find(|b| b.parent_bus_id.is_none()));
        let main_bus_id = main_bus.map(|b| b.id.as_str());
        let mut seen_submix_ids: HashSet<&str> = HashSet::new();
        let submix_buses: Vec<&nle_core::AudioBus> = seq
            .audio_buses
            .iter()
            .filter(|b| {
                Some(b.id.as_str()) != main_bus_id && seen_submix_ids.insert(b.id.as_str())
            })
            .collect();

        // Assign unique numeric Track.IDs (Master = 1, ClipTracks = 2..=atracks.len()+1, SubMixes = atracks.len()+2..)
        let mut submix_track_num_by_bus_id: HashMap<&str, usize> = HashMap::new();
        let mut submix_obj_id_by_bus_id: HashMap<&str, u64> = HashMap::new();
        for (s_idx, bus) in submix_buses.iter().enumerate() {
            let track_num = atracks.len() + 2 + s_idx;
            let obj_id = self.alloc_id();
            submix_track_num_by_bus_id.insert(bus.id.as_str(), track_num);
            submix_obj_id_by_bus_id.insert(bus.id.as_str(), obj_id);
        }

        let mut atrack_uids = Vec::with_capacity(atracks.len());
        let mut master_sources: Vec<(bool, String)> = Vec::new(); // (is_uref, id_str)
        let mut submix_sources: HashMap<&str, Vec<(bool, String)>> = HashMap::new();
        for (idx, track) in atracks.iter().enumerate() {
            let assign_track_num = track
                .output_bus_id
                .as_deref()
                .and_then(|bid| submix_track_num_by_bus_id.get(bid).copied());
            let uid = self.emit_audio_track(
                track,
                idx,
                seq,
                fps,
                assign_track_num,
                &mut link_groups,
                report,
            );
            if let Some(bid) = track
                .output_bus_id
                .as_deref()
                .filter(|bid| submix_track_num_by_bus_id.contains_key(*bid))
            {
                submix_sources
                    .entry(bid)
                    .or_default()
                    .push((true, uid.clone()));
            } else {
                master_sources.push((true, uid.clone()));
            }
            atrack_uids.push(uid);
        }

        // Precompute cycle-free submix parent routing so circular parent_bus_id graphs
        // safely fall back to Master rather than disconnecting buses from Master.
        let submix_parent_by_id: HashMap<&str, Option<&str>> = {
            let raw_parent: HashMap<&str, Option<&str>> = submix_buses
                .iter()
                .map(|b| (b.id.as_str(), b.parent_bus_id.as_deref()))
                .collect();
            let mut resolved = HashMap::with_capacity(submix_buses.len());
            for bus in &submix_buses {
                let mut cur = bus.parent_bus_id.as_deref();
                let mut seen: std::collections::HashSet<&str> = std::collections::HashSet::new();
                seen.insert(bus.id.as_str());
                let mut has_cycle = false;
                while let Some(pid) = cur {
                    if !submix_track_num_by_bus_id.contains_key(pid) {
                        break;
                    }
                    if !seen.insert(pid) {
                        has_cycle = true;
                        break;
                    }
                    cur = raw_parent.get(pid).copied().flatten();
                }
                let valid_parent = if has_cycle {
                    None
                } else {
                    bus.parent_bus_id
                        .as_deref()
                        .filter(|pid| submix_track_num_by_bus_id.contains_key(*pid))
                };
                resolved.insert(bus.id.as_str(), valid_parent);
            }
            resolved
        };

        // Wire submix-to-submix or submix-to-master routing into their parent Inlet Sources
        for bus in &submix_buses {
            let child_obj = submix_obj_id_by_bus_id[bus.id.as_str()].to_string();
            if let Some(pid) = submix_parent_by_id.get(bus.id.as_str()).copied().flatten() {
                submix_sources
                    .entry(pid)
                    .or_default()
                    .push((false, child_obj));
            } else {
                master_sources.push((false, child_obj));
            }
        }

        // VideoTrackGroup
        let vtg_id = self.alloc_id();
        let vtg_chain_id = self.alloc_id();
        self.push(format!(
            "\t<VideoComponentChain ObjectID=\"{vtg_chain_id}\" ClassID=\"0970e08a-f58f-4108-b29a-1a717b8e12e2\" Version=\"3\">\n\
             \t\t<ComponentChain Version=\"3\" />\n\
             \t</VideoComponentChain>"
        ));
        let mut vtg_tracks_xml = String::new();
        for (i, uid) in vtrack_uids.iter().enumerate() {
            vtg_tracks_xml.push_str(&format!(
                "\t\t\t\t<Track Index=\"{i}\" ObjectURef=\"{uid}\" />\n"
            ));
        }
        let field_type_xml = if seq.is_interlaced() {
            "\t\t<FieldType>1</FieldType>\n"
        } else {
            ""
        };
        let working_cs_xml = seq
            .metadata
            .get(nle_core::META_SEQ_COLOR_SPACE)
            .map(String::as_str)
            .or(self.project_color_space.as_deref())
            .and_then(premiere_working_color_space_json)
            .map(|json| format!("\t\t<WorkingColorSpace>{json}</WorkingColorSpace>\n"))
            .unwrap_or_default();
        self.push(format!(
            "\t<VideoTrackGroup ObjectID=\"{vtg_id}\" ClassID=\"9e9abf7a-0918-49c2-91ae-991b5dde77bb\" Version=\"13\">\n\
             \t\t<TrackGroup Version=\"1\">\n\
             \t\t\t<Tracks Version=\"1\">\n\
             {vtg_tracks_xml}\
             \t\t\t</Tracks>\n\
             \t\t\t<NextTrackID>{}</NextTrackID>\n\
             \t\t\t<FrameRate>{frame_ticks}</FrameRate>\n\
             \t\t</TrackGroup>\n\
             {field_type_xml}\
             {working_cs_xml}\
             \t\t<ColorManagementSettings>{COLOR_MGMT_SEQ}</ColorManagementSettings>\n\
             \t\t<AutoInputGamutCompressionEnabled>true</AutoInputGamutCompressionEnabled>\n\
             \t\t<ToneMappingDesaturation>0.5</ToneMappingDesaturation>\n\
             \t\t<IsGraphicsWhiteSameAsProject>false</IsGraphicsWhiteSameAsProject>\n\
             \t\t<IsColorAwareEffectsEnabledSameAsProject>false</IsColorAwareEffectsEnabledSameAsProject>\n\
             \t\t<FrameRect>0,0,{w},{h}</FrameRect>\n\
             \t\t<OutputColorSpace>{COLOR_SPACE_709_8BIT}</OutputColorSpace>\n\
             \t\t<ComponentOwner Version=\"1\">\n\
             \t\t\t<Components ObjectRef=\"{vtg_chain_id}\" />\n\
             \t\t</ComponentOwner>\n\
             \t</VideoTrackGroup>",
            vtrack_uids.len() + 1
        ));

        // AudioTrackGroup + AudioMixTrack (Master + optional SubMixTracks)
        let main_bus_name = main_bus.map(|b| b.name.as_str()).filter(|n| {
            !n.is_empty() && !n.eq_ignore_ascii_case("master") && !n.eq_ignore_ascii_case("bus 1")
        });
        let master_obj_id = self.alloc_id();
        self.emit_audio_mix_track(
            master_obj_id,
            true,
            1,
            0,
            main_bus_name,
            main_bus.map(|b| b.channels).unwrap_or(2),
            None,
            &master_sources,
        );

        let mut submix_tracks_xml = String::new();
        if !submix_buses.is_empty() {
            submix_tracks_xml.push_str("\t\t<SubMixTracks Version=\"1\">\n");
            for (s_idx, bus) in submix_buses.iter().enumerate() {
                let obj_id = submix_obj_id_by_bus_id[bus.id.as_str()];
                let track_num = submix_track_num_by_bus_id[bus.id.as_str()];
                let assign_parent = submix_parent_by_id
                    .get(bus.id.as_str())
                    .copied()
                    .flatten()
                    .and_then(|pid| submix_track_num_by_bus_id.get(pid).copied());
                let sources = submix_sources
                    .get(bus.id.as_str())
                    .map(|v| v.as_slice())
                    .unwrap_or(&[]);
                self.emit_audio_mix_track(
                    obj_id,
                    false,
                    track_num,
                    s_idx,
                    Some(bus.name.as_str()),
                    bus.channels,
                    assign_parent,
                    sources,
                );
                submix_tracks_xml.push_str(&format!(
                    "\t\t\t<SubMixTrack Index=\"{s_idx}\" ObjectRef=\"{obj_id}\" />\n"
                ));
            }
            submix_tracks_xml.push_str("\t\t</SubMixTracks>\n");
        }

        let atg_id = self.alloc_id();
        let mut atg_tracks_xml = String::new();
        for (i, uid) in atrack_uids.iter().enumerate() {
            atg_tracks_xml.push_str(&format!(
                "\t\t\t\t<Track Index=\"{i}\" ObjectURef=\"{uid}\" />\n"
            ));
        }
        let seq_audio_ticks = seq
            .audio_sample_rate()
            .filter(|&sr| (8_000..=384_000).contains(&sr))
            .map(|sr| (ADOBE_TICKS_PER_SECOND / sr as i64).max(1))
            .unwrap_or(TICKS_PER_48KHZ_SAMPLE);
        self.push(format!(
            "\t<AudioTrackGroup ObjectID=\"{atg_id}\" ClassID=\"9b9238b9-53a8-4cc3-b03f-b36246d052e6\" Version=\"6\">\n\
             \t\t<TrackGroup Version=\"1\">\n\
             \t\t\t<Tracks Version=\"1\">\n\
             {atg_tracks_xml}\
             \t\t\t</Tracks>\n\
             \t\t\t<NextTrackID>{}</NextTrackID>\n\
             \t\t\t<FrameRate>{seq_audio_ticks}</FrameRate>\n\
             \t\t</TrackGroup>\n\
             \t\t<MasterTrack ObjectRef=\"{master_obj_id}\" />\n\
             {submix_tracks_xml}\
             \t\t<ID>{}</ID>\n\
             \t\t<AutomationSafeFlags>0</AutomationSafeFlags>\n\
             \t\t<NumAdaptiveChannels>2</NumAdaptiveChannels>\n\
             \t</AudioTrackGroup>",
            atrack_uids.len() + 2 + submix_buses.len(),
            Uuid::new_v4()
        ));

        // DataTrackGroup (Captions / Subtitle tracks)
        let mut dtrack_uids: Vec<String> = Vec::new();
        for (st_idx, sub_track) in seq.subtitle_tracks.iter().enumerate() {
            let uid = self.emit_caption_track(sub_track, st_idx, fps);
            dtrack_uids.push(uid);
        }
        let dtg_id = self.alloc_id();
        let mut dtg_tracks_xml = String::new();
        if !dtrack_uids.is_empty() {
            dtg_tracks_xml.push_str("\t\t\t<Tracks Version=\"1\">\n");
            for (i, uid) in dtrack_uids.iter().enumerate() {
                dtg_tracks_xml.push_str(&format!(
                    "\t\t\t\t<Track Index=\"{i}\" ObjectURef=\"{uid}\" />\n"
                ));
            }
            dtg_tracks_xml.push_str("\t\t\t</Tracks>\n");
        }
        self.push(format!(
            "\t<DataTrackGroup ObjectID=\"{dtg_id}\" ClassID=\"b714b71d-6838-48dd-9b77-db19088ced7e\" Version=\"1\">\n\
             \t\t<TrackGroup Version=\"1\">\n\
             {dtg_tracks_xml}\
             \t\t\t<NextTrackID>{}</NextTrackID>\n\
             \t\t\t<FrameRate>{frame_ticks}</FrameRate>\n\
             \t\t</TrackGroup>\n\
             \t</DataTrackGroup>",
            dtrack_uids.len() + 1
        ));

        // Sequence markers
        let markers_to_write: &[Marker] = if self.options.include_markers {
            &seq.markers
        } else {
            &[]
        };
        report.markers_written += markers_to_write.len();
        let seq_markers_id = self.emit_markers(markers_to_write, fps);

        // Links
        let mut link_ids = Vec::new();
        for item_ids in link_groups.values() {
            if item_ids.len() < 2 {
                continue;
            }
            let lid = self.alloc_id();
            let mut items_xml = String::new();
            for (i, tid) in item_ids.iter().enumerate() {
                items_xml.push_str(&format!(
                    "\t\t\t\t<TrackItem Index=\"{i}\" ObjectRef=\"{tid}\" />\n"
                ));
            }
            self.push(format!(
                "\t<Link ObjectID=\"{lid}\" ClassID=\"149d4ea5-a7d4-4b34-9bb7-16d783904bf2\" Version=\"1\">\n\
                 \t\t<TrackItemGroup Version=\"1\">\n\
                 \t\t\t<TrackItems Version=\"1\">\n\
                 {items_xml}\
                 \t\t\t</TrackItems>\n\
                 \t\t</TrackItemGroup>\n\
                 \t</Link>"
            ));
            link_ids.push(lid);
        }

        let mut links_section = String::new();
        if !link_ids.is_empty() {
            links_section.push_str("\t\t<PersistentGroupContainer Version=\"1\">\n\t\t\t<LinkContainer Version=\"1\">\n\t\t\t\t<Links Version=\"1\">\n");
            for (i, lid) in link_ids.iter().enumerate() {
                links_section.push_str(&format!(
                    "\t\t\t\t\t<Link Index=\"{i}\" ObjectRef=\"{lid}\" />\n"
                ));
            }
            links_section.push_str(
                "\t\t\t\t</Links>\n\t\t\t</LinkContainer>\n\t\t</PersistentGroupContainer>\n",
            );
        }

        let mut extra_props = String::new();
        if !dtrack_uids.is_empty() {
            extra_props.push_str("\t\t\t\t<TL.SQDataTrackViewControlState>1</TL.SQDataTrackViewControlState>\n");
            extra_props.push_str("\t\t\t\t<TL.SQDataVisibleBase>0</TL.SQDataVisibleBase>\n");
        }
        if let Some(mi) = seq.mark_in {
            extra_props.push_str(&format!(
                "\t\t\t\t<MZ.InPoint>{}</MZ.InPoint>\n",
                fps.frames_to_adobe_ticks(mi)
            ));
        }
        if let Some(mo) = seq.mark_out {
            extra_props.push_str(&format!(
                "\t\t\t\t<MZ.OutPoint>{}</MZ.OutPoint>\n",
                fps.frames_to_adobe_ticks(mo)
            ));
        }

        let work_out = dur_ticks.max(fps.frames_to_adobe_ticks(250));
        self.push(format!(
            "\t<Sequence ObjectUID=\"{}\" ClassID=\"6a15d903-8739-11d5-af2d-9b7855ad8974\" Version=\"12\">\n\
             \t\t<Node Version=\"1\">\n\
             \t\t\t<Properties Version=\"1\">\n\
             \t\t\t\t<AMM.CurrentSolo>[]</AMM.CurrentSolo>\n\
             \t\t\t\t<MZ.EditLine>0</MZ.EditLine>\n\
             \t\t\t\t<MZ.Sequence.AudioTimeDisplayFormat>200</MZ.Sequence.AudioTimeDisplayFormat>\n\
             \t\t\t\t<MZ.Sequence.VideoTimeDisplayFormat>{td}</MZ.Sequence.VideoTimeDisplayFormat>\n\
             \t\t\t\t<MZ.WorkInPoint>0</MZ.WorkInPoint>\n\
             \t\t\t\t<MZ.WorkOutPoint>{work_out}</MZ.WorkOutPoint>\n\
             \t\t\t\t<Monitor.ProgramZoomIn>0</Monitor.ProgramZoomIn>\n\
             \t\t\t\t<Monitor.ProgramZoomOut>{dur_ticks}</Monitor.ProgramZoomOut>\n\
             \t\t\t\t<TL.SQAVDividerPosition>0.5</TL.SQAVDividerPosition>\n\
             \t\t\t\t<TL.SQHeaderWidth>180</TL.SQHeaderWidth>\n\
             \t\t\t\t<TL.SQTimePerPixel>0.015503875968992248</TL.SQTimePerPixel>\n\
             \t\t\t\t<MZ.Sequence.EditingModeGUID>{EDITING_MODE_GUID}</MZ.Sequence.EditingModeGUID>\n\
             \t\t\t\t<MZ.Sequence.PreviewUseMaxBitDepth>false</MZ.Sequence.PreviewUseMaxBitDepth>\n\
             \t\t\t\t<MZ.Sequence.PreviewUseMaxRenderQuality>false</MZ.Sequence.PreviewUseMaxRenderQuality>\n\
             \t\t\t\t<MZ.Sequence.PreviewFrameSizeWidth>{w}</MZ.Sequence.PreviewFrameSizeWidth>\n\
             \t\t\t\t<MZ.Sequence.PreviewFrameSizeHeight>{h}</MZ.Sequence.PreviewFrameSizeHeight>\n\
             \t\t\t\t<MZ.ZeroPoint>{zero_point_ticks}</MZ.ZeroPoint>\n\
             {extra_props}\
             \t\t\t</Properties>\n\
             \t\t</Node>\n\
             \t\t<MarkerOwner Version=\"1\">\n\
             \t\t\t<Markers ObjectRef=\"{seq_markers_id}\" />\n\
             \t\t</MarkerOwner>\n\
             {links_section}\
             \t\t<TrackGroups Version=\"1\">\n\
             \t\t\t<TrackGroup Version=\"1\" Index=\"0\">\n\
             \t\t\t\t<First>{MEDIA_TYPE_VIDEO}</First>\n\
             \t\t\t\t<Second ObjectRef=\"{vtg_id}\" />\n\
             \t\t\t</TrackGroup>\n\
             \t\t\t<TrackGroup Version=\"1\" Index=\"1\">\n\
             \t\t\t\t<First>{MEDIA_TYPE_AUDIO}</First>\n\
             \t\t\t\t<Second ObjectRef=\"{atg_id}\" />\n\
             \t\t\t</TrackGroup>\n\
             \t\t\t<TrackGroup Version=\"1\" Index=\"2\">\n\
             \t\t\t\t<First>{MEDIA_TYPE_DATA}</First>\n\
             \t\t\t\t<Second ObjectRef=\"{dtg_id}\" />\n\
             \t\t\t</TrackGroup>\n\
             \t\t</TrackGroups>\n\
             \t\t<Name>{escaped_name}</Name>\n\
             \t</Sequence>",
            seq_handle.seq_uid
        ));

        // Emit Sequence's VideoSequenceSource, AudioSequenceSource, MasterClip, and ClipProjectItem
        self.push(format!(
            "\t<VideoSequenceSource ObjectID=\"{}\" ClassID=\"4752dfa9-7a7e-4a3b-a25b-cafde1a8d036\" Version=\"3\">\n\
             \t\t<SequenceSource Version=\"4\">\n\
             \t\t\t<Content Version=\"10\" />\n\
             \t\t\t<Sequence ObjectURef=\"{}\" />\n\
             \t\t</SequenceSource>\n\
             \t\t<OriginalDuration>{dur_ticks}</OriginalDuration>\n\
             \t</VideoSequenceSource>",
            seq_handle.video_source_id, seq_handle.seq_uid
        ));
        self.push(format!(
            "\t<AudioSequenceSource ObjectID=\"{}\" ClassID=\"e8d4cc83-38cb-491f-9d94-e5f7e3b205ee\" Version=\"7\">\n\
             \t\t<SequenceSource Version=\"4\">\n\
             \t\t\t<Content Version=\"10\" />\n\
             \t\t\t<Sequence ObjectURef=\"{}\" />\n\
             \t\t</SequenceSource>\n\
             \t\t<OriginalDuration>{dur_ticks}</OriginalDuration>\n\
             \t</AudioSequenceSource>",
            seq_handle.audio_source_id, seq_handle.seq_uid
        ));

        let seq_log_id = self.alloc_id();
        self.push(format!(
            "\t<ClipLoggingInfo ObjectID=\"{seq_log_id}\" ClassID=\"77ab7fdd-dcdf-465d-9906-7a330ca1e738\" Version=\"10\" />"
        ));
        let seq_ac_chain_id = self.alloc_id();
        self.push(format!(
            "\t<AudioComponentChain ObjectID=\"{seq_ac_chain_id}\" ClassID=\"3cb131d1-d3c0-47ae-a19a-bdf75ea11674\" Version=\"4\">\n\
             \t\t<DefaultVol>true</DefaultVol>\n\
             \t\t<DefaultVolumeComponentID>1</DefaultVolumeComponentID>\n\
             \t\t<DefaultChannelVolumeComponentID>2</DefaultChannelVolumeComponentID>\n\
             \t\t<ComponentChain Version=\"3\" />\n\
             \t\t<AudioChannelLayout>{LAYOUT_STEREO}</AudioChannelLayout>\n\
             \t\t<ChannelType>1</ChannelType>\n\
             \t</AudioComponentChain>"
        ));
        let seq_audio_clip_id = self.alloc_id();
        let seq_sec_ids = self.emit_secondary_contents(seq_handle.audio_source_id, 2, 0);
        self.push(format!(
            "\t<AudioClip ObjectID=\"{seq_audio_clip_id}\" ClassID=\"b8830d03-de02-41ee-84ec-fe566dc70cd9\" Version=\"8\">\n\
             \t\t<Clip Version=\"18\">\n\
             \t\t\t<Node Version=\"1\"><Properties Version=\"1\">\n\
             \t\t\t\t<asl.clip.label.color>19005</asl.clip.label.color>\n\
             \t\t\t\t<asl.clip.label.name>BE.Prefs.LabelColors.5</asl.clip.label.name>\n\
             \t\t\t</Properties></Node>\n\
             \t\t\t<Source ObjectRef=\"{}\" />\n\
             \t\t\t<ClipID>{}</ClipID>\n\
             \t\t\t<InUse>false</InUse>\n\
             \t\t</Clip>\n\
             \t\t<SecondaryContents Version=\"1\">\n\
             \t\t\t<SecondaryContentItem Index=\"0\" ObjectRef=\"{}\" />\n\
             \t\t\t<SecondaryContentItem Index=\"1\" ObjectRef=\"{}\" />\n\
             \t\t</SecondaryContents>\n\
             \t\t<AudioChannelLayout>{LAYOUT_STEREO}</AudioChannelLayout>\n\
             \t</AudioClip>",
            seq_handle.audio_source_id,
            Uuid::new_v4(),
            seq_sec_ids[0],
            seq_sec_ids[1]
        ));
        let seq_video_clip_id = self.alloc_id();
        self.push(format!(
            "\t<VideoClip ObjectID=\"{seq_video_clip_id}\" ClassID=\"9308dbef-2440-4acb-9ab2-953b9a4e82ec\" Version=\"11\">\n\
             \t\t<Clip Version=\"18\">\n\
             \t\t\t<Node Version=\"1\"><Properties Version=\"1\">\n\
             \t\t\t\t<asl.clip.label.color>19005</asl.clip.label.color>\n\
             \t\t\t\t<asl.clip.label.name>BE.Prefs.LabelColors.5</asl.clip.label.name>\n\
             \t\t\t</Properties></Node>\n\
             \t\t\t<Source ObjectRef=\"{}\" />\n\
             \t\t\t<ClipID>{}</ClipID>\n\
             \t\t\t<InUse>false</InUse>\n\
             \t\t</Clip>\n\
             \t</VideoClip>",
            seq_handle.video_source_id,
            Uuid::new_v4()
        ));
        let seq_cg_id = self.emit_channel_groups(2);
        self.push(format!(
            "\t<MasterClip ObjectUID=\"{}\" ClassID=\"fb11c33a-b0a9-4465-aa94-b6d5db2628cf\" Version=\"12\">\n\
             \t\t<LoggingInfo ObjectRef=\"{seq_log_id}\" />\n\
             \t\t<AudioComponentChains Version=\"1\">\n\
             \t\t\t<AudioComponentChain Index=\"0\" ObjectRef=\"{seq_ac_chain_id}\" />\n\
             \t\t</AudioComponentChains>\n\
             \t\t<Clips Version=\"1\">\n\
             \t\t\t<Clip Index=\"0\" ObjectRef=\"{seq_audio_clip_id}\" />\n\
             \t\t\t<Clip Index=\"1\" ObjectRef=\"{seq_video_clip_id}\" />\n\
             \t\t</Clips>\n\
             \t\t<AudioClipChannelGroups ObjectRef=\"{seq_cg_id}\" />\n\
             \t\t<Name>{escaped_name}</Name>\n\
             \t\t<MasterClipChangeVersion>1</MasterClipChangeVersion>\n\
             \t</MasterClip>",
            seq_handle.master_clip_uid
        ));
        self.push(format!(
            "\t<ClipProjectItem ObjectUID=\"{}\" ClassID=\"cb4e0ed7-aca1-4171-8525-e3658dec06dd\" Version=\"1\">\n\
             \t\t<ProjectItem Version=\"1\">\n\
             \t\t\t<Node Version=\"1\"><Properties Version=\"1\">\n\
             \t\t\t\t<Column.PropertyText.Label>BE.Prefs.LabelColors.5</Column.PropertyText.Label>\n\
             \t\t\t</Properties></Node>\n\
             \t\t\t<Name>{escaped_name}</Name>\n\
             \t\t</ProjectItem>\n\
             \t\t<MasterClip ObjectURef=\"{}\" />\n\
             \t</ClipProjectItem>",
            seq_handle.clip_project_item_uid, seq_handle.master_clip_uid
        ));
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn emit_video_track(
        &mut self,
        track: &Track,
        track_idx: usize,
        seq: &Sequence,
        fps: Rational,
        seq_w: u32,
        seq_h: u32,
        link_groups: &mut BTreeMap<String, Vec<u64>>,
        report: &mut ConversionReport,
    ) -> String {
        let track_uid = Uuid::new_v4().to_string();

        // Pre-allocate transition IDs and match HeadTransition / TailTransition to clips
        let (trans_ids, head_by_clip, tail_by_clip) =
            self.emit_track_transitions(track, TrackKind::Video, fps);

        let mut item_ids = Vec::with_capacity(track.clips.len());
        for (clip_idx, clip) in track.clips.iter().enumerate() {
            if let Some(ti_id) = self.emit_video_clip_item(
                clip,
                seq,
                fps,
                seq_w,
                seq_h,
                head_by_clip.get(&clip_idx).copied(),
                tail_by_clip.get(&clip_idx).copied(),
                report,
            ) {
                if let Some(ref gid) = clip.link_group_id {
                    link_groups.entry(gid.clone()).or_default().push(ti_id);
                }
                item_ids.push(ti_id);
                report.video_clips_converted += 1;
            }
        }

        let mut clips_xml = String::new();
        for (i, id) in item_ids.iter().enumerate() {
            clips_xml.push_str(&format!(
                "\t\t\t\t\t<TrackItem Index=\"{i}\" ObjectRef=\"{id}\" />\n"
            ));
        }
        let mut trans_xml = String::new();
        for (i, id) in trans_ids.iter().enumerate() {
            trans_xml.push_str(&format!(
                "\t\t\t\t\t<TrackItem Index=\"{i}\" ObjectRef=\"{id}\" />\n"
            ));
        }

        let mut props_xml = "\t\t\t\t\t\t<TL.SQTrackExpanded>0</TL.SQTrackExpanded>\n\
             \t\t\t\t\t\t<TL.SQTrackExpandedHeight>41</TL.SQTrackExpandedHeight>\n\
             \t\t\t\t\t\t<TL.SQTrackShy>0</TL.SQTrackShy>\n"
            .to_string();
        if track_idx == 0 {
            props_xml.push_str("\t\t\t\t\t\t<MZ.TrackTargeted>1</MZ.TrackTargeted>\n");
        }
        if !track.name.is_empty() && track.name != format!("V{}", track_idx + 1) {
            props_xml.push_str(&format!(
                "\t\t\t\t\t\t<MZ.TrackName>{}</MZ.TrackName>\n",
                xml_escape(&track.name)
            ));
        }

        let muted_el = if track.muted || !track.enabled {
            "\t\t\t\t<IsMuted>true</IsMuted>\n"
        } else {
            ""
        };
        let locked_el = if track.locked {
            "\t\t\t\t<IsLocked>true</IsLocked>\n"
        } else {
            ""
        };

        self.push(format!(
            "\t<VideoClipTrack ObjectUID=\"{track_uid}\" ClassID=\"f68dcd81-8805-11d5-af2d-9bfa89d4ddd4\" Version=\"1\">\n\
             \t\t<ClipTrack Version=\"2\">\n\
             \t\t\t<Track Version=\"4\">\n\
             \t\t\t\t<Node Version=\"1\">\n\
             \t\t\t\t\t<Properties Version=\"1\">\n\
             {props_xml}\
             \t\t\t\t\t</Properties>\n\
             \t\t\t\t</Node>\n\
             {muted_el}\
             {locked_el}\
             \t\t\t\t<ID>{}</ID>\n\
             \t\t\t\t<MediaType>{MEDIA_TYPE_VIDEO}</MediaType>\n\
             \t\t\t\t<Index>{track_idx}</Index>\n\
             \t\t\t</Track>\n\
             \t\t\t<ClipItems Version=\"3\">\n\
             \t\t\t\t<TrackItems Version=\"1\">\n\
             {clips_xml}\
             \t\t\t\t</TrackItems>\n\
             \t\t\t\t<MediaType>{MEDIA_TYPE_VIDEO}</MediaType>\n\
             \t\t\t\t<Index>{track_idx}</Index>\n\
             \t\t\t</ClipItems>\n\
             \t\t\t<TransitionItems Version=\"3\">\n\
             \t\t\t\t<TrackItems Version=\"1\">\n\
             {trans_xml}\
             \t\t\t\t</TrackItems>\n\
             \t\t\t\t<MediaType>{MEDIA_TYPE_VIDEO}</MediaType>\n\
             \t\t\t\t<Index>{track_idx}</Index>\n\
             \t\t\t</TransitionItems>\n\
             \t\t</ClipTrack>\n\
             \t</VideoClipTrack>",
            track_idx + 1
        ));

        track_uid
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn emit_audio_track(
        &mut self,
        track: &Track,
        track_idx: usize,
        seq: &Sequence,
        fps: Rational,
        assign_track_num: Option<usize>,
        link_groups: &mut BTreeMap<String, Vec<u64>>,
        report: &mut ConversionReport,
    ) -> String {
        let track_uid = Uuid::new_v4().to_string();

        let (trans_ids, head_by_clip, tail_by_clip) =
            self.emit_track_transitions(track, TrackKind::Audio, fps);

        let track_has_stereo_clip = track.clips.iter().any(|c| {
            c.audio_channel == 0
                && self
                    .media_by_id
                    .get(&c.media_id)
                    .or_else(|| {
                        self.media_by_path
                            .get(&c.media_path.replace('\\', "/").to_ascii_lowercase())
                    })
                    .map(|h| h.is_stereo && !h.is_multi_mono)
                    .unwrap_or(false)
        });
        let effective_track_channels = if track.audio_channels == 6 {
            6
        } else if track.audio_channels == 1 && !track_has_stereo_clip {
            1
        } else {
            2
        };

        let mut item_ids = Vec::with_capacity(track.clips.len());
        for (clip_idx, clip) in track.clips.iter().enumerate() {
            if let Some(ti_id) = self.emit_audio_clip_item(
                clip,
                seq,
                fps,
                effective_track_channels,
                head_by_clip.get(&clip_idx).copied(),
                tail_by_clip.get(&clip_idx).copied(),
                report,
            ) {
                if let Some(ref gid) = clip.link_group_id {
                    link_groups.entry(gid.clone()).or_default().push(ti_id);
                }
                item_ids.push(ti_id);
                report.audio_clips_converted += 1;
            }
        }

        let (track_chain_id, panner_id) = self.emit_audio_track_mixer_components(
            false,
            effective_track_channels,
            track.volume_db,
            track.pan,
        );

        let mut clips_xml = String::new();
        for (i, id) in item_ids.iter().enumerate() {
            clips_xml.push_str(&format!(
                "\t\t\t\t\t<TrackItem Index=\"{i}\" ObjectRef=\"{id}\" />\n"
            ));
        }
        let mut trans_xml = String::new();
        for (i, id) in trans_ids.iter().enumerate() {
            trans_xml.push_str(&format!(
                "\t\t\t\t\t<TrackItem Index=\"{i}\" ObjectRef=\"{id}\" />\n"
            ));
        }

        let mut props_xml = "\t\t\t\t\t\t<TL.SQTrackExpanded>0</TL.SQTrackExpanded>\n\
             \t\t\t\t\t\t<TL.SQTrackExpandedHeight>41</TL.SQTrackExpandedHeight>\n\
             \t\t\t\t\t\t<TL.SQTrackAudioKeyframeStyle>0</TL.SQTrackAudioKeyframeStyle>\n\
             \t\t\t\t\t\t<TL.SQTrackShy>0</TL.SQTrackShy>\n\
             \t\t\t\t\t\t<CM.KeyframeMode>true</CM.KeyframeMode>\n"
            .to_string();
        if track_idx == 0 {
            props_xml.push_str("\t\t\t\t\t\t<MZ.TrackTargeted>1</MZ.TrackTargeted>\n");
        }
        if !track.name.is_empty() && track.name != format!("A{}", track_idx + 1) {
            props_xml.push_str(&format!(
                "\t\t\t\t\t\t<MZ.TrackName>{}</MZ.TrackName>\n",
                xml_escape(&track.name)
            ));
        }

        let muted_el = if track.muted || !track.enabled {
            "\t\t\t\t<IsMuted>true</IsMuted>\n"
        } else {
            ""
        };
        let locked_el = if track.locked {
            "\t\t\t\t<IsLocked>true</IsLocked>\n"
        } else {
            ""
        };
        let solo_el = if track.solo {
            "\t\t\t\t<Solo>1</Solo>\n"
        } else {
            ""
        };

        let assign_el = if let Some(target_id) = assign_track_num {
            format!("\t\t\t<Assign>{target_id}</Assign>\n")
        } else {
            String::new()
        };
        let channel_type_el = if effective_track_channels == 6 {
            "\t\t\t<ChannelType>2</ChannelType>\n"
        } else if effective_track_channels == 1 {
            "\t\t\t<ChannelType>0</ChannelType>\n"
        } else {
            ""
        };

        self.push(format!(
            "\t<AudioClipTrack ObjectUID=\"{track_uid}\" ClassID=\"097f6203-99ae-11d5-84f2-8cf14bde7040\" Version=\"7\">\n\
             \t\t<ClipTrack Version=\"2\">\n\
             \t\t\t<Track Version=\"4\">\n\
             \t\t\t\t<Node Version=\"1\">\n\
             \t\t\t\t\t<Properties Version=\"1\">\n\
             {props_xml}\
             \t\t\t\t\t</Properties>\n\
             \t\t\t\t</Node>\n\
             {muted_el}\
             {locked_el}\
             {solo_el}\
             \t\t\t\t<ID>{}</ID>\n\
             \t\t\t\t<MediaType>{MEDIA_TYPE_AUDIO}</MediaType>\n\
             \t\t\t\t<Index>{track_idx}</Index>\n\
             \t\t\t</Track>\n\
             \t\t\t<ClipItems Version=\"3\">\n\
             \t\t\t\t<TrackItems Version=\"1\">\n\
             {clips_xml}\
             \t\t\t\t</TrackItems>\n\
             \t\t\t\t<MediaType>{MEDIA_TYPE_AUDIO}</MediaType>\n\
             \t\t\t\t<Index>{track_idx}</Index>\n\
             \t\t\t</ClipItems>\n\
             \t\t\t<TransitionItems Version=\"3\">\n\
             \t\t\t\t<TrackItems Version=\"1\">\n\
             {trans_xml}\
             \t\t\t\t</TrackItems>\n\
             \t\t\t\t<MediaType>{MEDIA_TYPE_AUDIO}</MediaType>\n\
             \t\t\t\t<Index>{track_idx}</Index>\n\
             \t\t\t</TransitionItems>\n\
             \t\t</ClipTrack>\n\
             \t\t<AudioTrack Version=\"12\">\n\
             \t\t\t<ComponentOwner Version=\"1\">\n\
             \t\t\t\t<Components ObjectRef=\"{track_chain_id}\" />\n\
             \t\t\t</ComponentOwner>\n\
             \t\t\t<Panner ObjectRef=\"{panner_id}\" />\n\
             \t\t\t<ID>{}</ID>\n\
             {assign_el}\
             \t\t\t<NextPannerID>4294967279</NextPannerID>\n\
             {channel_type_el}\
             \t\t</AudioTrack>\n\
             \t</AudioClipTrack>",
            track_idx + 2,
            Uuid::new_v4()
        ));

        track_uid
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn emit_audio_mix_track(
        &mut self,
        mix_id: u64,
        is_master: bool,
        track_num_id: usize,
        track_index: usize,
        name: Option<&str>,
        channels: u32,
        assign_parent: Option<usize>,
        sources: &[(bool, String)],
    ) {
        let (ch_type, layout) = premiere_channel_type_and_layout(channels);
        let (chain_id, panner_id) =
            self.emit_audio_track_mixer_components(is_master, channels, 0.0, 0.0);
        let inlet_id = self.alloc_id();
        let mut sources_xml = String::new();
        for (i, (is_uref, id)) in sources.iter().enumerate() {
            if *is_uref {
                sources_xml.push_str(&format!(
                    "\t\t\t<Source Index=\"{i}\" ObjectURef=\"{id}\" />\n"
                ));
            } else {
                sources_xml.push_str(&format!(
                    "\t\t\t<Source Index=\"{i}\" ObjectRef=\"{id}\" />\n"
                ));
            }
        }
        self.push(format!(
            "\t<AudioTrackInlet ObjectID=\"{inlet_id}\" ClassID=\"be3af080-e8c6-11d5-abc4-a1c6d5dee670\" Version=\"4\">\n\
             \t\t<Sources Version=\"1\">\n\
             {sources_xml}\
             \t\t</Sources>\n\
             \t\t<AudioChannelLayout>{layout}</AudioChannelLayout>\n\
             \t</AudioTrackInlet>"
        ));
        let sub_type = if is_master { 3 } else { 2 };
        let assign_el = if is_master {
            "\t\t\t<Assign>0</Assign>\n".to_string()
        } else if let Some(parent_num) = assign_parent {
            format!("\t\t\t<Assign>{parent_num}</Assign>\n")
        } else {
            String::new()
        };
        let channel_type_el = if ch_type != 1 {
            format!("\t\t\t<ChannelType>{ch_type}</ChannelType>\n")
        } else {
            String::new()
        };
        let name_prop = name
            .filter(|n| !n.trim().is_empty())
            .map(|n| format!("\t\t\t\t\t<MZ.TrackName>{}</MZ.TrackName>\n", xml_escape(n)))
            .unwrap_or_default();
        self.push(format!(
            "\t<AudioMixTrack ObjectID=\"{mix_id}\" ClassID=\"4b1d8400-e89e-11d5-abc4-a1a13b1e80a0\" Version=\"4\">\n\
             \t\t<AudioTrack Version=\"12\">\n\
             \t\t\t<ComponentOwner Version=\"1\">\n\
             \t\t\t\t<Components ObjectRef=\"{chain_id}\" />\n\
             \t\t\t</ComponentOwner>\n\
             \t\t\t<Panner ObjectRef=\"{panner_id}\" />\n\
             \t\t\t<ID>{}</ID>\n\
             \t\t\t<SubType>{sub_type}</SubType>\n\
             {assign_el}\
             \t\t\t<NextPannerID>4294967279</NextPannerID>\n\
             {channel_type_el}\
             \t\t</AudioTrack>\n\
             \t\t<Track Version=\"4\">\n\
             \t\t\t<Node Version=\"1\">\n\
             \t\t\t\t<Properties Version=\"1\">\n\
             \t\t\t\t\t<TL.SQTrackExpanded>0</TL.SQTrackExpanded>\n\
             \t\t\t\t\t<TL.SQTrackExpandedHeight>41</TL.SQTrackExpandedHeight>\n\
             {name_prop}\
             \t\t\t\t</Properties>\n\
             \t\t\t</Node>\n\
             \t\t\t<ID>{track_num_id}</ID>\n\
             \t\t\t<MediaType>{MEDIA_TYPE_AUDIO}</MediaType>\n\
             \t\t\t<Index>{track_index}</Index>\n\
             \t\t</Track>\n\
             \t\t<Inlet ObjectRef=\"{inlet_id}\" />\n\
             \t</AudioMixTrack>",
            Uuid::new_v4()
        ));
    }

    pub(super) fn emit_audio_track_mixer_components(
        &mut self,
        is_master: bool,
        channels: u32,
        volume_db: f64,
        pan: f64,
    ) -> (u64, u64) {
        let (ch_type, layout) = premiere_channel_type_and_layout(channels);
        let vol_param = self.alloc_id();
        let vol_val_xml = if volume_db.is_finite() && volume_db.abs() > 1e-3 {
            let lin = nle_core::db_to_linear(volume_db.clamp(nle_core::AUDIO_SILENCE_DB, 15.0));
            format!(
                "\t\t<StartKeyframe>{START_KF_SENTINEL},{lin:.9},0,0,0,0,0,0</StartKeyframe>\n\
                 \t\t<CurrentValue>{lin:.9}</CurrentValue>\n"
            )
        } else {
            String::new()
        };
        self.push(format!(
            "\t<AudioComponentParam ObjectID=\"{vol_param}\" ClassID=\"a714635e-a628-4b27-9d59-77eba47dbc1a\" Version=\"10\">\n\
             {vol_val_xml}\
             \t\t<Name>Volume</Name>\n\
             \t\t<RangeLocked>false</RangeLocked>\n\
             \t\t<UnitsString>dB</UnitsString>\n\
             \t\t<UpperBound>5.6234130859375</UpperBound>\n\
             \t</AudioComponentParam>"
        ));
        let mute_param = self.alloc_id();
        self.push(format!(
            "\t<AudioComponentParam ObjectID=\"{mute_param}\" ClassID=\"32657501-3aa4-445f-a49b-d09ecb9fa1ae\" Version=\"10\">\n\
             \t\t<Name>Mute</Name>\n\
             \t\t<RangeLocked>false</RangeLocked>\n\
             \t</AudioComponentParam>"
        ));
        let fader_id = self.alloc_id();
        self.push(format!(
            "\t<AudioFader ObjectID=\"{fader_id}\" ClassID=\"1a38c583-ed5c-11d5-abc4-c1cbf61ec590\" Version=\"3\">\n\
             \t\t<AudioComponent Version=\"3\">\n\
             \t\t\t<Component Version=\"7\">\n\
             \t\t\t\t<Params Version=\"1\">\n\
             \t\t\t\t\t<Param Index=\"0\" ObjectRef=\"{vol_param}\" />\n\
             \t\t\t\t\t<Param Index=\"1\" ObjectRef=\"{mute_param}\" />\n\
             \t\t\t\t</Params>\n\
             \t\t\t\t<ID>1</ID>\n\
             \t\t\t</Component>\n\
             \t\t\t<AudioChannelLayout>{layout}</AudioChannelLayout>\n\
             \t\t\t<AudioComponentType>1</AudioComponentType>\n\
             \t\t\t<FrameRate>{TICKS_PER_48KHZ_SAMPLE}</FrameRate>\n\
             \t\t\t<ChannelType>{ch_type}</ChannelType>\n\
             \t\t</AudioComponent>\n\
             \t</AudioFader>"
        ));
        let meter_id = self.alloc_id();
        self.push(format!(
            "\t<AudioMeter ObjectID=\"{meter_id}\" ClassID=\"72ea4700-f615-11d5-abc4-c186585e63e0\" Version=\"2\">\n\
             \t\t<AudioComponent Version=\"3\">\n\
             \t\t\t<Component Version=\"7\"><ID>2</ID></Component>\n\
             \t\t\t<AudioChannelLayout>{layout}</AudioChannelLayout>\n\
             \t\t\t<AudioComponentType>2</AudioComponentType>\n\
             \t\t\t<FrameRate>{TICKS_PER_48KHZ_SAMPLE}</FrameRate>\n\
             \t\t\t<ChannelType>{ch_type}</ChannelType>\n\
             \t\t</AudioComponent>\n\
             \t</AudioMeter>"
        ));
        let chain_id = self.alloc_id();
        self.push(format!(
            "\t<AudioComponentChain ObjectID=\"{chain_id}\" ClassID=\"3cb131d1-d3c0-47ae-a19a-bdf75ea11674\" Version=\"4\">\n\
             \t\t<ComponentChain Version=\"3\">\n\
             \t\t\t<Components Version=\"1\">\n\
             \t\t\t\t<Component Index=\"0\" ObjectRef=\"{fader_id}\" />\n\
             \t\t\t\t<Component Index=\"1\" ObjectRef=\"{meter_id}\" />\n\
             \t\t\t</Components>\n\
             \t\t</ComponentChain>\n\
             \t\t<AudioChannelLayout>{layout}</AudioChannelLayout>\n\
             \t\t<ChannelType>{ch_type}</ChannelType>\n\
             \t</AudioComponentChain>"
        ));

        let pan_norm = if pan.is_finite() && pan.abs() > 1e-3 {
            ((100.0 - pan.clamp(-100.0, 100.0)) / 200.0).clamp(0.0, 1.0)
        } else {
            0.5
        };
        let panner_id = self.alloc_id();
        if !is_master && ch_type == 0 {
            // Native Premiere Pro 2026 mono-to-stereo panner (`MonoToStereoPanProcessor`)
            let pan_param = self.alloc_id();
            self.push(format!(
                "\t<AudioComponentParam ObjectID=\"{pan_param}\" ClassID=\"a714635e-a628-4b27-9d59-77eba47dbc1a\" Version=\"10\">\n\
                 \t\t<StartKeyframe>{START_KF_SENTINEL},{pan_norm:.6},0,0,0,0,0,0</StartKeyframe>\n\
                 \t\t<CurrentValue>{pan_norm:.6}</CurrentValue>\n\
                 \t\t<Name>Pan</Name>\n\
                 \t\t<IsInverted>true</IsInverted>\n\
                 \t</AudioComponentParam>"
            ));
            self.push(format!(
                "\t<MonoToStereoPanProcessor ObjectID=\"{panner_id}\" ClassID=\"33a94283-ee2c-11d5-abc4-c1cd7f9e3c10\" Version=\"1\">\n\
                 \t\t<PanProcessor Version=\"3\">\n\
                 \t\t\t<AudioComponent Version=\"3\">\n\
                 \t\t\t\t<Component Version=\"7\">\n\
                 \t\t\t\t\t<Params Version=\"1\">\n\
                 \t\t\t\t\t\t<Param Index=\"0\" ObjectRef=\"{pan_param}\" />\n\
                 \t\t\t\t\t</Params>\n\
                 \t\t\t\t\t<ID>4294967280</ID>\n\
                 \t\t\t\t</Component>\n\
                 \t\t\t\t<AudioChannelLayout>{LAYOUT_MONO}</AudioChannelLayout>\n\
                 \t\t\t\t<AudioComponentType>0</AudioComponentType>\n\
                 \t\t\t\t<FrameRate>{TICKS_PER_48KHZ_SAMPLE}</FrameRate>\n\
                 \t\t\t\t<ChannelType>0</ChannelType>\n\
                 \t\t\t</AudioComponent>\n\
                 \t\t\t<OutputAudioChannelLayout>{LAYOUT_STEREO}</OutputAudioChannelLayout>\n\
                 \t\t</PanProcessor>\n\
                 \t</MonoToStereoPanProcessor>"
            ));
        } else if is_master || ch_type != 1 {
            let out_ch_type = if is_master || ch_type == 2 { ch_type } else { 1 };
            self.push(format!(
                "\t<DefaultPanProcessor ObjectID=\"{panner_id}\" ClassID=\"33a94282-ee2c-11d5-abc4-c1cd7f9e3c10\" Version=\"2\">\n\
                 \t\t<PanProcessor Version=\"3\">\n\
                 \t\t\t<AudioComponent Version=\"3\">\n\
                 \t\t\t\t<Component Version=\"7\"><ID>4294967280</ID></Component>\n\
                 \t\t\t\t<AudioChannelLayout>{layout}</AudioChannelLayout>\n\
                 \t\t\t\t<AudioComponentType>0</AudioComponentType>\n\
                 \t\t\t\t<FrameRate>{TICKS_PER_48KHZ_SAMPLE}</FrameRate>\n\
                 \t\t\t\t<ChannelType>{ch_type}</ChannelType>\n\
                 \t\t\t</AudioComponent>\n\
                 \t\t</PanProcessor>\n\
                 \t\t<DefaultPannerOutputChannelType>{out_ch_type}</DefaultPannerOutputChannelType>\n\
                 \t\t<DefaultPannerInputChannelType>{ch_type}</DefaultPannerInputChannelType>\n\
                 \t</DefaultPanProcessor>"
            ));
        } else {
            let bal_param = self.alloc_id();
            self.push(format!(
                "\t<AudioComponentParam ObjectID=\"{bal_param}\" ClassID=\"a714635e-a628-4b27-9d59-77eba47dbc1a\" Version=\"10\">\n\
                 \t\t<StartKeyframe>{START_KF_SENTINEL},{pan_norm:.6},0,0,0,0,0,0</StartKeyframe>\n\
                 \t\t<CurrentValue>{pan_norm:.6}</CurrentValue>\n\
                 \t\t<Name>Balance</Name>\n\
                 \t\t<IsInverted>true</IsInverted>\n\
                 \t</AudioComponentParam>"
            ));
            self.push(format!(
                "\t<StereoToStereoPanProcessor ObjectID=\"{panner_id}\" ClassID=\"7bf86a01-efbe-11d5-abc4-c1ce2b1e9090\" Version=\"1\">\n\
                 \t\t<PanProcessor Version=\"3\">\n\
                 \t\t\t<AudioComponent Version=\"3\">\n\
                 \t\t\t\t<Component Version=\"7\">\n\
                 \t\t\t\t\t<Params Version=\"1\">\n\
                 \t\t\t\t\t\t<Param Index=\"0\" ObjectRef=\"{bal_param}\" />\n\
                 \t\t\t\t\t</Params>\n\
                 \t\t\t\t\t<ID>4294967280</ID>\n\
                 \t\t\t\t</Component>\n\
                 \t\t\t\t<AudioChannelLayout>{layout}</AudioChannelLayout>\n\
                 \t\t\t\t<AudioComponentType>0</AudioComponentType>\n\
                 \t\t\t\t<FrameRate>{TICKS_PER_48KHZ_SAMPLE}</FrameRate>\n\
                 \t\t\t\t<ChannelType>{ch_type}</ChannelType>\n\
                 \t\t\t</AudioComponent>\n\
                 \t\t</PanProcessor>\n\
                 \t</StereoToStereoPanProcessor>"
            ));
        }

        (chain_id, panner_id)
    }
}

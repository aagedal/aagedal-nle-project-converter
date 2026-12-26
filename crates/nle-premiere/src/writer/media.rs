use super::helpers::{
    append_premiere_item_metadata_props, format_premiere_par, is_native_hd_anamorphic_par,
    normalize_uuid, premiere_channel_type_and_layout, premiere_label_color_int,
    video_time_display_format,
};
use super::{
    DEF_MAPPING_ID, LAYOUT_51, LAYOUT_MONO, LAYOUT_STEREO, MediaHandle, PrprojBuilder, SeqHandle,
};
use nle_core::{
    ADOBE_TICKS_PER_SECOND, AlphaMode, ConversionReport, MediaAsset, MediaKind, Project,
    ProjectBin, Rational, xml_escape,
};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use uuid::Uuid;

impl<'a> PrprojBuilder<'a> {
    pub(super) fn emit_media_asset(
        &mut self,
        asset: &MediaAsset,
        has_audio: bool,
        effective_audio_channels: u32,
        is_multi_mono: bool,
    ) -> MediaHandle {
        let media_uid = Uuid::new_v4().to_string();
        let master_clip_uid = Uuid::new_v4().to_string();
        let clip_project_item_uid = Uuid::new_v4().to_string();

        let fps = if asset.frame_rate.num > 0 && asset.frame_rate.den > 0 {
            asset.frame_rate
        } else {
            Rational::FPS_25
        };
        let frame_ticks = fps.frames_to_adobe_ticks(1);
        let dur_frames = if asset.duration_frames > 0 {
            asset.duration_frames
        } else {
            250
        };
        let dur_ticks = fps.frames_to_adobe_ticks(dur_frames);
        let start_tc_ticks = fps.frames_to_adobe_ticks(asset.source_tc_frame.max(0));
        let is_video = asset.media_kind != MediaKind::Audio;
        let is_51 = !is_multi_mono && effective_audio_channels == 6;
        let ch_total = if is_multi_mono {
            effective_audio_channels.max(2)
        } else if is_51 {
            6
        } else if effective_audio_channels == 1 {
            1
        } else {
            2
        };
        let is_stereo = !is_multi_mono && ch_total >= 2;
        let audio_layout = if is_multi_mono {
            let entries: Vec<&str> = vec!["{\"channellabel\":0}"; ch_total as usize];
            format!("[{}]", entries.join(","))
        } else if is_51 {
            LAYOUT_51.to_string()
        } else if is_stereo {
            LAYOUT_STEREO.to_string()
        } else {
            LAYOUT_MONO.to_string()
        };
        let audio_channel_type = if is_51 {
            2
        } else if is_stereo {
            1
        } else {
            0
        };
        let sample_rate = asset.audio_sample_rate.max(8_000) as i64;
        let sample_ticks = ADOBE_TICKS_PER_SECOND / sample_rate;
        let w = if asset.width > 0 { asset.width } else { 1920 };
        let h = if asset.height > 0 { asset.height } else { 1080 };

        let video_stream_body = if is_video {
            let effective_rot = asset
                .rotation_deg
                .or_else(|| nle_core::probe_mov_mp4_rotation(&asset.path));
            let orientation_type = match effective_rot {
                Some(90) => 6,
                Some(180) => 3,
                Some(270) => 8,
                _ => 1,
            };
            // Premiere Pro's VideoStream <FrameRect> stores pre-rotation coded pixel dimensions
            // alongside <OriginalImageOrientationType> (EXIF 1=0°, 3=180°, 6=90° CW, 8=270° CW).
            let (coded_w, coded_h) = if matches!(effective_rot, Some(90) | Some(270)) {
                (h, w)
            } else {
                (w, h)
            };
            let (ignore_alpha_str, alpha_type_num) = match asset.alpha_mode {
                AlphaMode::Straight => ("false", 1),
                AlphaMode::Premultiplied => ("false", 2),
                AlphaMode::None => ("true", 0),
                AlphaMode::Default => ("false", 3),
            };
            let par_xml = if let Some(par) = asset.pixel_aspect_ratio {
                if par.is_finite() && par > 0.0 && (par - 1.0).abs() > 1e-4 {
                    let par_rat = format_premiere_par(par);
                    if is_native_hd_anamorphic_par(coded_w, coded_h, par) {
                        format!("\t\t<OriginalPAR>{par_rat}</OriginalPAR>\n")
                    } else {
                        // Premiere Pro re-reads <OriginalPAR> from the media container header on open,
                        // so non-HD-native PARs (e.g. SD PAL 720x576 overridden from 4:3 to 16:9 1024,702)
                        // must emit Interpret Footage <IsPAROverridden> + <OverriddenPAR> to stick.
                        format!(
                            "\t\t<OverriddenPAR>{par_rat}</OverriddenPAR>\n\
                             \t\t<OriginalPAR>{par_rat}</OriginalPAR>\n\
                             \t\t<IsPAROverridden>true</IsPAROverridden>\n"
                        )
                    }
                } else {
                    String::new()
                }
            } else {
                String::new()
            };
            Some(format!(
                "\t\t<Duration>{dur_ticks}</Duration>\n\
                 \t\t<IgnoreAlpha>{ignore_alpha_str}</IgnoreAlpha>\n\
                 {par_xml}\
                 \t\t<FieldTypeIsUncertain>true</FieldTypeIsUncertain>\n\
                 \t\t<OriginalImageOrientationType>{orientation_type}</OriginalImageOrientationType>\n\
                 \t\t<FrameRate>{frame_ticks}</FrameRate>\n\
                 \t\t<FrameRect>0,0,{coded_w},{coded_h}</FrameRect>\n\
                 \t\t<AlphaType>{alpha_type_num}</AlphaType>\n"
            ))
        } else {
            None
        };

        let video_stream_id = video_stream_body.as_ref().map(|body| {
            let vs_id = self.alloc_id();
            self.push(format!(
                "\t<VideoStream ObjectID=\"{vs_id}\" ClassID=\"a36e4719-3ec6-4a0c-ab11-8b4aab377aa5\" Version=\"23\">\n\
                 {body}\
                 \t</VideoStream>"
            ));
            vs_id
        });

        let audio_stream_id = if has_audio {
            let as_id = self.alloc_id();
            self.push(format!(
                "\t<AudioStream ObjectID=\"{as_id}\" ClassID=\"0b5cf52f-2b85-4863-890b-8844b64ecfe9\" Version=\"8\">\n\
                 \t\t<AudioChannelLayout>{audio_layout}</AudioChannelLayout>\n\
                 \t\t<Duration>{dur_ticks}</Duration>\n\
                 \t\t<FrameRate>{sample_ticks}</FrameRate>\n\
                 \t</AudioStream>"
            ));
            Some(as_id)
        } else {
            None
        };

        let linked_proxy_path = asset
            .proxy_path
            .as_deref()
            .map(str::trim)
            .filter(|p| !p.is_empty() && *p != asset.path);
        // When a local proxy exists on disk while the full-res path does not (e.g. unmounted
        // NAS/SMB share), mark the full-res <Media> intentionally
        // offline (<OfflineReason>1</OfflineReason>, omitting <FilePath> while preserving
        // <ActualMediaFilePath>) so Premiere opens immediately onto the attached proxy without
        // stalling on Locate Media probes.
        let full_res_offline_with_proxy = linked_proxy_path.is_some_and(|ppath| {
            !asset.path.is_empty() && !Path::new(&asset.path).exists() && Path::new(ppath).exists()
        });

        let escaped_path = xml_escape(&asset.path);
        let display_name = if asset.name.is_empty() {
            let norm_path = asset.path.replace('\\', "/");
            Path::new(&norm_path)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("Media")
                .to_string()
        } else {
            asset.name.clone()
        };
        let escaped_name = xml_escape(&display_name);

        let mut media_xml = format!(
            "\t<Media ObjectUID=\"{media_uid}\" ClassID=\"7a5c103e-f3ac-4391-b6b4-7cc3d2f9a7ff\" Version=\"30\">\n"
        );
        if let Some(as_id) = audio_stream_id {
            media_xml.push_str(&format!("\t\t<AudioStream ObjectRef=\"{as_id}\" />\n"));
        }
        if let Some(vs_id) = video_stream_id {
            media_xml.push_str(&format!("\t\t<VideoStream ObjectRef=\"{vs_id}\" />\n"));
        }
        media_xml.push_str(&format!("\t\t<FileKey>{}</FileKey>\n", Uuid::new_v4()));
        if full_res_offline_with_proxy {
            media_xml.push_str("\t\t<OfflineReason>1</OfflineReason>\n");
        }
        media_xml.push_str(&format!(
            "\t\t<ConformedAudioRate>{sample_ticks}</ConformedAudioRate>\n\
             \t\t<ActualMediaFilePath>{escaped_path}</ActualMediaFilePath>\n"
        ));
        if !full_res_offline_with_proxy {
            media_xml.push_str(&format!("\t\t<FilePath>{escaped_path}</FilePath>\n"));
        }
        media_xml.push_str(&format!("\t\t<Title>{escaped_name}</Title>\n"));
        if start_tc_ticks > 0 {
            media_xml.push_str(&format!(
                "\t\t<AlternateStart>{start_tc_ticks}</AlternateStart>\n\
                 \t\t<UseAlternateStart>true</UseAlternateStart>\n"
            ));
        }
        media_xml.push_str("\t</Media>");
        self.push(media_xml);

        // Optional attached proxy <Media> (<IsProxy>true</IsProxy>) referenced by
        // <VideoMediaSource><Content><ProxyMedia> and <AudioMediaSource><Content><AudioProxies>.
        let proxy_media_uid = if let Some(proxy_path) = linked_proxy_path {
            let p_uid = Uuid::new_v4().to_string();
            let p_vs_id = video_stream_body.as_ref().map(|body| {
                let vs_id = self.alloc_id();
                self.push(format!(
                    "\t<VideoStream ObjectID=\"{vs_id}\" ClassID=\"a36e4719-3ec6-4a0c-ab11-8b4aab377aa5\" Version=\"23\">\n\
                     {body}\
                     \t</VideoStream>"
                ));
                vs_id
            });
            let p_as_id = if has_audio {
                let as_id = self.alloc_id();
                self.push(format!(
                    "\t<AudioStream ObjectID=\"{as_id}\" ClassID=\"0b5cf52f-2b85-4863-890b-8844b64ecfe9\" Version=\"8\">\n\
                     \t\t<AudioChannelLayout>{audio_layout}</AudioChannelLayout>\n\
                     \t\t<Duration>{dur_ticks}</Duration>\n\
                     \t\t<FrameRate>{sample_ticks}</FrameRate>\n\
                     \t</AudioStream>"
                ));
                Some(as_id)
            } else {
                None
            };
            let escaped_proxy_path = xml_escape(proxy_path);
            let proxy_norm = proxy_path.replace('\\', "/");
            let proxy_title = Path::new(&proxy_norm)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(&display_name);
            let escaped_proxy_title = xml_escape(proxy_title);

            let mut p_media_xml = format!(
                "\t<Media ObjectUID=\"{p_uid}\" ClassID=\"7a5c103e-f3ac-4391-b6b4-7cc3d2f9a7ff\" Version=\"30\">\n"
            );
            if let Some(as_id) = p_as_id {
                p_media_xml.push_str(&format!("\t\t<AudioStream ObjectRef=\"{as_id}\" />\n"));
            }
            if let Some(vs_id) = p_vs_id {
                p_media_xml.push_str(&format!("\t\t<VideoStream ObjectRef=\"{vs_id}\" />\n"));
            }
            p_media_xml.push_str(&format!(
                "\t\t<FileKey>{}</FileKey>\n\
                 \t\t<ConformedAudioRate>{sample_ticks}</ConformedAudioRate>\n\
                 \t\t<IsProxy>true</IsProxy>\n\
                 \t\t<ActualMediaFilePath>{escaped_proxy_path}</ActualMediaFilePath>\n\
                 \t\t<FilePath>{escaped_proxy_path}</FilePath>\n\
                 \t\t<Title>{escaped_proxy_title}</Title>\n",
                Uuid::new_v4()
            ));
            if start_tc_ticks > 0 {
                p_media_xml.push_str(&format!(
                    "\t\t<AlternateStart>{start_tc_ticks}</AlternateStart>\n\
                     \t\t<UseAlternateStart>true</UseAlternateStart>\n"
                ));
            }
            p_media_xml.push_str("\t</Media>");
            self.push(p_media_xml);
            Some(p_uid)
        } else {
            None
        };

        // MediaSources
        let video_source_id = if is_video {
            let vms_id = self.alloc_id();
            let v_content_xml = if let Some(ref p_uid) = proxy_media_uid {
                format!(
                    "\t\t\t<Content Version=\"10\">\n\
                     \t\t\t\t<ProxyMedia ObjectURef=\"{p_uid}\" />\n\
                     \t\t\t</Content>\n"
                )
            } else {
                "\t\t\t<Content Version=\"10\" />\n".to_string()
            };
            self.push(format!(
                "\t<VideoMediaSource ObjectID=\"{vms_id}\" ClassID=\"e64ddf74-8fac-4682-8aa8-0e0ca2248949\" Version=\"2\">\n\
                 \t\t<MediaSource Version=\"4\">\n\
                 {v_content_xml}\
                 \t\t\t<Media ObjectURef=\"{media_uid}\" />\n\
                 \t\t</MediaSource>\n\
                 \t\t<OriginalDuration>{dur_ticks}</OriginalDuration>\n\
                 \t</VideoMediaSource>"
            ));
            Some(vms_id)
        } else {
            None
        };

        let audio_source_id = if has_audio {
            let ams_id = self.alloc_id();
            let a_content_xml = if let Some(ref p_uid) = proxy_media_uid {
                let mut ap_items_xml = String::new();
                for ch_idx in 0..ch_total.max(1) {
                    let ap_id = self.alloc_id();
                    self.push(format!(
                        "\t<AudioProxy ObjectID=\"{ap_id}\" ClassID=\"56e9cdb3-7244-44ff-98a3-f1932ebf202d\" Version=\"1\">\n\
                         \t\t<ProxyMedia ObjectURef=\"{p_uid}\" />\n\
                         \t\t<ProxyStreamIndex>{ch_idx}</ProxyStreamIndex>\n\
                         \t\t<OriginalSecondaryIndex>{ch_idx}</OriginalSecondaryIndex>\n\
                         \t</AudioProxy>"
                    ));
                    ap_items_xml.push_str(&format!(
                        "\t\t\t\t\t<AudioProxyItem Index=\"{ch_idx}\" ObjectRef=\"{ap_id}\" />\n"
                    ));
                }
                format!(
                    "\t\t\t<Content Version=\"10\">\n\
                     \t\t\t\t<AudioProxies Version=\"1\">\n\
                     {ap_items_xml}\
                     \t\t\t\t</AudioProxies>\n\
                     \t\t\t</Content>\n"
                )
            } else {
                "\t\t\t<Content Version=\"10\" />\n".to_string()
            };
            self.push(format!(
                "\t<AudioMediaSource ObjectID=\"{ams_id}\" ClassID=\"f588da05-fc2a-4fbc-9383-74d653b379e3\" Version=\"2\">\n\
                 \t\t<MediaSource Version=\"4\">\n\
                 {a_content_xml}\
                 \t\t\t<Media ObjectURef=\"{media_uid}\" />\n\
                 \t\t</MediaSource>\n\
                 \t\t<OriginalDuration>{dur_ticks}</OriginalDuration>\n\
                 \t</AudioMediaSource>"
            ));
            Some(ams_id)
        } else {
            None
        };

        // Shared Markers container for this MasterClip (source clip markers)
        let source_markers = if self.options.include_markers {
            asset.markers.as_slice()
        } else {
            &[]
        };
        let markers_id = self.emit_markers(source_markers, fps);

        // ClipLoggingInfo
        let log_id = self.alloc_id();
        let td = video_time_display_format(fps, None);
        let media_out_ticks = start_tc_ticks.saturating_add(dur_ticks);
        let log_rate = if is_video { frame_ticks } else { sample_ticks };
        let mut extra_log = String::new();
        for (canon, xml_tag) in [
            ("Description", "Description"),
            ("Comments", "Comment"),
            ("Log Note", "LogNote"),
            ("Tape Name", "TapeName"),
            ("Scene", "Scene"),
            ("Shot", "ShotTake"),
        ] {
            if let Some(val) = asset
                .metadata
                .get(canon)
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
            {
                extra_log.push_str(&format!(
                    "\t\t<{xml_tag}>{}</{xml_tag}>\n",
                    xml_escape(val)
                ));
            }
        }
        self.push(format!(
            "\t<ClipLoggingInfo ObjectID=\"{log_id}\" ClassID=\"77ab7fdd-dcdf-465d-9906-7a330ca1e738\" Version=\"10\">\n\
             \t\t<ClipName>{escaped_name}</ClipName>\n\
             {extra_log}\
             \t\t<MediaInPoint>{start_tc_ticks}</MediaInPoint>\n\
             \t\t<MediaOutPoint>{media_out_ticks}</MediaOutPoint>\n\
             \t\t<MediaFrameRate>{log_rate}</MediaFrameRate>\n\
             \t\t<TimecodeFormat>{td}</TimecodeFormat>\n\
             \t</ClipLoggingInfo>"
        ));

        let resolved_label_idx = asset.label_preset_index.unwrap_or(if is_video { 1 } else { 2 });
        let resolved_label_name = asset
            .label_name
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("BE.Prefs.LabelColors.{resolved_label_idx}"));
        let resolved_label_color = premiere_label_color_int(resolved_label_idx);
        let clip_label_node = format!(
            "\t\t\t<Node Version=\"1\">\n\
             \t\t\t\t<Properties Version=\"1\">\n\
             \t\t\t\t\t<asl.clip.label.color>{resolved_label_color}</asl.clip.label.color>\n\
             \t\t\t\t\t<asl.clip.label.name>{}</asl.clip.label.name>\n\
             \t\t\t\t</Properties>\n\
             \t\t\t</Node>\n",
            xml_escape(&resolved_label_name)
        );
        let audio_lang_prop = asset
            .metadata
            .get("Language")
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(|lang| {
                format!(
                    "\t\t\t\t\t<BE.Text.LanguageIdentifier>{}</BE.Text.LanguageIdentifier>\n",
                    xml_escape(lang)
                )
            })
            .unwrap_or_default();
        let audio_clip_node = format!(
            "\t\t\t<Node Version=\"1\">\n\
             \t\t\t\t<Properties Version=\"1\">\n\
             \t\t\t\t\t<asl.clip.label.color>{resolved_label_color}</asl.clip.label.color>\n\
             \t\t\t\t\t<asl.clip.label.name>{}</asl.clip.label.name>\n\
             {audio_lang_prop}\
             \t\t\t\t</Properties>\n\
             \t\t\t</Node>\n",
            xml_escape(&resolved_label_name)
        );

        // Source clip Mark In / Mark Out on MasterClip's VideoClip & AudioClip.
        // Still images keep 0..dur_ticks (default 5s duration); video/audio omit InPoint/OutPoint
        // when unmarked so Premiere doesn't display spurious full-clip In/Out bars.
        let mut master_in_out_xml = String::new();
        if asset.media_kind == MediaKind::Image {
            master_in_out_xml.push_str(&format!(
                "\t\t\t<InPoint>0</InPoint>\n\t\t\t<OutPoint>{dur_ticks}</OutPoint>\n"
            ));
        } else {
            if let Some(mi) = asset.mark_in.filter(|&v| v >= 0) {
                let in_ticks = fps.frames_to_adobe_ticks(mi);
                master_in_out_xml.push_str(&format!("\t\t\t<InPoint>{in_ticks}</InPoint>\n"));
            }
            if let Some(mo) = asset.mark_out.filter(|&v| v > 0) {
                let out_ticks = fps.frames_to_adobe_ticks(mo);
                master_in_out_xml.push_str(&format!("\t\t\t<OutPoint>{out_ticks}</OutPoint>\n"));
            }
        }

        // MasterClip clips + audio channel groups
        let mut master_clips: Vec<u64> = Vec::new();
        if let Some(vms_id) = video_source_id {
            let vc_id = self.alloc_id();
            self.push(format!(
                "\t<VideoClip ObjectID=\"{vc_id}\" ClassID=\"9308dbef-2440-4acb-9ab2-953b9a4e82ec\" Version=\"11\">\n\
                 \t\t<Clip Version=\"18\">\n\
                 {clip_label_node}\
                 \t\t\t<MarkerOwner Version=\"1\"><Markers ObjectRef=\"{markers_id}\" /></MarkerOwner>\n\
                 \t\t\t<Source ObjectRef=\"{vms_id}\" />\n\
                 \t\t\t<ClipID>{}</ClipID>\n\
                 \t\t\t<InUse>false</InUse>\n\
                 {master_in_out_xml}\
                 \t\t</Clip>\n\
                 \t</VideoClip>",
                Uuid::new_v4()
            ));
            master_clips.push(vc_id);
        }

        let mut master_audio_chain_ids: Vec<u64> = Vec::new();
        let mut master_channel_groups_id = None;
        if let Some(ams_id) = audio_source_id {
            let ac_id = self.alloc_id();
            let sec_ids = self.emit_secondary_contents(ams_id, ch_total, 0);
            let mut sec_xml = String::new();
            for (idx, sid) in sec_ids.iter().enumerate() {
                sec_xml.push_str(&format!(
                    "\t\t\t<SecondaryContentItem Index=\"{idx}\" ObjectRef=\"{sid}\" />\n"
                ));
            }
            self.push(format!(
                "\t<AudioClip ObjectID=\"{ac_id}\" ClassID=\"b8830d03-de02-41ee-84ec-fe566dc70cd9\" Version=\"8\">\n\
                 \t\t<Clip Version=\"18\">\n\
                 {audio_clip_node}\
                 \t\t\t<MarkerOwner Version=\"1\"><Markers ObjectRef=\"{markers_id}\" /></MarkerOwner>\n\
                 \t\t\t<Source ObjectRef=\"{ams_id}\" />\n\
                 \t\t\t<ClipID>{}</ClipID>\n\
                 \t\t\t<InUse>false</InUse>\n\
                 {master_in_out_xml}\
                 \t\t</Clip>\n\
                 \t\t<SecondaryContents Version=\"1\">\n\
                 {sec_xml}\
                 \t\t</SecondaryContents>\n\
                 \t\t<AudioChannelLayout>{audio_layout}</AudioChannelLayout>\n\
                 \t</AudioClip>",
                Uuid::new_v4()
            ));
            master_clips.push(ac_id);

            if is_multi_mono {
                for _ in 0..ch_total {
                    let ach_id = self.alloc_id();
                    self.push(format!(
                        "\t<AudioComponentChain ObjectID=\"{ach_id}\" ClassID=\"3cb131d1-d3c0-47ae-a19a-bdf75ea11674\" Version=\"4\">\n\
                         \t\t<DefaultVol>true</DefaultVol>\n\
                         \t\t<DefaultVolumeComponentID>1</DefaultVolumeComponentID>\n\
                         \t\t<ComponentChain Version=\"3\" />\n\
                         \t</AudioComponentChain>"
                    ));
                    master_audio_chain_ids.push(ach_id);
                }
                master_channel_groups_id = Some(self.emit_multi_mono_channel_groups(ch_total));
            } else {
                let ach_id = self.alloc_id();
                self.push(format!(
                    "\t<AudioComponentChain ObjectID=\"{ach_id}\" ClassID=\"3cb131d1-d3c0-47ae-a19a-bdf75ea11674\" Version=\"4\">\n\
                     \t\t<DefaultVol>true</DefaultVol>\n\
                     \t\t<DefaultVolumeComponentID>1</DefaultVolumeComponentID>\n\
                     \t\t<DefaultChannelVolumeComponentID>2</DefaultChannelVolumeComponentID>\n\
                     \t\t<ComponentChain Version=\"3\" />\n\
                     \t\t<AudioChannelLayout>{audio_layout}</AudioChannelLayout>\n\
                     \t\t<ChannelType>{audio_channel_type}</ChannelType>\n\
                     \t</AudioComponentChain>"
                ));
                master_audio_chain_ids.push(ach_id);
                master_channel_groups_id = Some(self.emit_channel_groups(ch_total));
            }
        }

        let mut mc_xml = format!(
            "\t<MasterClip ObjectUID=\"{master_clip_uid}\" ClassID=\"fb11c33a-b0a9-4465-aa94-b6d5db2628cf\" Version=\"12\">\n\
             \t\t<LoggingInfo ObjectRef=\"{log_id}\" />\n"
        );
        if !master_audio_chain_ids.is_empty() {
            mc_xml.push_str("\t\t<AudioComponentChains Version=\"1\">\n");
            for (idx, ach_id) in master_audio_chain_ids.iter().enumerate() {
                mc_xml.push_str(&format!(
                    "\t\t\t<AudioComponentChain Index=\"{idx}\" ObjectRef=\"{ach_id}\" />\n"
                ));
            }
            mc_xml.push_str("\t\t</AudioComponentChains>\n");
        }
        mc_xml.push_str("\t\t<Clips Version=\"1\">\n");
        for (idx, cid) in master_clips.iter().enumerate() {
            mc_xml.push_str(&format!(
                "\t\t\t<Clip Index=\"{idx}\" ObjectRef=\"{cid}\" />\n"
            ));
        }
        mc_xml.push_str("\t\t</Clips>\n");
        if let Some(cg_id) = master_channel_groups_id {
            mc_xml.push_str(&format!(
                "\t\t<AudioClipChannelGroups ObjectRef=\"{cg_id}\" />\n"
            ));
        }
        mc_xml.push_str(&format!(
            "\t\t<Name>{escaped_name}</Name>\n\
             \t\t<DefMappingID>{DEF_MAPPING_ID}</DefMappingID>\n\
             \t\t<MasterClipChangeVersion>1</MasterClipChangeVersion>\n\
             \t</MasterClip>"
        ));
        self.push(mc_xml);

        let mut cpi_props = format!(
            "\t\t\t\t\t<Column.PropertyText.Label>{}</Column.PropertyText.Label>\n",
            xml_escape(&resolved_label_name)
        );
        append_premiere_item_metadata_props(&asset.metadata, &asset.custom_metadata, true, &mut cpi_props);
        self.push(format!(
            "\t<ClipProjectItem ObjectUID=\"{clip_project_item_uid}\" ClassID=\"cb4e0ed7-aca1-4171-8525-e3658dec06dd\" Version=\"1\">\n\
             \t\t<ProjectItem Version=\"1\">\n\
             \t\t\t<Node Version=\"1\">\n\
             \t\t\t\t<Properties Version=\"1\">\n\
             {cpi_props}\
             \t\t\t\t</Properties>\n\
             \t\t\t</Node>\n\
             \t\t\t<Name>{escaped_name}</Name>\n\
             \t\t</ProjectItem>\n\
             \t\t<MasterClip ObjectURef=\"{master_clip_uid}\" />\n\
             \t</ClipProjectItem>"
        ));

        MediaHandle {
            master_clip_uid,
            clip_project_item_uid,
            video_source_id,
            audio_source_id,
            markers_id,
            audio_channels: ch_total,
            audio_stream_channels: asset.audio_stream_channels.clone(),
            is_stereo,
            is_multi_mono,
            asset_duration_ticks: dur_ticks,
        }
    }

    pub(super) fn emit_secondary_contents_for_channels(
        &mut self,
        source_id: u64,
        channel_indices: &[u32],
    ) -> Vec<u64> {
        let mut ids = Vec::with_capacity(channel_indices.len());
        for &ch_idx in channel_indices {
            let sid = self.alloc_id();
            self.push(format!(
                "\t<SecondaryContent ObjectID=\"{sid}\" ClassID=\"f9d004b5-cb04-4e2f-af6f-64fadc2c4be9\" Version=\"1\">\n\
                 \t\t<Content ObjectRef=\"{source_id}\" />\n\
                 \t\t<ChannelIndex>{ch_idx}</ChannelIndex>\n\
                 \t</SecondaryContent>"
            ));
            ids.push(sid);
        }
        ids
    }

    pub(super) fn emit_secondary_contents(
        &mut self,
        source_id: u64,
        channel_count: u32,
        start_channel_index: u32,
    ) -> Vec<u64> {
        let mut ids = Vec::with_capacity(channel_count as usize);
        for offset in 0..channel_count {
            let sid = self.alloc_id();
            let ch_idx = start_channel_index + offset;
            self.push(format!(
                "\t<SecondaryContent ObjectID=\"{sid}\" ClassID=\"f9d004b5-cb04-4e2f-af6f-64fadc2c4be9\" Version=\"1\">\n\
                 \t\t<Content ObjectRef=\"{source_id}\" />\n\
                 \t\t<ChannelIndex>{ch_idx}</ChannelIndex>\n\
                 \t</SecondaryContent>"
            ));
            ids.push(sid);
        }
        ids
    }

    pub(super) fn emit_multi_mono_channel_groups(&mut self, channel_count: u32) -> u64 {
        let mut vec_ids = Vec::with_capacity(channel_count as usize);
        for ch in 0..channel_count {
            let cid = self.alloc_id();
            self.push(format!(
                "\t<ClipChannelSerializer ObjectID=\"{cid}\" ClassID=\"5c89aa7a-89a6-4483-becd-f2b1def42316\" Version=\"1\">\n\
                 \t\t<mSourceChannelIndex>{ch}</mSourceChannelIndex>\n\
                 \t\t<SourceClipIndex>0</SourceClipIndex>\n\
                 \t</ClipChannelSerializer>"
            ));
            let vec_id = self.alloc_id();
            self.push(format!(
                "\t<ClipChannelVectorSerializer ObjectID=\"{vec_id}\" ClassID=\"333d203b-3a53-4195-8894-fc7523ff3dc7\" Version=\"1\">\n\
                 \t\t<ClipChannels Version=\"1\">\n\
                 \t\t\t<ClipChannelItem Index=\"0\" ObjectRef=\"{cid}\" />\n\
                 \t\t</ClipChannels>\n\
                 \t\t<ChannelType>0</ChannelType>\n\
                 \t</ClipChannelVectorSerializer>"
            ));
            vec_ids.push(vec_id);
        }
        let grp_id = self.alloc_id();
        let mut grp_items = String::new();
        for (i, vid) in vec_ids.iter().enumerate() {
            grp_items.push_str(&format!(
                "\t\t\t<ClipChannelVectorItem Index=\"{i}\" ObjectRef=\"{vid}\" />\n"
            ));
        }
        self.push(format!(
            "\t<ClipChannelGroupVectorSerializer ObjectID=\"{grp_id}\" ClassID=\"a3127a8c-95d4-456e-a7f5-171b3f922426\" Version=\"1\">\n\
             \t\t<ClipChannelVectors Version=\"1\">\n\
             {grp_items}\
             \t\t</ClipChannelVectors>\n\
             \t</ClipChannelGroupVectorSerializer>"
        ));
        grp_id
    }

    pub(super) fn emit_channel_groups(&mut self, channels: u32) -> u64 {
        let ch_count = match channels {
            1 => 1u32,
            6 => 6u32,
            _ => 2u32,
        };
        let (ch_type, _) = premiere_channel_type_and_layout(ch_count);
        let mut ch_ids = Vec::new();
        for ch in 0..ch_count {
            let cid = self.alloc_id();
            self.push(format!(
                "\t<ClipChannelSerializer ObjectID=\"{cid}\" ClassID=\"5c89aa7a-89a6-4483-becd-f2b1def42316\" Version=\"1\">\n\
                 \t\t<mSourceChannelIndex>{ch}</mSourceChannelIndex>\n\
                 \t\t<SourceClipIndex>0</SourceClipIndex>\n\
                 \t</ClipChannelSerializer>"
            ));
            ch_ids.push(cid);
        }
        let vec_id = self.alloc_id();
        let mut ch_items = String::new();
        for (i, cid) in ch_ids.iter().enumerate() {
            ch_items.push_str(&format!(
                "\t\t\t<ClipChannelItem Index=\"{i}\" ObjectRef=\"{cid}\" />\n"
            ));
        }
        self.push(format!(
            "\t<ClipChannelVectorSerializer ObjectID=\"{vec_id}\" ClassID=\"333d203b-3a53-4195-8894-fc7523ff3dc7\" Version=\"1\">\n\
             \t\t<ClipChannels Version=\"1\">\n\
             {ch_items}\
             \t\t</ClipChannels>\n\
             \t\t<ChannelType>{ch_type}</ChannelType>\n\
             \t</ClipChannelVectorSerializer>"
        ));
        let grp_id = self.alloc_id();
        self.push(format!(
            "\t<ClipChannelGroupVectorSerializer ObjectID=\"{grp_id}\" ClassID=\"a3127a8c-95d4-456e-a7f5-171b3f922426\" Version=\"1\">\n\
             \t\t<ClipChannelVectors Version=\"1\">\n\
             \t\t\t<ClipChannelVectorItem Index=\"0\" ObjectRef=\"{vec_id}\" />\n\
             \t\t</ClipChannelVectors>\n\
             \t</ClipChannelGroupVectorSerializer>"
        ));
        grp_id
    }

    pub(super) fn emit_bins_and_root(
        &mut self,
        project: &Project,
        seq_handles: &[SeqHandle],
        root_bin_uid: &str,
        report: &mut ConversionReport,
    ) {
        let mut placed_cpis: HashSet<String> = HashSet::new();
        let mut root_items: Vec<String> = Vec::new();

        if self.options.include_bins && !project.bins.is_empty() {
            // Deduplicate bins by ID and normalized ObjectUID so colliding variants never emit duplicate UIDs.
            let mut seen_bin_ids: HashSet<&str> = HashSet::new();
            let unique_bins: Vec<&nle_core::ProjectBin> = project
                .bins
                .iter()
                .filter(|b| seen_bin_ids.insert(b.id.as_str()))
                .collect();
            let bins_by_id: HashMap<&str, &nle_core::ProjectBin> =
                unique_bins.iter().map(|&b| (b.id.as_str(), b)).collect();
            let mut used_bin_uids: HashSet<String> = HashSet::from([root_bin_uid.to_string()]);
            let mut bin_uid_by_id: HashMap<String, String> = HashMap::new();
            for bin in &unique_bins {
                let mut uid = normalize_uuid(&bin.id);
                if !used_bin_uids.insert(uid.clone()) {
                    uid = Uuid::new_v4().to_string();
                    used_bin_uids.insert(uid.clone());
                }
                bin_uid_by_id.insert(bin.id.clone(), uid);
            }

            // Collect child bins while breaking self-parenting / cyclic bin chains into Root Bin.
            let mut child_bins: HashMap<String, Vec<String>> = HashMap::new();
            for bin in &unique_bins {
                let buid = bin_uid_by_id[&bin.id].clone();
                let mut cur = bin.parent_id.as_deref();
                let mut seen = HashSet::new();
                seen.insert(bin.id.as_str());
                let mut cyclic = false;
                while let Some(pid) = cur {
                    if !bins_by_id.contains_key(pid) {
                        break;
                    }
                    if !seen.insert(pid) {
                        cyclic = true;
                        break;
                    }
                    cur = bins_by_id.get(pid).and_then(|p| p.parent_id.as_deref());
                }
                if !cyclic
                    && let Some(pid) = bin
                        .parent_id
                        .as_ref()
                        .filter(|p| bin_uid_by_id.contains_key(*p))
                {
                    child_bins.entry(pid.clone()).or_default().push(buid);
                } else {
                    root_items.push(buid);
                }
            }

            for bin in &unique_bins {
                let buid = bin_uid_by_id[&bin.id].clone();
                let mut items: Vec<String> = Vec::new();
                if let Some(sub) = child_bins.get(&bin.id) {
                    items.extend(sub.iter().cloned());
                }
                for path in &bin.media_paths {
                    let norm_path = path.replace('\\', "/").to_ascii_lowercase();
                    if let Some(mh) = self.media_by_path.get(&norm_path)
                        && placed_cpis.insert(mh.clip_project_item_uid.clone())
                    {
                        items.push(mh.clip_project_item_uid.clone());
                    }
                }
                for sid in &bin.sequence_ids {
                    if let Some(sh) = self.seq_handles.get(sid)
                        && placed_cpis.insert(sh.clip_project_item_uid.clone())
                    {
                        items.push(sh.clip_project_item_uid.clone());
                    }
                }
                self.emit_bin_item(&buid, bin, &items);
                report.bins_created += 1;
            }
        }

        // Place any remaining unbinned sequences and media items directly in Root Bin
        for sh in seq_handles {
            if placed_cpis.insert(sh.clip_project_item_uid.clone()) {
                root_items.push(sh.clip_project_item_uid.clone());
            }
        }
        let mut media_cpis: Vec<String> = self
            .media_by_id
            .values()
            .chain(self.media_by_path.values())
            .map(|h| h.clip_project_item_uid.clone())
            .collect();
        media_cpis.sort();
        media_cpis.dedup();
        for cpi in media_cpis {
            if placed_cpis.insert(cpi.clone()) {
                root_items.push(cpi);
            }
        }
        for cpi in &self.extra_root_cpis {
            if placed_cpis.insert(cpi.clone()) {
                root_items.push(cpi.clone());
            }
        }

        let mut items_xml = String::new();
        for (i, uid) in root_items.iter().enumerate() {
            items_xml.push_str(&format!(
                "\t\t\t\t<Item Index=\"{i}\" ObjectURef=\"{uid}\" />\n"
            ));
        }
        self.push(format!(
            "\t<RootProjectItem ObjectUID=\"{root_bin_uid}\" ClassID=\"1c307a89-9318-47d7-a583-bf2553736543\" Version=\"1\">\n\
             \t\t<ProjectItem Version=\"1\">\n\
             \t\t\t<Node Version=\"1\">\n\
             \t\t\t\t<Properties Version=\"1\" />\n\
             \t\t\t\t<ID>1000000</ID>\n\
             \t\t\t</Node>\n\
             \t\t\t<Name>Root Bin</Name>\n\
             \t\t</ProjectItem>\n\
             \t\t<ProjectItemContainer Version=\"1\">\n\
             \t\t\t<Items Version=\"1\">\n\
             {items_xml}\
             \t\t\t</Items>\n\
             \t\t</ProjectItemContainer>\n\
             \t</RootProjectItem>"
        ));
    }

    pub(super) fn emit_bin_item(&mut self, uid: &str, bin: &ProjectBin, item_uids: &[String]) {
        let mut items_xml = String::new();
        for (i, child_uid) in item_uids.iter().enumerate() {
            items_xml.push_str(&format!(
                "\t\t\t\t<Item Index=\"{i}\" ObjectURef=\"{child_uid}\" />\n"
            ));
        }
        let bin_label = bin
            .label_name
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.to_string())
            .or_else(|| {
                bin.label_preset_index
                    .map(|idx| format!("BE.Prefs.LabelColors.{idx}"))
            })
            .unwrap_or_else(|| "BE.Prefs.LabelColors.7".to_string());
        let mut extra_props = String::new();
        append_premiere_item_metadata_props(&bin.metadata, &bin.custom_metadata, false, &mut extra_props);
        self.push(format!(
            "\t<BinProjectItem ObjectUID=\"{uid}\" ClassID=\"dbfd6653-24da-480e-a35e-ba45e9504e4b\" Version=\"1\">\n\
             \t\t<ProjectItem Version=\"1\">\n\
             \t\t\t<Node Version=\"1\">\n\
             \t\t\t\t<Properties Version=\"1\">\n\
             \t\t\t\t\t<Column.PropertyText.Label>{}</Column.PropertyText.Label>\n\
             {extra_props}\
             \t\t\t\t</Properties>\n\
             \t\t\t</Node>\n\
             \t\t\t<Name>{}</Name>\n\
             \t\t</ProjectItem>\n\
             \t\t<ProjectItemContainer Version=\"1\">\n\
             \t\t\t<Items Version=\"1\">\n\
             {items_xml}\
             \t\t\t</Items>\n\
             \t\t</ProjectItemContainer>\n\
             \t</BinProjectItem>",
            xml_escape(&bin_label),
            xml_escape(&bin.name)
        ));
    }
}

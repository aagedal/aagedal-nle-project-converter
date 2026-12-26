use super::xml_patch::{
    extract_attr, extract_tag_inner, path_key, replace_root_db_id, set_child_text, set_tag_inner,
    strip_mp_clip_elements,
};
use crate::binary::{
    ProtoField, decode_protobuf, decode_wrapper_hex, encode_keyed_fields, encode_protobuf,
    encode_utf16be, encode_wrapper_hex, hex_encode,
};
use crate::state::label_preset_to_resolve_folder_color;
use crate::timemap::build_media_timemap;
use crate::titles::{
    encode_fusion_text_plus_composition, encode_fusion_title_fields_blob,
    encode_subtitle_fields_blob,
};
use nle_core::{Clip, ConversionOptions, NleFormat, Project, Sequence, SubtitleTrack, xml_escape};
use std::collections::{BTreeMap, HashMap};
use uuid::Uuid;

pub(super) fn build_track_xml(
    track_tpl: &str,
    track: &nle_core::Track,
    items_xml: &str,
    is_audio: bool,
    is_multicam_seq: bool,
) -> String {
    let mut node = replace_root_db_id(track_tpl, &Uuid::new_v4().to_string());
    node = set_tag_inner(&node, "Items", items_xml);
    node = set_child_text(&node, "FusionCompHolderItems", "");
    node = set_child_text(&node, "LayersVec", "");
    if is_audio {
        let sub_type = if is_multicam_seq {
            (256 + track.audio_channels.clamp(1, 32)).to_string()
        } else {
            match track.audio_channels {
                1 => "1".to_string(),
                6 => "4".to_string(),
                n if n > 2 => (256 + n.min(32)).to_string(),
                _ => "0".to_string(),
            }
        };
        node = set_child_text(&node, "SubType", &sub_type);
    }
    let track_name = if is_multicam_seq
        && (track.name.is_empty()
            || track.name == format!("V{}", track.index)
            || track.name == format!("A{}", track.index))
    {
        format!("Angle {}", track.index)
    } else {
        track.name.clone()
    };
    node = set_child_text(&node, "UserDefinedName", &xml_escape(&track_name));
    let base_flags: u32 = extract_tag_inner(&node, "Flags")
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0);
    let flags = (base_flags & !3)
        | if track.locked { 1 } else { 0 }
        | if !track.enabled || track.muted { 2 } else { 0 };
    node = set_child_text(&node, "Flags", &flags.to_string());
    node
}

/// Infer the default active audio angle (e.g. `"Camera 1"`) for a `SequenceKind::MulticamClip`
/// sequence when referencing audio clips do not specify `active_angle` (Premiere Pro fixed-camera
/// multicam audio). Picks the first angle whose audio tracks are not muted.
pub(super) fn infer_multicam_default_audio_angle(seq: &Sequence) -> String {
    let angle_count = seq.video_tracks.len().max(1);
    if seq.audio_tracks.len() > seq.video_tracks.len() && !seq.video_tracks.is_empty() {
        let consolidated = consolidate_multicam_audio_tracks(seq);
        if let Some((idx, _)) = consolidated
            .iter()
            .enumerate()
            .find(|(_, t)| !t.muted && !t.clips.is_empty())
        {
            return format!("Camera {}", idx + 1);
        }
    } else if let Some((idx, _)) = seq
        .audio_tracks
        .iter()
        .enumerate()
        .take(angle_count)
        .find(|(_, t)| !t.muted && !t.clips.is_empty())
    {
        return format!("Camera {}", idx + 1);
    }
    "Camera 1".to_string()
}

/// Consolidate Premiere-style multi-track multicam audio (e.g. 8 discrete mono tracks for
/// Camera 1 + 1 stereo track for Camera 2) into DaVinci Resolve's 1 Adaptive `AudioTrackVec`
/// per video camera angle (`Angle 1` = Adaptive 8ch, `Angle 2` = Adaptive 2ch).
pub(super) fn consolidate_multicam_audio_tracks(seq: &Sequence) -> Vec<nle_core::Track> {
    let num_angles = seq.video_tracks.len();
    let mut link_to_angle: HashMap<&str, usize> = HashMap::new();
    let mut media_to_angle: HashMap<String, usize> = HashMap::new();
    for (angle_idx, vt) in seq.video_tracks.iter().enumerate() {
        for clip in &vt.clips {
            if let Some(lg) = clip.link_group_id.as_deref() {
                link_to_angle.entry(lg).or_insert(angle_idx);
            }
            if !clip.media_id.is_empty() {
                media_to_angle
                    .entry(clip.media_id.clone())
                    .or_insert(angle_idx);
            }
            if !clip.media_path.is_empty() {
                media_to_angle
                    .entry(path_key(&clip.media_path, &clip.name))
                    .or_insert(angle_idx);
            }
        }
    }

    type AngleClipGroup = ((String, i64, i64), Clip, u32);
    // Per angle: grouped clips keyed by (media_key, start_frame, end_frame) -> (representative_clip, channel_count)
    let mut angle_clips: Vec<Vec<AngleClipGroup>> = vec![Vec::new(); num_angles];
    let mut angle_unmuted_count: Vec<usize> = vec![0; num_angles];
    let mut angle_total_count: Vec<usize> = vec![0; num_angles];

    for at in &seq.audio_tracks {
        for clip in &at.clips {
            let angle_idx = clip
                .link_group_id
                .as_deref()
                .and_then(|lg| link_to_angle.get(lg).copied())
                .or_else(|| {
                    (!clip.media_id.is_empty())
                        .then(|| media_to_angle.get(&clip.media_id).copied())
                        .flatten()
                })
                .or_else(|| {
                    media_to_angle
                        .get(&path_key(&clip.media_path, &clip.name))
                        .copied()
                })
                .unwrap_or(0)
                .min(num_angles.saturating_sub(1));

            angle_total_count[angle_idx] += 1;
            if !at.muted && at.enabled {
                angle_unmuted_count[angle_idx] += 1;
            }

            let mkey = if !clip.media_id.is_empty() {
                clip.media_id.clone()
            } else {
                path_key(&clip.media_path, &clip.name)
            };
            let group_key = (mkey, clip.start_frame, clip.end_frame);
            let contrib_ch = at.audio_channels.max(1);
            if let Some((_, existing_clip, ch_count)) = angle_clips[angle_idx]
                .iter_mut()
                .find(|(k, _, _)| *k == group_key)
            {
                *ch_count = (*ch_count + contrib_ch).max(clip.audio_channel);
                if clip.audio_channel < existing_clip.audio_channel {
                    existing_clip.audio_channel = clip.audio_channel;
                }
            } else {
                let mut rep = clip.clone();
                rep.audio_channel = 1;
                angle_clips[angle_idx].push((group_key, rep, contrib_ch.max(clip.audio_channel)));
            }
        }
    }

    (0..num_angles)
        .map(|angle_idx| {
            let mut max_ch = 2u32;
            let mut clips: Vec<Clip> = Vec::new();
            for (_, clip, ch) in angle_clips[angle_idx].drain(..) {
                max_ch = max_ch.max(ch);
                clips.push(clip);
            }
            clips.sort_by_key(|c| c.start_frame);
            let all_muted =
                angle_total_count[angle_idx] > 0 && angle_unmuted_count[angle_idx] == 0;
            let angle_name = seq
                .video_tracks
                .get(angle_idx)
                .map(|vt| vt.name.trim())
                .filter(|n| !n.is_empty() && *n != format!("V{}", angle_idx + 1))
                .map(ToString::to_string)
                .unwrap_or_else(|| format!("Angle {}", angle_idx + 1));
            nle_core::Track {
                index: angle_idx + 1,
                kind: nle_core::TrackKind::Audio,
                name: angle_name,
                enabled: !all_muted,
                locked: false,
                muted: all_muted,
                solo: false,
                audio_channels: max_ch.clamp(1, 32),
                output_bus_id: None,
                extra_output_bus_ids: Vec::new(),
                send_bus_ids: Vec::new(),
                volume_db: 0.0,
                pan: 0.0,
                clips,
                transitions: Vec::new(),
                markers: Vec::new(),
            }
        })
        .collect()
}

/// Inject Resolve 21's child subfolder registry (protobuf field 2 keyed-dict `"0" -> childDbId`, ...)
/// into a parent `Sm2MpFolder`'s `<FieldsBlob>` so DaVinci Resolve discovers all child bins on import.
pub(super) fn inject_child_folders_into_blob(blob_hex: &str, child_folder_ids: &[String]) -> String {
    if child_folder_ids.is_empty() {
        return blob_hex.to_string();
    }
    let Ok(raw) = decode_wrapper_hex(blob_hex) else {
        return blob_hex.to_string();
    };
    let Ok(mut fields) = decode_protobuf(&raw) else {
        return blob_hex.to_string();
    };
    fields.retain(|f| f.number != 2);
    let entries: Vec<(String, u32, Vec<u8>)> = child_folder_ids
        .iter()
        .enumerate()
        .map(|(i, cid)| (i.to_string(), 10, encode_utf16be(cid)))
        .collect();
    fields.insert(0, ProtoField::bytes(2, encode_keyed_fields(&entries)));
    encode_wrapper_hex(&encode_protobuf(&fields))
}

pub(super) fn resolve_bin_zip_path<'a>(
    bin_id: &'a str,
    bins_by_id: &HashMap<&'a str, &'a nle_core::ProjectBin>,
    safe_parent_id: &HashMap<&'a str, Option<&'a str>>,
    cache: &mut HashMap<String, String>,
    visiting: &mut std::collections::HashSet<&'a str>,
) -> String {
    if let Some(p) = cache.get(bin_id) {
        return p.clone();
    }
    let Some(bin) = bins_by_id.get(bin_id) else {
        return "MediaPool/Master".to_string();
    };
    if !visiting.insert(bin_id) {
        return "MediaPool/Master".to_string();
    }
    let parent_path = match safe_parent_id.get(bin_id).copied().flatten() {
        Some(pid) if pid != bin_id && bins_by_id.contains_key(pid) => {
            resolve_bin_zip_path(pid, bins_by_id, safe_parent_id, cache, visiting)
        }
        _ => "MediaPool/Master".to_string(),
    };
    visiting.remove(bin_id);
    let safe_name: String = bin
        .name
        .chars()
        .map(|c| if "\\/:*?\"<>|".contains(c) || c.is_control() { '_' } else { c })
        .collect();
    let idx = cache.len();
    let path = format!("{parent_path}/{idx:03}_{safe_name}");
    cache.insert(bin_id.to_string(), path.clone());
    path
}


pub(super) fn build_subtitle_track_xml(
    track: &SubtitleTrack,
    sequence_db_id: &str,
    tc_offset: i64,
    width: u32,
    height: u32,
    seq_fps: f64,
) -> String {
    let track_db_id = Uuid::new_v4();
    let flags: u32 = (if track.locked { 1 } else { 0 }) | (if !track.enabled { 2 } else { 0 });
    let mut items_xml = String::new();
    for cue in &track.cues {
        let dur = cue.duration_frames();
        if dur <= 0 || cue.text.trim().is_empty() {
            continue;
        }
        let abs_start = tc_offset + cue.start_frame.max(0);
        let cue_db_id = Uuid::new_v4();
        let cue_flags = if cue.enabled { 0 } else { 2 };
        let fb_hex = encode_subtitle_fields_blob(&cue.text, abs_start, dur);
        let escaped = xml_escape(&cue.text);
        items_xml.push_str(&format!(
            "<Element><Sm2TiGenerator DbId=\"{cue_db_id}\">\
             <FieldsBlob>{fb_hex}</FieldsBlob>\
             <PrettyType>Subtitle</PrettyType>\
             <Name>{escaped}</Name>\
             <Start>{abs_start}</Start>\
             <Duration>{dur}</Duration>\
             <LinkedItemSync/>\
             <WasDisbanded>false</WasDisbanded>\
             <MarkersBA/>\
             <UiMemento>0</UiMemento>\
             <Flags>{cue_flags}</Flags>\
             <PriorityIndex>0</PriorityIndex>\
             <EffectFiltersBA/>\
             <ImportExportMetadataBA/>\
             <RenderTextEnabled>true</RenderTextEnabled>\
             <RenderTextGanged>true</RenderTextGanged>\
             <RenderTextPrefixed>true</RenderTextPrefixed>\
             <In/>\
            </Sm2TiGenerator></Element>"
        ));
    }

    // Optional styled subtitle FusionCompHolderItems when track carries styling
    let holder_xml = if !track.style.is_empty() {
        let style_clip_id = Uuid::new_v4();
        let comp_tbl_id = Uuid::new_v4();
        let tpl_path = track
            .style
            .template_name
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or("Text+");
        let display_name = tpl_path.rsplit('/').next().unwrap_or(tpl_path);
        let fb_hex = encode_fusion_title_fields_blob(display_name, tpl_path);
        let comp_ba = encode_fusion_text_plus_composition(
            "Sample",
            &track.style,
            250,
            width,
            height,
            seq_fps,
            tpl_path,
        );
        let mut fps_bytes = Vec::with_capacity(16);
        fps_bytes.extend_from_slice(&seq_fps.to_le_bytes());
        fps_bytes.extend_from_slice(&[0u8; 8]);
        let fps_hex = hex_encode(&fps_bytes);
        let tm_hex = build_media_timemap(250, seq_fps, 100.0, false);
        format!(
            "<Element><Sm2TiVideoClip DbId=\"{style_clip_id}\">\
             <FieldsBlob>{fb_hex}</FieldsBlob>\
             <PrettyType>Fusion Title</PrettyType>\
             <Name>Fusion Title</Name>\
             <Start>0</Start>\
             <Duration>250</Duration>\
             <LinkedItemSync/>\
             <WasDisbanded>false</WasDisbanded>\
             <MarkersBA/>\
             <UiMemento>0</UiMemento>\
             <Flags>0</Flags>\
             <PriorityIndex>0</PriorityIndex>\
             <EffectFiltersBA/>\
             <ImportExportMetadataBA/>\
             <RenderTextEnabled>true</RenderTextEnabled>\
             <RenderTextGanged>true</RenderTextGanged>\
             <RenderTextPrefixed>true</RenderTextPrefixed>\
             <CompositionTable><Sm2TiCompositionTable DbId=\"{comp_tbl_id}\"><FieldsBlob/><DbSavedTime>0</DbSavedTime><CompositionBA>{comp_ba}</CompositionBA><ActiveCompositionIdx>0</ActiveCompositionIdx></Sm2TiCompositionTable></CompositionTable>\
             <In/>\
             <MixedFrameRateAlignment>0</MixedFrameRateAlignment>\
             <MediaStartTime>0</MediaStartTime>\
             <MediaFilePath/>\
             <MediaReelNumber/>\
             <MediaFrameRate>{fps_hex}</MediaFrameRate>\
             <MediaTimemapBA>{tm_hex}</MediaTimemapBA>\
             <LastChangedTime>0</LastChangedTime>\
             <LastRenderedTime>0</LastRenderedTime>\
             <IsMarkedForCaching>false</IsMarkedForCaching>\
             <IsForceConformed>true</IsForceConformed>\
             <MatchConflictState>0</MatchConflictState>\
             <UseOppositeSrcForLeftEye>false</UseOppositeSrcForLeftEye>\
             <UseOppositeSrcForRightEye>false</UseOppositeSrcForRightEye>\
             <RenderCacheBA/>\
             <CurrentSelectorIdx>0</CurrentSelectorIdx>\
             <IsPreConformed>false</IsPreConformed>\
             <PreConformMediaExtents>00000100000030c20000010000003042</PreConformMediaExtents>\
             <MediaMetadata/>\
             <ThumbnailDirtyFlag>true</ThumbnailDirtyFlag>\
            </Sm2TiVideoClip></Element>"
        )
    } else {
        String::new()
    };

    let track_name = xml_escape(&track.name);
    format!(
        "<Sm2TiTrack DbId=\"{track_db_id}\">\
         <FieldsBlob>000000010000000100000012004e0075006d004c00610079006500720073000000020000000000</FieldsBlob>\
         <Type>2</Type>\
         <SubType>0</SubType>\
         <Flags>{flags}</Flags>\
         <Sequence>{sequence_db_id}</Sequence>\
         <Items>{items_xml}</Items>\
         <FusionCompHolderItems>{holder_xml}</FusionCompHolderItems>\
         <UserDefinedName>{track_name}</UserDefinedName>\
         <LayersVec/>\
        </Sm2TiTrack>"
    )
}


pub(super) fn build_media_pool_folders(
    project: &Project,
    options: &ConversionOptions,
    orig_pool_xml: &str,
    pool_key: String,
    media_pool_entries: &[(String, String)],
    timeline_clip_blocks: &[(String, String)],
    members: &mut BTreeMap<String, Vec<u8>>,
) -> usize {
    let mut bins_created = 0usize;
    let mut base_pool = strip_mp_clip_elements(orig_pool_xml);

    let mut master_items: Vec<String> = Vec::new();
    if options.include_bins && !project.bins.is_empty() {
        let master_id = extract_attr(&base_pool, "Sm2MpFolder", "DbId")
            .unwrap_or_else(|| Uuid::new_v4().to_string());
        let media_pool_id = extract_tag_inner(&base_pool, "MediaPool")
            .unwrap_or_else(|| Uuid::new_v4().to_string());
        let folder_blob = "0000000200000027800a061090d395a40d1890d395a40d2090d395a40d5a100a0c3030303030302030303030301200";

        let mut seen_bin_ids = std::collections::HashSet::new();
        let unique_bins: Vec<&nle_core::ProjectBin> = project
            .bins
            .iter()
            .filter(|b| seen_bin_ids.insert(b.id.as_str()))
            .collect();

        let folder_db_ids: HashMap<&str, String> = unique_bins
            .iter()
            .map(|b| (b.id.as_str(), Uuid::new_v4().to_string()))
            .collect();
        let bins_by_id: HashMap<&str, &nle_core::ProjectBin> =
            unique_bins.iter().map(|&b| (b.id.as_str(), b)).collect();

        // Break any self-parenting or multi-bin parent cycles so cyclic folders remain reachable under Master.
        let mut safe_parent_id: HashMap<&str, Option<&str>> = HashMap::new();
        for b in &unique_bins {
            let mut cur = b.parent_id.as_deref();
            let mut seen = std::collections::HashSet::new();
            seen.insert(b.id.as_str());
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
            let effective_parent = if cyclic {
                None
            } else {
                b.parent_id
                    .as_deref()
                    .filter(|pid| folder_db_ids.contains_key(*pid))
            };
            safe_parent_id.insert(b.id.as_str(), effective_parent);
        }

        // Map each parent Sm2MpFolder DbId -> direct child folder DbIds (required in parent FieldsBlob field 2 for Resolve 21!)
        let mut children_by_parent: HashMap<String, Vec<String>> = HashMap::new();
        for b in &unique_bins {
            let folder_id = folder_db_ids[b.id.as_str()].clone();
            let parent_folder_id = safe_parent_id
                .get(b.id.as_str())
                .copied()
                .flatten()
                .and_then(|pid| folder_db_ids.get(pid))
                .cloned()
                .unwrap_or_else(|| master_id.clone());
            children_by_parent
                .entry(parent_folder_id)
                .or_default()
                .push(folder_id);
        }

        if let Some(master_children) = children_by_parent.get(&master_id)
            && let Some(orig_master_blob) = extract_tag_inner(&base_pool, "FieldsBlob")
        {
            let updated_master_blob =
                inject_child_folders_into_blob(&orig_master_blob, master_children);
            base_pool = set_child_text(&base_pool, "FieldsBlob", &updated_master_blob);
        }

        let mut media_to_bin: HashMap<String, String> = HashMap::new();
        let mut seq_to_bin: HashMap<String, String> = HashMap::new();
        for b in &unique_bins {
            for p in &b.media_paths {
                let k = path_key(p, "");
                media_to_bin.entry(k).or_insert_with(|| b.id.clone());
            }
            for sid in &b.sequence_ids {
                seq_to_bin
                    .entry(sid.clone())
                    .or_insert_with(|| b.id.clone());
            }
        }

        let mut bin_items: HashMap<&str, Vec<String>> = unique_bins
            .iter()
            .map(|b| (b.id.as_str(), Vec::new()))
            .collect();

        for (pkey, block) in media_pool_entries {
            if let Some(bin_id) = media_to_bin.get(pkey) {
                let target_folder_id = &folder_db_ids[bin_id.as_str()];
                let moved = set_child_text(block, "MpFolder", target_folder_id);
                bin_items.get_mut(bin_id.as_str()).unwrap().push(moved);
            } else {
                master_items.push(block.clone());
            }
        }
        for (seq_id, block) in timeline_clip_blocks {
            if let Some(bin_id) = seq_to_bin.get(seq_id) {
                let target_folder_id = &folder_db_ids[bin_id.as_str()];
                let moved = set_child_text(block, "MpFolder", target_folder_id);
                bin_items.get_mut(bin_id.as_str()).unwrap().push(moved);
            } else {
                master_items.push(block.clone());
            }
        }

        let mut folder_paths: HashMap<String, String> = HashMap::new();
        for b in &unique_bins {
            let mut visiting = std::collections::HashSet::new();
            let fpath = resolve_bin_zip_path(
                &b.id,
                &bins_by_id,
                &safe_parent_id,
                &mut folder_paths,
                &mut visiting,
            );
            let folder_id = &folder_db_ids[b.id.as_str()];
            let parent_folder_id = safe_parent_id
                .get(b.id.as_str())
                .copied()
                .flatten()
                .and_then(|pid| folder_db_ids.get(pid))
                .map(|s| s.as_str())
                .unwrap_or(&master_id);
            let moved_xml = bin_items
                .get(b.id.as_str())
                .map(|v| v.join("\n"))
                .unwrap_or_default();
            let this_blob = children_by_parent
                .get(folder_id)
                .map(|kids| inject_child_folders_into_blob(folder_blob, kids))
                .unwrap_or_else(|| folder_blob.to_string());

            let color_tag = if options.include_clip_colors {
                if let Some(tag) = b
                    .label_name
                    .as_deref()
                    .filter(|s| s.starts_with("FOLDER_COLOR_"))
                {
                    tag
                } else if let Some(preset) = b.label_preset_index
                    && !(project.source_format == NleFormat::PremierePro && preset == 7)
                {
                    label_preset_to_resolve_folder_color(preset)
                } else {
                    "FOLDER_COLOR_NONE"
                }
            } else {
                "FOLDER_COLOR_NONE"
            };
            let bin_xml = format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!--DbAppVer=\"21.0.2.0004\" DbPrjVer=\"17\"-->\n<Sm2MpFolder DbId=\"{folder_id}\"><FieldsBlob>{this_blob}</FieldsBlob><Name>{}</Name><MpFolder>{parent_folder_id}</MpFolder><UniqueMediaPoolItemId>{}</UniqueMediaPoolItemId><MediaVec>{moved_xml}</MediaVec><MediaPool>{media_pool_id}</MediaPool><Folded>true</Folded><ColorTag>{}</ColorTag><LockSysId/><DbSavedTime>0</DbSavedTime></Sm2MpFolder>\n",
                xml_escape(&b.name),
                Uuid::new_v4(),
                xml_escape(color_tag),
            );
            members.insert(format!("{fpath}/MpFolder.xml"), bin_xml.into_bytes());
            bins_created += 1;
        }
    } else {
        for (_, block) in media_pool_entries {
            master_items.push(block.clone());
        }
        for (_, block) in timeline_clip_blocks {
            master_items.push(block.clone());
        }
    }

    let final_pool = set_tag_inner(
        &base_pool,
        "MediaVec",
        &format!("\n{}\n", master_items.join("\n")),
    );
    members.insert(pool_key, final_pool.into_bytes());
    bins_created
}

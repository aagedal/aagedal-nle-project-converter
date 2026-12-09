use crate::audio::{
    FairlightBusSpec, FairlightTrackSpec, adaptive_channel_mapping,
    encode_virtual_audio_tracks_map, explicit_channel_mapping, mono_channel_mapping,
    mono_stream_channel_mapping, rebuild_fairlight_track_model, stereo_channel_mapping,
    surround_51_channel_mapping,
};
use crate::binary::{
    ProtoField, ProtoValue, decode_flag_prefixed_hex, decode_keyed_fields, decode_protobuf,
    decode_wrapper_hex, encode_flag_prefixed_hex, encode_keyed_fields, encode_protobuf,
    encode_qvariant_bytearray_list, encode_utf16be, encode_utf16le, encode_wrapper_bytes,
    encode_wrapper_hex, hex_decode, hex_encode, replace_subslice,
};
use crate::grade::{build_grade_and_effects_body, build_version_table_xml};
use crate::state::{
    append_lockable_blobs, build_sequence_setup_blob, clip_item_lockable_blob_xml,
    configure_project_color_blob, label_preset_to_resolve_folder_color,
    media_metadata_lockable_blob_xml, mp_item_lockable_blob_xml,
    patch_project_setup_defaults, premiere_label_to_resolve_color, resolve_setup_fps_code,
    sequence_lockable_blob_xml,
};
use crate::timemap::{
    STILL_SOURCE_IN, build_freeze_timemap, build_media_timemap, build_speed_ramp_timemap,
    build_still_timemap, retimed_source_in_with_ticks,
};
use crate::titles::{
    encode_adjustment_clip_fields_blob, encode_fusion_text_plus_composition,
    encode_fusion_title_fields_blob, encode_rich_title_filter_bytes,
    encode_solid_color_filter_bytes, encode_subtitle_fields_blob,
};
use nle_core::{
    ADOBE_TICKS_PER_SECOND, AlphaMode, Clip, ClipSourceKind, ConversionMessage, ConversionOptions,
    ConversionReport, DataLevels, KeyframeInterpolation, MediaKind, NleError, NleFormat,
    NleResult, Project, ProjectWriter, RetimeInterpolation, Sequence, SequenceKind, Severity,
    SubtitleTrack, TitleData, TitleKind, collect_target_sequences,
    flatten_nested_and_multicam_clips, xml_escape,
};
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::io::{BufWriter, Cursor, Read, Write};
use std::path::Path;
use std::sync::OnceLock;
use uuid::Uuid;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

const RESOLVE_TEMPLATE_BYTES: &[u8] = include_bytes!("../resources/resolve21_native_template.drp");

pub struct ResolveWriter;

impl ProjectWriter for ResolveWriter {
    fn format(&self) -> NleFormat {
        NleFormat::DaVinciResolve
    }

    fn write_file(
        &self,
        project: &Project,
        output_path: &Path,
        options: &ConversionOptions,
    ) -> NleResult<ConversionReport> {
        write_drp_file(project, output_path, options)
    }
}

/// Write a native DaVinci Resolve `.drp` ZIP project archive directly from our canonical `Project` IR.
pub fn write_drp_file(
    project: &Project,
    output_path: &Path,
    options: &ConversionOptions,
) -> NleResult<ConversionReport> {
    let mut pre_messages: Vec<ConversionMessage> = Vec::new();
    let project_cow: Cow<'_, Project> = if options.flatten_nested_and_multicam {
        let mut cloned = project.clone();
        let flat = flatten_nested_and_multicam_clips(&mut cloned);
        pre_messages.extend(flat.messages);
        Cow::Owned(cloned)
    } else {
        Cow::Borrowed(project)
    };
    let project = project_cow.as_ref();

    let selected_sequences = collect_target_sequences(project, &options.selected_sequence_ids);
    let has_media_pool_only =
        selected_sequences.is_empty() && options.include_unused_media && !project.media_assets.is_empty();
    if selected_sequences.is_empty() && !has_media_pool_only {
        return Err(NleError::InvalidFormat(
            "No sequences selected to convert into DaVinci Resolve .drp".into(),
        ));
    }

    let mut members = load_template_members()?;
    let pool_key = "MediaPool/Master/MpFolder.xml".to_string();
    let orig_seq_key = members
        .keys()
        .find(|k| k.starts_with("SeqContainer/") && k.ends_with(".xml"))
        .cloned()
        .ok_or_else(|| NleError::InvalidFormat("Template DRP missing SeqContainer XML".into()))?;

    let orig_pool_xml = String::from_utf8(
        members
            .get(&pool_key)
            .cloned()
            .ok_or_else(|| NleError::InvalidFormat("Template DRP missing MpFolder.xml".into()))?,
    )
    .map_err(|e| NleError::InvalidFormat(e.to_string()))?;

    let orig_seq_bytes = members
        .remove(&orig_seq_key)
        .ok_or_else(|| NleError::InvalidFormat("Template DRP missing SeqContainer XML".into()))?;
    let orig_seq_xml =
        String::from_utf8(orig_seq_bytes).map_err(|e| NleError::InvalidFormat(e.to_string()))?;

    // Extract reusable node templates from the Resolve 21 scaffold
    let mp_video_templates = extract_elements_by_tag(&orig_pool_xml, "Sm2MpVideoClip");
    let mp_audio_templates = extract_elements_by_tag(&orig_pool_xml, "Sm2MpAudioClip");
    let mp_timeline_template = extract_elements_by_tag(&orig_pool_xml, "Sm2MpTimelineClip")
        .into_iter()
        .next()
        .ok_or_else(|| NleError::InvalidFormat("Template missing Sm2MpTimelineClip".into()))?;
    let orig_mp_tl_clip_id =
        extract_attr(&mp_timeline_template, "Sm2MpTimelineClip", "DbId").unwrap_or_default();

    let mp_video_tpl = mp_video_templates
        .iter()
        .find(|s| s.contains("neutral-source.mp4"))
        .or_else(|| mp_video_templates.first())
        .ok_or_else(|| NleError::InvalidFormat("Template missing video media pool node".into()))?
        .clone();
    let mp_still_tpl = mp_video_templates
        .iter()
        .find(|s| s.contains("neutral-still.png"))
        .unwrap_or(&mp_video_tpl)
        .clone();
    let mp_audio_wav_tpl = mp_audio_templates
        .iter()
        .find(|s| s.contains("neutral-audio.wav"))
        .or_else(|| mp_audio_templates.first())
        .ok_or_else(|| NleError::InvalidFormat("Template missing audio media pool node".into()))?
        .clone();
    let mp_audio_mp3_tpl = mp_audio_templates
        .iter()
        .find(|s| s.contains("neutral-audio.mp3"))
        .unwrap_or(&mp_audio_wav_tpl)
        .clone();
    let mp_audio_flac_tpl = mp_audio_templates
        .iter()
        .find(|s| s.contains("neutral-audio.flac"))
        .unwrap_or(&mp_audio_wav_tpl)
        .clone();
    let mp_audio_tpls = AudioPoolTemplates {
        wav: &mp_audio_wav_tpl,
        mp3: &mp_audio_mp3_tpl,
        flac: &mp_audio_flac_tpl,
    };

    let ti_video_templates = extract_elements_by_tag(&orig_seq_xml, "Sm2TiVideoClip");
    let ti_audio_templates = extract_elements_by_tag(&orig_seq_xml, "Sm2TiAudioClip");
    let ti_video_tpl = ti_video_templates
        .iter()
        .find(|s| s.contains("neutral-source.mp4"))
        .or_else(|| ti_video_templates.first())
        .ok_or_else(|| NleError::InvalidFormat("Template missing Sm2TiVideoClip".into()))?
        .clone();
    let ti_still_tpl = ti_video_templates
        .iter()
        .find(|s| s.contains("neutral-still.png"))
        .unwrap_or(&ti_video_tpl)
        .clone();
    let ti_audio_tpl = ti_audio_templates
        .first()
        .ok_or_else(|| NleError::InvalidFormat("Template missing Sm2TiAudioClip".into()))?
        .clone();
    let ti_audio_wav_tpl = ti_audio_templates
        .iter()
        .find(|s| s.contains("neutral-audio.wav"))
        .unwrap_or(&ti_audio_tpl)
        .clone();

    let vtrack_vec_inner = extract_tag_inner(&orig_seq_xml, "VideoTrackVec")
        .ok_or_else(|| NleError::InvalidFormat("Template missing VideoTrackVec".into()))?;
    let atrack_vec_inner = extract_tag_inner(&orig_seq_xml, "AudioTrackVec")
        .ok_or_else(|| NleError::InvalidFormat("Template missing AudioTrackVec".into()))?;
    let vtrack_tpl = extract_elements_by_tag(&vtrack_vec_inner, "Sm2TiTrack")
        .into_iter()
        .next()
        .ok_or_else(|| NleError::InvalidFormat("Template missing video Sm2TiTrack".into()))?;
    let atrack_tpl = extract_elements_by_tag(&atrack_vec_inner, "Sm2TiTrack")
        .into_iter()
        .next()
        .ok_or_else(|| NleError::InvalidFormat("Template missing audio Sm2TiTrack".into()))?;

    let orig_container_id = extract_attr(&orig_seq_xml, "Sm2SequenceContainer", "DbId")
        .ok_or_else(|| {
            NleError::InvalidFormat("Template missing Sm2SequenceContainer DbId".into())
        })?;
    let orig_sequence_ref = extract_tag_inner(&orig_seq_xml, "Sequence")
        .ok_or_else(|| NleError::InvalidFormat("Template missing <Sequence> ref".into()))?;
    let template_master_folder_id = extract_attr(&orig_pool_xml, "Sm2MpFolder", "DbId")
        .unwrap_or_else(|| Uuid::new_v4().to_string());

    // Index project MediaAssets by id & normalized path
    let asset_by_id: HashMap<&str, &nle_core::MediaAsset> = project
        .media_assets
        .iter()
        .map(|a| (a.id.as_str(), a))
        .collect();
    let asset_by_path: HashMap<String, &nle_core::MediaAsset> = project
        .media_assets
        .iter()
        .filter(|a| !a.path.is_empty())
        .map(|a| (path_key(&a.path, &a.name), a))
        .collect();

    // Canonical deduplicated media pool entries: path_key -> (db_id, xml_block, is_video)
    let mut media_pool_ids: HashMap<String, String> = HashMap::new();
    let mut media_pool_entries: Vec<(String, String)> = Vec::new(); // (path_key, <Element>...</Element>)
    let mut video_clip_paths: std::collections::HashSet<String> = std::collections::HashSet::new();

    // Pre-scan which media paths appear on video tracks (skip sequence-backed nested/multicam clips)
    for seq in &selected_sequences {
        for track in &seq.video_tracks {
            for clip in &track.clips {
                if clip.source_kind == ClipSourceKind::Media {
                    let eff_path = if !clip.media_path.is_empty() {
                        clip.media_path.as_str()
                    } else {
                        asset_by_id
                            .get(clip.media_id.as_str())
                            .map(|a| a.path.as_str())
                            .unwrap_or("")
                    };
                    video_clip_paths.insert(path_key(eff_path, &clip.name));
                }
            }
        }
    }

    // Pre-allocate Resolve DbIds for every sequence so nested/compound/multicam clips
    // can reference the target Sm2MpTimelineClip / Sm2MpCompoundClip / Sm2MpMulticamClip DbId.
    struct SeqResolveIds {
        container_id: String,
        seq_db_id: String,
        timeline_id: String,
        mp_clip_id: String,
        unique_seq_id: String,
        unique_mp_id: String,
        duration_frames: i64,
        fps: f64,
        width: u32,
        height: u32,
        is_multicam: bool,
        default_audio_angle: Option<String>,
    }
    let mut seq_resolve_ids: HashMap<&str, SeqResolveIds> = HashMap::new();
    for seq in &selected_sequences {
        let default_audio_angle = if seq.kind == SequenceKind::MulticamClip {
            Some(infer_multicam_default_audio_angle(seq))
        } else {
            None
        };
        seq_resolve_ids.insert(
            seq.id.as_str(),
            SeqResolveIds {
                container_id: Uuid::new_v4().to_string(),
                seq_db_id: Uuid::new_v4().to_string(),
                timeline_id: Uuid::new_v4().to_string(),
                mp_clip_id: Uuid::new_v4().to_string(),
                unique_seq_id: Uuid::new_v4().to_string(),
                unique_mp_id: Uuid::new_v4().to_string(),
                duration_frames: seq.computed_duration_frames().max(2),
                fps: seq.frame_rate.as_f64(),
                width: seq.width,
                height: seq.height,
                is_multicam: seq.kind == SequenceKind::MulticamClip,
                default_audio_angle,
            },
        );
    }

    let mut timeline_clip_blocks: Vec<(String, String)> = Vec::new(); // (source_seq_id, <Element>...</Element>)
    let mut timeline_handles: Vec<String> = Vec::new();
    let mut timeline_handle_seq_ids: Vec<String> = Vec::new();
    let mut lockable_blobs: Vec<String> = Vec::new();
    let mut messages: Vec<ConversionMessage> = pre_messages;

    let mut total_video_clips = 0usize;
    let mut total_audio_clips = 0usize;
    let mut total_markers = 0usize;
    let mut total_grades = 0usize;

    // Choose project default resolution/fps preferring the active/open sequence from the source NLE
    let open_seq_ids = project.open_sequence_ids();
    let primary_seq = project
        .active_sequence_id()
        .and_then(|aid| {
            selected_sequences
                .iter()
                .copied()
                .find(|s| s.id == aid && s.kind == SequenceKind::Timeline)
        })
        .or_else(|| {
            open_seq_ids.iter().find_map(|oid| {
                selected_sequences
                    .iter()
                    .copied()
                    .find(|s| &s.id == oid && s.kind == SequenceKind::Timeline)
            })
        })
        .or_else(|| {
            selected_sequences
                .iter()
                .copied()
                .find(|s| s.kind == SequenceKind::Timeline && s.total_clip_count() > 0)
        })
        .or_else(|| {
            selected_sequences
                .iter()
                .copied()
                .find(|s| s.total_clip_count() > 0)
        })
        .or_else(|| selected_sequences.first().copied());
    let (default_w, default_h, default_fps) = if let Some(pseq) = primary_seq {
        (pseq.width, pseq.height, pseq.frame_rate)
    } else if let Some(v_asset) = project
        .media_assets
        .iter()
        .find(|a| a.media_kind == MediaKind::Video && a.width > 0 && a.height > 0)
    {
        let fps = if v_asset.frame_rate.num > 0 && v_asset.frame_rate.den > 0 {
            v_asset.frame_rate
        } else {
            nle_core::Rational::FPS_25
        };
        (v_asset.width, v_asset.height, fps)
    } else {
        (1920, 1080, nle_core::Rational::FPS_25)
    };
    let default_fps_code = resolve_setup_fps_code(default_fps);
    let default_df = primary_seq.and_then(|s| s.drop_frame());
    let default_interlaced = primary_seq.is_some_and(|s| s.is_interlaced());

    for seq in &selected_sequences {
        let sids = &seq_resolve_ids[seq.id.as_str()];
        let new_container_id = sids.container_id.clone();
        let new_seq_db_id = sids.seq_db_id.clone();
        let new_timeline_id = sids.timeline_id.clone();
        let new_timeline_clip_id = sids.mp_clip_id.clone();
        let new_unique_seq_id = sids.unique_seq_id.clone();
        let new_unique_mp_id = sids.unique_mp_id.clone();
        let seq_fps = seq.frame_rate.as_f64();
        let tc_offset = seq.start_tc_frame.max(0);

        // DaVinci Resolve Sm2MpMulticamClip expects 1 Adaptive AudioTrackVec per camera angle
        // (e.g. Angle 1 = SubType 264 8ch Adaptive, Angle 2 = SubType 258 2ch Adaptive), whereas
        // Premiere Pro stores discrete mono audio channels across separate tracks A1..AN.
        // Consolidate multi-track multicam audio into per-angle Adaptive tracks when needed.
        let effective_audio_tracks: std::borrow::Cow<'_, [nle_core::Track]> =
            if seq.kind == SequenceKind::MulticamClip
                && !seq.video_tracks.is_empty()
                && seq.audio_tracks.len() > seq.video_tracks.len()
            {
                std::borrow::Cow::Owned(consolidate_multicam_audio_tracks(seq))
            } else {
                std::borrow::Cow::Borrowed(&seq.audio_tracks)
            };

        // Pre-assign Resolve DbIds to every clip in this sequence so linked clips (Premiere <Link> groups)
        // can reference each other's DbIds inside FieldsBlob f1.f1.f1.
        let mut video_clip_db_ids: Vec<Vec<String>> = Vec::with_capacity(seq.video_tracks.len());
        let mut audio_clip_db_ids: Vec<Vec<String>> =
            Vec::with_capacity(effective_audio_tracks.len());
        let mut link_groups: HashMap<String, Vec<String>> = HashMap::new();
        let mut mc_audio_group_counts: HashMap<(String, String), usize> = HashMap::new();
        for track in &seq.video_tracks {
            let mut ids = Vec::with_capacity(track.clips.len());
            for clip in &track.clips {
                let db_id = Uuid::new_v4().to_string();
                if clip.source_kind != ClipSourceKind::SolidColor
                    && let Some(lg) = &clip.link_group_id
                {
                    link_groups
                        .entry(lg.clone())
                        .or_default()
                        .push(db_id.clone());
                }
                ids.push(db_id);
            }
            video_clip_db_ids.push(ids);
        }
        for track in effective_audio_tracks.iter() {
            let mut ids = Vec::with_capacity(track.clips.len());
            for clip in &track.clips {
                let db_id = Uuid::new_v4().to_string();
                if !clip.source_kind.is_synthetic()
                    && let Some(lg) = &clip.link_group_id
                {
                    link_groups
                        .entry(lg.clone())
                        .or_default()
                        .push(db_id.clone());
                    if clip.source_kind == ClipSourceKind::MulticamClip && !clip.media_id.is_empty()
                    {
                        *mc_audio_group_counts
                            .entry((lg.clone(), clip.media_id.clone()))
                            .or_insert(0) += 1;
                    }
                }
                ids.push(db_id);
            }
            audio_clip_db_ids.push(ids);
        }

        // Build video tracks XML
        let mut video_tracks_xml = String::new();
        for (t_idx, track) in seq.video_tracks.iter().enumerate() {
            let mut timed_items: Vec<(i64, u8, String)> = Vec::new();
            for (c_idx, clip) in track.clips.iter().enumerate() {
                let clip_db_id = video_clip_db_ids[t_idx][c_idx].clone();
                let abs_start = tc_offset + clip.start_frame.max(0);
                let dur_frames = clip.duration_frames().max(1);

                // Emit native DaVinci Resolve 21.2 <Sm2TiGenerator PrettyType="Solid Color">
                // with Filter 10 Param 6 Qt QColor payload (+ any Transform/Crop/Opacity/Fade filters).
                if clip.source_kind == ClipSourceKind::SolidColor {
                    let solid = clip.solid_color.unwrap_or_default();
                    let solid_filter = encode_solid_color_filter_bytes(solid);
                    let mut outer_fields = vec![ProtoField::bytes(1, solid_filter)];
                    if let Some(extra_hex) = build_video_effects_payload(
                        clip,
                        0,
                        seq_fps,
                        (seq.width, seq.height),
                        1.0,
                        (seq.width, seq.height),
                    ) && let Ok(raw) = decode_wrapper_hex(&extra_hex)
                        && let Ok(extra_pf) = decode_protobuf(&raw)
                    {
                        outer_fields.extend(extra_pf);
                    }
                    let ef_hex = encode_wrapper_hex(&encode_protobuf(&outer_fields));
                    let flags = if clip.enabled { 0 } else { 2 };
                    let gen_name = xml_escape(if clip.name.is_empty() {
                        "Solid Color"
                    } else {
                        &clip.name
                    });
                    let node = format!(
                        "<Sm2TiGenerator DbId=\"{clip_db_id}\">\
                         <FieldsBlob>000000020000000d800a0a1a08080410a0bec0e404</FieldsBlob>\
                         <PrettyType>Solid Color</PrettyType>\
                         <Name>{gen_name}</Name>\
                         <Start>{abs_start}</Start>\
                         <Duration>{dur_frames}</Duration>\
                         <LinkedItemSync/>\
                         <WasDisbanded>false</WasDisbanded>\
                         <MarkersBA/>\
                         <UiMemento>0</UiMemento>\
                         <Flags>{flags}</Flags>\
                         <PriorityIndex>0</PriorityIndex>\
                         <EffectFiltersBA>{ef_hex}</EffectFiltersBA>\
                         <ImportExportMetadataBA/>\
                         <RenderTextEnabled>true</RenderTextEnabled>\
                         <RenderTextGanged>true</RenderTextGanged>\
                         <RenderTextPrefixed>true</RenderTextPrefixed>\
                         <In/>\
                        </Sm2TiGenerator>"
                    );
                    let resolve_color = if options.include_clip_colors {
                        clip.label_preset_index
                            .and_then(premiere_label_to_resolve_color)
                    } else {
                        None
                    };
                    let clip_markers: &[nle_core::Marker] = if options.include_markers {
                        &clip.markers
                    } else {
                        &[]
                    };
                    if let Some(blob) =
                        clip_item_lockable_blob_xml(&clip_db_id, clip_markers, resolve_color)
                    {
                        lockable_blobs.push(blob);
                        total_markers += clip_markers.len();
                    }
                    timed_items.push((abs_start, 0, format!("<Element>{node}</Element>")));
                    total_video_clips += 1;
                    continue;
                }

                // Handle synthetic Adjustment Clips & Titles directly without creating MediaPool items
                if clip.source_kind == ClipSourceKind::AdjustmentLayer {
                    let mut node = replace_root_db_id(&ti_video_tpl, &clip_db_id);
                    node = set_child_text(&node, "PrettyType", "Adjustment Clip");
                    node = set_child_text(
                        &node,
                        "Name",
                        &xml_escape(if clip.name.is_empty() {
                            "Adjustment Clip"
                        } else {
                            &clip.name
                        }),
                    );
                    node = set_child_text(&node, "Start", &abs_start.to_string());
                    node = set_child_text(&node, "Duration", &dur_frames.to_string());
                    node = set_child_text(&node, "In", &tc_offset.to_string());
                    node = remove_tag_block(&node, "MediaRef");
                    node = set_child_text(&node, "MediaFilePath", "");
                    node = set_child_text(&node, "MediaStartTime", "0");
                    node = set_child_text(&node, "CurrentSelectorIdx", "0");
                    node = set_child_text(&node, "IsForceConformed", "true");
                    let mut fps_bytes = Vec::with_capacity(16);
                    fps_bytes.extend_from_slice(&seq_fps.to_le_bytes());
                    fps_bytes.extend_from_slice(&[0u8; 8]);
                    node = set_child_text(&node, "MediaFrameRate", &hex_encode(&fps_bytes));
                    node = set_child_text(
                        &node,
                        "MediaTimemapBA",
                        &build_media_timemap(dur_frames, seq_fps, 100.0, false),
                    );
                    node = set_child_text(
                        &node,
                        "FieldsBlob",
                        &encode_adjustment_clip_fields_blob(),
                    );
                    let motion_hex = build_video_effects_payload(
                        clip,
                        tc_offset,
                        seq_fps,
                        (seq.width, seq.height),
                        1.0,
                        (seq.width, seq.height),
                    );
                    node = set_child_text(
                        &node,
                        "EffectFiltersBA",
                        motion_hex.as_deref().unwrap_or(""),
                    );
                    let lumetri_slice: &[nle_core::LumetriData] = if options.include_lumetri_grades {
                        &clip.lumetri_effects
                    } else {
                        &[]
                    };
                    if let Some(body) = build_grade_and_effects_body(
                        lumetri_slice,
                        &clip.effects,
                        false,
                        tc_offset,
                        seq_fps,
                        seq.width,
                        seq.height,
                    ) {
                        let ver_table = build_version_table_xml(&body);
                        node = replace_or_insert_block(
                            &node,
                            "pLmVerTable",
                            &ver_table,
                            "</Sm2TiVideoClip>",
                        );
                        if !lumetri_slice.is_empty() {
                            total_grades += 1;
                        }
                    }
                    if !clip.enabled {
                        let base_flags: u32 = extract_tag_inner(&node, "Flags")
                            .and_then(|s| s.trim().parse().ok())
                            .unwrap_or(0);
                        node = set_child_text(&node, "Flags", &(base_flags | 2).to_string());
                    }
                    let resolve_color = if options.include_clip_colors {
                        clip.label_preset_index
                            .and_then(premiere_label_to_resolve_color)
                    } else {
                        None
                    };
                    let clip_markers: &[nle_core::Marker] = if options.include_markers {
                        &clip.markers
                    } else {
                        &[]
                    };
                    if let Some(blob) =
                        clip_item_lockable_blob_xml(&clip_db_id, clip_markers, resolve_color)
                    {
                        lockable_blobs.push(blob);
                        total_markers += clip_markers.len();
                    }
                    timed_items.push((abs_start, 0, format!("<Element>{node}</Element>")));
                    total_video_clips += 1;
                    continue;
                }

                if clip.source_kind == ClipSourceKind::Title {
                    let title = clip.title_data.clone().unwrap_or_else(|| TitleData {
                        text: clip.name.clone(),
                        kind: TitleKind::Basic,
                        style: Default::default(),
                    });
                    let lumetri_slice: &[nle_core::LumetriData] = if options.include_lumetri_grades
                    {
                        &clip.lumetri_effects
                    } else {
                        &[]
                    };
                    let enable_stabilization = clip.effects.iter().any(|e| {
                        e.enabled
                            && (e.category == nle_core::EffectCategory::Stabilization
                                || e.match_name
                                    .to_ascii_lowercase()
                                    .contains("subspacestabilizer")
                                || e.match_name.to_ascii_lowercase().contains("stabiliz"))
                    });
                    let grade_and_fx_body = build_grade_and_effects_body(
                        lumetri_slice,
                        &clip.effects,
                        enable_stabilization,
                        0,
                        seq_fps,
                        seq.width,
                        seq.height,
                    );
                    let use_basic_rich = grade_and_fx_body.is_none()
                        && title.kind == TitleKind::Basic
                        && title.style.alignment == nle_core::TextAlignment::Center
                        && title.style.position_x.is_none()
                        && title.style.position_y.is_none()
                        && !title.style.shadow_enabled
                        && !title.style.background_enabled
                        && !title.style.vertical_text;

                    let node = if use_basic_rich {
                        let rich_filter = encode_rich_title_filter_bytes(&title);
                        let mut outer_fields = vec![ProtoField::bytes(1, rich_filter)];
                        if let Some(extra_hex) = build_video_effects_payload(
                            clip,
                            0,
                            seq_fps,
                            (seq.width, seq.height),
                            1.0,
                            (seq.width, seq.height),
                        ) && let Ok(raw) = decode_wrapper_hex(&extra_hex)
                            && let Ok(extra_pf) = decode_protobuf(&raw)
                        {
                            outer_fields.extend(extra_pf);
                        }
                        let ef_hex = encode_wrapper_hex(&encode_protobuf(&outer_fields));
                        let flags = if clip.enabled { 0 } else { 2 };
                        format!(
                            "<Sm2TiGenerator DbId=\"{clip_db_id}\">\
                             <FieldsBlob/>\
                             <PrettyType>Rich</PrettyType>\
                             <Name>Rich</Name>\
                             <Start>{abs_start}</Start>\
                             <Duration>{dur_frames}</Duration>\
                             <LinkedItemSync/>\
                             <WasDisbanded>false</WasDisbanded>\
                             <MarkersBA/>\
                             <UiMemento>0</UiMemento>\
                             <Flags>{flags}</Flags>\
                             <PriorityIndex>0</PriorityIndex>\
                             <EffectFiltersBA>{ef_hex}</EffectFiltersBA>\
                             <ImportExportMetadataBA/>\
                             <RenderTextEnabled>true</RenderTextEnabled>\
                             <RenderTextGanged>true</RenderTextGanged>\
                             <RenderTextPrefixed>true</RenderTextPrefixed>\
                             <In/>\
                            </Sm2TiGenerator>"
                        )
                    } else {
                        let mut node = replace_root_db_id(&ti_video_tpl, &clip_db_id);
                        node = set_child_text(&node, "PrettyType", "Fusion Title");
                        node = set_child_text(&node, "Name", "Fusion Title");
                        node = set_child_text(&node, "Start", &abs_start.to_string());
                        node = set_child_text(&node, "Duration", &dur_frames.to_string());
                        node = set_child_text(&node, "In", "");
                        node = remove_tag_block(&node, "MediaRef");
                        node = set_child_text(&node, "MediaFilePath", "");
                        node = set_child_text(&node, "MediaStartTime", "0");
                        node = set_child_text(&node, "CurrentSelectorIdx", "0");
                        node = set_child_text(&node, "IsForceConformed", "true");
                        let mut fps_bytes = Vec::with_capacity(16);
                        fps_bytes.extend_from_slice(&seq_fps.to_le_bytes());
                        fps_bytes.extend_from_slice(&[0u8; 8]);
                        node = set_child_text(&node, "MediaFrameRate", &hex_encode(&fps_bytes));
                        node = set_child_text(
                            &node,
                            "MediaTimemapBA",
                            &build_media_timemap(dur_frames, seq_fps, 100.0, false),
                        );
                        let tpl_id = title
                            .style
                            .template_name
                            .as_deref()
                            .filter(|s| !s.is_empty())
                            .unwrap_or("Text+");
                        node = set_child_text(
                            &node,
                            "FieldsBlob",
                            &encode_fusion_title_fields_blob("Text+", tpl_id),
                        );
                        let comp_ba = encode_fusion_text_plus_composition(
                            &title.text,
                            &title.style,
                            dur_frames,
                            seq.width,
                            seq.height,
                            seq_fps,
                            tpl_id,
                        );
                        let comp_tbl_id = Uuid::new_v4();
                        let comp_xml = format!(
                            "<CompositionTable><Sm2TiCompositionTable DbId=\"{comp_tbl_id}\"><FieldsBlob/><DbSavedTime>0</DbSavedTime><CompositionBA>{comp_ba}</CompositionBA><ActiveCompositionIdx>0</ActiveCompositionIdx></Sm2TiCompositionTable></CompositionTable>"
                        );
                        node = replace_or_insert_block(
                            &node,
                            "CompositionTable",
                            &comp_xml,
                            "</Sm2TiVideoClip>",
                        );
                        let motion_hex = build_video_effects_payload(
                            clip,
                            0,
                            seq_fps,
                            (seq.width, seq.height),
                            1.0,
                            (seq.width, seq.height),
                        );
                        node = set_child_text(
                            &node,
                            "EffectFiltersBA",
                            motion_hex.as_deref().unwrap_or(""),
                        );
                        if let Some(body) = grade_and_fx_body {
                            let ver_table = build_version_table_xml(&body);
                            node = replace_or_insert_block(
                                &node,
                                "pLmVerTable",
                                &ver_table,
                                "</Sm2TiVideoClip>",
                            );
                            if !lumetri_slice.is_empty() {
                                total_grades += 1;
                            }
                        }
                        if !clip.enabled {
                            let base_flags: u32 = extract_tag_inner(&node, "Flags")
                                .and_then(|s| s.trim().parse().ok())
                                .unwrap_or(0);
                            node = set_child_text(&node, "Flags", &(base_flags | 2).to_string());
                        }
                        node
                    };

                    let resolve_color = if options.include_clip_colors {
                        clip.label_preset_index
                            .and_then(premiere_label_to_resolve_color)
                    } else {
                        None
                    };
                    let clip_markers: &[nle_core::Marker] = if options.include_markers {
                        &clip.markers
                    } else {
                        &[]
                    };
                    if let Some(blob) =
                        clip_item_lockable_blob_xml(&clip_db_id, clip_markers, resolve_color)
                    {
                        lockable_blobs.push(blob);
                        total_markers += clip_markers.len();
                    }
                    timed_items.push((abs_start, 0, format!("<Element>{node}</Element>")));
                    total_video_clips += 1;
                    continue;
                }

                let container_target = if clip.source_kind.is_nested_container() {
                    seq_resolve_ids.get(clip.media_id.as_str())
                } else {
                    None
                };

                let (
                    media_ref_id,
                    effective_media_path,
                    src_fps,
                    asset_dur,
                    media_start_sec,
                    source_par,
                    eff_src_w,
                    eff_src_h,
                ) = if let Some(target) = container_target {
                    let sw = if clip.source_width > 0 {
                        clip.source_width
                    } else {
                        target.width
                    };
                    let sh = if clip.source_height > 0 {
                        clip.source_height
                    } else {
                        target.height
                    };
                    (
                        target.mp_clip_id.clone(),
                        String::new(),
                        target.fps,
                        target
                            .duration_frames
                            .max(clip.source_out_frame)
                            .max(clip.duration_frames())
                            .max(2),
                        0.0_f64,
                        1.0_f64,
                        sw,
                        sh,
                    )
                } else {
                    let matched_asset = asset_by_id
                        .get(clip.media_id.as_str())
                        .copied()
                        .or_else(|| {
                            asset_by_path
                                .get(&path_key(&clip.media_path, &clip.name))
                                .copied()
                        });
                    let effective_path = if !clip.media_path.is_empty() {
                        clip.media_path.clone()
                    } else {
                        matched_asset
                            .map(|a| a.path.clone())
                            .unwrap_or_default()
                    };
                    let pkey = path_key(&effective_path, &clip.name);
                    let mref = ensure_media_pool_item(
                        &pkey,
                        clip,
                        matched_asset,
                        true,
                        options.include_markers,
                        options.include_clip_colors,
                        project.source_format == NleFormat::PremierePro,
                        &mp_video_tpl,
                        &mp_still_tpl,
                        &mp_audio_tpls,
                        &mut media_pool_ids,
                        &mut media_pool_entries,
                        &mut lockable_blobs,
                    )?;
                    let dur = matched_asset
                        .map(|a| a.duration_frames)
                        .unwrap_or(0)
                        .max(clip.source_out_frame)
                        .max(clip.duration_frames())
                        .max(2);
                    let afps = matched_asset
                        .map(|a| a.frame_rate.as_f64())
                        .filter(|&f| f > 0.0)
                        .unwrap_or_else(|| clip.source_fps.as_f64().max(1.0));
                    let mstart = matched_asset
                        .filter(|a| a.source_tc_frame > 0)
                        .map(|a| a.source_tc_frame as f64 / afps)
                        .unwrap_or(0.0);
                    let par = matched_asset
                        .and_then(|a| a.pixel_aspect_ratio)
                        .filter(|p| p.is_finite() && *p > 0.0)
                        .unwrap_or(1.0);
                    let sw = if clip.source_width > 0 {
                        clip.source_width
                    } else {
                        matched_asset.map(|a| a.width).unwrap_or(0)
                    };
                    let sh = if clip.source_height > 0 {
                        clip.source_height
                    } else {
                        matched_asset.map(|a| a.height).unwrap_or(0)
                    };
                    (
                        mref,
                        effective_path,
                        clip.source_fps.as_f64(),
                        dur,
                        mstart,
                        par,
                        sw,
                        sh,
                    )
                };

                let chosen_tpl =
                    if clip.media_kind == MediaKind::Image && container_target.is_none() {
                        &ti_still_tpl
                    } else {
                        &ti_video_tpl
                    };
                let mut node = replace_root_db_id(chosen_tpl, &clip_db_id);
                node = set_child_text(&node, "Name", &xml_escape(&clip.name));
                node = set_child_text(&node, "Start", &abs_start.to_string());
                node = set_child_text(&node, "Duration", &dur_frames.to_string());

                let signed_speed = if clip.reversed && clip.speed_percent > 0.0 {
                    -clip.speed_percent
                } else {
                    clip.speed_percent
                };
                let is_still = clip.media_kind == MediaKind::Image && container_target.is_none();
                let is_freeze = !is_still && signed_speed.is_finite() && signed_speed.abs() < 1e-6;
                let ramp_timemap = if !is_still && clip.speed_keyframes.len() > 2 {
                    build_speed_ramp_timemap(&clip.speed_keyframes)
                } else {
                    None
                };
                let is_reversed = clip.reversed || (signed_speed.is_finite() && signed_speed < 0.0);
                let source_in = if is_still {
                    STILL_SOURCE_IN.to_string()
                } else if is_freeze || ramp_timemap.is_some() {
                    // Freeze hold offset and speed-ramp source_sec are already encoded inside
                    // MediaTimemapBA starting at x = 0.0, so <In> must be 0 to avoid double-offset.
                    "0".to_string()
                } else {
                    retimed_source_in_with_ticks(
                        clip.source_in_frame,
                        clip.source_out_frame,
                        clip.source_in_ticks,
                        clip.source_out_ticks,
                        asset_dur,
                        src_fps,
                        seq_fps,
                        signed_speed,
                        is_reversed,
                    )
                };
                node = set_child_text(&node, "In", &source_in);
                node = set_child_text(&node, "MediaRef", &media_ref_id);
                node = set_child_text(&node, "MediaFilePath", &xml_escape(&effective_media_path));
                if media_start_sec > 0.0 {
                    node = set_child_text(
                        &node,
                        "MediaStartTime",
                        format!("{:.6}", media_start_sec)
                            .trim_end_matches('0')
                            .trim_end_matches('.'),
                    );
                } else {
                    node = set_child_text(&node, "MediaStartTime", "0");
                }
                node = set_child_text(&node, "CurrentSelectorIdx", "0");
                if container_target.is_some() {
                    node = set_child_text(&node, "IsForceConformed", "true");
                }
                let mut fps_bytes = Vec::with_capacity(16);
                fps_bytes.extend_from_slice(&src_fps.to_le_bytes());
                fps_bytes.extend_from_slice(&[0u8; 8]);
                node = set_child_text(&node, "MediaFrameRate", &hex_encode(&fps_bytes));

                let timemap = if is_still {
                    build_still_timemap()
                } else if let Some(ramp) = ramp_timemap {
                    ramp
                } else if is_freeze {
                    let hold_sec = clip
                        .source_in_ticks
                        .filter(|&t| t >= 0)
                        .map(|t| t as f64 / ADOBE_TICKS_PER_SECOND as f64)
                        .unwrap_or_else(|| clip.source_in_frame.max(0) as f64 / src_fps.max(1.0));
                    build_freeze_timemap(hold_sec)
                } else {
                    build_media_timemap(asset_dur, src_fps, signed_speed, false)
                };
                node = set_child_text(&node, "MediaTimemapBA", &timemap);

                // Clip FieldsBlob: linked sibling UUIDs (Premiere <Link>) + active multicam angle
                let sibling_ids: Vec<String> = clip
                    .link_group_id
                    .as_deref()
                    .and_then(|lg| link_groups.get(lg))
                    .map(|g| g.iter().filter(|id| **id != clip_db_id).cloned().collect())
                    .unwrap_or_default();
                if let Some(fb_hex) =
                    build_clip_fields_blob(&sibling_ids, clip.active_angle.as_deref())
                {
                    node = set_child_text(&node, "FieldsBlob", &fb_hex);
                } else {
                    node = set_child_text(&node, "FieldsBlob", "");
                }
                if !sibling_ids.is_empty() {
                    node = set_child_text(&node, "LinkedItemSync", "744");
                } else {
                    node = set_child_text(&node, "LinkedItemSync", "");
                }

                // Motion transform (static + f10 keyframes), Crop, Opacity (static + f10 keyframes),
                // Blend Mode, native Video Fade Handles (Filter 72), & Retime Interpolation
                let resolve_in_frame = source_in
                    .split('|')
                    .next()
                    .and_then(|s| s.trim().parse::<i64>().ok())
                    .unwrap_or(clip.source_in_frame.max(0));
                let motion_hex = build_video_effects_payload(
                    clip,
                    resolve_in_frame,
                    seq_fps,
                    (eff_src_w, eff_src_h),
                    source_par,
                    (seq.width, seq.height),
                );
                let has_explicit_motion_kfs = clip.motion.position_keyframes.len() > 1
                    || clip.motion.scale_keyframes.len() > 1
                    || clip.motion.scale_y_keyframes.len() > 1
                    || clip.motion.rotation_keyframes.len() > 1
                    || clip.motion.anchor_keyframes.len() > 1
                    || clip.motion.crop_left_keyframes.len() > 1
                    || clip.motion.crop_right_keyframes.len() > 1
                    || clip.motion.crop_top_keyframes.len() > 1
                    || clip.motion.crop_bottom_keyframes.len() > 1;
                if clip.motion.has_keyframes && !has_explicit_motion_kfs {
                    messages.push(ConversionMessage {
                        severity: Severity::Warning,
                        code: "MOTION_KF".into(),
                        sequence: Some(seq.name.clone()),
                        clip: Some(clip.name.clone()),
                        message: "Animated Motion/Crop keyframes without explicit curve data converted using initial values; review animation in Resolve.".into(),
                    });
                }
                node = set_child_text(
                    &node,
                    "EffectFiltersBA",
                    motion_hex.as_deref().unwrap_or(""),
                );

                // Lumetri Color -> native DRX grade attachment, and/or activated Inspector Stabilization
                let lumetri_slice: &[nle_core::LumetriData] = if options.include_lumetri_grades {
                    &clip.lumetri_effects
                } else {
                    &[]
                };
                let enable_stabilization = clip.effects.iter().any(|e| {
                    e.enabled
                        && (e.category == nle_core::EffectCategory::Stabilization
                            || e.match_name
                                .to_ascii_lowercase()
                                .contains("subspacestabilizer")
                            || e.match_name.to_ascii_lowercase().contains("stabiliz"))
                });
                let drx_in_frame = if is_still {
                    resolve_in_frame
                } else {
                    clip.source_in_frame.max(0)
                };
                if let Some(body) = build_grade_and_effects_body(
                    lumetri_slice,
                    &clip.effects,
                    enable_stabilization,
                    drx_in_frame,
                    src_fps,
                    seq.width,
                    seq.height,
                ) {
                    let ver_table = build_version_table_xml(&body);
                    node = replace_or_insert_block(
                        &node,
                        "pLmVerTable",
                        &ver_table,
                        "</Sm2TiVideoClip>",
                    );
                    if !lumetri_slice.is_empty() {
                        total_grades += 1;
                    }
                }

                // Clip disabled flag (bit 1 = 2)
                if !clip.enabled {
                    let base_flags: u32 = extract_tag_inner(&node, "Flags")
                        .and_then(|s| s.trim().parse().ok())
                        .unwrap_or(0);
                    node = set_child_text(&node, "Flags", &(base_flags | 2).to_string());
                }

                // Clip color label + per-clip markers (Sm2TiItemLockableBlob)
                let resolve_color = if options.include_clip_colors {
                    clip.label_preset_index
                        .and_then(premiere_label_to_resolve_color)
                } else {
                    None
                };
                let clip_markers: &[nle_core::Marker] = if options.include_markers {
                    &clip.markers
                } else {
                    &[]
                };
                if let Some(blob) =
                    clip_item_lockable_blob_xml(&clip_db_id, clip_markers, resolve_color)
                {
                    lockable_blobs.push(blob);
                    total_markers += clip_markers.len();
                }

                timed_items.push((abs_start, 0, format!("<Element>{node}</Element>")));
                total_video_clips += 1;
            }

            for tr in &track.transitions {
                if let Some((tr_xml, approximated)) =
                    build_resolve_transition_xml(tr, &track.clips, tc_offset, false)
                {
                    if approximated {
                        messages.push(ConversionMessage {
                            severity: Severity::Warning,
                            code: "TRANSITION_APPROX".into(),
                            sequence: Some(seq.name.clone()),
                            clip: None,
                            message: format!(
                                "Video transition '{}' has no direct Resolve match; approximated as Cross Dissolve.",
                                tr.name
                            ),
                        });
                    }
                    let abs_start = tc_offset + tr.start_frame.max(0);
                    timed_items.push((abs_start, 1, format!("<Element>{tr_xml}</Element>")));
                }
            }
            timed_items.sort_by_key(|(s, ord, _)| (*s, *ord));
            let items_xml: String = timed_items.into_iter().map(|(_, _, x)| x).collect();

            let is_multicam_seq = seq.kind == SequenceKind::MulticamClip;
            let track_xml = build_track_xml(&vtrack_tpl, track, &items_xml, false, is_multicam_seq);
            video_tracks_xml.push_str("<Element>");
            video_tracks_xml.push_str(&track_xml);
            video_tracks_xml.push_str("</Element>");
        }

        // Build audio tracks XML
        let mut audio_tracks_xml = String::new();
        for (t_idx, track) in effective_audio_tracks.iter().enumerate() {
            let mut timed_items: Vec<(i64, u8, String)> = Vec::new();
            for (c_idx, clip) in track.clips.iter().enumerate() {
                if clip.source_kind.is_synthetic() {
                    continue;
                }
                let container_target = if clip.source_kind.is_nested_container() {
                    seq_resolve_ids.get(clip.media_id.as_str())
                } else {
                    None
                };

                let (
                    media_ref_id,
                    effective_media_path,
                    is_video_backed,
                    src_fps,
                    asset_dur,
                    media_start_sec,
                ) = if let Some(target) = container_target {
                    (
                        target.mp_clip_id.clone(),
                        String::new(),
                        true,
                        target.fps,
                        target
                            .duration_frames
                            .max(clip.source_out_frame)
                            .max(clip.duration_frames())
                            .max(2),
                        0.0_f64,
                    )
                } else {
                    let matched_asset = asset_by_id
                        .get(clip.media_id.as_str())
                        .copied()
                        .or_else(|| {
                            asset_by_path
                                .get(&path_key(&clip.media_path, &clip.name))
                                .copied()
                        });
                    let effective_path = if !clip.media_path.is_empty() {
                        clip.media_path.clone()
                    } else {
                        matched_asset
                            .map(|a| a.path.clone())
                            .unwrap_or_default()
                    };
                    let pkey = path_key(&effective_path, &clip.name);
                    let video_backed = video_clip_paths.contains(&pkey)
                        || matched_asset.is_some_and(|a| a.media_kind == MediaKind::Video);
                    let mref = ensure_media_pool_item(
                        &pkey,
                        clip,
                        matched_asset,
                        video_backed,
                        options.include_markers,
                        options.include_clip_colors,
                        project.source_format == NleFormat::PremierePro,
                        &mp_video_tpl,
                        &mp_still_tpl,
                        &mp_audio_tpls,
                        &mut media_pool_ids,
                        &mut media_pool_entries,
                        &mut lockable_blobs,
                    )?;
                    let dur = matched_asset
                        .map(|a| a.duration_frames)
                        .unwrap_or(0)
                        .max(clip.source_out_frame)
                        .max(clip.duration_frames())
                        .max(2);
                    let afps = matched_asset
                        .map(|a| a.frame_rate.as_f64())
                        .filter(|&f| f > 0.0)
                        .unwrap_or_else(|| clip.source_fps.as_f64().max(1.0));
                    let mstart = matched_asset
                        .filter(|a| a.source_tc_frame > 0)
                        .map(|a| a.source_tc_frame as f64 / afps)
                        .unwrap_or(0.0);
                    (
                        mref,
                        effective_path,
                        video_backed,
                        clip.source_fps.as_f64(),
                        dur,
                        mstart,
                    )
                };

                let chosen_tpl = if is_video_backed {
                    &ti_audio_tpl
                } else {
                    &ti_audio_wav_tpl
                };
                let clip_db_id = audio_clip_db_ids[t_idx][c_idx].clone();
                let mut node = replace_root_db_id(chosen_tpl, &clip_db_id);
                let abs_start = tc_offset + clip.start_frame.max(0);
                let has_subframe_ticks = clip.start_ticks.is_some_and(|t| t >= 0)
                    || clip.end_ticks.is_some_and(|t| t > 0);
                let (start_str, dur_str) = if has_subframe_ticks {
                    let eff_start_ticks = clip
                        .start_ticks
                        .filter(|&t| t >= 0)
                        .unwrap_or_else(|| seq.frame_rate.frames_to_adobe_ticks(clip.start_frame.max(0)));
                    let eff_end_ticks = clip
                        .end_ticks
                        .filter(|&t| t > eff_start_ticks)
                        .unwrap_or_else(|| {
                            seq.frame_rate
                                .frames_to_adobe_ticks(clip.end_frame.max(clip.start_frame.max(0).saturating_add(1)))
                                .max(eff_start_ticks.saturating_add(1))
                        });
                    let exact_start = tc_offset as f64
                        + (eff_start_ticks as f64 * seq_fps) / ADOBE_TICKS_PER_SECOND as f64;
                    let exact_dur = ((eff_end_ticks - eff_start_ticks) as f64 * seq_fps)
                        / ADOBE_TICKS_PER_SECOND as f64;
                    (
                        format_resolve_subframe_val(exact_start),
                        format_resolve_subframe_val(exact_dur.max(1e-4)),
                    )
                } else {
                    (
                        abs_start.to_string(),
                        clip.duration_frames().max(1).to_string(),
                    )
                };
                node = set_child_text(&node, "Name", &xml_escape(&clip.name));
                node = set_child_text(&node, "Start", &start_str);
                node = set_child_text(&node, "Duration", &dur_str);
                let is_multicam_inner = seq.kind == SequenceKind::MulticamClip;
                let is_multicam_ref = container_target.is_some_and(|t| t.is_multicam);
                let mc_has_split_channels = is_multicam_ref
                    && clip.link_group_id.as_ref().is_some_and(|lg| {
                        mc_audio_group_counts
                            .get(&(lg.clone(), clip.media_id.clone()))
                            .copied()
                            .unwrap_or(0)
                            > 1
                    });
                let pkey_audio = path_key(&clip.media_path, &clip.name);
                let matched_audio_asset = asset_by_id
                    .get(clip.media_id.as_str())
                    .copied()
                    .or_else(|| asset_by_path.get(&pkey_audio).copied());
                let audio_full_path = matched_audio_asset
                    .map(|a| a.path.as_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or(clip.media_path.as_str());
                let audio_full_path_norm = audio_full_path.replace('\\', "/");
                let audio_file_name = Path::new(&audio_full_path_norm)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or(&clip.name);
                let probed_audio = nle_core::probe_local_audio_layout(audio_full_path);
                let physical_streams = resolve_physical_audio_streams(
                    audio_file_name,
                    matched_audio_asset.map(|a| a.audio_channels).unwrap_or(2),
                    matched_audio_asset
                        .map(|a| a.audio_stream_channels.as_slice())
                        .unwrap_or(&[]),
                    probed_audio
                        .as_ref()
                        .map(|p| p.stream_channels.as_slice())
                        .unwrap_or(&[]),
                );
                let is_51_track = !is_multicam_inner && track.audio_channels == 6;
                let is_stereo_track =
                    !is_multicam_inner && matches!(track.audio_channels, 0 | 2);
                let is_adaptive_track =
                    !is_multicam_inner && track.audio_channels > 2 && !is_51_track;
                let is_discrete_multi_mono =
                    physical_streams.len() > 1 && physical_streams.iter().all(|&c| c == 1);
                let vat_hex = if is_multicam_inner {
                    let ch = track.audio_channels.max(1);
                    adaptive_channel_mapping(ch, is_discrete_multi_mono)
                } else if is_multicam_ref
                    && (track.audio_channels == 1 || clip.audio_channel > 1 || mc_has_split_channels)
                {
                    mono_channel_mapping(clip.audio_channel.max(1))
                } else if !is_multicam_ref && !clip.audio_source_channels.is_empty() {
                    let norm_ch = normalize_clip_source_channels(
                        &clip.audio_source_channels,
                        &physical_streams,
                    );
                    explicit_channel_mapping(&norm_ch)
                } else if is_51_track {
                    let stream_1based = matched_audio_asset
                        .and_then(|a| {
                            a.audio_track_mappings
                                .iter()
                                .find(|m| m.enabled && m.channels == 6)
                                .and_then(|m| m.source_channels.first().map(|&(st, _)| st))
                        })
                        .unwrap_or(1);
                    surround_51_channel_mapping(stream_1based)
                } else if is_adaptive_track {
                    adaptive_channel_mapping(track.audio_channels.min(32), is_discrete_multi_mono)
                } else if is_stereo_track {
                    let total_src_ch: u32 = physical_streams.iter().sum();
                    if total_src_ch == 1 {
                        // A mono source asset placed on a Stereo track must use Mono VirtualAudioTrackBA
                        // so Resolve plays it centered in both L+R instead of Left-only.
                        mono_channel_mapping(1)
                    } else if physical_streams.len() > 1 {
                        let ch_l = clip.audio_channel.max(1);
                        let norm_ch = normalize_clip_source_channels(
                            &[(1, ch_l), (1, ch_l + 1)],
                            &physical_streams,
                        );
                        explicit_channel_mapping(&norm_ch)
                    } else {
                        stereo_channel_mapping(clip.audio_channel.max(1))
                    }
                } else if is_discrete_multi_mono {
                    mono_stream_channel_mapping(clip.audio_channel.max(1))
                } else if physical_streams.len() > 1 {
                    let norm_ch = normalize_clip_source_channels(
                        &[(1, clip.audio_channel.max(1))],
                        &physical_streams,
                    );
                    explicit_channel_mapping(&norm_ch)
                } else {
                    mono_channel_mapping(clip.audio_channel.max(1))
                };
                node = set_child_text(&node, "VirtualAudioTrackBA", &vat_hex);

                let signed_speed = if clip.reversed && clip.speed_percent > 0.0 {
                    -clip.speed_percent
                } else {
                    clip.speed_percent
                };
                let is_freeze = signed_speed.is_finite() && signed_speed.abs() < 1e-6;
                let ramp_timemap = if clip.speed_keyframes.len() > 2 {
                    build_speed_ramp_timemap(&clip.speed_keyframes)
                } else {
                    None
                };
                let is_reversed = clip.reversed || (signed_speed.is_finite() && signed_speed < 0.0);
                let source_in = if is_freeze || ramp_timemap.is_some() {
                    "0".to_string()
                } else {
                    retimed_source_in_with_ticks(
                        clip.source_in_frame,
                        clip.source_out_frame,
                        clip.source_in_ticks,
                        clip.source_out_ticks,
                        asset_dur,
                        src_fps,
                        seq_fps,
                        signed_speed,
                        is_reversed,
                    )
                };
                node = set_child_text(&node, "In", &source_in);
                node = set_child_text(&node, "MediaRef", &media_ref_id);
                node = set_child_text(&node, "MediaFilePath", &xml_escape(&effective_media_path));
                if media_start_sec > 0.0 {
                    node = set_child_text(
                        &node,
                        "MediaStartTime",
                        format!("{:.6}", media_start_sec)
                            .trim_end_matches('0')
                            .trim_end_matches('.'),
                    );
                } else {
                    node = set_child_text(&node, "MediaStartTime", "0");
                }
                if container_target.is_some() {
                    node = set_child_text(&node, "IsForceConformed", "true");
                }
                let mut fps_bytes = Vec::with_capacity(16);
                fps_bytes.extend_from_slice(&src_fps.to_le_bytes());
                fps_bytes.extend_from_slice(&[0u8; 8]);
                node = set_child_text(&node, "MediaFrameRate", &hex_encode(&fps_bytes));

                let timemap = if let Some(ramp) = ramp_timemap {
                    ramp
                } else if is_freeze {
                    let hold_sec = clip
                        .source_in_ticks
                        .filter(|&t| t >= 0)
                        .map(|t| t as f64 / ADOBE_TICKS_PER_SECOND as f64)
                        .unwrap_or_else(|| clip.source_in_frame.max(0) as f64 / src_fps.max(1.0));
                    build_freeze_timemap(hold_sec)
                } else {
                    build_media_timemap(asset_dur, src_fps, signed_speed, true)
                };
                node = set_child_text(&node, "MediaTimemapBA", &timemap);
                let resolve_in_frame = source_in
                    .split('|')
                    .next()
                    .and_then(|s| s.trim().parse::<i64>().ok())
                    .unwrap_or(clip.source_in_frame.max(0));
                let audio_fx_hex = build_audio_effects_payload(clip, resolve_in_frame, seq_fps);
                node = set_child_text(
                    &node,
                    "EffectFiltersBA",
                    audio_fx_hex.as_deref().unwrap_or(""),
                );

                let sibling_ids: Vec<String> = clip
                    .link_group_id
                    .as_deref()
                    .and_then(|lg| link_groups.get(lg))
                    .map(|g| g.iter().filter(|id| **id != clip_db_id).cloned().collect())
                    .unwrap_or_default();
                let effective_audio_angle = clip.active_angle.as_deref().or_else(|| {
                    container_target
                        .filter(|t| t.is_multicam)
                        .and_then(|t| t.default_audio_angle.as_deref())
                });
                if let Some(fb_hex) = build_clip_fields_blob(&sibling_ids, effective_audio_angle) {
                    node = set_child_text(&node, "FieldsBlob", &fb_hex);
                } else {
                    node = set_child_text(&node, "FieldsBlob", "");
                }
                if !sibling_ids.is_empty() {
                    node = set_child_text(&node, "LinkedItemSync", "744");
                } else {
                    node = set_child_text(&node, "LinkedItemSync", "");
                }

                if !clip.enabled {
                    let base_flags: u32 = extract_tag_inner(&node, "Flags")
                        .and_then(|s| s.trim().parse().ok())
                        .unwrap_or(0);
                    node = set_child_text(&node, "Flags", &(base_flags | 2).to_string());
                }

                let resolve_color = if options.include_clip_colors {
                    clip.label_preset_index
                        .and_then(premiere_label_to_resolve_color)
                } else {
                    None
                };
                let clip_markers: &[nle_core::Marker] = if options.include_markers {
                    &clip.markers
                } else {
                    &[]
                };
                if let Some(blob) =
                    clip_item_lockable_blob_xml(&clip_db_id, clip_markers, resolve_color)
                {
                    lockable_blobs.push(blob);
                    total_markers += clip_markers.len();
                }

                timed_items.push((abs_start, 0, format!("<Element>{node}</Element>")));
                total_audio_clips += 1;
            }

            for tr in &track.transitions {
                if let Some((tr_xml, approximated)) =
                    build_resolve_transition_xml(tr, &track.clips, tc_offset, true)
                {
                    if approximated {
                        messages.push(ConversionMessage {
                            severity: Severity::Warning,
                            code: "TRANSITION_APPROX".into(),
                            sequence: Some(seq.name.clone()),
                            clip: None,
                            message: format!(
                                "Audio transition '{}' has no direct Resolve match; approximated as Cross Fade +3DB.",
                                tr.name
                            ),
                        });
                    }
                    let abs_start = tc_offset + tr.start_frame.max(0);
                    timed_items.push((abs_start, 1, format!("<Element>{tr_xml}</Element>")));
                }
            }
            timed_items.sort_by_key(|(s, ord, _)| (*s, *ord));
            let items_xml: String = timed_items.into_iter().map(|(_, _, x)| x).collect();

            let is_multicam_seq = seq.kind == SequenceKind::MulticamClip;
            let track_xml = build_track_xml(&atrack_tpl, track, &items_xml, true, is_multicam_seq);
            audio_tracks_xml.push_str("<Element>");
            audio_tracks_xml.push_str(&track_xml);
            audio_tracks_xml.push_str("</Element>");
        }

        // Build subtitle tracks XML (<SubtitleTrackVec>)
        let mut subtitle_tracks_xml = String::new();
        for sub_track in &seq.subtitle_tracks {
            let sub_xml = build_subtitle_track_xml(
                sub_track,
                &new_seq_db_id,
                tc_offset,
                seq.width,
                seq.height,
                seq_fps,
            );
            subtitle_tracks_xml.push_str("<Element>");
            subtitle_tracks_xml.push_str(&sub_xml);
            subtitle_tracks_xml.push_str("</Element>");
        }

        // Assemble SeqContainer/<new_container_id>.xml
        let mut seq_container_xml = orig_seq_xml.replacen(&orig_container_id, &new_container_id, 1);
        seq_container_xml = set_tag_inner(&seq_container_xml, "VideoTrackVec", &video_tracks_xml);
        seq_container_xml = set_tag_inner(&seq_container_xml, "AudioTrackVec", &audio_tracks_xml);
        if !subtitle_tracks_xml.is_empty() {
            seq_container_xml = replace_or_insert_block(
                &seq_container_xml,
                "SubtitleTrackVec",
                &format!("<SubtitleTrackVec>{subtitle_tracks_xml}</SubtitleTrackVec>"),
                "</Sm2SequenceContainer>",
            );
        }
        seq_container_xml = seq_container_xml.replace(&orig_sequence_ref, &new_seq_db_id);
        members.insert(
            format!("SeqContainer/{new_container_id}.xml"),
            seq_container_xml.into_bytes(),
        );

        // Assemble MediaPool container:
        // - SequenceKind::CompoundClip -> <Sm2MpCompoundClip> (SequenceType=1)
        // - SequenceKind::MulticamClip -> <Sm2MpMulticamClip> (SequenceType=2)
        // - SequenceKind::Timeline     -> <Sm2MpTimelineClip> (added to TimelineHandles)
        let tl_block = if matches!(
            seq.kind,
            SequenceKind::CompoundClip | SequenceKind::MulticamClip
        ) {
            let tag = if seq.kind == SequenceKind::CompoundClip {
                "Sm2MpCompoundClip"
            } else {
                "Sm2MpMulticamClip"
            };
            let seq_type_code: i32 = if seq.kind == SequenceKind::CompoundClip {
                1
            } else {
                2
            };
            let escaped_seq_name = xml_escape(&seq.name);
            let mut fr_hex_bytes = Vec::with_capacity(16);
            fr_hex_bytes.extend_from_slice(&seq_fps.to_le_bytes());
            let supports_df = seq.frame_rate.is_ntsc() && matches!(seq.frame_rate.timebase(), 30 | 60);
            let df_u64: u64 = if supports_df && seq.drop_frame().unwrap_or(true) {
                1
            } else {
                0
            };
            fr_hex_bytes.extend_from_slice(&df_u64.to_be_bytes());
            let fr_hex = hex_encode(&fr_hex_bytes);

            let mut res_bytes = Vec::with_capacity(16);
            res_bytes.extend_from_slice(&(seq.width as u64).to_be_bytes());
            res_bytes.extend_from_slice(&(seq.height as u64).to_be_bytes());
            let res_hex = hex_encode(&res_bytes);

            let start_sec = tc_offset as f64 / seq_fps.max(1.0);
            let dur_sec = seq.computed_duration_frames().max(0) as f64 / seq_fps.max(1.0);
            let mut ext_bytes = Vec::with_capacity(16);
            ext_bytes.extend_from_slice(&start_sec.to_le_bytes());
            ext_bytes.extend_from_slice(&dur_sec.to_le_bytes());
            let ext_hex = hex_encode(&ext_bytes);

            let seq_blob_entries = vec![
                (
                    "SequenceType".into(),
                    2u32,
                    seq_type_code.to_be_bytes().to_vec(),
                ),
                ("SeqRef".into(), 10u32, encode_utf16be(&new_container_id)),
                ("IsRenderCacheBAVersioned".into(), 1u32, vec![1u8]),
            ];
            let seq_blob_hex = hex_encode(&encode_keyed_fields(&seq_blob_entries));

            let vm_entries = vec![
                (
                    "UniqueId".into(),
                    10u32,
                    encode_utf16be(&Uuid::new_v4().to_string()),
                ),
                ("DbType".into(), 10u32, encode_utf16be("BtVideoMetadata")),
            ];
            let vm_hex = hex_encode(&encode_keyed_fields(&vm_entries));
            let ptzr_id = Uuid::new_v4().to_string();
            let num_audio_ch = if seq.kind == SequenceKind::MulticamClip {
                effective_audio_tracks
                    .iter()
                    .map(|t| t.audio_channels)
                    .max()
                    .unwrap_or(2)
                    .clamp(2, 16)
            } else {
                (effective_audio_tracks.len().max(2) as u32).min(16)
            };

            format!(
                "<{tag} DbId=\"{new_timeline_clip_id}\">\
                 <FieldsBlob/>\
                 <Name>{escaped_seq_name}</Name>\
                 <MpFolder>{template_master_folder_id}</MpFolder>\
                 <UniqueMediaPoolItemId>{new_unique_mp_id}</UniqueMediaPoolItemId>\
                 <MarkIn/><MarkInVideo/><MarkInAudio/><MarkOut/><MarkOutVideo/><MarkOutAudio/>\
                 <CurPlayheadPosition/><PinsBA/><VirtualAudioTracksBA/><MatteVec/>\
                 <AudioSource>AUDIO_SOURCE_EMBEDDED</AudioSource>\
                 <PTZRPreset><SmPTZRPreset DbId=\"{ptzr_id}\"><FieldsBlob/><Name/><ID>100</ID><IsCustom>true</IsCustom><Producer>Producer@Resolve</Producer><Presets>7b7d</Presets></SmPTZRPreset></PTZRPreset>\
                 <PTZRPresetType>0</PTZRPresetType>\
                 <SlateTC>-68719476737</SlateTC>\
                 <Sequence>\
                  <Sm2Sequence DbId=\"{new_seq_db_id}\">\
                   <FieldsBlob>{seq_blob_hex}</FieldsBlob>\
                   <UniqueSequenceId>{new_unique_seq_id}</UniqueSequenceId>\
                   <MediaExtents>{ext_hex}</MediaExtents>\
                   <FrameRate>{fr_hex}</FrameRate>\
                   <Resolution>{res_hex}</Resolution>\
                   <VideoTrackVec/><AudioTrackVec/>\
                   <Parent>{new_timeline_clip_id}</Parent>\
                   <LastChangedTime>0</LastChangedTime>\
                   <RenderCacheBA>00000024789c6366606420040000b20005</RenderCacheBA>\
                   <AuxRenderCacheBA>00000024789c6366606420040000b20005</AuxRenderCacheBA>\
                   <UIElementsState/>\
                   <NumOutputAudioChannels>{num_audio_ch}</NumOutputAudioChannels>\
                   <OutputAudioGain>0</OutputAudioGain>\
                   <PinsBA/><ImportExportMetadataBA/><LockSysId/><DbSavedTime>0</DbSavedTime>\
                  </Sm2Sequence>\
                 </Sequence>\
                 <VideoMetadata>{vm_hex}</VideoMetadata>\
                 <MediaMetadata/>\
                </{tag}>"
            )
        } else {
            let mut tl_block = mp_timeline_template.clone();
            tl_block = replace_attr_first(
                &tl_block,
                "Sm2MpTimelineClip",
                "DbId",
                &new_timeline_clip_id,
            );
            tl_block = set_child_text(&tl_block, "UniqueMediaPoolItemId", &new_unique_mp_id);
            tl_block = replace_attr_first(&tl_block, "Sm2Timeline", "DbId", &new_timeline_id);
            tl_block = set_child_text(&tl_block, "MpTimelineClip", &new_timeline_clip_id);
            tl_block = replace_attr_first(&tl_block, "Sm2Sequence", "DbId", &new_seq_db_id);
            tl_block = set_child_text(&tl_block, "UniqueSequenceId", &new_unique_seq_id);
            tl_block = set_child_text(&tl_block, "Parent", &new_timeline_id);

            // Update sequence names
            let escaped_seq_name = xml_escape(&seq.name);
            tl_block =
                replace_first_child_in_tag(&tl_block, "Sm2Timeline", "Name", &escaped_seq_name);
            tl_block = replace_first_child_in_tag(
                &tl_block,
                "Sm2MpTimelineClip",
                "Name",
                &escaped_seq_name,
            );

            // Update UTF-16BE hex container UUID inside Sm2Sequence FieldsBlob / SequenceContainer ref
            let old_hex = hex_encode(&encode_utf16be(&orig_container_id));
            let new_hex = hex_encode(&encode_utf16be(&new_container_id));
            tl_block = tl_block.replace(&old_hex, &new_hex);
            // Update UTF-16BE hex MediaRef UUID inside Sm2MpTimelineClip FieldsBlob
            if !orig_mp_tl_clip_id.is_empty() {
                let old_mp_hex = hex_encode(&encode_utf16be(&orig_mp_tl_clip_id));
                let new_mp_hex = hex_encode(&encode_utf16be(&new_timeline_clip_id));
                tl_block = tl_block.replace(&old_mp_hex, &new_mp_hex);
            }
            // Start playhead cleanly at the timeline start timecode instead of template's stale frame
            tl_block = set_child_text(&tl_block, "CurPlayheadPosition", &tc_offset.to_string());

            // Update FrameRate, Resolution, MediaExtents, Marks
            let mut fr_hex_bytes = Vec::with_capacity(16);
            fr_hex_bytes.extend_from_slice(&seq_fps.to_le_bytes());
            let supports_df = seq.frame_rate.is_ntsc() && matches!(seq.frame_rate.timebase(), 30 | 60);
            let df_u64: u64 = if supports_df && seq.drop_frame().unwrap_or(true) {
                1
            } else {
                0
            };
            fr_hex_bytes.extend_from_slice(&df_u64.to_be_bytes());
            tl_block = set_child_text(&tl_block, "FrameRate", &hex_encode(&fr_hex_bytes));

            let mut res_bytes = Vec::with_capacity(16);
            res_bytes.extend_from_slice(&(seq.width as u64).to_be_bytes());
            res_bytes.extend_from_slice(&(seq.height as u64).to_be_bytes());
            tl_block = set_child_text(&tl_block, "Resolution", &hex_encode(&res_bytes));

            let start_sec = tc_offset as f64 / seq_fps.max(1.0);
            let dur_sec = seq.computed_duration_frames().max(0) as f64 / seq_fps.max(1.0);
            let mut ext_bytes = Vec::with_capacity(16);
            ext_bytes.extend_from_slice(&start_sec.to_le_bytes());
            ext_bytes.extend_from_slice(&dur_sec.to_le_bytes());
            tl_block = set_child_text(&tl_block, "MediaExtents", &hex_encode(&ext_bytes));

            let mark_in_str = seq
                .mark_in
                .map(|v| (tc_offset + v.max(0)).to_string())
                .unwrap_or_default();
            let mark_out_str = seq
                .mark_out
                .map(|v| (tc_offset + v - 1).max(0).to_string())
                .unwrap_or_default();
            for kind in ["Audio", "Video"] {
                tl_block = set_child_text(&tl_block, &format!("MarkIn{kind}"), &mark_in_str);
                tl_block = set_child_text(&tl_block, &format!("MarkOut{kind}"), &mark_out_str);
            }

            // Rebuild Fairlight audio model and inject custom SequenceSetup (when timeline res/fps/DF/interlaced differs or needs explicit flags)
            let seq_interlaced = seq.is_interlaced();
            let seq_df = seq.drop_frame();
            let needs_custom_setup = seq.width != default_w
                || seq.height != default_h
                || seq.frame_rate != default_fps
                || seq_df != default_df
                || seq_interlaced != default_interlaced
                || seq_interlaced
                || (supports_df && seq_df.is_some());
            if (!seq.audio_tracks.is_empty() || !seq.audio_buses.is_empty() || needs_custom_setup)
                && let Some((blob_start, blob_end)) =
                    find_first_hex_fields_blob_after_tag(&tl_block, "Sm2Sequence")
            {
                let mut blob_bytes = hex_decode(&tl_block[blob_start..blob_end])?;
                    if !seq.audio_tracks.is_empty() || !seq.audio_buses.is_empty() {
                        // Order buses so main/root bus is index 0, followed by submixes
                        let mut ordered_buses: Vec<&nle_core::AudioBus> = Vec::new();
                        for b in &seq.audio_buses {
                            if b.is_main || b.parent_bus_id.is_none() {
                                ordered_buses.push(b);
                            }
                        }
                        for b in &seq.audio_buses {
                            if !(b.is_main || b.parent_bus_id.is_none()) {
                                ordered_buses.push(b);
                            }
                        }
                        let mut bus_idx_by_id: HashMap<&str, usize> = HashMap::new();
                        for (i, b) in ordered_buses.iter().enumerate() {
                            bus_idx_by_id.insert(b.id.as_str(), i);
                        }
                        let bus_specs: Vec<FairlightBusSpec> = ordered_buses
                            .iter()
                            .enumerate()
                            .map(|(i, b)| {
                                let parent_idx = b
                                    .parent_bus_id
                                    .as_deref()
                                    .and_then(|pid| bus_idx_by_id.get(pid).copied())
                                    .filter(|&p| p != i)
                                    .or(if i > 0 && !b.is_main { Some(0) } else { None });
                                FairlightBusSpec {
                                    name: b.name.clone(),
                                    channels: if b.channels == 0 { 2 } else { b.channels },
                                    is_main: b.is_main || parent_idx.is_none(),
                                    parent_bus_index: parent_idx,
                                }
                            })
                            .collect();

                        let specs: Vec<FairlightTrackSpec> = seq
                            .audio_tracks
                            .iter()
                            .map(|t| {
                                let bus_index = t
                                    .output_bus_id
                                    .as_deref()
                                    .and_then(|bid| bus_idx_by_id.get(bid).copied())
                                    .unwrap_or(0);
                                let extra_bus_indices: Vec<usize> = t
                                    .extra_output_bus_ids
                                    .iter()
                                    .filter_map(|bid| bus_idx_by_id.get(bid.as_str()).copied())
                                    .collect();
                                let send_bus_indices: Vec<usize> = t
                                    .send_bus_ids
                                    .iter()
                                    .filter_map(|bid| bus_idx_by_id.get(bid.as_str()).copied())
                                    .collect();
                                FairlightTrackSpec {
                                    channels: if t.audio_channels == 0 {
                                        2
                                    } else {
                                        t.audio_channels
                                    },
                                    name: t.name.clone(),
                                    enabled: t.enabled && !t.muted,
                                    locked: t.locked,
                                    bus_index,
                                    extra_bus_indices,
                                    send_bus_indices,
                                }
                            })
                            .collect();
                        match rebuild_fairlight_track_model(&blob_bytes, &specs, &bus_specs) {
                            Ok(rebuilt) => blob_bytes = rebuilt,
                            Err(err) => {
                                messages.push(ConversionMessage {
                                    severity: Severity::Warning,
                                    code: "FAIRLIGHT_MODEL".into(),
                                    sequence: Some(seq.name.clone()),
                                    clip: None,
                                    message: format!(
                                        "Could not rebuild Fairlight strip model: {err}"
                                    ),
                                });
                            }
                        }
                    }
                    if needs_custom_setup && let Ok(mut kfields) = decode_keyed_fields(&blob_bytes)
                    {
                        kfields.retain(|(k, _, _)| k != "SequenceSetup");
                        let setup_blob = build_sequence_setup_blob(
                            seq.width,
                            seq.height,
                            seq.frame_rate,
                            seq_df,
                            seq_interlaced,
                        );
                        let insert_pos = usize::from(!kfields.is_empty());
                        kfields.insert(insert_pos, ("SequenceSetup".into(), 12, setup_blob));
                        blob_bytes = encode_keyed_fields(&kfields);
                    }
                let encoded = hex_encode(&blob_bytes);
                let mut updated =
                    String::with_capacity(tl_block.len() - (blob_end - blob_start) + encoded.len());
                updated.push_str(&tl_block[..blob_start]);
                updated.push_str(&encoded);
                updated.push_str(&tl_block[blob_end..]);
                tl_block = updated;
            }

            timeline_handles.push(new_timeline_id);
            timeline_handle_seq_ids.push(seq.id.clone());
            tl_block
        };

        // Sequence markers
        if options.include_markers && !seq.markers.is_empty() {
            lockable_blobs.push(sequence_lockable_blob_xml(&new_seq_db_id, &seq.markers));
            total_markers += seq.markers.len();
        }

        timeline_clip_blocks.push((
            seq.id.clone(),
            format!("   <Element>\n{tl_block}\n   </Element>"),
        ));
    }

    // Optionally include unplaced project bin media items (preserving their file & custom metadata)
    if options.include_unused_media {
        for asset in &project.media_assets {
            if asset.path.is_empty() && asset.name.is_empty() {
                continue;
            }
            let pkey = path_key(&asset.path, &asset.name);
            if media_pool_ids.contains_key(&pkey) {
                continue;
            }
            let is_video = asset.media_kind != MediaKind::Audio;
            ensure_media_pool_asset(
                &pkey,
                asset,
                is_video,
                options.include_markers,
                options.include_clip_colors,
                project.source_format == NleFormat::PremierePro,
                &mp_video_tpl,
                &mp_still_tpl,
                &mp_audio_tpls,
                &mut media_pool_ids,
                &mut media_pool_entries,
                &mut lockable_blobs,
            )?;
        }
    }

    // Build Master MpFolder.xml + optional nested bins
    let mut bins_created = 0usize;
    let mut base_pool = strip_mp_clip_elements(&orig_pool_xml);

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

        for (pkey, block) in &media_pool_entries {
            if let Some(bin_id) = media_to_bin.get(pkey) {
                let target_folder_id = &folder_db_ids[bin_id.as_str()];
                let moved = set_child_text(block, "MpFolder", target_folder_id);
                bin_items.get_mut(bin_id.as_str()).unwrap().push(moved);
            } else {
                master_items.push(block.clone());
            }
        }
        for (seq_id, block) in &timeline_clip_blocks {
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
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!--DbAppVer=\"21.0.2.0004\" DbPrjVer=\"17\"-->\n<Sm2MpFolder DbId=\"{folder_id}\"><FieldsBlob>{this_blob}</FieldsBlob><Name>{}</Name><MpFolder>{parent_folder_id}</MpFolder><UniqueMediaPoolItemId>{}</UniqueMediaPoolItemId><MediaVec>{moved_xml}</MediaVec><MediaPool>{media_pool_id}</MediaPool><Folded>true</Folded><ColorTag>{color_tag}</ColorTag><LockSysId/><DbSavedTime>0</DbSavedTime></Sm2MpFolder>\n",
                xml_escape(&b.name),
                Uuid::new_v4(),
            );
            members.insert(format!("{fpath}/MpFolder.xml"), bin_xml.into_bytes());
            bins_created += 1;
        }
    } else {
        for (_, block) in &media_pool_entries {
            master_items.push(block.clone());
        }
        for (_, block) in &timeline_clip_blocks {
            master_items.push(block.clone());
        }
    }

    let final_pool = set_tag_inner(
        &base_pool,
        "MediaVec",
        &format!("\n{}\n", master_items.join("\n")),
    );
    members.insert(pool_key, final_pool.into_bytes());

    // Configure project.xml (color science, SetupBA resolution/fps, TimelineHandleVec, lockable blobs, ProjectName)
    configure_project_color_blob(&mut members, &project.color_config)?;
    let project_xml_bytes = members
        .get("project.xml")
        .cloned()
        .ok_or_else(|| NleError::InvalidFormat("Template DRP missing project.xml".into()))?;
    let mut project_xml =
        String::from_utf8(project_xml_bytes).map_err(|e| NleError::InvalidFormat(e.to_string()))?;

    let handles_inner: String = timeline_handles
        .iter()
        .map(|h| format!("<Element>{h}</Element>"))
        .collect();
    project_xml = set_tag_inner(&project_xml, "TimelineHandleVec", &handles_inner);

    // Select active timeline on open (matching Premiere's active/open sequence when available)
    let active_timeline_idx: i64 = if timeline_handles.is_empty() {
        -1
    } else {
        project
            .active_sequence_id()
            .and_then(|aid| timeline_handle_seq_ids.iter().position(|id| id == aid))
            .or_else(|| {
                open_seq_ids
                    .iter()
                    .find_map(|oid| timeline_handle_seq_ids.iter().position(|id| id == oid))
            })
            .unwrap_or(0) as i64
    };
    project_xml = set_child_text(
        &project_xml,
        "CurrentTimelineIndex",
        &active_timeline_idx.to_string(),
    );
    project_xml = replace_attr_first(
        &project_xml,
        "SM_Project",
        "DbId",
        &Uuid::new_v4().to_string(),
    );

    project_xml = append_lockable_blobs(&project_xml, &lockable_blobs)?;

    project_xml = patch_project_setup_defaults(
        &project_xml,
        default_w,
        default_h,
        default_fps_code,
        default_fps.as_f64(),
        &project.color_config,
    )?;

    let out_name = options
        .project_name
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&project.name);
    let escaped_proj_name = xml_escape(out_name);
    project_xml = project_xml.replace(
        "_mcp_pr2resolve_codec_template_20260915",
        &escaped_proj_name,
    );
    project_xml = set_child_text(&project_xml, "ProjectName", &escaped_proj_name);
    members.insert("project.xml".into(), project_xml.into_bytes());

    // Write final .drp ZIP archive
    nle_core::atomic_write_with(output_path, |file| -> NleResult<()> {
        let buf = BufWriter::new(file);
        let mut zip = ZipWriter::new(buf);
        let zip_opts =
            SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        for (name, data) in &members {
            zip.start_file(name, zip_opts)
                .map_err(|e| NleError::Archive(e.to_string()))?;
            zip.write_all(data)?;
        }
        let mut buf = zip
            .finish()
            .map_err(|e| NleError::Archive(e.to_string()))?;
        buf.flush()?;
        Ok(())
    })?;

    Ok(ConversionReport {
        output_path: output_path.to_string_lossy().into_owned(),
        source_format: project.source_format,
        target_format: NleFormat::DaVinciResolve,
        sequences_converted: selected_sequences.len(),
        video_clips_converted: total_video_clips,
        audio_clips_converted: total_audio_clips,
        media_assets_linked: media_pool_entries.len(),
        bins_created,
        markers_written: total_markers,
        grades_attached: total_grades,
        effect_markers_injected: 0,
        messages,
    })
}

fn load_template_members() -> NleResult<BTreeMap<String, Vec<u8>>> {
    static TEMPLATE_CACHE: OnceLock<Result<BTreeMap<String, Vec<u8>>, String>> = OnceLock::new();
    let cached = TEMPLATE_CACHE.get_or_init(|| {
        let cursor = Cursor::new(RESOLVE_TEMPLATE_BYTES);
        let mut archive = ZipArchive::new(cursor).map_err(|e| e.to_string())?;
        let mut map = BTreeMap::new();
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
            let mut buf = Vec::with_capacity(entry.size() as usize);
            entry.read_to_end(&mut buf).map_err(|e| e.to_string())?;
            map.insert(entry.name().to_string(), buf);
        }
        Ok(map)
    });
    cached.clone().map_err(NleError::Archive)
}

struct AudioPoolTemplates<'a> {
    wav: &'a str,
    mp3: &'a str,
    flac: &'a str,
}

impl<'a> AudioPoolTemplates<'a> {
    fn select_for_path(&self, path: &str) -> &'a str {
        let ext = Path::new(&path.replace('\\', "/"))
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        match ext.as_str() {
            "mp3" => self.mp3,
            "flac" => self.flac,
            _ => self.wav,
        }
    }
}

/// Infer native DaVinci Resolve video & audio codec strings for `BtVideoInfo/Clip`, `BtAudioInfo/Clip`,
/// and `BtAudioInfo/TracksBA` (`CodecName`) so generated `MediaPoolItem`s never inherit misleading
/// placeholder `"avc1"` / `"AAC"` strings from the scaffold template when source media is ProRes,
/// HEVC, MXF, RAW, WAV, MP3, FLAC, etc.
fn infer_resolve_codecs(
    full_path: &str,
    file_name: &str,
    is_still: bool,
    is_standalone_audio: bool,
    explicit_video_codec: Option<&str>,
    explicit_audio_codec: Option<&str>,
) -> (Option<String>, Option<String>) {
    let ext = Path::new(&full_path.replace('\\', "/"))
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let lower_name = file_name.to_ascii_lowercase();

    let video_codec = if is_still || is_standalone_audio {
        None
    } else if let Some(vc) = explicit_video_codec
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(vc.to_string())
    } else {
        match ext.as_str() {
            "mp4" | "m4v" => {
                if lower_name.contains("hevc")
                    || lower_name.contains("h265")
                    || lower_name.contains("h.265")
                {
                    Some("hvc1".to_string())
                } else {
                    Some("avc1".to_string())
                }
            }
            "mov" => {
                if lower_name.contains("4444") {
                    Some("ap4h".to_string())
                } else if lower_name.contains("prores") && lower_name.contains("hq") {
                    Some("apch".to_string())
                } else if lower_name.contains("prores") && lower_name.contains("lt") {
                    Some("apcs".to_string())
                } else if lower_name.contains("prores") && lower_name.contains("proxy") {
                    Some("apco".to_string())
                } else if lower_name.contains("prores") {
                    Some("apcn".to_string())
                } else if lower_name.contains("hevc")
                    || lower_name.contains("h265")
                    || lower_name.contains("h.265")
                {
                    Some("hvc1".to_string())
                } else if lower_name.contains("dnxhr") || lower_name.contains("dnxhd") {
                    Some("AVdn".to_string())
                } else {
                    // Omit placeholder codec so Resolve probes the actual MOV codec on relink
                    None
                }
            }
            "r3d" => Some("RED".to_string()),
            "braw" => Some("BRAW".to_string()),
            "ari" | "arx" => Some("ARRI".to_string()),
            "crm" => Some("CRM".to_string()),
            "mxf" => sniff_mxf_video_codec(full_path).map(str::to_string),
            "ts" | "m2ts" | "mts" => Some("HDMV".to_string()),
            // MKV, AVI, WebM, etc.: avoid stamping misleading "avc1"
            _ => None,
        }
    };

    let audio_codec = if is_still {
        None
    } else if let Some(ac) = explicit_audio_codec
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(ac.to_string())
    } else {
        match ext.as_str() {
            "wav" | "bwf" | "aif" | "aiff" | "caf" | "mov" | "mxf" | "r3d" | "braw" | "ari"
            | "arx" | "crm" => Some("Linear PCM".to_string()),
            "mp3" => Some("MP3".to_string()),
            "flac" => Some("FLAC".to_string()),
            "mp4" | "m4v" | "m4a" | "aac" | "ts" | "m2ts" | "mts" => Some("AAC".to_string()),
            "opus" | "webm" => Some("Opus".to_string()),
            "ogg" => Some("Vorbis".to_string()),
            _ => None,
        }
    };

    (video_codec, audio_codec)
}

/// Resolve 21.2 `BtClip` protobuf field 18 selects Resolve's container demuxer:
/// - `16384` (`0x4000`): QuickTime / MP4 / MOV / M4A
/// - `16396` (`0x400C`): MXF
/// - `16398` (`0x400E`): MPEG-TS (`.ts` / `.m2ts` / `.mts`, e.g. MAM proxies)
/// - `32768` (`0x8000`): WAV / BWF / RF64
/// - `32776` (`0x8008`): MP3
/// - `32778` (`0x800A`): FLAC
///
/// Returns `None` for other extensions (such as `.png`/`.jpg` stills where the template holds
/// `8230` (`0x2026`)) so the template's native demuxer ID is preserved.
/// Omitting field 18 on proxy `FieldsBlob.f2` clips leaves Resolve with no demuxer so the clip
/// reports `Online Status = Proxy` yet renders "Media Offline" in the viewer.
fn resolve_container_demuxer_id(file_name: &str) -> Option<u64> {
    let ext = Path::new(file_name)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "wav" | "bwf" | "rf64" => Some(32768),
        "mp3" => Some(32776),
        "flac" => Some(32778),
        "mxf" => Some(16396),
        "ts" | "m2ts" | "mts" => Some(16398),
        "mp4" | "mov" | "m4v" | "m4a" | "aac" | "3gp" | "3g2" | "qt" => Some(16384),
        _ => None,
    }
}

/// Resolve the physical audio stream channel layout of a media item (e.g. `[1, 1, 1, 1]` for 4×
/// mono PCM `.mov`/`.mxf`, `[2]` for stereo `.mp4`, `[1]` for mono `.wav`).
///
/// Priority:
/// 1. Probed directly from the local container file on disk (`probe_local_audio_layout`)
/// 2. Explicit `MediaAsset.audio_stream_channels` parsed from the source NLE project (works offline)
/// 3. Legacy fallback (`N × 1` for `.mxf` when `ch > 1`, else `[ch]`)
fn resolve_physical_audio_streams(
    file_name: &str,
    audio_channels: u32,
    asset_stream_channels: &[u32],
    probed_stream_channels: &[u32],
) -> Vec<u32> {
    if !probed_stream_channels.is_empty() {
        return probed_stream_channels
            .iter()
            .map(|&c| c.clamp(1, 32))
            .collect();
    }
    if !asset_stream_channels.is_empty() {
        return asset_stream_channels
            .iter()
            .map(|&c| c.clamp(1, 32))
            .collect();
    }
    let ch = if audio_channels > 0 {
        audio_channels.clamp(1, 32)
    } else {
        2
    };
    if ch > 1 && file_name.to_ascii_lowercase().ends_with(".mxf") {
        vec![1; ch as usize]
    } else {
        vec![ch]
    }
}

/// Normalize `(stream_1based, chan_in_stream_1based)` pairs against a clip's actual physical stream
/// layout. If a flat channel reference `(1, ch)` exceeds stream 1's width (e.g. `(1, 3)` on a
/// `[1, 1, 1, 1]` 4× mono file), remaps it to the corresponding `(stream, ch_in_stream)` pair.
fn normalize_clip_source_channels(
    raw_channels: &[(u32, u32)],
    physical_streams: &[u32],
) -> Vec<(u32, u32)> {
    if physical_streams.is_empty() {
        return raw_channels.to_vec();
    }
    let flat_to_stream = |flat_1based: u32| -> (u32, u32) {
        let mut rem = flat_1based.max(1);
        for (idx, &w) in physical_streams.iter().enumerate() {
            let width = w.max(1);
            if rem <= width {
                return ((idx as u32) + 1, rem);
            }
            rem -= width;
        }
        let last_st = physical_streams.len() as u32;
        let last_ch = physical_streams.last().copied().unwrap_or(1).max(1);
        (last_st, last_ch)
    };

    raw_channels
        .iter()
        .map(|&(st, ch)| {
            let st1 = st.max(1);
            let ch1 = ch.max(1);
            if let Some(&stream_w) = physical_streams.get((st1 - 1) as usize) {
                if ch1 <= stream_w.max(1) {
                    (st1, ch1)
                } else if st1 == 1 {
                    flat_to_stream(ch1)
                } else {
                    (st1, stream_w.max(1))
                }
            } else {
                // Out-of-range stream index (e.g. proxy has fewer streams than HiRes): map via flat index
                flat_to_stream(st1.saturating_sub(1) + ch1)
            }
        })
        .collect()
}

/// Read up to 64 KiB from a regular local file (skipping FIFOs, device nodes, and UNC shares)
/// using a full read loop so partial/interrupted reads don't miss MXF header ULs.
fn read_mxf_header_64k(full_path: &str) -> Option<Vec<u8>> {
    use std::io::Read;
    if full_path.starts_with("\\\\") || full_path.starts_with("//") {
        return None;
    }
    if !nle_core::local_media_probe_allowed(Path::new(full_path)) {
        return None;
    }
    let meta = std::fs::metadata(full_path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let f = std::fs::File::open(full_path).ok()?;
    let mut buf = Vec::with_capacity(65_536.min(meta.len() as usize));
    f.take(65_536).read_to_end(&mut buf).ok()?;
    Some(buf)
}

/// Sniff the SMPTE 377M `PictureEssenceCoding` UL (Local Tag `0x3201`, 16-byte UL) from the first
/// 64 KiB of a local `.mxf` file so DaVinci Resolve receives the exact video codec FourCC (e.g.
/// `"avci"` for AVC-Intra / H.264 MXF, `"AVdn"` for DNxHD/DNxHR, `"xd5c"` for XDCAM MPEG-2).
fn sniff_mxf_video_codec(full_path: &str) -> Option<&'static str> {
    let hdr = read_mxf_header_64k(full_path)?;
    // SMPTE PictureEssenceCoding UL prefix: 06 0E 2B 34 04 01 01 <ver> 04 01 02 02 ...
    const UL_HEAD: &[u8] = &[0x06, 0x0E, 0x2B, 0x34, 0x04, 0x01, 0x01];
    const UL_MID: &[u8] = &[0x04, 0x01, 0x02, 0x02];
    let mut i = 0usize;
    while i + 16 <= hdr.len() {
        if &hdr[i..i + 7] == UL_HEAD && &hdr[i + 8..i + 12] == UL_MID {
            let b12 = hdr[i + 12];
            let b13 = hdr[i + 13];
            if b12 == 0x01 && b13 == 0x32 {
                return Some("avci");
            }
            if b12 == 0x71 {
                return Some("AVdn");
            }
            if b12 == 0x03 && b13 == 0x06 {
                return Some("apcn");
            }
            if b12 == 0x01 && matches!(b13, 0x01 | 0x02 | 0x04) {
                return Some("xd5c");
            }
        }
        i += 1;
    }
    None
}

/// Sniff SMPTE 377M Local Tag `0x320E` (`AspectRatio`, 8 bytes = `u32be num, u32be den`) from a
/// local `.mxf` header and derive pixel aspect ratio `(dar_num / dar_den) / (width / height)` when
/// non-square (e.g. 1440×1080 with 16:9 DAR -> PAR 4/3 = 1.333333...).
fn sniff_mxf_par(full_path: &str, width: u32, height: u32) -> Option<f64> {
    if width == 0 || height == 0 || !full_path.to_ascii_lowercase().ends_with(".mxf") {
        return None;
    }
    let hdr = read_mxf_header_64k(full_path)?;
    const TAG: &[u8] = &[0x32, 0x0E, 0x00, 0x08];
    let pos = hdr.windows(4).position(|w| w == TAG)?;
    if pos + 12 > hdr.len() {
        return None;
    }
    let num = u32::from_be_bytes(hdr[pos + 4..pos + 8].try_into().ok()?) as f64;
    let den = u32::from_be_bytes(hdr[pos + 8..pos + 12].try_into().ok()?) as f64;
    if num <= 0.0 || den <= 0.0 {
        return None;
    }
    let dar = num / den;
    let sar = (width as f64) / (height as f64);
    let par = dar / sar;
    if par.is_finite() && (0.25..=4.0).contains(&par) && (par - 1.0).abs() > 1e-3 {
        Some(par)
    } else {
        None
    }
}

#[allow(clippy::too_many_arguments)]
fn ensure_media_pool_item(
    pkey: &str,
    clip: &Clip,
    asset: Option<&nle_core::MediaAsset>,
    is_video: bool,
    include_markers: bool,
    include_clip_colors: bool,
    skip_default_premiere_labels: bool,
    mp_video_tpl: &str,
    mp_still_tpl: &str,
    mp_audio_tpls: &AudioPoolTemplates<'_>,
    media_pool_ids: &mut HashMap<String, String>,
    media_pool_entries: &mut Vec<(String, String)>,
    lockable_blobs: &mut Vec<String>,
) -> NleResult<String> {
    if let Some(existing_id) = media_pool_ids.get(pkey) {
        return Ok(existing_id.clone());
    }
    let item_id = Uuid::new_v4().to_string();
    media_pool_ids.insert(pkey.to_string(), item_id.clone());

    let full_path = if !clip.media_path.is_empty() {
        clip.media_path.clone()
    } else if let Some(p) = asset.map(|a| a.path.as_str()).filter(|p| !p.is_empty()) {
        p.to_string()
    } else {
        format!("/{}", clip.name)
    };
    let is_still = is_video && clip.media_kind == MediaKind::Image;
    let tpl = if is_video {
        if is_still { mp_still_tpl } else { mp_video_tpl }
    } else {
        mp_audio_tpls.select_for_path(&full_path)
    };

    let file_name = Path::new(&full_path.replace('\\', "/"))
        .file_name()
        .and_then(|s| s.to_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| clip.name.clone());
    let clip_display_name = asset
        .map(|a| a.name.as_str())
        .filter(|n| !n.trim().is_empty())
        .or_else(|| (!clip.name.trim().is_empty()).then_some(clip.name.as_str()));

    let duration = if is_still {
        1
    } else {
        asset
            .map(|a| a.duration_frames)
            .unwrap_or(0)
            .max(clip.source_out_frame)
            .max(clip.duration_frames())
            .max(1)
    };
    let fps = asset
        .map(|a| a.frame_rate.as_f64())
        .filter(|f| f.is_finite() && *f > 0.0)
        .or_else(|| {
            let f = clip.source_fps.as_f64();
            (f.is_finite() && f > 0.0).then_some(f)
        })
        .unwrap_or(25.0);
    let width = asset
        .map(|a| a.width)
        .filter(|&w| w > 0)
        .unwrap_or(clip.source_width);
    let height = asset
        .map(|a| a.height)
        .filter(|&h| h > 0)
        .unwrap_or(clip.source_height);
    let source_start = asset.map(|a| a.source_tc_frame).unwrap_or(0);
    let sample_rate = asset.map(|a| a.audio_sample_rate).unwrap_or(48_000);
    let audio_channels = asset.map(|a| a.audio_channels).unwrap_or(2);
    let (vcodec, acodec) = infer_resolve_codecs(
        &full_path,
        &file_name,
        is_still,
        !is_video,
        asset.and_then(|a| a.video_codec.as_deref()),
        asset.and_then(|a| a.audio_codec.as_deref()),
    );

    let mut node = replace_root_db_id(tpl, &item_id);
    node = set_child_text(&node, "UniqueMediaPoolItemId", &Uuid::new_v4().to_string());
    node = set_child_text(&node, "Name", &xml_escape(&file_name));
    let (rewritten, primary_info_id) = rewrite_media_pool_av_blobs(
        &node,
        &full_path,
        &file_name,
        duration,
        fps,
        width,
        height,
        source_start,
        sample_rate,
        audio_channels,
        asset.map(|a| a.audio_stream_channels.as_slice()).unwrap_or(&[]),
        !is_video,
        asset.and_then(|a| a.color_space.as_deref()),
        vcodec.as_deref(),
        acodec.as_deref(),
        asset.map(|a| a.alpha_mode).unwrap_or(AlphaMode::Default),
        asset.map(|a| a.data_levels).unwrap_or(DataLevels::Auto),
        asset.and_then(|a| a.pixel_aspect_ratio),
        asset.and_then(|a| a.rotation_deg),
    )?;
    node = rewritten;

    node = apply_mp_asset_extras(node, asset, clip_display_name, &file_name, !is_video);

    if let (Some(a), Some(info_id)) = (asset, primary_info_id.as_deref())
        && let Some(blob) =
            media_metadata_lockable_blob_xml(info_id, &a.metadata, &a.custom_metadata)
    {
        lockable_blobs.push(blob);
    }
    let mp_markers = if include_markers {
        asset.map(|a| a.markers.as_slice()).unwrap_or(&[])
    } else {
        &[]
    };
    let mp_color = if include_clip_colors {
        asset
            .and_then(|a| a.label_preset_index)
            .filter(|&preset| {
                !(skip_default_premiere_labels
                    && ((is_video && preset == 1) || (!is_video && preset == 2)))
            })
            .and_then(premiere_label_to_resolve_color)
    } else {
        None
    };
    if let Some(blob) = mp_item_lockable_blob_xml(&item_id, mp_markers, mp_color) {
        lockable_blobs.push(blob);
    }

    media_pool_entries.push((
        pkey.to_string(),
        format!("   <Element>\n{node}\n   </Element>"),
    ));
    Ok(item_id)
}

#[allow(clippy::too_many_arguments)]
fn ensure_media_pool_asset(
    pkey: &str,
    asset: &nle_core::MediaAsset,
    is_video: bool,
    include_markers: bool,
    include_clip_colors: bool,
    skip_default_premiere_labels: bool,
    mp_video_tpl: &str,
    mp_still_tpl: &str,
    mp_audio_tpls: &AudioPoolTemplates<'_>,
    media_pool_ids: &mut HashMap<String, String>,
    media_pool_entries: &mut Vec<(String, String)>,
    lockable_blobs: &mut Vec<String>,
) -> NleResult<String> {
    if let Some(existing_id) = media_pool_ids.get(pkey) {
        return Ok(existing_id.clone());
    }
    let item_id = Uuid::new_v4().to_string();
    media_pool_ids.insert(pkey.to_string(), item_id.clone());

    let full_path = if !asset.path.is_empty() {
        asset.path.clone()
    } else {
        format!("/{}", asset.name)
    };
    let is_still = is_video && asset.media_kind == MediaKind::Image;
    let tpl = if is_video {
        if is_still { mp_still_tpl } else { mp_video_tpl }
    } else {
        mp_audio_tpls.select_for_path(&full_path)
    };

    let file_name = Path::new(&full_path.replace('\\', "/"))
        .file_name()
        .and_then(|s| s.to_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| asset.name.clone());
    let clip_display_name = (!asset.name.trim().is_empty()).then_some(asset.name.as_str());

    let duration = if is_still {
        1
    } else {
        asset.duration_frames.max(25)
    };
    let raw_fps = asset.frame_rate.as_f64();
    let fps = if raw_fps.is_finite() && raw_fps > 0.0 {
        raw_fps
    } else {
        25.0
    };
    let width = asset.width;
    let height = asset.height;
    let source_start = asset.source_tc_frame;
    let sample_rate = asset.audio_sample_rate;
    let audio_channels = asset.audio_channels;
    let (vcodec, acodec) = infer_resolve_codecs(
        &full_path,
        &file_name,
        is_still,
        !is_video,
        asset.video_codec.as_deref(),
        asset.audio_codec.as_deref(),
    );

    let mut node = replace_root_db_id(tpl, &item_id);
    node = set_child_text(&node, "UniqueMediaPoolItemId", &Uuid::new_v4().to_string());
    node = set_child_text(&node, "Name", &xml_escape(&file_name));
    let (rewritten, primary_info_id) = rewrite_media_pool_av_blobs(
        &node,
        &full_path,
        &file_name,
        duration,
        fps,
        width,
        height,
        source_start,
        sample_rate,
        audio_channels,
        &asset.audio_stream_channels,
        !is_video,
        asset.color_space.as_deref(),
        vcodec.as_deref(),
        acodec.as_deref(),
        asset.alpha_mode,
        asset.data_levels,
        asset.pixel_aspect_ratio,
        asset.rotation_deg,
    )?;
    node = rewritten;

    node = apply_mp_asset_extras(node, Some(asset), clip_display_name, &file_name, !is_video);

    if let Some(info_id) = primary_info_id.as_deref()
        && let Some(blob) =
            media_metadata_lockable_blob_xml(info_id, &asset.metadata, &asset.custom_metadata)
    {
        lockable_blobs.push(blob);
    }
    let mp_markers = if include_markers {
        asset.markers.as_slice()
    } else {
        &[]
    };
    let mp_color = if include_clip_colors {
        asset
            .label_preset_index
            .filter(|&preset| {
                !(skip_default_premiere_labels
                    && ((is_video && preset == 1) || (!is_video && preset == 2)))
            })
            .and_then(premiere_label_to_resolve_color)
    } else {
        None
    };
    if let Some(blob) = mp_item_lockable_blob_xml(&item_id, mp_markers, mp_color) {
        lockable_blobs.push(blob);
    }

    media_pool_entries.push((
        pkey.to_string(),
        format!("   <Element>\n{node}\n   </Element>"),
    ));
    Ok(item_id)
}

/// Apply MediaPool asset extras to a `<Sm2MpVideoClip>` / `<Sm2MpAudioClip>` XML block:
/// - `<VirtualAudioTracksBA>` when `asset.audio_track_mappings` is non-empty (Clip Attributes)
/// - Root `<FieldsBlob>` custom display Clip Name (`f1.f1.f1.f2` for `Sm2MpVideoClip`,
///   `f1.f1.f2` for `Sm2MpAudioClip` where `Sm2MpItem` sits one level shallower) and linked proxy path
///   (`f2` keyed-dict `"VIDEO_INFO"` -> `"Clip"` wrapper protobuf).
fn apply_mp_asset_extras(
    mut node: String,
    asset: Option<&nle_core::MediaAsset>,
    clip_display_name: Option<&str>,
    file_name: &str,
    is_audio: bool,
) -> String {
    if let Some(a) = asset {
        if !a.audio_track_mappings.is_empty() {
            let vat_hex = encode_virtual_audio_tracks_map(&a.audio_track_mappings);
            node = set_child_text(&node, "VirtualAudioTracksBA", &vat_hex);
        }
        // Source clip Mark In / Mark Out (Resolve MarkOutVideo/MarkOutAudio is inclusive).
        let mark_in_str = a
            .mark_in
            .filter(|&v| v >= 0)
            .map(|v| v.to_string())
            .unwrap_or_default();
        let mark_out_str = a
            .mark_out
            .filter(|&v| v > 0)
            .map(|v| v.saturating_sub(1).to_string())
            .unwrap_or_default();
        if !is_audio {
            node = set_child_text(&node, "MarkInVideo", &mark_in_str);
            node = set_child_text(&node, "MarkOutVideo", &mark_out_str);
        }
        node = set_child_text(&node, "MarkInAudio", &mark_in_str);
        node = set_child_text(&node, "MarkOutAudio", &mark_out_str);
    }

    let custom_name = clip_display_name
        .map(str::trim)
        .filter(|n| !n.is_empty() && *n != file_name);
    let proxy_path = asset
        .and_then(|a| a.proxy_path.as_deref())
        .filter(|p| !p.trim().is_empty());

    if custom_name.is_none() && proxy_path.is_none() {
        return node;
    }

    let Some((blob_start, blob_end)) = find_immediate_mp_clip_fields_blob(&node) else {
        return node;
    };
    let Ok(raw) = decode_wrapper_hex(&node[blob_start..blob_end]) else {
        return node;
    };
    let Ok(mut top_fields) = decode_protobuf(&raw) else {
        return node;
    };

    if let Some(cname) = custom_name {
        let mut updated = false;
        if is_audio {
            // Sm2MpAudioClip inherits directly from Sm2MpItem: f1 (audio clip) -> f1 (Sm2MpItem) -> f2 (Clip Name).
            for f in &mut top_fields {
                if f.number == 1
                    && let ProtoValue::Bytes(f1_bytes) = &mut f.value
                    && let Ok(mut f1_fields) = decode_protobuf(f1_bytes)
                {
                    let mut found_f11 = false;
                    for sf in &mut f1_fields {
                        if sf.number == 1
                            && let ProtoValue::Bytes(f11_bytes) = &mut sf.value
                            && let Ok(mut f11_fields) = decode_protobuf(f11_bytes)
                        {
                            f11_fields.retain(|lf| lf.number != 2);
                            f11_fields.push(ProtoField::bytes(2, cname.as_bytes().to_vec()));
                            *f11_bytes = encode_protobuf(&f11_fields);
                            found_f11 = true;
                            updated = true;
                        }
                    }
                    if !found_f11 {
                        let f11 = encode_protobuf(&[ProtoField::bytes(
                            2,
                            cname.as_bytes().to_vec(),
                        )]);
                        f1_fields.insert(0, ProtoField::bytes(1, f11));
                        updated = true;
                    }
                    *f1_bytes = encode_protobuf(&f1_fields);
                }
            }
            if !updated {
                let f11 = encode_protobuf(&[ProtoField::bytes(2, cname.as_bytes().to_vec())]);
                let f1 = encode_protobuf(&[ProtoField::bytes(1, f11)]);
                top_fields.insert(0, ProtoField::bytes(1, f1));
            }
        } else {
            // Sm2MpVideoClip -> Sm2MpClip -> Sm2MpItem: f1.f1.f1.f2 (Clip Name).
            for f in &mut top_fields {
                if f.number == 1
                    && let ProtoValue::Bytes(f1_bytes) = &mut f.value
                    && let Ok(mut f1_fields) = decode_protobuf(f1_bytes)
                {
                    for sf in &mut f1_fields {
                        if sf.number == 1
                            && let ProtoValue::Bytes(f11_bytes) = &mut sf.value
                            && let Ok(mut f11_fields) = decode_protobuf(f11_bytes)
                        {
                            let mut found_f111 = false;
                            for ssf in &mut f11_fields {
                                if ssf.number == 1
                                    && let ProtoValue::Bytes(f111_bytes) = &mut ssf.value
                                    && let Ok(mut f111_fields) = decode_protobuf(f111_bytes)
                                {
                                    f111_fields.retain(|lf| lf.number != 2);
                                    f111_fields
                                        .push(ProtoField::bytes(2, cname.as_bytes().to_vec()));
                                    *f111_bytes = encode_protobuf(&f111_fields);
                                    found_f111 = true;
                                    updated = true;
                                }
                            }
                            if !found_f111 {
                                let f111 = encode_protobuf(&[ProtoField::bytes(
                                    2,
                                    cname.as_bytes().to_vec(),
                                )]);
                                f11_fields.insert(0, ProtoField::bytes(1, f111));
                                updated = true;
                            }
                            *f11_bytes = encode_protobuf(&f11_fields);
                        }
                    }
                    *f1_bytes = encode_protobuf(&f1_fields);
                }
            }
            if !updated {
                let f111 = encode_protobuf(&[ProtoField::bytes(2, cname.as_bytes().to_vec())]);
                let f11 = encode_protobuf(&[ProtoField::bytes(1, f111)]);
                let f1 = encode_protobuf(&[ProtoField::bytes(1, f11)]);
                top_fields.insert(0, ProtoField::bytes(1, f1));
            }
        }
    }

    if let Some(ppath) = proxy_path
        && !is_audio
    {
        let outer_kd = build_resolve21_proxy_fields_blob_f2(ppath, asset, &node);
        top_fields.retain(|f| f.number != 2);
        top_fields.push(ProtoField::bytes(2, outer_kd));
    }

    let new_hex = encode_wrapper_hex(&encode_protobuf(&top_fields));
    let mut next = String::with_capacity(node.len() - (blob_end - blob_start) + new_hex.len());
    next.push_str(&node[..blob_start]);
    next.push_str(&new_hex);
    next.push_str(&node[blob_end..]);
    next
}

fn extract_first_tag_hex(xml: &str, tag: &str) -> Option<Vec<u8>> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = start + xml[start..].find(&close)?;
    hex_decode(xml[start..end].trim()).ok()
}

/// Build Resolve 21.2's complete `Sm2MpVideoClip/FieldsBlob.f2` keyed-dict for an attached proxy:
/// - `VIDEO_INFO` (`BtVideoInfo` with `Clip`, `Time`, `Geometry`, `Radiometry`, `Proxy`, `VideoMetadata`, `UniqueId`, `DbType`)
/// - `AUDIO_TRACKS_EXTENTS` (`QVariantList` of `[0.0f64le, dur_sec_f64le]` bytearrays) when audio is present
/// - `AUDIO_INFO_VEC` (`QVariantList` of `BtAudioInfo` keyed-dicts with `TracksBA` + proxy `Clip`) when audio is present
fn build_resolve21_proxy_fields_blob_f2(
    proxy_path: &str,
    asset: Option<&nle_core::MediaAsset>,
    node_xml: &str,
) -> Vec<u8> {
    let norm = proxy_path.replace('\\', "/");
    let p_dir = Path::new(&norm)
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let p_file = Path::new(&norm)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(&norm)
        .to_string();

    let width = asset.map(|a| a.width).filter(|&w| w > 0).unwrap_or(1920);
    let height = asset.map(|a| a.height).filter(|&h| h > 0).unwrap_or(1080);
    let fps = asset
        .map(|a| a.frame_rate.as_f64())
        .filter(|&f| f.is_finite() && f > 0.0)
        .unwrap_or(25.0);
    let source_tc_frame = asset
        .map(|a| a.source_tc_frame.max(0))
        .unwrap_or(0);
    let num_frames = asset
        .map(|a| a.duration_frames.clamp(1, i32::MAX as i64) as i32)
        .unwrap_or(100);
    let dur_sec = (num_frames as f64) / fps;

    // Infer container demuxer (`f18`) and codec FourCC (`f5`) from the *proxy* file path/extension
    // (NOT the HiRes asset, e.g. an MXF/ProRes HiRes often has an H.264 `.mp4` or MPEG-TS `.ts` proxy).
    let proxy_audio_probe = nle_core::probe_local_audio_layout(&norm);
    let (proxy_vcodec, mut proxy_acodec) =
        infer_resolve_codecs(&norm, &p_file, false, false, None, None);
    if let Some(ref probe) = proxy_audio_probe
        && let Some(ref pc) = probe.codec_name
    {
        proxy_acodec = Some(pc.clone());
    }
    let proxy_container_id = resolve_container_demuxer_id(&p_file).unwrap_or(16384);
    let proxy_mtime_us: u64 = if !norm.starts_with("\\\\")
        && !norm.starts_with("//")
        && nle_core::local_media_probe_allowed(Path::new(&norm))
    {
        std::fs::metadata(&norm)
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_micros() as u64)
            .unwrap_or(1_789_374_204_649_844)
    } else {
        1_789_374_204_649_844
    };

    let qstr = |s: &str| encode_utf16be(s);
    let uuid_str = || Uuid::new_v4().to_string();

    let video_metadata_kd = encode_keyed_fields(&[
        ("UniqueId".into(), 10, qstr(&uuid_str())),
        ("DbType".into(), 10, qstr("BtVideoMetadata")),
    ]);

    // Resolve 21.2 keeps `StartFrame = 0` for single video files and stores non-zero SMPTE TC
    // in the `Timecode` QString key (matching `rewrite_media_pool_av_blobs`).
    let mut fps_bytes = [0u8; 16];
    fps_bytes[..8].copy_from_slice(&fps.to_le_bytes());
    let mut time_entries = vec![
        ("UniqueId".into(), 10u32, qstr(&uuid_str())),
        ("StartFrame".into(), 2, 0i32.to_be_bytes().to_vec()),
        ("NumFrames".into(), 2, num_frames.to_be_bytes().to_vec()),
        ("FrameRate".into(), 12, fps_bytes.to_vec()),
        ("DbType".into(), 10, qstr("BtVideoTime")),
    ];
    if source_tc_frame > 0 {
        let tc = nle_core::frames_to_timecode(
            source_tc_frame,
            nle_core::Rational::from_fps_approx(fps),
        );
        time_entries.push(("Timecode".into(), 10, qstr(&tc)));
    }
    let time_kd = encode_keyed_fields(&time_entries);

    let radiometry_bytes = extract_first_tag_hex(node_xml, "Radiometry").unwrap_or_else(|| {
        vec![
            0x80, 0x08, 0x94, 0x03, 0x10, 0x02, 0x28, 0x10, 0x88, 0x01, 0x32, 0x90, 0x01, 0xd0,
            0x80, 0xe8, 0x04, 0x98, 0x01, 0x00, 0xd8, 0x01, 0x00,
        ]
    });

    let proxy_meta_kd = encode_keyed_fields(&[
        ("UniqueId".into(), 10, qstr(&uuid_str())),
        ("DbType".into(), 10, qstr("BtVideoProxy")),
        ("DataManagerID".into(), 2, 50i32.to_be_bytes().to_vec()),
    ]);

    let mut res_bytes = [0u8; 16];
    res_bytes[..8].copy_from_slice(&(width as u64).to_be_bytes());
    res_bytes[8..].copy_from_slice(&(height as u64).to_be_bytes());
    let frame_size = ((width as u64)
        .saturating_mul(height as u64)
        .saturating_mul(3)
        / 2)
    .min(i32::MAX as u64) as i32;
    let mut geom_entries = vec![
        ("UniqueId".into(), 10u32, qstr(&uuid_str())),
        ("Resolution".into(), 12, res_bytes.to_vec()),
        ("FrameSize".into(), 2, frame_size.to_be_bytes().to_vec()),
        ("DbType".into(), 10, qstr("BtGeometry")),
    ];
    if let Some(par) = asset
        .and_then(|a| a.pixel_aspect_ratio)
        .filter(|p| p.is_finite() && *p > 0.0 && (*p - 1.0).abs() > 1e-3)
    {
        geom_entries.push((
            "PixelAspectRatio".into(),
            135,
            (par as f32 as f64).to_be_bytes().to_vec(),
        ));
    }
    let geometry_kd = encode_keyed_fields(&geom_entries);

    let mut clip_fields = vec![
        ProtoField::bytes(1, p_dir.as_bytes().to_vec()),
        ProtoField::bytes(2, p_file.as_bytes().to_vec()),
        ProtoField::bytes(3, b"Mon Sep 14 16:23:24 2026".to_vec()),
    ];
    if let Some(ref vc) = proxy_vcodec {
        clip_fields.push(ProtoField::bytes(5, vc.as_bytes().to_vec()));
    }
    clip_fields.push(ProtoField::bytes(6, p_file.as_bytes().to_vec()));
    clip_fields.push(ProtoField::bytes(7, uuid_str().into_bytes()));
    clip_fields.push(ProtoField::varint(13, proxy_mtime_us));
    clip_fields.push(ProtoField::varint(15, 2));
    clip_fields.push(ProtoField::varint(16, 100));
    clip_fields.push(ProtoField::varint(18, proxy_container_id));
    let clip_proto = encode_protobuf(&clip_fields);
    let clip_wrapped = encode_wrapper_bytes(&clip_proto);

    let vi_kd = encode_keyed_fields(&[
        ("VideoMetadata".into(), 12, video_metadata_kd),
        ("UniqueId".into(), 10, qstr(&uuid_str())),
        ("Time".into(), 12, time_kd),
        ("Radiometry".into(), 12, radiometry_bytes),
        ("Proxy".into(), 12, proxy_meta_kd),
        ("Geometry".into(), 12, geometry_kd),
        ("DbType".into(), 10, qstr("BtVideoInfo")),
        ("Clip".into(), 12, clip_wrapped),
    ]);

    let mut outer_entries = vec![("VIDEO_INFO".to_string(), 12u32, vi_kd)];

    if let Some(raw_tracks_ba) = extract_first_tag_hex(node_xml, "TracksBA") {
        // Rewrite `TracksBA` for the *proxy* file: if the local proxy was probed, emit its exact
        // physical stream count/channels/sample rate (e.g. a 4× mono PCM HiRes often has a 1× stereo
        // AAC `.mp4` proxy); otherwise preserve the HiRes track layout with updated `UniqueId` & `CodecName`.
        let (tracks_ba, track_count) = if let Ok(mut phys) = decode_keyed_fields(&raw_tracks_ba) {
            if let Some(ref probe) = proxy_audio_probe
                && !probe.stream_channels.is_empty()
                && let Some((_, ttype, template_track_raw)) = phys.first().cloned()
                && let Ok(base_fields) = decode_keyed_fields(&template_track_raw)
            {
                let rate = probe
                    .sample_rate
                    .or_else(|| asset.map(|a| a.audio_sample_rate).filter(|&r| r > 0))
                    .unwrap_or(48_000);
                let sample_dur = (dur_sec * rate as f64).round().max(1.0) as i64;
                let mut new_phys = Vec::with_capacity(probe.stream_channels.len());
                for (idx, &stream_ch) in probe.stream_channels.iter().enumerate() {
                    let sch = stream_ch.clamp(1, 32);
                    let mut tfields = base_fields.clone();
                    let mut saw_ch_layout = false;
                    let mut saw_codec_name = false;
                    for (k, kind, v) in &mut tfields {
                        if k == "UniqueId" {
                            *v = qstr(&uuid_str());
                        } else if k == "IdxTrack" {
                            *v = (idx as u32).to_be_bytes().to_vec();
                        } else if k == "SampleRate" {
                            *v = rate.to_be_bytes().to_vec();
                        } else if k == "Duration" {
                            *v = sample_dur.to_be_bytes().to_vec();
                        } else if k == "NumChannels" {
                            *v = sch.to_be_bytes().to_vec();
                        } else if k == "ChannelLayout" {
                            saw_ch_layout = true;
                            if sch == 1 || sch == 2 {
                                *kind = 2;
                                *v = sch.to_be_bytes().to_vec();
                            } else if sch == 6 {
                                *kind = 2;
                                *v = 9u32.to_be_bytes().to_vec();
                            }
                        } else if k == "CodecName" {
                            saw_codec_name = true;
                            if let Some(ref ac) = proxy_acodec {
                                *kind = 10;
                                *v = qstr(ac);
                            }
                        }
                    }
                    if matches!(sch, 1 | 2 | 6) {
                        if !saw_ch_layout {
                            let layout = if sch == 6 { 9u32 } else { sch };
                            tfields.push(("ChannelLayout".into(), 2, layout.to_be_bytes().to_vec()));
                        }
                    } else {
                        tfields.retain(|(k, _, _)| k != "ChannelLayout");
                    }
                    if let Some(ref ac) = proxy_acodec {
                        if !saw_codec_name {
                            tfields.push(("CodecName".into(), 10, qstr(ac)));
                        }
                    } else {
                        tfields.retain(|(k, _, _)| k != "CodecName");
                    }
                    new_phys.push((idx.to_string(), ttype, encode_keyed_fields(&tfields)));
                }
                let cnt = new_phys.len().clamp(1, 64);
                (encode_keyed_fields(&new_phys), cnt)
            } else {
                for (_, _, track_raw) in &mut phys {
                    if let Ok(mut tfields) = decode_keyed_fields(track_raw) {
                        for (k, _, v) in &mut tfields {
                            if k == "UniqueId" {
                                *v = qstr(&uuid_str());
                            } else if k == "CodecName"
                                && let Some(ref ac) = proxy_acodec
                            {
                                *v = qstr(ac);
                            }
                        }
                        if proxy_acodec.is_none() {
                            tfields.retain(|(k, _, _)| k != "CodecName");
                        }
                        *track_raw = encode_keyed_fields(&tfields);
                    }
                }
                let cnt = phys.len().clamp(1, 64);
                (encode_keyed_fields(&phys), cnt)
            }
        } else {
            (raw_tracks_ba, 1)
        };

        let mut ext_bytes = [0u8; 16];
        ext_bytes[..8].copy_from_slice(&0.0f64.to_le_bytes());
        ext_bytes[8..].copy_from_slice(&dur_sec.to_le_bytes());
        let extents_vec = vec![ext_bytes.to_vec(); track_count];
        let extents_list = encode_qvariant_bytearray_list(&extents_vec);

        let mut audio_clip_fields = vec![
            ProtoField::bytes(1, p_dir.as_bytes().to_vec()),
            ProtoField::bytes(2, p_file.as_bytes().to_vec()),
            ProtoField::bytes(3, b"Mon Sep 14 16:23:24 2026".to_vec()),
        ];
        if let Some(ref ac) = proxy_acodec {
            audio_clip_fields.push(ProtoField::bytes(5, ac.as_bytes().to_vec()));
        }
        audio_clip_fields.push(ProtoField::varint(13, proxy_mtime_us));
        audio_clip_fields.push(ProtoField::varint(15, 2));
        audio_clip_fields.push(ProtoField::varint(16, 100));
        audio_clip_fields.push(ProtoField::varint(18, proxy_container_id));
        audio_clip_fields.push(ProtoField::varint(19, 16));
        let audio_clip_proto = encode_protobuf(&audio_clip_fields);
        let audio_clip_wrapped = encode_wrapper_bytes(&audio_clip_proto);
        let audio_info_kd = encode_keyed_fields(&[
            ("UniqueId".into(), 10, qstr(&uuid_str())),
            ("TracksBA".into(), 12, tracks_ba),
            ("DbType".into(), 10, qstr("BtAudioInfo")),
            ("Clip".into(), 12, audio_clip_wrapped),
        ]);
        let audio_info_list = encode_qvariant_bytearray_list(&[audio_info_kd]);

        outer_entries.push(("AUDIO_TRACKS_EXTENTS".into(), 9, extents_list));
        outer_entries.push(("AUDIO_INFO_VEC".into(), 9, audio_info_list));
    }

    encode_keyed_fields(&outer_entries)
}

#[allow(clippy::too_many_arguments)]
fn rewrite_media_pool_av_blobs(
    xml: &str,
    full_path: &str,
    file_name: &str,
    duration: i64,
    fps: f64,
    width: u32,
    height: u32,
    source_start: i64,
    sample_rate: u32,
    audio_channels: u32,
    audio_stream_channels: &[u32],
    is_standalone_audio: bool,
    color_space: Option<&str>,
    video_codec: Option<&str>,
    audio_codec: Option<&str>,
    alpha_mode: AlphaMode,
    data_levels: DataLevels,
    pixel_aspect_ratio: Option<f64>,
    rotation_deg: Option<u16>,
) -> NleResult<(String, Option<String>)> {
    let mut out = xml.to_string();
    let mut primary_info_id: Option<String> = None;
    let effective_rotation = rotation_deg.or_else(|| nle_core::probe_mov_mp4_rotation(full_path));
    let probed_audio = nle_core::probe_local_audio_layout(full_path);
    let physical_streams = resolve_physical_audio_streams(
        file_name,
        audio_channels,
        audio_stream_channels,
        probed_audio
            .as_ref()
            .map(|p| p.stream_channels.as_slice())
            .unwrap_or(&[]),
    );
    let effective_sample_rate = probed_audio
        .as_ref()
        .and_then(|p| p.sample_rate)
        .unwrap_or(if sample_rate > 0 { sample_rate } else { 48_000 });
    let effective_audio_codec = audio_codec.or_else(|| {
        probed_audio
            .as_ref()
            .and_then(|p| p.codec_name.as_deref())
    });
    let norm = full_path.replace('\\', "/");
    let parent_dir = Path::new(&norm)
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "/".to_string());
    let video_uuid = Uuid::new_v4().to_string();

    for info_tag in ["BtVideoInfo", "BtAudioInfo"] {
        let blocks = extract_elements_by_tag(&out, info_tag);

        for orig_block in blocks {
            let mut block = orig_block.clone();
            let old_info_id = extract_attr(&block, info_tag, "DbId").unwrap_or_default();
            let new_info_id = Uuid::new_v4().to_string();
            if primary_info_id.is_none()
                && ((info_tag == "BtVideoInfo" && !is_standalone_audio)
                    || (info_tag == "BtAudioInfo" && is_standalone_audio))
            {
                primary_info_id = Some(new_info_id.clone());
            }
            block = replace_attr_first(&block, info_tag, "DbId", &new_info_id);

            if info_tag == "BtVideoInfo" {
                if let Some(cs) = color_space {
                    let csl = cs.to_ascii_lowercase();
                    if csl.contains("pq") || csl.contains("2084") {
                        // Verified Resolve 21.2 10-bit BT.2100 PQ <Radiometry> protobuf
                        // (f1=404, f2=2, f14=2, f15=122, f16=64, f17=50, f18=262456, f19=0, f27=0)
                        const RADIOMETRY_BT2100_PQ: &str =
                            "8008940310027002787a8001408801329001b88210980100d80100";
                        block = set_child_text(&block, "Radiometry", RADIOMETRY_BT2100_PQ);
                    } else if csl.contains("hlg") {
                        // Verified Resolve 21.2 10-bit BT.2100 HLG <Radiometry> protobuf
                        // (f1=404, f2=2, f14=2, f15=118, f16=60, f17=50, f18=262450, f19=0, f27=0)
                        const RADIOMETRY_BT2100_HLG: &str =
                            "8008940310027002787680013c8801329001b28210980100d80100";
                        block = set_child_text(&block, "Radiometry", RADIOMETRY_BT2100_HLG);
                    }
                }
                if (alpha_mode != AlphaMode::Default
                    || data_levels != DataLevels::Auto
                    || effective_rotation.is_some())
                    && let Some(rad_hex) = extract_tag_inner(&block, "Radiometry")
                    && let Some(patched) = patch_bt_radiometry(
                        &rad_hex,
                        alpha_mode,
                        data_levels,
                        effective_rotation,
                    )
                {
                    block = set_child_text(&block, "Radiometry", &patched);
                }
            }

            if let Some(clip_hex) = extract_tag_inner(&block, "Clip")
                && let Ok(raw) = decode_wrapper_hex(&clip_hex)
                && let Ok(mut fields) = decode_protobuf(&raw)
            {
                let desired_container_id = resolve_container_demuxer_id(file_name);
                let desired_codec = if info_tag == "BtVideoInfo" {
                    video_codec
                } else {
                    effective_audio_codec
                };
                let mut saw_codec_field = false;
                let mut saw_container_field = false;
                for f in &mut fields {
                    match &mut f.value {
                        ProtoValue::Bytes(bytes) => match f.number {
                            1 => *bytes = parent_dir.as_bytes().to_vec(),
                            2 => *bytes = file_name.as_bytes().to_vec(),
                            5 => {
                                saw_codec_field = true;
                                if let Some(c) = desired_codec {
                                    *bytes = c.as_bytes().to_vec();
                                }
                            }
                            6 if info_tag == "BtVideoInfo" => {
                                *bytes = file_name.as_bytes().to_vec()
                            }
                            7 if info_tag == "BtVideoInfo" => {
                                *bytes = video_uuid.as_bytes().to_vec()
                            }
                            _ => {}
                        },
                        // Field 18 selects Resolve's container demuxer (16384 MOV/MP4, 16396 MXF,
                        // 16398 MPEG-TS, 32768 WAV, 32776 MP3, 32778 FLAC, 8230 PNG still).
                        // Only overwrite when we have an exact known demuxer ID for this extension.
                        ProtoValue::Varint(v) if f.number == 18 => {
                            saw_container_field = true;
                            if let Some(cid) = desired_container_id {
                                *v = cid;
                            }
                        }
                        _ => {}
                    }
                }
                if !saw_container_field
                    && let Some(cid) = desired_container_id
                {
                    fields.push(ProtoField::varint(18, cid));
                }
                if desired_codec.is_none() {
                    // Strip placeholder codec (e.g. template "avc1" / "AAC") so Resolve probes accurately
                    fields.retain(|f| f.number != 5);
                } else if !saw_codec_field && let Some(c) = desired_codec {
                    let insert_pos = fields
                        .iter()
                        .position(|f| f.number > 5)
                        .unwrap_or(fields.len());
                    fields.insert(insert_pos, ProtoField::bytes(5, c.as_bytes().to_vec()));
                }
                let new_hex = encode_wrapper_hex(&encode_protobuf(&fields));
                block = set_child_text(&block, "Clip", &new_hex);
            }

            if info_tag == "BtVideoInfo" {
                if let Some(time_hex) = extract_tag_inner(&block, "Time")
                    && let Ok(raw) = hex_decode(&time_hex)
                    && let Ok(mut tfields) = decode_keyed_fields(&raw)
                {
                    // Resolve 21.2 keeps `StartFrame = 0` for single video/MXF/MOV/MP4 files
                    // and stores embedded source timecode in the `Timecode` QString key.
                    // Writing a large SMPTE TC frame count into `StartFrame` causes Resolve to
                    // treat the asset as a missing image-sequence offset ("Media Offline").
                    let mut saw_tc = false;
                    let tc_str = if source_start > 0 && fps > 0.0 {
                        Some(nle_core::frames_to_timecode(
                            source_start,
                            nle_core::Rational::from_fps_approx(fps),
                        ))
                    } else {
                        None
                    };
                    for (k, kind, v) in &mut tfields {
                        match k.as_str() {
                            "UniqueId" => {
                                *kind = 10;
                                *v = encode_utf16be(&Uuid::new_v4().to_string());
                            }
                            "StartFrame" => {
                                *kind = 2;
                                *v = 0i32.to_be_bytes().to_vec();
                            }
                            "NumFrames" if duration > 0 => {
                                *kind = 2;
                                *v = (duration.min(i32::MAX as i64) as i32).to_be_bytes().to_vec();
                            }
                            "FrameRate" if fps > 0.0 => {
                                *kind = 12;
                                let mut fr = Vec::with_capacity(16);
                                fr.extend_from_slice(&fps.to_le_bytes());
                                fr.extend_from_slice(&[0u8; 8]);
                                *v = fr;
                            }
                            "Timecode" => {
                                saw_tc = true;
                                if let Some(ref tc) = tc_str {
                                    *kind = 10;
                                    *v = encode_utf16be(tc);
                                }
                            }
                            _ => {}
                        }
                    }
                    if let Some(tc) = tc_str {
                        if !saw_tc {
                            tfields.push(("Timecode".to_string(), 10, encode_utf16be(&tc)));
                        }
                    } else {
                        tfields.retain(|(k, _, _)| k != "Timecode");
                    }
                    block = set_child_text(&block, "Time", &hex_encode(&encode_keyed_fields(&tfields)));
                }
                if width > 0
                    && height > 0
                    && let Some(geo_hex) = extract_tag_inner(&block, "Geometry")
                    && let Ok(raw) = hex_decode(&geo_hex)
                    && let Ok(mut gfields) = decode_keyed_fields(&raw)
                {
                    let mut res = Vec::with_capacity(16);
                    res.extend_from_slice(&(width as u64).to_be_bytes());
                    res.extend_from_slice(&(height as u64).to_be_bytes());
                    let effective_par = pixel_aspect_ratio
                        .filter(|p| p.is_finite() && *p > 0.0 && (*p - 1.0).abs() > 1e-3)
                        .or_else(|| sniff_mxf_par(full_path, width, height));
                    let is_transposed = matches!(effective_rotation, Some(90) | Some(270));
                    let mut saw_par = false;
                    let mut saw_transposed = false;
                    for (k, kind, v) in &mut gfields {
                        if k == "UniqueId" {
                            *kind = 10;
                            *v = encode_utf16be(&Uuid::new_v4().to_string());
                        } else if k == "Resolution" {
                            *kind = 12;
                            *v = res.clone();
                        } else if k == "IsResolutionTransposed" {
                            saw_transposed = true;
                            if is_transposed {
                                *kind = 1;
                                *v = vec![1u8];
                            }
                        } else if k == "PixelAspectRatio" {
                            saw_par = true;
                            if let Some(par) = effective_par {
                                *kind = 135;
                                *v = (par as f32 as f64).to_be_bytes().to_vec();
                            }
                        }
                    }
                    if is_transposed {
                        if !saw_transposed {
                            let insert_pos = gfields
                                .iter()
                                .position(|(k, _, _)| k == "Resolution")
                                .map(|i| i + 1)
                                .unwrap_or(gfields.len());
                            gfields.insert(
                                insert_pos,
                                ("IsResolutionTransposed".to_string(), 1, vec![1u8]),
                            );
                        }
                    } else {
                        gfields.retain(|(k, _, _)| k != "IsResolutionTransposed");
                    }
                    if let Some(par) = effective_par {
                        if !saw_par {
                            gfields.push((
                                "PixelAspectRatio".to_string(),
                                135,
                                (par as f32 as f64).to_be_bytes().to_vec(),
                            ));
                        }
                    } else {
                        gfields.retain(|(k, _, _)| k != "PixelAspectRatio");
                    }
                    block = set_child_text(
                        &block,
                        "Geometry",
                        &hex_encode(&encode_keyed_fields(&gfields)),
                    );
                }
            } else if info_tag == "BtAudioInfo"
                && duration > 0
                && fps.is_finite()
                && fps > 0.0
                && let Some(tracks_hex) = extract_tag_inner(&block, "TracksBA")
                && let Ok(raw) = hex_decode(&tracks_hex)
                && let Ok(mut phys) = decode_keyed_fields(&raw)
            {
                let rate = effective_sample_rate;
                let sample_dur = ((duration as f64 / fps) * rate as f64).round() as i64;
                let start_sec = if source_start > 0 && fps > 0.0 {
                    (source_start as f64) / fps
                } else {
                    0.0
                };
                if let Some((_, ttype, template_track_raw)) = phys.first().cloned()
                    && let Ok(base_fields) = decode_keyed_fields(&template_track_raw)
                {
                    let mut new_phys = Vec::with_capacity(physical_streams.len());
                    for (idx, &stream_ch) in physical_streams.iter().enumerate() {
                        let sch = stream_ch.clamp(1, 32);
                        let mut tfields = base_fields.clone();
                        let mut saw_ch_layout = false;
                        let mut saw_codec_name = false;
                        for (k, kind, v) in &mut tfields {
                            if k == "UniqueId" {
                                *v = encode_utf16be(&Uuid::new_v4().to_string());
                            } else if k == "StartTime" {
                                *kind = 6;
                                *v = start_sec.to_be_bytes().to_vec();
                            } else if k == "SampleRate" {
                                *v = rate.to_be_bytes().to_vec();
                            } else if k == "Duration" {
                                *v = sample_dur.to_be_bytes().to_vec();
                            } else if k == "NumChannels" {
                                *v = sch.to_be_bytes().to_vec();
                            } else if k == "ChannelLayout" {
                                saw_ch_layout = true;
                                if sch == 1 || sch == 2 {
                                    *kind = 2;
                                    *v = sch.to_be_bytes().to_vec();
                                } else if sch == 6 {
                                    *kind = 2;
                                    *v = 9u32.to_be_bytes().to_vec();
                                }
                            } else if k == "IdxTrack" {
                                *v = (idx as u32).to_be_bytes().to_vec();
                            } else if k == "CodecName" {
                                saw_codec_name = true;
                                if let Some(ac) = effective_audio_codec {
                                    *kind = 10;
                                    *v = encode_utf16be(ac);
                                }
                            }
                        }
                        if matches!(sch, 1 | 2 | 6) {
                            if !saw_ch_layout {
                                let layout = if sch == 6 { 9u32 } else { sch };
                                tfields.push((
                                    "ChannelLayout".to_string(),
                                    2,
                                    layout.to_be_bytes().to_vec(),
                                ));
                            }
                        } else {
                            tfields.retain(|(k, _, _)| k != "ChannelLayout");
                        }
                        if let Some(ac) = effective_audio_codec {
                            if !saw_codec_name {
                                tfields.push(("CodecName".to_string(), 10, encode_utf16be(ac)));
                            }
                        } else {
                            tfields.retain(|(k, _, _)| k != "CodecName");
                        }
                        new_phys.push((idx.to_string(), ttype, encode_keyed_fields(&tfields)));
                    }
                    phys = new_phys;
                }
                block =
                    set_child_text(&block, "TracksBA", &hex_encode(&encode_keyed_fields(&phys)));
            }

            out = out.replacen(&orig_block, &block, 1);

            // Update root clip's <FieldsBlob> audio track summary (f1.f1.f5 for Sm2MpVideoClip,
            // f1.f5 for Sm2MpAudioClip): MediaRef (UTF-16BE BtAudioInfo DbId), MediaExtents
            // ([start_sec, dur_sec]), Type (0 = Stereo, 4 = 5.1, 3 = Adaptive, omitted = Mono),
            // CodecName, and ChannelVecBA ("0".."ch-1" with TrackIdx/ChannelIdx per physical stream).
            if let Some((blob_start, blob_end)) = find_immediate_mp_clip_fields_blob(&out)
                && let Ok(raw) = decode_wrapper_hex(&out[blob_start..blob_end])
            {
                let updated_raw = if info_tag == "BtAudioInfo" {
                    let rate = effective_sample_rate;
                    let start_sec = if source_start > 0 && fps > 0.0 {
                        (source_start as f64) / fps
                    } else {
                        0.0
                    };
                    let dur_sec = if duration > 0 && fps > 0.0 {
                        let sample_dur = ((duration as f64 / fps) * rate as f64).round() as i64;
                        (sample_dur as f64) / (rate as f64)
                    } else {
                        2.0
                    };
                    rebuild_mp_audio_fields_blob(
                        &raw,
                        is_standalone_audio,
                        &new_info_id,
                        &physical_streams,
                        start_sec,
                        dur_sec,
                        effective_audio_codec,
                    )
                    .unwrap_or_else(|| {
                        let mut fb = raw.clone();
                        if !old_info_id.is_empty() {
                            fb = replace_subslice(
                                &fb,
                                &encode_utf16be(&old_info_id),
                                &encode_utf16be(&new_info_id),
                            );
                            fb = replace_subslice(
                                &fb,
                                &encode_utf16le(&old_info_id),
                                &encode_utf16le(&new_info_id),
                            );
                        }
                        fb
                    })
                } else if !old_info_id.is_empty() {
                    let fb = replace_subslice(
                        &raw,
                        &encode_utf16be(&old_info_id),
                        &encode_utf16be(&new_info_id),
                    );
                    replace_subslice(
                        &fb,
                        &encode_utf16le(&old_info_id),
                        &encode_utf16le(&new_info_id),
                    )
                } else {
                    raw
                };
                let new_hex = encode_wrapper_hex(&updated_raw);
                let mut next =
                    String::with_capacity(out.len() - (blob_end - blob_start) + new_hex.len());
                next.push_str(&out[..blob_start]);
                next.push_str(&new_hex);
                next.push_str(&out[blob_end..]);
                out = next;
            }
        }
    }

    Ok((out, primary_info_id))
}

/// Rebuild Resolve 21's Media Pool audio track descriptor inside `<Sm2MpVideoClip>` (`f1.f1.f5`)
/// or `<Sm2MpAudioClip>` (`f1.f5`) `<FieldsBlob>` so `ChannelVecBA.MediaRef` points to the clip's
/// actual `<BtAudioInfo DbId>`, `MediaExtents` covers the full source duration instead of the
/// 2.0-second template clip, and every physical stream in `physical_streams` (e.g. `[1, 1, 1, 1]`
/// for 4× mono PCM `.mov`/`.mxf`) gets its own `"0".."S-1"` entry with `TrackIdx` / `ChannelIdx`.
fn rebuild_mp_audio_fields_blob(
    raw: &[u8],
    is_audio_clip: bool,
    audio_info_id: &str,
    physical_streams: &[u32],
    start_sec: f64,
    dur_sec: f64,
    audio_codec: Option<&str>,
) -> Option<Vec<u8>> {
    let mut top_fields = decode_protobuf(raw).ok()?;
    let streams: Vec<u32> = if physical_streams.is_empty() {
        vec![2]
    } else {
        physical_streams
            .iter()
            .take(32)
            .map(|&c| c.clamp(1, 32))
            .collect()
    };

    let build_f5_bytes = |existing_f5: &[u8]| -> Vec<u8> {
        let mut preserved_bit_depth: Option<(u32, Vec<u8>)> = None;
        if let Ok(outer) = decode_keyed_fields(existing_f5)
            && let Some((_, _, first_track)) = outer.first()
            && let Ok(inner) = decode_keyed_fields(first_track)
            && let Some((_, kind, val)) = inner.into_iter().find(|(k, _, _)| k == "BitDepth")
        {
            preserved_bit_depth = Some((kind, val));
        }

        let mut extents = Vec::with_capacity(16);
        extents.extend_from_slice(&start_sec.to_le_bytes());
        extents.extend_from_slice(&dur_sec.max(0.0).to_le_bytes());

        let mut outer_tracks: Vec<(String, u32, Vec<u8>)> = Vec::with_capacity(streams.len());
        for (s_idx, &ch_count) in streams.iter().enumerate() {
            let mut chan_vec_entries: Vec<(String, u32, Vec<u8>)> =
                Vec::with_capacity(ch_count as usize);
            for c in 0..ch_count {
                let mut ch_fields: Vec<(String, u32, Vec<u8>)> =
                    vec![("MediaRef".into(), 10, encode_utf16be(audio_info_id))];
                if s_idx > 0 {
                    ch_fields.push(("TrackIdx".into(), 2, (s_idx as i32).to_be_bytes().to_vec()));
                }
                if c > 0 {
                    ch_fields.push(("ChannelIdx".into(), 2, (c as i32).to_be_bytes().to_vec()));
                }
                chan_vec_entries.push((c.to_string(), 12, encode_keyed_fields(&ch_fields)));
            }

            let mut track_entries: Vec<(String, u32, Vec<u8>)> = Vec::new();
            let track_type: Option<u32> = match ch_count {
                1 => None,    // Mono omits Type (matches neutral-source.mp4 & neutral-audio.wav)
                2 => Some(0), // Stereo (matches neutral-audio.mp3 & neutral-audio.flac)
                6 => Some(4), // 5.1 Surround
                _ => Some(3), // Adaptive
            };
            if let Some(tt) = track_type {
                track_entries.push(("Type".into(), 3, tt.to_be_bytes().to_vec()));
            }
            track_entries.push(("MediaExtents".into(), 12, extents.clone()));
            if let Some(ac) = audio_codec {
                track_entries.push(("CodecName".into(), 10, encode_utf16be(ac)));
            }
            track_entries.push(("ChannelVecBA".into(), 12, encode_keyed_fields(&chan_vec_entries)));
            if let Some((bd_kind, ref bd_val)) = preserved_bit_depth {
                track_entries.push(("BitDepth".into(), bd_kind, bd_val.clone()));
            }

            outer_tracks.push((s_idx.to_string(), 12, encode_keyed_fields(&track_entries)));
        }

        encode_keyed_fields(&outer_tracks)
    };

    let mut updated = false;
    if is_audio_clip {
        // Sm2MpAudioClip: f1 -> f5
        for f in &mut top_fields {
            if f.number == 1
                && let ProtoValue::Bytes(f1_bytes) = &mut f.value
                && let Ok(mut f1_fields) = decode_protobuf(f1_bytes)
            {
                let mut found_f5 = false;
                for sf in &mut f1_fields {
                    if sf.number == 5
                        && let ProtoValue::Bytes(f5_bytes) = &mut sf.value
                    {
                        *f5_bytes = build_f5_bytes(f5_bytes);
                        found_f5 = true;
                        updated = true;
                    }
                }
                if !found_f5 {
                    f1_fields.push(ProtoField::bytes(5, build_f5_bytes(&[])));
                    updated = true;
                }
                *f1_bytes = encode_protobuf(&f1_fields);
            }
        }
    } else {
        // Sm2MpVideoClip: f1 -> f1 -> f5
        for f in &mut top_fields {
            if f.number == 1
                && let ProtoValue::Bytes(f1_bytes) = &mut f.value
                && let Ok(mut f1_fields) = decode_protobuf(f1_bytes)
            {
                for sf in &mut f1_fields {
                    if sf.number == 1
                        && let ProtoValue::Bytes(f11_bytes) = &mut sf.value
                        && let Ok(mut f11_fields) = decode_protobuf(f11_bytes)
                    {
                        let mut found_f5 = false;
                        for ssf in &mut f11_fields {
                            if ssf.number == 5
                                && let ProtoValue::Bytes(f5_bytes) = &mut ssf.value
                            {
                                *f5_bytes = build_f5_bytes(f5_bytes);
                                found_f5 = true;
                                updated = true;
                            }
                        }
                        if !found_f5 {
                            f11_fields.push(ProtoField::bytes(5, build_f5_bytes(&[])));
                            updated = true;
                        }
                        *f11_bytes = encode_protobuf(&f11_fields);
                    }
                }
                *f1_bytes = encode_protobuf(&f1_fields);
            }
        }
    }

    if !updated {
        return None;
    }
    Some(encode_protobuf(&top_fields))
}

/// Patch Resolve 21.2 `BtVideoInfo/Radiometry` protobuf (`0x80` / `0x81`) with:
/// - `AlphaMode` (`f6`: `1` = Premultiplied, `3` = Straight, omitted = None)
/// - `DataLevels` (`f13`: `1` = Video, `2` = Full, omitted = Auto)
/// - Display rotation (`f19` and `f27`: clockwise degrees × 2 — `0`, `180`, `360`, `540`)
fn patch_bt_radiometry(
    hex: &str,
    alpha_mode: AlphaMode,
    data_levels: DataLevels,
    rotation_deg: Option<u16>,
) -> Option<String> {
    let raw = decode_flag_prefixed_hex(hex).ok()?;
    let mut fields = decode_protobuf(&raw).ok()?;

    let upsert_varint = |fields: &mut Vec<ProtoField>, num: u32, val: Option<u64>| {
        fields.retain(|f| f.number != num);
        if let Some(v) = val {
            let pos = fields
                .iter()
                .position(|f| f.number > num)
                .unwrap_or(fields.len());
            fields.insert(pos, ProtoField::varint(num, v));
        }
    };

    match alpha_mode {
        AlphaMode::Premultiplied => upsert_varint(&mut fields, 6, Some(1)),
        AlphaMode::Straight => upsert_varint(&mut fields, 6, Some(3)),
        AlphaMode::None => upsert_varint(&mut fields, 6, None),
        AlphaMode::Default => {}
    }

    match data_levels {
        DataLevels::Video => upsert_varint(&mut fields, 13, Some(1)),
        DataLevels::Full => upsert_varint(&mut fields, 13, Some(2)),
        DataLevels::Auto => upsert_varint(&mut fields, 13, None),
    }

    if let Some(deg) = rotation_deg {
        let rot2 = (nle_core::normalize_rotation_deg(deg as i32) as u64) * 2;
        upsert_varint(&mut fields, 19, Some(rot2));
        upsert_varint(&mut fields, 27, Some(rot2));
    }

    Some(encode_flag_prefixed_hex(&encode_protobuf(&fields)))
}

/// Build Resolve 21.2 clip `<FieldsBlob>` encoding linked sibling DbIds (`f1.f1.f1`)
/// and/or active multicam angle name (`f1.f3`, `f1.f4 = 1`).
fn build_clip_fields_blob(sibling_ids: &[String], active_angle: Option<&str>) -> Option<String> {
    let angle = active_angle.map(str::trim).filter(|s| !s.is_empty());
    if sibling_ids.is_empty() && angle.is_none() {
        return None;
    }
    let mut f1_fields: Vec<ProtoField> = Vec::new();
    if !sibling_ids.is_empty() {
        let entries: Vec<(String, u32, Vec<u8>)> = sibling_ids
            .iter()
            .enumerate()
            .map(|(idx, id)| (idx.to_string(), 10u32, encode_utf16be(id)))
            .collect();
        let dict_bytes = encode_keyed_fields(&entries);
        let f11 = encode_protobuf(&[ProtoField::bytes(1, dict_bytes)]);
        f1_fields.push(ProtoField::bytes(1, f11));
    }
    if let Some(a) = angle {
        f1_fields.push(ProtoField::bytes(3, a.as_bytes().to_vec()));
    }
    // Resolve 21.2 sets f1.f4 = 1 on both linked clips and active multicam angles.
    f1_fields.push(ProtoField::varint(4, 1));
    let outer = encode_protobuf(&[ProtoField::bytes(1, encode_protobuf(&f1_fields))]);
    Some(encode_wrapper_hex(&outer))
}

/// Format a frame position or duration for Resolve's `<Start>` / `<Duration>` tags,
/// emitting `whole|<f64le hex>` when sub-frame precision is needed (e.g. sample-accurate audio trims).
fn format_resolve_subframe_val(frames: f64) -> String {
    let clamped = frames.max(0.0);
    let whole = clamped.floor() as i64;
    let frac = clamped - (whole as f64);
    if frac > 1e-6 && frac < 1.0 - 1e-6 {
        format!("{whole}|{}", hex_encode(&frac.to_le_bytes()))
    } else {
        (clamped.round() as i64).to_string()
    }
}

/// Encode a Resolve compact `param.f10` scalar keyframe array:
/// - `Linear`: `flags = 0x000C` (16 bytes/entry)
/// - `Bezier`: `flags = 0x000D` (64 bytes/entry = 16B scalar + 48B Easy Ease tangent handles)
/// - `Hold`: emits `0x000C` at `frame` plus a step hold point at `next_frame - 1` when separated by > 1 frame.
fn encode_resolve_f10_scalar(points: &[(i64, f64, KeyframeInterpolation)]) -> Vec<u8> {
    let mut sorted = points.to_vec();
    sorted.sort_by_key(|p| p.0);
    let mut expanded: Vec<(i64, f64, KeyframeInterpolation)> = Vec::with_capacity(sorted.len());
    for (i, &(frame, val, interp)) in sorted.iter().enumerate() {
        expanded.push((frame, val, interp));
        if interp == KeyframeInterpolation::Hold
            && let Some(&(next_frame, _, _)) = sorted.get(i + 1)
            && next_frame > frame.saturating_add(1)
        {
            expanded.push((next_frame - 1, val, KeyframeInterpolation::Linear));
        }
    }
    let mut body = Vec::with_capacity(expanded.len() * 16);
    for (i, &(frame, val, interp)) in expanded.iter().enumerate() {
        body.extend_from_slice(&(frame.clamp(0, i32::MAX as i64) as i32).to_le_bytes());
        body.extend_from_slice(&0u16.to_le_bytes());
        if interp == KeyframeInterpolation::Bezier {
            body.extend_from_slice(&0x000Du16.to_le_bytes());
            body.extend_from_slice(&val.to_le_bytes());
            let left_dx = if i > 0 {
                -((frame - expanded[i - 1].0).max(0) as f64 / 3.0)
            } else {
                0.0
            };
            let right_dx = if i + 1 < expanded.len() {
                (expanded[i + 1].0 - frame).max(0) as f64 / 3.0
            } else {
                0.0
            };
            for handle in [left_dx, 0.0, right_dx, 0.0, 0.0, 0.0] {
                body.extend_from_slice(&handle.to_le_bytes());
            }
        } else {
            body.extend_from_slice(&0x000Cu16.to_le_bytes());
            body.extend_from_slice(&val.to_le_bytes());
        }
    }
    let mut out = Vec::with_capacity(4 + body.len());
    out.extend_from_slice(&(body.len() as u32).wrapping_neg().to_be_bytes());
    out.extend_from_slice(&body);
    out
}

/// Encode a Resolve compact `param.f10` 2D point keyframe array (used by Filter 4 Param 48 `AnchorPoint`):
/// - `Linear`: `flags = 0x0034` (24 bytes/entry)
/// - `Bezier`: `flags = 0x0035` (72 bytes/entry = 24B point + 48B Easy Ease tangent handles)
/// - `Hold`: emits `0x0034` at `frame` plus a step hold point at `next_frame - 1` when separated by > 1 frame.
fn encode_resolve_f10_point(points: &[(i64, f64, f64, KeyframeInterpolation)]) -> Vec<u8> {
    let mut sorted = points.to_vec();
    sorted.sort_by_key(|p| p.0);
    let mut expanded: Vec<(i64, f64, f64, KeyframeInterpolation)> =
        Vec::with_capacity(sorted.len());
    for (i, &(frame, x, y, interp)) in sorted.iter().enumerate() {
        expanded.push((frame, x, y, interp));
        if interp == KeyframeInterpolation::Hold
            && let Some(&(next_frame, _, _, _)) = sorted.get(i + 1)
            && next_frame > frame.saturating_add(1)
        {
            expanded.push((next_frame - 1, x, y, KeyframeInterpolation::Linear));
        }
    }
    let mut body = Vec::with_capacity(expanded.len() * 24);
    for (i, &(frame, x, y, interp)) in expanded.iter().enumerate() {
        body.extend_from_slice(&(frame.clamp(0, i32::MAX as i64) as i32).to_le_bytes());
        body.extend_from_slice(&0u16.to_le_bytes());
        if interp == KeyframeInterpolation::Bezier {
            body.extend_from_slice(&0x0035u16.to_le_bytes());
            body.extend_from_slice(&x.to_le_bytes());
            body.extend_from_slice(&y.to_le_bytes());
            let left_dx = if i > 0 {
                -((frame - expanded[i - 1].0).max(0) as f64 / 3.0)
            } else {
                0.0
            };
            let right_dx = if i + 1 < expanded.len() {
                (expanded[i + 1].0 - frame).max(0) as f64 / 3.0
            } else {
                0.0
            };
            for handle in [left_dx, 0.0, right_dx, 0.0, 0.0, 0.0] {
                body.extend_from_slice(&handle.to_le_bytes());
            }
        } else {
            body.extend_from_slice(&0x0034u16.to_le_bytes());
            body.extend_from_slice(&x.to_le_bytes());
            body.extend_from_slice(&y.to_le_bytes());
        }
    }
    let mut out = Vec::with_capacity(4 + body.len());
    out.extend_from_slice(&(body.len() as u32).wrapping_neg().to_be_bytes());
    out.extend_from_slice(&body);
    out
}

fn encode_static_f64_param(pid: u64, val: f64) -> Vec<u8> {
    let kf = encode_protobuf(&[ProtoField::f64_le(2, val)]);
    let curve = encode_protobuf(&[ProtoField::bytes(1, kf)]);
    encode_protobuf(&[ProtoField::varint(1, pid), ProtoField::bytes(3, curve)])
}

fn encode_static_bool_param(pid: u64, val: bool) -> Vec<u8> {
    let kf = encode_protobuf(&[ProtoField::varint(5, if val { 1 } else { 0 })]);
    let curve = encode_protobuf(&[ProtoField::bytes(1, kf)]);
    encode_protobuf(&[ProtoField::varint(1, pid), ProtoField::bytes(3, curve)])
}

fn encode_static_int_param(pid: u64, val: i64) -> Vec<u8> {
    let kf = encode_protobuf(&[ProtoField::varint(1, val as u64)]);
    let curve = encode_protobuf(&[ProtoField::bytes(1, kf)]);
    encode_protobuf(&[ProtoField::varint(1, pid), ProtoField::bytes(3, curve)])
}

fn encode_static_f64be_pair_param(pid: u64, x: f64, y: f64) -> Vec<u8> {
    let mut payload = Vec::with_capacity(16);
    payload.extend_from_slice(&x.to_be_bytes());
    payload.extend_from_slice(&y.to_be_bytes());
    let kf = encode_protobuf(&[ProtoField::bytes(7, payload)]);
    let curve = encode_protobuf(&[ProtoField::bytes(1, kf)]);
    encode_protobuf(&[ProtoField::varint(1, pid), ProtoField::bytes(3, curve)])
}

fn encode_keyframed_scalar_param(
    pid: u64,
    points: &[(i64, f64, KeyframeInterpolation)],
) -> Vec<u8> {
    encode_protobuf(&[
        ProtoField::varint(1, pid),
        ProtoField::bytes(10, encode_resolve_f10_scalar(points)),
    ])
}

fn encode_keyframed_point_param(
    pid: u64,
    points: &[(i64, f64, f64, KeyframeInterpolation)],
) -> Vec<u8> {
    encode_protobuf(&[
        ProtoField::varint(1, pid),
        ProtoField::bytes(10, encode_resolve_f10_point(points)),
    ])
}

fn build_video_effects_payload(
    clip: &Clip,
    in_frame: i64,
    seq_fps: f64,
    source_geom: (u32, u32),
    source_par: f64,
    timeline_geom: (u32, u32),
) -> Option<String> {
    let motion = &clip.motion;
    let opacity = clip.opacity;
    let blend_mode = clip.blend_mode;
    let retime_interpolation = clip.retime_interpolation;
    let fps = seq_fps.max(1.0);

    let has_pos_kfs = motion.position_keyframes.len() > 1;
    let has_scale_kfs = motion.scale_keyframes.len() > 1;
    let has_scale_y_kfs = motion.scale_y_keyframes.len() > 1;
    let has_rot_kfs = motion.rotation_keyframes.len() > 1;
    let has_anchor_kfs = motion.anchor_keyframes.len() > 1;
    let any_transform_kf =
        has_pos_kfs || has_scale_kfs || has_scale_y_kfs || has_rot_kfs || has_anchor_kfs;

    let (sw, sh) = source_geom;
    let (tw, th) = timeline_geom;
    let par = if source_par.is_finite() && source_par > 0.0 {
        source_par
    } else {
        1.0
    };
    let fit = if sw > 0 && sh > 0 && tw > 0 && th > 0 {
        let eff_w = (sw as f64) * par;
        (tw as f64 / eff_w).min(th as f64 / sh as f64)
    } else {
        1.0
    }
    .max(1e-6);
    let safe_f = |v: f64, fallback: f64| if v.is_finite() { v } else { fallback };
    let scale_val = safe_f(motion.scale, 100.0);
    let scale_y_opt = motion.scale_y.filter(|v| v.is_finite());
    let pos_x = safe_f(motion.position_x, 0.0);
    let pos_y = safe_f(motion.position_y, 0.0);
    let rot = safe_f(motion.rotation, 0.0);
    let anc_x = safe_f(motion.anchor_x, 0.0);
    let anc_y = safe_f(motion.anchor_y, 0.0);
    let crop_l = safe_f(motion.crop_left, 0.0);
    let crop_r = safe_f(motion.crop_right, 0.0);
    let crop_t = safe_f(motion.crop_top, 0.0);
    let crop_b = safe_f(motion.crop_bottom, 0.0);
    let zoom = (scale_val / 100.0) / fit;
    let zoom_y = scale_y_opt.map(|sy| (sy / 100.0) / fit).unwrap_or(zoom);

    let has_transform = any_transform_kf
        || (zoom - 1.0).abs() > 1e-4
        || (zoom_y - 1.0).abs() > 1e-4
        || pos_x.abs() > 1e-6
        || pos_y.abs() > 1e-6
        || rot.abs() > 1e-6
        || (motion.pitch.is_finite() && motion.pitch.abs() > 1e-6)
        || (motion.yaw.is_finite() && motion.yaw.abs() > 1e-6)
        || anc_x.abs() > 1e-6
        || anc_y.abs() > 1e-6
        || motion.flip_h
        || motion.flip_v;
    let has_crop_kfs = motion.crop_left_keyframes.len() > 1
        || motion.crop_right_keyframes.len() > 1
        || motion.crop_top_keyframes.len() > 1
        || motion.crop_bottom_keyframes.len() > 1;
    let has_crop = has_crop_kfs
        || crop_l.abs() > 1e-6
        || crop_r.abs() > 1e-6
        || crop_t.abs() > 1e-6
        || crop_b.abs() > 1e-6
        || (motion.crop_softness.is_finite() && motion.crop_softness.abs() > 1e-6);
    let has_opacity_kfs = clip.opacity_keyframes.len() > 1;
    let has_opacity = has_opacity_kfs || (opacity.is_finite() && (opacity - 100.0).abs() > 1e-3);
    let has_blend = !blend_mode.is_normal();
    let has_video_fades = clip.fade_in_frames > 0 || clip.fade_out_frames > 0;
    let has_retime_interp = retime_interpolation != RetimeInterpolation::Default;
    if !has_transform
        && !has_crop
        && !has_opacity
        && !has_blend
        && !has_video_fades
        && !has_retime_interp
    {
        return None;
    }

    let mut outer_fields: Vec<ProtoField> = Vec::new();
    let to_frame = |time_sec: f64| -> i64 {
        if !time_sec.is_finite() || !fps.is_finite() {
            return in_frame;
        }
        in_frame.saturating_add((time_sec.max(0.0) * fps).round() as i64)
    };

    if has_transform {
        // Verified Resolve 21.2 Filter 4 (Transform) slot layout:
        // slot 0: param 42 (ZoomX)
        // slot 1: param 43 (ZoomY)
        // slot 2: empty (ZoomRetainAspect)
        // slot 3: param 40 (Pan)
        // slot 4: param 41 (Tilt)
        // slot 5: param 47 (RotationAngle)
        // slot 6: param 48 (AnchorPoint 2D)
        // slot 9: param 50 (FlipX bool)
        // slot 10: param 51 (FlipY bool)
        let mut slots: Vec<Vec<u8>> = vec![Vec::new(); 12];

        slots[0] = if has_scale_kfs {
            let pts: Vec<(i64, f64, KeyframeInterpolation)> = motion
                .scale_keyframes
                .iter()
                .filter(|kf| kf.time_sec.is_finite() && kf.value.is_finite())
                .map(|kf| (to_frame(kf.time_sec), (kf.value / 100.0) / fit, kf.interpolation))
                .collect();
            encode_keyframed_scalar_param(42, &pts)
        } else {
            encode_static_f64_param(42, zoom)
        };

        slots[1] = if has_scale_y_kfs {
            let pts: Vec<(i64, f64, KeyframeInterpolation)> = motion
                .scale_y_keyframes
                .iter()
                .filter(|kf| kf.time_sec.is_finite() && kf.value.is_finite())
                .map(|kf| (to_frame(kf.time_sec), (kf.value / 100.0) / fit, kf.interpolation))
                .collect();
            encode_keyframed_scalar_param(43, &pts)
        } else if has_scale_kfs && scale_y_opt.is_none() {
            let pts: Vec<(i64, f64, KeyframeInterpolation)> = motion
                .scale_keyframes
                .iter()
                .filter(|kf| kf.time_sec.is_finite() && kf.value.is_finite())
                .map(|kf| (to_frame(kf.time_sec), (kf.value / 100.0) / fit, kf.interpolation))
                .collect();
            encode_keyframed_scalar_param(43, &pts)
        } else {
            encode_static_f64_param(43, zoom_y)
        };

        slots[3] = if has_pos_kfs {
            let pts: Vec<(i64, f64, KeyframeInterpolation)> = motion
                .position_keyframes
                .iter()
                .filter(|kf| kf.time_sec.is_finite() && kf.x.is_finite())
                .map(|kf| (to_frame(kf.time_sec), kf.x, kf.interpolation))
                .collect();
            encode_keyframed_scalar_param(40, &pts)
        } else {
            encode_static_f64_param(40, pos_x)
        };

        slots[4] = if has_pos_kfs {
            let pts: Vec<(i64, f64, KeyframeInterpolation)> = motion
                .position_keyframes
                .iter()
                .filter(|kf| kf.time_sec.is_finite() && kf.y.is_finite())
                .map(|kf| (to_frame(kf.time_sec), kf.y, kf.interpolation))
                .collect();
            encode_keyframed_scalar_param(41, &pts)
        } else {
            encode_static_f64_param(41, pos_y)
        };

        slots[5] = if has_rot_kfs {
            let pts: Vec<(i64, f64, KeyframeInterpolation)> = motion
                .rotation_keyframes
                .iter()
                .filter(|kf| kf.time_sec.is_finite() && kf.value.is_finite())
                .map(|kf| (to_frame(kf.time_sec), -kf.value, kf.interpolation))
                .collect();
            encode_keyframed_scalar_param(47, &pts)
        } else {
            encode_static_f64_param(47, -rot)
        };

        if has_anchor_kfs {
            let pts: Vec<(i64, f64, f64, KeyframeInterpolation)> = motion
                .anchor_keyframes
                .iter()
                .filter(|kf| kf.time_sec.is_finite() && kf.x.is_finite() && kf.y.is_finite())
                .map(|kf| (to_frame(kf.time_sec), kf.x, -kf.y, kf.interpolation))
                .collect();
            slots[6] = encode_keyframed_point_param(48, &pts);
        } else if anc_x.abs() > 1e-6 || anc_y.abs() > 1e-6 {
            slots[6] = encode_keyframed_point_param(
                48,
                &[(in_frame, anc_x, -anc_y, KeyframeInterpolation::Linear)],
            );
        }

        if motion.pitch.is_finite() && motion.pitch.abs() > 1e-6 {
            slots[7] = encode_static_f64_param(45, motion.pitch);
        }
        if motion.yaw.is_finite() && motion.yaw.abs() > 1e-6 {
            slots[8] = encode_static_f64_param(46, motion.yaw);
        }
        if motion.flip_h {
            slots[9] = encode_static_bool_param(50, true);
        }
        if motion.flip_v {
            slots[10] = encode_static_bool_param(51, true);
        }

        let mut fields = vec![
            ProtoField::varint(1, 4),
            ProtoField::varint(7, if any_transform_kf { 0 } else { 20 }),
        ];
        for slot_bytes in slots {
            fields.push(ProtoField::bytes(9, slot_bytes));
        }
        outer_fields.push(ProtoField::bytes(1, encode_protobuf(&fields)));
    }

    if has_crop {
        // Resolve Filter 6 (Cropping): params 54=CropLeft, 55=CropRight, 56=CropTop, 57=CropBottom
        // (normalized 0.0..=1.0, static via f3 or animated via compact f10 `0x000C` array)
        let crop_specs: [(u64, f64, &[nle_core::ScalarKeyframe]); 4] = [
            (54, (crop_l / 100.0).clamp(0.0, 1.0), &motion.crop_left_keyframes),
            (55, (crop_r / 100.0).clamp(0.0, 1.0), &motion.crop_right_keyframes),
            (56, (crop_t / 100.0).clamp(0.0, 1.0), &motion.crop_top_keyframes),
            (57, (crop_b / 100.0).clamp(0.0, 1.0), &motion.crop_bottom_keyframes),
        ];
        let mut crop_fields = vec![ProtoField::varint(1, 6)];
        if has_crop_kfs {
            crop_fields.push(ProtoField::varint(7, 0));
        }
        for (pid, val, kfs) in crop_specs {
            if kfs.len() > 1 {
                let pts: Vec<(i64, f64, KeyframeInterpolation)> = kfs
                    .iter()
                    .filter(|k| k.time_sec.is_finite() && k.value.is_finite())
                    .map(|k| {
                        (
                            to_frame(k.time_sec),
                            (k.value / 100.0).clamp(0.0, 1.0),
                            k.interpolation,
                        )
                    })
                    .collect();
                crop_fields.push(ProtoField::bytes(
                    9,
                    encode_keyframed_scalar_param(pid, &pts),
                ));
            } else if val.abs() > 1e-6 {
                crop_fields.push(ProtoField::bytes(9, encode_static_f64_param(pid, val)));
            } else {
                crop_fields.push(ProtoField::bytes(9, Vec::new()));
            }
        }
        if motion.crop_softness.is_finite() && motion.crop_softness.abs() > 1e-6 {
            crop_fields.push(ProtoField::bytes(
                9,
                encode_static_f64_param(58, motion.crop_softness.clamp(-100.0, 100.0)),
            ));
        }
        outer_fields.push(ProtoField::bytes(1, encode_protobuf(&crop_fields)));
    }

    if has_opacity || has_blend {
        // Resolve Filter 2 (Composite):
        // - slot 0: param 0 CompositeMode (varint enum, or empty for Normal)
        // - slot 1: param 1 Opacity (f64le 0..=100 static via f3 or animated via f10)
        let slot0 = if has_blend {
            let kf = encode_protobuf(&[ProtoField::varint(4, blend_mode.to_resolve_code())]);
            let curve = encode_protobuf(&[ProtoField::bytes(1, kf)]);
            encode_protobuf(&[ProtoField::varint(1, 0), ProtoField::bytes(3, curve)])
        } else {
            Vec::new()
        };
        let slot1 = if has_opacity_kfs {
            let pts: Vec<(i64, f64, KeyframeInterpolation)> = clip
                .opacity_keyframes
                .iter()
                .filter(|kf| kf.time_sec.is_finite() && kf.value.is_finite())
                .map(|kf| (to_frame(kf.time_sec), kf.value.clamp(0.0, 100.0), kf.interpolation))
                .collect();
            encode_keyframed_scalar_param(1, &pts)
        } else if has_opacity {
            encode_static_f64_param(1, opacity.clamp(0.0, 100.0))
        } else {
            Vec::new()
        };
        let mut comp_fields = vec![ProtoField::varint(1, 2)];
        if has_opacity_kfs {
            comp_fields.push(ProtoField::varint(7, 14));
        }
        comp_fields.push(ProtoField::bytes(9, slot0));
        comp_fields.push(ProtoField::bytes(9, slot1));
        outer_fields.push(ProtoField::bytes(1, encode_protobuf(&comp_fields)));
    }

    if has_video_fades {
        // Verified Resolve 21.2 Filter 72 (Video Fade Handles):
        // - slot 0: param 137 FadeIn (frames, f64le)
        // - slot 1: param 138 FadeOut (frames, f64le)
        let slot0 = if clip.fade_in_frames > 0 {
            encode_static_f64_param(137, clip.fade_in_frames as f64)
        } else {
            Vec::new()
        };
        let slot1 = if clip.fade_out_frames > 0 {
            encode_static_f64_param(138, clip.fade_out_frames as f64)
        } else {
            Vec::new()
        };
        let fade_fields = vec![
            ProtoField::varint(1, 72),
            ProtoField::varint(3, 6),
            ProtoField::varint(7, 20),
            ProtoField::bytes(9, slot0),
            ProtoField::bytes(9, slot1),
        ];
        outer_fields.push(ProtoField::bytes(1, encode_protobuf(&fade_fields)));
    }

    if has_retime_interp {
        // Resolve Filter 44 (Retime & Scaling): param 91 RetimeProcess enum (1 = Nearest, 2 = Frame Blend, 3 = Optical Flow)
        let enum_val: u64 = match retime_interpolation {
            RetimeInterpolation::FrameSampling => 1,
            RetimeInterpolation::FrameBlending => 2,
            RetimeInterpolation::OpticalFlow => 3,
            RetimeInterpolation::Default => 0,
        };
        if enum_val > 0 {
            let kf = encode_protobuf(&[ProtoField::varint(4, enum_val)]);
            let curve = encode_protobuf(&[ProtoField::bytes(1, kf)]);
            let param = encode_protobuf(&[ProtoField::varint(1, 91), ProtoField::bytes(3, curve)]);
            let retime_fields = vec![ProtoField::varint(1, 44), ProtoField::bytes(9, param)];
            outer_fields.push(ProtoField::bytes(1, encode_protobuf(&retime_fields)));
        }
    }

    let outer = encode_protobuf(&outer_fields);
    Some(encode_wrapper_hex(&outer))
}

/// Encode Resolve audio Inspector filters for `<Sm2TiAudioClip>`:
/// - Filter 124: Audio Volume (param 95 static/f10 dB) + Audio Fade Handles (param 97 FadeIn / param 98 FadeOut frames)
/// - Filter 144: Audio Pan (param 96 static/f10 `-100..=100`)
/// - Filter 134: Audio Pitch (param 140 static semitones)
fn build_audio_effects_payload(clip: &Clip, in_frame: i64, seq_fps: f64) -> Option<String> {
    let has_vol_kfs = clip.volume_keyframes.len() > 1;
    let has_vol = has_vol_kfs || (clip.volume_db.is_finite() && clip.volume_db.abs() > 1e-3);
    let has_fade_in = clip.fade_in_frames > 0;
    let has_fade_out = clip.fade_out_frames > 0;
    let has_pan_kfs = clip.pan_keyframes.len() > 1;
    let has_pan = has_pan_kfs || (clip.pan.is_finite() && clip.pan.abs() > 1e-3);
    let has_pitch = clip.pitch_semitones.is_finite() && clip.pitch_semitones.abs() > 1e-4;
    if !has_vol && !has_fade_in && !has_fade_out && !has_pan && !has_pitch {
        return None;
    }

    let fps = seq_fps.max(1.0);
    let to_frame = |time_sec: f64| -> i64 {
        if !time_sec.is_finite() || !fps.is_finite() {
            return in_frame;
        }
        in_frame.saturating_add((time_sec.max(0.0) * fps).round() as i64)
    };
    let mut outer_fields: Vec<ProtoField> = Vec::new();

    if has_vol || has_fade_in || has_fade_out {
        let slot0 = if has_vol_kfs {
            let pts: Vec<(i64, f64, KeyframeInterpolation)> = clip
                .volume_keyframes
                .iter()
                .filter(|kf| kf.time_sec.is_finite() && kf.value.is_finite())
                .map(|kf| {
                    (
                        to_frame(kf.time_sec),
                        kf.value.clamp(nle_core::AUDIO_SILENCE_DB, 24.0),
                        kf.interpolation,
                    )
                })
                .collect();
            encode_keyframed_scalar_param(95, &pts)
        } else if has_vol {
            encode_static_f64_param(95, clip.volume_db.clamp(nle_core::AUDIO_SILENCE_DB, 24.0))
        } else {
            Vec::new()
        };
        let slot1 = if has_fade_in {
            encode_static_f64_param(97, clip.fade_in_frames as f64)
        } else {
            Vec::new()
        };
        let slot2 = if has_fade_out {
            encode_static_f64_param(98, clip.fade_out_frames as f64)
        } else {
            Vec::new()
        };
        let slot3 = if has_fade_in
            && let Some([x, y]) = clip.fade_in_curve
            && x.is_finite()
            && y.is_finite()
        {
            encode_static_f64be_pair_param(99, x, y)
        } else {
            Vec::new()
        };
        let slot4 = if has_fade_out
            && let Some([x, y]) = clip.fade_out_curve
            && x.is_finite()
            && y.is_finite()
        {
            encode_static_f64be_pair_param(100, x, y)
        } else {
            Vec::new()
        };

        let vol_fields = vec![
            ProtoField::varint(1, 124),
            ProtoField::varint(7, 0),
            ProtoField::bytes(9, slot0),
            ProtoField::bytes(9, slot1),
            ProtoField::bytes(9, slot2),
            ProtoField::bytes(9, slot3),
            ProtoField::bytes(9, slot4),
        ];
        outer_fields.push(ProtoField::bytes(1, encode_protobuf(&vol_fields)));
    }

    if has_pan {
        let slot0 = if has_pan_kfs {
            let pts: Vec<(i64, f64, KeyframeInterpolation)> = clip
                .pan_keyframes
                .iter()
                .filter(|kf| kf.time_sec.is_finite() && kf.value.is_finite())
                .map(|kf| (to_frame(kf.time_sec), kf.value.clamp(-100.0, 100.0), kf.interpolation))
                .collect();
            encode_keyframed_scalar_param(96, &pts)
        } else {
            encode_static_f64_param(96, clip.pan.clamp(-100.0, 100.0))
        };
        let pan_fields = vec![
            ProtoField::varint(1, 144),
            ProtoField::varint(7, 0),
            ProtoField::bytes(9, slot0),
        ];
        outer_fields.push(ProtoField::bytes(1, encode_protobuf(&pan_fields)));
    }

    if has_pitch {
        let clamped = clip.pitch_semitones.clamp(-24.0, 24.0);
        let mut semitones = clamped.trunc() as i64;
        let mut cents = ((clamped - semitones as f64) * 100.0).round() as i64;
        if cents >= 100 {
            semitones += 1;
            cents -= 100;
        } else if cents <= -100 {
            semitones -= 1;
            cents += 100;
        }
        let mut pitch_fields = vec![ProtoField::varint(1, 134), ProtoField::varint(7, 4)];
        if semitones != 0 || cents == 0 {
            pitch_fields.push(ProtoField::bytes(
                9,
                encode_static_int_param(140, semitones),
            ));
        } else {
            pitch_fields.push(ProtoField::bytes(9, Vec::new()));
        }
        if cents != 0 {
            pitch_fields.push(ProtoField::bytes(9, encode_static_int_param(141, cents)));
        }
        outer_fields.push(ProtoField::bytes(1, encode_protobuf(&pitch_fields)));
    }

    let outer = encode_protobuf(&outer_fields);
    Some(encode_wrapper_hex(&outer))
}

/// Determine Resolve `<Sm2TiTransition><Position>` (`1` = head of clip, `2` = cut between two
/// clips, `3` = tail of clip), independent of `<AlignmentType>` (`1` = Start on Edit, `2` = Center
/// on Edit, `3` = End on Edit).
fn resolve_transition_position(
    tr: &nle_core::Transition,
    clips: &[nle_core::Clip],
    align_code: u32,
) -> u32 {
    let edit_frame = match align_code {
        1 => tr.start_frame,
        3 => tr.end_frame,
        _ => (tr.start_frame + tr.end_frame) / 2,
    };
    let tol: i64 = if align_code == 2 { 1 } else { 0 };

    let mut outgoing: Option<(usize, i64)> = None;
    let mut incoming: Option<(usize, i64)> = None;
    for (idx, c) in clips.iter().enumerate() {
        if c.end_frame <= c.start_frame {
            continue;
        }
        let out_dist = (c.end_frame - edit_frame).abs();
        if out_dist <= tol && outgoing.is_none_or(|(_, best)| out_dist < best) {
            outgoing = Some((idx, out_dist));
        }
        let in_dist = (c.start_frame - edit_frame).abs();
        if in_dist <= tol && incoming.is_none_or(|(_, best)| in_dist < best) {
            incoming = Some((idx, in_dist));
        }
    }

    match (outgoing, incoming) {
        (Some((out_i, _)), Some((in_i, _)))
            if out_i != in_i && clips[out_i].end_frame == clips[in_i].start_frame =>
        {
            2
        }
        (Some((_, out_d)), Some((_, in_d))) if out_d != in_d => {
            if out_d < in_d {
                3
            } else {
                1
            }
        }
        (None, Some(_)) => 1,
        (Some(_), None) => 3,
        _ => align_code,
    }
}

/// Parse optional Motion Blur strength (`0.0..=1.0`) from a transition name/effect_id.
/// Examples: `"Push (Motion Blur)"` -> `Some(1.0)`, `"Push Right (Motion Blur 60%)"` -> `Some(0.6)`,
/// `"Push (Motion Blur 0.75)"` -> `Some(0.75)`.
fn parse_transition_motion_blur(combined_lower: &str) -> Option<f64> {
    let idx = combined_lower.find("motion blur")?;
    let after = combined_lower[idx + "motion blur".len()..].trim_start_matches([' ', ':', '=', '(']);
    let num_str: String = after
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    if num_str.is_empty() {
        return Some(1.0);
    }
    let rest = &after[num_str.len()..];
    if let Ok(val) = num_str.parse::<f64>() {
        let normalized = if rest.starts_with('%') || val > 1.0 {
            (val / 100.0).clamp(0.0, 1.0)
        } else {
            val.clamp(0.0, 1.0)
        };
        Some(normalized)
    } else {
        Some(1.0)
    }
}

/// Encode Resolve 21.2 `EffectFiltersBA` for native `Push` (`Filter 100`) or `Slide` (`Filter 98`)
/// with verified direction (`Param 85` for Push, `Param 86` for Slide; `1` = Right) and Motion Blur
/// (`Param 150`, `f64` in `0.0..=1.0`) plus the 36-byte linear progress curve (`Param 139`).
fn build_resolve_push_slide_effect_filters_hex(
    is_slide: bool,
    dur: i64,
    direction_enum: Option<u64>,
    motion_blur: Option<f64>,
) -> String {
    let dir_param_id = if is_slide { 86u64 } else { 85u64 };
    let filter_id = if is_slide { 98u64 } else { 100u64 };

    let dir_entry = match direction_enum.filter(|&d| d > 0) {
        Some(d) => encode_protobuf(&[
            ProtoField {
                number: 1,
                value: ProtoValue::Varint(dir_param_id),
            },
            ProtoField {
                number: 3,
                value: ProtoValue::Bytes(encode_protobuf(&[ProtoField {
                    number: 1,
                    value: ProtoValue::Bytes(encode_protobuf(&[ProtoField {
                        number: 4,
                        value: ProtoValue::Varint(d),
                    }])),
                }])),
            },
        ]),
        None => Vec::new(),
    };

    let blur_entry = match motion_blur.filter(|&b| b > 0.0) {
        Some(b) => encode_protobuf(&[
            ProtoField {
                number: 1,
                value: ProtoValue::Varint(150),
            },
            ProtoField {
                number: 3,
                value: ProtoValue::Bytes(encode_protobuf(&[ProtoField {
                    number: 1,
                    value: ProtoValue::Bytes(encode_protobuf(&[ProtoField {
                        number: 2,
                        value: ProtoValue::Fixed64(b.clamp(0.0, 1.0).to_le_bytes()),
                    }])),
                }])),
            },
        ]),
        None => Vec::new(),
    };

    let mut curve = Vec::with_capacity(36);
    curve.extend_from_slice(&[0xff, 0xff, 0xff, 0xe0]);
    curve.extend_from_slice(&0u32.to_le_bytes());
    curve.extend_from_slice(&0u16.to_le_bytes());
    curve.extend_from_slice(&0x000cu16.to_le_bytes());
    curve.extend_from_slice(&0.0f64.to_le_bytes());
    curve.extend_from_slice(&(dur.max(1) as u32).to_le_bytes());
    curve.extend_from_slice(&0u16.to_le_bytes());
    curve.extend_from_slice(&0x000cu16.to_le_bytes());
    curve.extend_from_slice(&1.0f64.to_le_bytes());

    let curve_entry = encode_protobuf(&[
        ProtoField {
            number: 1,
            value: ProtoValue::Varint(139),
        },
        ProtoField {
            number: 10,
            value: ProtoValue::Bytes(curve),
        },
    ]);

    // Push (Filter 100): 7 slots [dir(85), border, color, _, motion_blur(150), ease, curve(139)]
    // Slide (Filter 98): 8 slots [mode, dir(86), border, color, _, motion_blur(150), ease, curve(139)]
    let mut filter_fields = vec![
        ProtoField {
            number: 1,
            value: ProtoValue::Varint(filter_id),
        },
        ProtoField {
            number: 7,
            value: ProtoValue::Varint(2),
        },
    ];
    if is_slide {
        filter_fields.push(ProtoField {
            number: 9,
            value: ProtoValue::Bytes(Vec::new()),
        });
    }
    filter_fields.extend([
        ProtoField {
            number: 9,
            value: ProtoValue::Bytes(dir_entry),
        },
        ProtoField {
            number: 9,
            value: ProtoValue::Bytes(Vec::new()),
        },
        ProtoField {
            number: 9,
            value: ProtoValue::Bytes(Vec::new()),
        },
        ProtoField {
            number: 9,
            value: ProtoValue::Bytes(Vec::new()),
        },
        ProtoField {
            number: 9,
            value: ProtoValue::Bytes(blur_entry),
        },
        ProtoField {
            number: 9,
            value: ProtoValue::Bytes(Vec::new()),
        },
        ProtoField {
            number: 9,
            value: ProtoValue::Bytes(curve_entry),
        },
    ]);

    let outer = encode_protobuf(&[ProtoField {
        number: 1,
        value: ProtoValue::Bytes(encode_protobuf(&filter_fields)),
    }]);
    encode_wrapper_hex(&outer)
}

fn encode_fusion_transition_fields_blob(template_path: &str) -> String {
    let f1 = encode_protobuf(&[ProtoField::bytes(4, template_path.as_bytes().to_vec())]);
    let f2: Vec<u8> = vec![
        0x00, 0x00, 0x00, 0x2c, 0x78, 0x9c, 0x63, 0x66, 0x60, 0x64, 0x00, 0x01, 0xe1, 0xf9, 0x13,
        0x0d, 0x18, 0x08, 0x00, 0x00, 0x32, 0xb5, 0x01, 0x78,
    ];
    encode_wrapper_hex(&encode_protobuf(&[
        ProtoField::bytes(1, f1),
        ProtoField::bytes(2, f2),
    ]))
}

fn build_resolve_transition_xml(
    tr: &nle_core::Transition,
    clips: &[nle_core::Clip],
    tc_offset: i64,
    is_audio: bool,
) -> Option<(String, bool)> {
    let dur = tr.end_frame - tr.start_frame;
    if dur <= 0 {
        return None;
    }
    let id_lower = tr.effect_id.to_ascii_lowercase();
    let nm_lower = tr.name.to_ascii_lowercase();

    let (pretty_type, approximated, fusion_target): (&str, bool, Option<(&str, &str)>) = if is_audio
    {
        if id_lower.contains("exponential")
            || nm_lower.contains("exponential")
            || id_lower.contains("-3db")
            || nm_lower.contains("-3db")
            || id_lower.contains("-3 db")
            || nm_lower.contains("-3 db")
        {
            ("Cross Fade -3DB", false, None)
        } else if id_lower.contains("constant gain")
            || nm_lower.contains("constant gain")
            || id_lower.contains("0db")
            || nm_lower.contains("0db")
            || id_lower.contains("0 db")
            || nm_lower.contains("0 db")
            || id_lower.contains("custom fade")
            || nm_lower.contains("custom fade")
        {
            ("Cross Fade 0DB", false, None)
        } else if id_lower.contains("constant power")
            || nm_lower.contains("constant power")
            || id_lower.contains("+3db")
            || nm_lower.contains("+3db")
            || id_lower.contains("+3 db")
            || nm_lower.contains("+3 db")
            || id_lower.contains("cross fade")
            || nm_lower.contains("cross fade")
            || id_lower.contains("fade")
            || nm_lower.contains("fade")
        {
            ("Cross Fade +3DB", false, None)
        } else {
            ("Cross Fade +3DB", true, None)
        }
    } else if id_lower.contains("dip to black")
        || nm_lower.contains("dip to black")
        || id_lower.contains("dip to white")
        || nm_lower.contains("dip to white")
        || id_lower.contains("dip to color")
        || nm_lower.contains("dip to color")
        || id_lower.contains("fade to color")
        || nm_lower.contains("fade to color")
        || id_lower.contains("impact_blur_to_color")
        || id_lower.contains("impact_dip_to_black")
        || id_lower.contains("impact_dip_to_white")
    {
        ("Dip To Color Dissolve", false, None)
    } else if id_lower.contains("non-additive")
        || nm_lower.contains("non-additive")
        || id_lower.contains("non additive")
        || nm_lower.contains("non additive")
    {
        ("Non-Additive Dissolve", false, None)
    } else if id_lower.contains("additive dissolve") || nm_lower.contains("additive dissolve") {
        ("Additive Dissolve", false, None)
    } else if id_lower.contains("smooth cut")
        || nm_lower.contains("smooth cut")
        || id_lower.contains("morph cut")
        || nm_lower.contains("morph cut")
        || id_lower.contains("morphcut")
        || id_lower.contains("flow")
        || nm_lower.contains("flow")
    {
        ("Smooth Cut", false, None)
    } else if id_lower.contains("wipe") || nm_lower.contains("wipe") {
        ("Edge Wipe", false, None)
    } else if id_lower.contains("push") || nm_lower.contains("push") {
        ("Push", false, None)
    } else if id_lower.contains("slide") || nm_lower.contains("slide") {
        ("Slide", false, None)
    } else if id_lower.contains("blur dissolve")
        || nm_lower.contains("blur dissolve")
        || id_lower.contains("blur_dissolve")
    {
        ("Blur Dissolve", false, None)
    } else if id_lower.contains("zoom blur")
        || nm_lower.contains("zoom blur")
        || id_lower.contains("zoom_blur")
    {
        (
            "Fusion Transition",
            false,
            Some(("Zoom Blur", "Templates/Edit/Transitions/Zoom Blur")),
        )
    } else if id_lower.contains("cross dissolve")
        || nm_lower.contains("cross dissolve")
        || id_lower.contains("film dissolve")
        || nm_lower.contains("film dissolve")
        || id_lower.contains("dissolve")
        || nm_lower.contains("dissolve")
        || id_lower.contains("fade")
        || nm_lower.contains("fade")
    {
        ("Cross Dissolve", false, None)
    } else {
        ("Cross Dissolve", true, None)
    };

    let align_code = match tr.alignment.as_str() {
        "start" => 1,
        "end" => 3,
        _ => 2,
    };
    let pos_code = resolve_transition_position(tr, clips, align_code);
    let abs_start = tc_offset + tr.start_frame.max(0);
    let db_id = Uuid::new_v4();

    let ef_xml = if !is_audio && matches!(pretty_type, "Push" | "Slide") {
        let combined = format!("{nm_lower} {id_lower}");
        let explicit_dir = tr.parameters.get("direction").and_then(|d| {
            let trimmed = d.trim().to_ascii_lowercase();
            match trimmed.as_str() {
                "left" => Some(0u64),
                "right" => Some(1u64),
                "up" => Some(2u64),
                "down" => Some(3u64),
                other => other.parse::<u64>().ok().filter(|&v| v <= 3),
            }
        });
        let has_word = |w: &str| {
            combined
                .split(|c: char| !c.is_ascii_alphanumeric())
                .any(|tok| tok == w)
        };
        let direction_enum = explicit_dir.or_else(|| {
            if has_word("right")
                || combined.contains("pushright")
                || combined.contains("slideright")
            {
                Some(1u64)
            } else if has_word("up")
                || combined.contains("pushup")
                || combined.contains("slideup")
            {
                Some(2u64)
            } else if has_word("down")
                || combined.contains("pushdown")
                || combined.contains("slidedown")
            {
                Some(3u64)
            } else {
                None
            }
        });
        let motion_blur = tr
            .parameters
            .get("motion_blur")
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|v| v.is_finite() && *v > 0.0)
            .or_else(|| {
                parse_transition_motion_blur(&combined).filter(|&v| v.is_finite() && v > 0.0)
            });
        if direction_enum.is_some_and(|d| d > 0) || motion_blur.is_some() {
            let ef_hex = build_resolve_push_slide_effect_filters_hex(
                pretty_type == "Slide",
                dur,
                direction_enum,
                motion_blur,
            );
            format!("<EffectFiltersBA>{ef_hex}</EffectFiltersBA>")
        } else {
            "<EffectFiltersBA/>".to_string()
        }
    } else {
        "<EffectFiltersBA/>".to_string()
    };

    let (fields_blob_xml, name_xml) = if let Some((disp_name, tpl_path)) = fusion_target {
        let fb_hex = encode_fusion_transition_fields_blob(tpl_path);
        let escaped_name = xml_escape(disp_name);
        (
            format!("<FieldsBlob>{fb_hex}</FieldsBlob>"),
            format!("<Name>{escaped_name}</Name>"),
        )
    } else {
        (
            "<FieldsBlob/>".to_string(),
            "<Name>Transition</Name>".to_string(),
        )
    };

    Some((
        format!(
            "<Sm2TiTransition DbId=\"{db_id}\">{fields_blob_xml}<PrettyType>{pretty_type}</PrettyType>{name_xml}<Start>{abs_start}</Start><Duration>{dur}</Duration><LinkedItemSync/><WasDisbanded>false</WasDisbanded><MarkersBA/><UiMemento>0</UiMemento><Flags>0</Flags><PriorityIndex>0</PriorityIndex>{ef_xml}<ImportExportMetadataBA/><RenderTextEnabled>true</RenderTextEnabled><RenderTextGanged>true</RenderTextGanged><RenderTextPrefixed>true</RenderTextPrefixed><AlignmentType>{align_code}</AlignmentType><Position>{pos_code}</Position></Sm2TiTransition>"
        ),
        approximated,
    ))
}

fn build_track_xml(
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
fn infer_multicam_default_audio_angle(seq: &Sequence) -> String {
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
fn consolidate_multicam_audio_tracks(seq: &Sequence) -> Vec<nle_core::Track> {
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
fn inject_child_folders_into_blob(blob_hex: &str, child_folder_ids: &[String]) -> String {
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

fn resolve_bin_zip_path<'a>(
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

fn path_key(path: &str, fallback_name: &str) -> String {
    let raw = if path.is_empty() { fallback_name } else { path };
    raw.replace('\\', "/").to_ascii_lowercase()
}

fn replace_first_child_in_tag(
    xml: &str,
    container_tag: &str,
    child_tag: &str,
    new_inner: &str,
) -> String {
    let Some((_, container_open_end, _)) = find_open_tag(xml, container_tag, 0) else {
        return xml.to_string();
    };
    let Some((_, open_end, close_start, _)) = find_paired_tag(xml, child_tag, container_open_end)
    else {
        return xml.to_string();
    };
    let mut out = String::with_capacity(xml.len() - (close_start - open_end) + new_inner.len());
    out.push_str(&xml[..open_end]);
    out.push_str(new_inner);
    out.push_str(&xml[close_start..]);
    out
}

fn find_first_hex_fields_blob_after_tag(xml: &str, container_tag: &str) -> Option<(usize, usize)> {
    let (_, container_open_end, _) = find_open_tag(xml, container_tag, 0)?;
    let (_, open_end, close_start, _) = find_paired_tag(xml, "FieldsBlob", container_open_end)?;
    if open_end < close_start
        && xml[open_end..close_start]
            .bytes()
            .all(|b| b.is_ascii_hexdigit())
    {
        Some((open_end, close_start))
    } else {
        None
    }
}

fn find_immediate_mp_clip_fields_blob(xml: &str) -> Option<(usize, usize)> {
    let v = find_open_tag(xml, "Sm2MpVideoClip", 0);
    let a = find_open_tag(xml, "Sm2MpAudioClip", 0);
    let (_, open_end, _) = match (v, a) {
        (Some(v), Some(a)) => {
            if v.0 <= a.0 {
                v
            } else {
                a
            }
        }
        (Some(v), None) => v,
        (None, Some(a)) => a,
        (None, None) => return None,
    };
    let after_ws = open_end + (xml[open_end..].len() - xml[open_end..].trim_start().len());
    if !xml[after_ws..].starts_with("<FieldsBlob>") {
        return None;
    }
    let val_start = after_ws + "<FieldsBlob>".len();
    let val_end = val_start + xml[val_start..].find("</FieldsBlob>")?;
    if val_start < val_end
        && xml[val_start..val_end]
            .bytes()
            .all(|b| b.is_ascii_hexdigit())
    {
        Some((val_start, val_end))
    } else {
        None
    }
}

fn strip_mp_clip_elements(xml: &str) -> String {
    let mut out = String::with_capacity(xml.len());
    let mut pos = 0;
    while let Some(rel) = xml[pos..].find("<Element>") {
        let start = pos + rel;
        let after_open = start + "<Element>".len();
        let ws_len = xml[after_open..].len() - xml[after_open..].trim_start().len();
        let inner_start = after_open + ws_len;
        let matched_tag = ["Sm2MpVideoClip", "Sm2MpAudioClip", "Sm2MpTimelineClip"]
            .iter()
            .copied()
            .find(|tag| {
                xml[inner_start..]
                    .strip_prefix('<')
                    .and_then(|s| s.strip_prefix(tag))
                    .is_some_and(|rest| {
                        matches!(
                            rest.as_bytes().first().copied(),
                            Some(b'>' | b'/' | b' ' | b'\t' | b'\r' | b'\n')
                        )
                    })
            });
        if let Some(tag) = matched_tag {
            let close_tag = format!("</{tag}>");
            if let Some(close_rel) = xml[inner_start..].find(&close_tag) {
                let after_close_tag = inner_start + close_rel + close_tag.len();
                let ws2_len =
                    xml[after_close_tag..].len() - xml[after_close_tag..].trim_start().len();
                let end_elem_start = after_close_tag + ws2_len;
                if xml[end_elem_start..].starts_with("</Element>") {
                    out.push_str(&xml[pos..start]);
                    pos = end_elem_start + "</Element>".len();
                    continue;
                }
            }
        }
        out.push_str(&xml[pos..after_open]);
        pos = after_open;
    }
    out.push_str(&xml[pos..]);
    out
}

/// Find the next opening tag `<{tag}...>` starting at or after `from`.
/// Returns `(tag_start, open_end_exclusive, is_self_closing)`.
fn find_open_tag(xml: &str, tag: &str, from: usize) -> Option<(usize, usize, bool)> {
    let bytes = xml.as_bytes();
    let tag_bytes = tag.as_bytes();
    let mut pos = from;
    while let Some(rel) = xml[pos..].find('<') {
        let start = pos + rel;
        let name_start = start + 1;
        let name_end = name_start + tag_bytes.len();
        if name_end <= bytes.len() && &bytes[name_start..name_end] == tag_bytes {
            let next = bytes.get(name_end).copied();
            if matches!(next, Some(b'>' | b'/' | b' ' | b'\t' | b'\r' | b'\n'))
                && let Some(gt_rel) = xml[name_end..].find('>')
            {
                let gt_pos = name_end + gt_rel;
                let before_gt = xml[name_end..gt_pos].trim_end();
                let is_self_closing = before_gt.ends_with('/');
                return Some((start, gt_pos + 1, is_self_closing));
            }
        }
        pos = start + 1;
    }
    None
}

/// Find the first paired `<{tag}...>...</{tag}>` element.
/// Returns `(start, open_end, close_start, close_end)`.
fn find_paired_tag(xml: &str, tag: &str, from: usize) -> Option<(usize, usize, usize, usize)> {
    let close_pat = format!("</{tag}>");
    let mut pos = from;
    while let Some((start, open_end, is_self_closing)) = find_open_tag(xml, tag, pos) {
        if is_self_closing {
            pos = open_end;
            continue;
        }
        let close_rel = xml[open_end..].find(&close_pat)?;
        let close_start = open_end + close_rel;
        let close_end = close_start + close_pat.len();
        return Some((start, open_end, close_start, close_end));
    }
    None
}

/// Find the first self-closing `<{tag}.../>` element.
fn find_self_closing_tag(xml: &str, tag: &str, from: usize) -> Option<(usize, usize)> {
    let mut pos = from;
    while let Some((start, open_end, is_self_closing)) = find_open_tag(xml, tag, pos) {
        if is_self_closing {
            return Some((start, open_end));
        }
        pos = open_end;
    }
    None
}

fn extract_elements_by_tag(xml: &str, tag: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut pos = 0;
    while let Some((start, _, _, close_end)) = find_paired_tag(xml, tag, pos) {
        out.push(xml[start..close_end].to_string());
        pos = close_end;
    }
    out
}

fn extract_tag_inner(xml: &str, tag: &str) -> Option<String> {
    let (_, open_end, close_start, _) = find_paired_tag(xml, tag, 0)?;
    Some(xml[open_end..close_start].to_string())
}

fn extract_attr(xml: &str, tag: &str, attr: &str) -> Option<String> {
    let (start, open_end, _) = find_open_tag(xml, tag, 0)?;
    let header = &xml[start..open_end];
    let needle = format!("{attr}=\"");
    let attr_pos = header.find(&needle)?;
    let val_start = attr_pos + needle.len();
    let val_end = val_start + header[val_start..].find('"')?;
    Some(header[val_start..val_end].to_string())
}

fn replace_root_db_id(xml: &str, new_id: &str) -> String {
    let needle = "DbId=\"";
    if let Some(attr_pos) = xml.find(needle) {
        let val_start = attr_pos + needle.len();
        if let Some(rel_end) = xml[val_start..].find('"') {
            let val_end = val_start + rel_end;
            let mut out = String::with_capacity(xml.len() + new_id.len());
            out.push_str(&xml[..val_start]);
            out.push_str(new_id);
            out.push_str(&xml[val_end..]);
            return out;
        }
    }
    xml.to_string()
}

fn replace_attr_first(xml: &str, tag: &str, attr: &str, new_val: &str) -> String {
    let Some((start, open_end, _)) = find_open_tag(xml, tag, 0) else {
        return xml.to_string();
    };
    let header = &xml[start..open_end];
    let needle = format!("{attr}=\"");
    if let Some(attr_rel) = header.find(&needle) {
        let val_start = start + attr_rel + needle.len();
        if let Some(rel_end) = xml[val_start..open_end].find('"') {
            let val_end = val_start + rel_end;
            let mut out = String::with_capacity(xml.len() + new_val.len());
            out.push_str(&xml[..val_start]);
            out.push_str(new_val);
            out.push_str(&xml[val_end..]);
            return out;
        }
    }
    xml.to_string()
}

enum EarliestTagMatch {
    Paired(usize, usize, usize, usize),
    SelfClosing(usize, usize),
}

fn find_earliest_tag(xml: &str, tag: &str) -> Option<EarliestTagMatch> {
    let paired = find_paired_tag(xml, tag, 0);
    let self_closing = find_self_closing_tag(xml, tag, 0);
    match (paired, self_closing) {
        (Some(p), Some(s)) => {
            if s.0 < p.0 {
                Some(EarliestTagMatch::SelfClosing(s.0, s.1))
            } else {
                Some(EarliestTagMatch::Paired(p.0, p.1, p.2, p.3))
            }
        }
        (Some(p), None) => Some(EarliestTagMatch::Paired(p.0, p.1, p.2, p.3)),
        (None, Some(s)) => Some(EarliestTagMatch::SelfClosing(s.0, s.1)),
        (None, None) => None,
    }
}

fn set_child_text(xml: &str, tag: &str, value: &str) -> String {
    match find_earliest_tag(xml, tag) {
        Some(EarliestTagMatch::Paired(start, _, _, close_end)) => {
            let mut out = String::with_capacity(xml.len() + value.len());
            out.push_str(&xml[..start]);
            out.push('<');
            out.push_str(tag);
            out.push('>');
            out.push_str(value);
            out.push_str("</");
            out.push_str(tag);
            out.push('>');
            out.push_str(&xml[close_end..]);
            out
        }
        Some(EarliestTagMatch::SelfClosing(start, open_end)) => {
            let mut out = String::with_capacity(xml.len() + value.len() + tag.len() + 3);
            out.push_str(&xml[..start]);
            out.push('<');
            out.push_str(tag);
            out.push('>');
            out.push_str(value);
            out.push_str("</");
            out.push_str(tag);
            out.push('>');
            out.push_str(&xml[open_end..]);
            out
        }
        None => xml.to_string(),
    }
}

fn set_tag_inner(xml: &str, tag: &str, inner: &str) -> String {
    match find_earliest_tag(xml, tag) {
        Some(EarliestTagMatch::Paired(_, open_end, close_start, _)) => {
            let mut out = String::with_capacity(xml.len() + inner.len());
            out.push_str(&xml[..open_end]);
            out.push_str(inner);
            out.push_str(&xml[close_start..]);
            out
        }
        Some(EarliestTagMatch::SelfClosing(start, open_end)) => {
            let mut out = String::with_capacity(xml.len() + inner.len() + tag.len() + 3);
            out.push_str(&xml[..start]);
            out.push('<');
            out.push_str(tag);
            out.push('>');
            out.push_str(inner);
            out.push_str("</");
            out.push_str(tag);
            out.push('>');
            out.push_str(&xml[open_end..]);
            out
        }
        None => xml.to_string(),
    }
}

fn replace_or_insert_block(
    xml: &str,
    tag: &str,
    replacement: &str,
    closing_parent: &str,
) -> String {
    match find_earliest_tag(xml, tag) {
        Some(EarliestTagMatch::Paired(start, _, _, close_end)) => {
            let mut out = String::with_capacity(xml.len() + replacement.len());
            out.push_str(&xml[..start]);
            out.push_str(replacement);
            out.push_str(&xml[close_end..]);
            out
        }
        Some(EarliestTagMatch::SelfClosing(start, open_end)) => {
            let mut out = String::with_capacity(xml.len() + replacement.len());
            out.push_str(&xml[..start]);
            out.push_str(replacement);
            out.push_str(&xml[open_end..]);
            out
        }
        None => {
            if let Some(pos) = xml.rfind(closing_parent) {
                let mut out = String::with_capacity(xml.len() + replacement.len());
                out.push_str(&xml[..pos]);
                out.push_str(replacement);
                out.push_str(&xml[pos..]);
                out
            } else {
                xml.to_string()
            }
        }
    }
}

fn remove_tag_block(xml: &str, tag: &str) -> String {
    match find_earliest_tag(xml, tag) {
        Some(EarliestTagMatch::Paired(start, _, _, close_end)) => {
            let mut out = String::with_capacity(xml.len());
            out.push_str(&xml[..start]);
            out.push_str(&xml[close_end..]);
            out
        }
        Some(EarliestTagMatch::SelfClosing(start, open_end)) => {
            let mut out = String::with_capacity(xml.len());
            out.push_str(&xml[..start]);
            out.push_str(&xml[open_end..]);
            out
        }
        None => xml.to_string(),
    }
}

fn build_subtitle_track_xml(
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

#[cfg(test)]
mod tests {
    use super::*;
    use nle_core::{MotionTransform, Transition};

    fn make_clip(start: i64, end: i64) -> Clip {
        Clip {
            start_frame: start,
            end_frame: end,
            ..Default::default()
        }
    }

    #[test]
    fn resolve_transition_position_handles_short_clips_and_one_frame_gaps() {
        // End-on-Edit transition [0, 25] on short clip [0, 25] adjacent to [25, 100] -> Position 2 (cut)
        let short_clips = vec![make_clip(0, 25), make_clip(25, 100)];
        let end_on_edit = Transition {
            name: "Cross Dissolve".into(),
            effect_id: "Cross Dissolve".into(),
            start_frame: 0,
            end_frame: 25,
            alignment: "end".into(),
            ..Default::default()
        };
        assert_eq!(resolve_transition_position(&end_on_edit, &short_clips, 3), 2);

        // Tail fade-out [75, 100] on [0, 100] next to 1-frame gap [100, 101] + [101, 200] -> Position 3 (tail)
        let gap_clips = vec![make_clip(0, 100), make_clip(101, 200)];
        let tail_fade = Transition {
            name: "Cross Dissolve".into(),
            effect_id: "Cross Dissolve".into(),
            start_frame: 75,
            end_frame: 100,
            alignment: "end".into(),
            ..Default::default()
        };
        assert_eq!(resolve_transition_position(&tail_fade, &gap_clips, 3), 3);

        // Centered odd-duration cut transition [87, 112] on cut 100 between [0, 100] and [100, 200] -> Position 2
        let adj_clips = vec![make_clip(0, 100), make_clip(100, 200)];
        let odd_center = Transition {
            name: "Cross Dissolve".into(),
            effect_id: "Cross Dissolve".into(),
            start_frame: 87,
            end_frame: 112,
            alignment: "center".into(),
            ..Default::default()
        };
        assert_eq!(resolve_transition_position(&odd_center, &adj_clips, 2), 2);
    }

    #[test]
    fn resolve_transition_push_slide_direction_blur_and_blur_dissolve_zoom_blur() {
        let clips = vec![make_clip(0, 100), make_clip(100, 200)];

        // 1. Explicit "left" parameter must NOT be overridden by "Right" in the name
        let mut tr_left = Transition {
            name: "Push Right".into(),
            effect_id: "Push Right".into(),
            start_frame: 88,
            end_frame: 112,
            alignment: "center".into(),
            ..Default::default()
        };
        tr_left
            .parameters
            .insert("direction".into(), "left".into());
        let (xml_left, approx) = build_resolve_transition_xml(&tr_left, &clips, 0, false).unwrap();
        assert!(!approx);
        assert!(xml_left.contains("<PrettyType>Push</PrettyType>"));
        assert!(
            xml_left.contains("<EffectFiltersBA/>"),
            "explicit left direction without blur must emit empty EffectFiltersBA, got: {xml_left}"
        );

        // 2. Premiere degree angles ("90", "180", "270") must be rejected as Resolve direction enums
        for deg in ["90", "180", "270"] {
            let mut tr_deg = Transition {
                name: "Push".into(),
                effect_id: "Push".into(),
                start_frame: 88,
                end_frame: 112,
                alignment: "center".into(),
                ..Default::default()
            };
            tr_deg.parameters.insert("direction".into(), deg.into());
            let (xml_deg, _) = build_resolve_transition_xml(&tr_deg, &clips, 0, false).unwrap();
            assert!(
                xml_deg.contains("<EffectFiltersBA/>"),
                "degree angle {deg} must not emit EffectFiltersBA, got: {xml_deg}"
            );
        }

        // 3. 0% motion blur in name must NOT emit EffectFiltersBA
        let tr_zero_blur = Transition {
            name: "Push (Motion Blur 0%)".into(),
            effect_id: "Push (Motion Blur 0%)".into(),
            start_frame: 88,
            end_frame: 112,
            alignment: "center".into(),
            ..Default::default()
        };
        let (xml_zb, _) = build_resolve_transition_xml(&tr_zero_blur, &clips, 0, false).unwrap();
        assert!(
            xml_zb.contains("<EffectFiltersBA/>"),
            "0% motion blur must not emit EffectFiltersBA, got: {xml_zb}"
        );

        // 4. "Slide Up" falls back to direction enum 2 when no explicit parameter is set
        let tr_up = Transition {
            name: "Slide Up".into(),
            effect_id: "Slide Up".into(),
            start_frame: 88,
            end_frame: 112,
            alignment: "center".into(),
            ..Default::default()
        };
        let (xml_up, _) = build_resolve_transition_xml(&tr_up, &clips, 0, false).unwrap();
        assert!(xml_up.contains("<PrettyType>Slide</PrettyType>"));
        assert!(!xml_up.contains("<EffectFiltersBA/>"));

        // 5. Blur Dissolve maps natively without falling through to Cross Dissolve
        let tr_bd = Transition {
            name: "Blur Dissolve".into(),
            effect_id: "resolve.transition.blur_dissolve".into(),
            start_frame: 88,
            end_frame: 112,
            alignment: "center".into(),
            ..Default::default()
        };
        let (xml_bd, approx_bd) = build_resolve_transition_xml(&tr_bd, &clips, 0, false).unwrap();
        assert!(!approx_bd);
        assert!(xml_bd.contains("<PrettyType>Blur Dissolve</PrettyType>"));

        // 6. Zoom Blur maps to Fusion Transition with Templates/Edit/Transitions/Zoom Blur FieldsBlob
        let tr_zoom = Transition {
            name: "Zoom Blur".into(),
            effect_id: "resolve.transition.zoom_blur".into(),
            start_frame: 88,
            end_frame: 112,
            alignment: "center".into(),
            ..Default::default()
        };
        let (xml_zoom, approx_zoom) =
            build_resolve_transition_xml(&tr_zoom, &clips, 0, false).unwrap();
        assert!(!approx_zoom);
        assert!(xml_zoom.contains("<PrettyType>Fusion Transition</PrettyType>"));
        assert!(xml_zoom.contains("<Name>Zoom Blur</Name>"));
        let doc = roxmltree::Document::parse(&xml_zoom).unwrap();
        let fb_hex = doc
            .descendants()
            .find(|n| n.has_tag_name("FieldsBlob"))
            .and_then(|n| n.text())
            .expect("Fusion Transition FieldsBlob");
        let raw = decode_wrapper_hex(fb_hex).expect("decode wrapper");
        let outer = decode_protobuf(&raw).expect("decode outer");
        let f1_bytes = outer
            .iter()
            .find_map(|f| match (f.number, &f.value) {
                (1, ProtoValue::Bytes(b)) => Some(b.as_slice()),
                _ => None,
            })
            .expect("f1");
        let inner = decode_protobuf(f1_bytes).expect("decode inner");
        let tpl = inner
            .iter()
            .find_map(|f| match (f.number, &f.value) {
                (4, ProtoValue::Bytes(b)) => std::str::from_utf8(b).ok(),
                _ => None,
            })
            .expect("f1.f4 template path");
        assert_eq!(tpl, "Templates/Edit/Transitions/Zoom Blur");
    }

    #[test]
    fn video_effects_payload_guards_nonfinite_pitch_yaw_crop_softness_and_clamps_softness() {
        let nonfinite_clip = Clip {
            motion: MotionTransform {
                pitch: f64::NAN,
                yaw: f64::INFINITY,
                crop_softness: f64::NEG_INFINITY,
                ..Default::default()
            },
            ..Default::default()
        };
        assert!(
            build_video_effects_payload(&nonfinite_clip, 0, 25.0, (1920, 1080), 1.0, (1920, 1080))
                .is_none(),
            "non-finite pitch/yaw/crop_softness must not trigger Filter 4 / Filter 6"
        );

        let extreme_soft_clip = Clip {
            motion: MotionTransform {
                crop_softness: -250.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let hex = build_video_effects_payload(
            &extreme_soft_clip,
            0,
            25.0,
            (1920, 1080),
            1.0,
            (1920, 1080),
        )
        .expect("payload for extreme crop_softness");
        let raw = decode_wrapper_hex(&hex).unwrap();
        let outer = decode_protobuf(&raw).unwrap();
        let f6_bytes = outer
            .iter()
            .find_map(|f| match (f.number, &f.value) {
                (1, ProtoValue::Bytes(b)) => Some(b.as_slice()),
                _ => None,
            })
            .unwrap();
        let f6 = decode_protobuf(f6_bytes).unwrap();
        let param58_val = f6
            .iter()
            .filter(|f| f.number == 9)
            .find_map(|f| {
                let ProtoValue::Bytes(pb) = &f.value else {
                    return None;
                };
                let pf = decode_protobuf(pb).ok()?;
                let pid = pf.iter().find_map(|x| match (x.number, &x.value) {
                    (1, ProtoValue::Varint(v)) => Some(*v),
                    _ => None,
                })?;
                if pid != 58 {
                    return None;
                }
                let curve = pf.iter().find_map(|x| match (x.number, &x.value) {
                    (3, ProtoValue::Bytes(b)) => Some(b.as_slice()),
                    _ => None,
                })?;
                let cf = decode_protobuf(curve).ok()?;
                let kf = cf.iter().find_map(|x| match (x.number, &x.value) {
                    (1, ProtoValue::Bytes(b)) => Some(b.as_slice()),
                    _ => None,
                })?;
                let kff = decode_protobuf(kf).ok()?;
                kff.iter().find_map(|x| match (x.number, &x.value) {
                    (2, ProtoValue::Fixed64(arr)) => Some(f64::from_le_bytes(*arr)),
                    _ => None,
                })
            })
            .expect("Param 58");
        assert!((param58_val - (-100.0)).abs() < 1e-6);
    }
}

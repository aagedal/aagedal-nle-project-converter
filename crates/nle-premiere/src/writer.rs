use base64::Engine as _;
use crate::escape_premiere_prop_tag;
use crate::text::{
    PREMIERE_TITLE_BOX_H, PREMIERE_TITLE_BOX_W, encode_premiere_formatted_text_b64_with_hash,
    premiere_binary_hash, premiere_binary_hash_b64,
};
use flate2::Compression;
use flate2::write::GzEncoder;
use nle_core::{
    ADOBE_TICKS_PER_SECOND, AUDIO_SILENCE_DB, AlphaMode, BlendMode, Clip, ClipSourceKind,
    ConversionMessage, ConversionOptions, ConversionReport, CustomMetadataType, DataLevels,
    KeyframeInterpolation, LumetriData, Marker, MediaAsset, MediaKind, MotionTransform, NleError,
    NleFormat, NleResult, PointKeyframe, Project, ProjectBin, ProjectWriter, Rational,
    RetimeInterpolation, ScalarKeyframe, Sequence, SequenceKind, Severity, SpeedKeyframe,
    SubtitleTrack, TitleData, TitleKind, Track, TrackKind, Transition, clamped_speed_ease_handles,
    flatten_nested_and_multicam_clips,
};
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Write;
use std::path::Path;
use uuid::Uuid;

// ── Adobe Premiere Pro 2026 ClassIDs & MediaType GUIDs ─────────────────

const MEDIA_TYPE_VIDEO: &str = "228cda18-3625-4d2d-951e-348879e4ed93";
const MEDIA_TYPE_AUDIO: &str = "80b8e3d5-6dca-4195-aefb-cb5f407ab009";
const MEDIA_TYPE_DATA: &str = "d8143ffe-eec4-4d2a-a909-d5f7bf094dc5";
const EDITING_MODE_GUID: &str = "795454d9-d3c2-429d-9474-923ab13b7018";
const DEF_MAPPING_ID: &str = "0551e2a0-6da1-4691-800e-b3ded5ca94f7";

const START_KF_SENTINEL: &str = "-91445760000000000";
const TICKS_PER_48KHZ_SAMPLE: i64 = 5_292_000;

const LAYOUT_MONO: &str = r#"[{"channellabel":0}]"#;
const LAYOUT_STEREO: &str = r#"[{"channellabel":100},{"channellabel":101}]"#;
const LAYOUT_51: &str = r#"[{"channellabel":100},{"channellabel":101},{"channellabel":102},{"channellabel":103},{"channellabel":104},{"channellabel":105}]"#;

fn premiere_channel_type_and_layout(channels: u32) -> (u32, &'static str) {
    match channels {
        1 => (0, LAYOUT_MONO),
        6 => (2, LAYOUT_51),
        _ => (1, LAYOUT_STEREO),
    }
}

const COLOR_SPACE_709_8BIT: &str = r#"{"baseColorProfile":{"colorProfileData":"AQAAAGQAAAA=","colorProfileName":"BT.709,8-bit,Display-Referred"},"baseProfileType":1,"colorSpaceMetadata":{"peakLuminance":100}}"#;
const COLOR_MGMT_PROJECT: &str =
    r#"{"enableLogColorManagement":2,"graphicsWhiteLuminance":203,"lutInterpolationMethod":1}"#;
const COLOR_MGMT_SEQ: &str = r#"{"autoToneMapEnabled":true,"enableLogColorManagement":2,"graphicsWhiteLuminance":203,"lutInterpolationMethod":1}"#;

pub struct PremiereWriter;

impl ProjectWriter for PremiereWriter {
    fn format(&self) -> NleFormat {
        NleFormat::PremierePro
    }

    fn write_file(
        &self,
        project: &Project,
        output_path: &Path,
        options: &ConversionOptions,
    ) -> NleResult<ConversionReport> {
        write_prproj_file(project, output_path, options)
    }
}

/// Write a native gzip-compressed Adobe Premiere Pro 2026 `.prproj` file directly from the IR.
pub fn write_prproj_file(
    project: &Project,
    output_path: &Path,
    options: &ConversionOptions,
) -> NleResult<ConversionReport> {
    let (xml, mut report) = build_prproj_xml(project, options)?;
    report.output_path = output_path.to_string_lossy().into_owned();

    nle_core::atomic_write_with(output_path, |file| -> NleResult<()> {
        let mut encoder = GzEncoder::new(file, Compression::default());
        encoder
            .write_all(xml.as_bytes())
            .map_err(|e| NleError::Archive(format!("Failed to gzip .prproj: {e}")))?;
        encoder
            .finish()
            .map_err(|e| NleError::Archive(format!("Failed to finish gzip .prproj: {e}")))?;
        Ok(())
    })?;

    Ok(report)
}

/// Build the full decompressed `<PremiereData Version="3">` XML document for Premiere Pro 2026.
pub fn build_prproj_xml(
    project: &Project,
    options: &ConversionOptions,
) -> NleResult<(String, ConversionReport)> {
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

    let sequences = nle_core::collect_target_sequences(project, &options.selected_sequence_ids);
    let has_media_pool_only =
        sequences.is_empty() && options.include_unused_media && !project.media_assets.is_empty();
    if sequences.is_empty() && !has_media_pool_only {
        return Err(NleError::InvalidFormat(
            "No sequences available to export to Premiere Pro (.prproj)".into(),
        ));
    }

    let mut ctx = PrprojBuilder::new(project, options);
    let mut report = ctx.build(project, &sequences)?;
    pre_messages.append(&mut report.messages);
    report.messages = pre_messages;
    let mut xml = ctx.finish_xml();

    if let Some(target_ver) = options.premiere_target_version
        && target_ver != crate::downgrade::DEFAULT_WRITER_PROJECT_VERSION
    {
        let (retargeted, reinserted) =
            crate::downgrade::retarget_generated_prproj_xml(xml, target_ver)?;
        xml = retargeted;
        let reinserted_total: usize = reinserted.values().sum();
        let note = if reinserted_total > 0 {
            format!(
                "Targeted {} (re-inserted {reinserted_total} sparse VideoComponentParam bound field(s) for dense legacy compatibility).",
                crate::downgrade::format_premiere_version(target_ver)
            )
        } else {
            format!(
                "Targeted {}.",
                crate::downgrade::format_premiere_version(target_ver)
            )
        };
        report.messages.push(ConversionMessage {
            severity: Severity::Info,
            code: "premiere_target_version".into(),
            sequence: None,
            clip: None,
            message: note,
        });
    }

    Ok((xml, report))
}

#[inline]
fn finite_or(v: f64, fallback: f64) -> f64 {
    if v.is_finite() { v } else { fallback }
}

// ── Internal object-graph records ──────────────────────────────────────

#[derive(Clone)]
struct MediaHandle {
    master_clip_uid: String,
    clip_project_item_uid: String,
    video_source_id: Option<u64>,
    audio_source_id: Option<u64>,
    markers_id: u64,
    audio_channels: u32,
    audio_stream_channels: Vec<u32>,
    is_stereo: bool,
    is_multi_mono: bool,
    asset_duration_ticks: i64,
}

#[derive(Clone)]
struct SeqHandle {
    seq_uid: String,
    master_clip_uid: String,
    clip_project_item_uid: String,
    video_source_id: u64,
    audio_source_id: u64,
    track_names: Vec<String>,
}

struct PrprojBuilder<'a> {
    options: &'a ConversionOptions,
    project_color_space: Option<String>,
    next_id: u64,
    xml_out: String,
    /// Media lookup by asset ID, and fallback lookup by normalized path.
    media_by_id: HashMap<String, MediaHandle>,
    media_by_path: HashMap<String, MediaHandle>,
    /// Sequence lookup by original IR sequence ID.
    seq_handles: HashMap<String, SeqHandle>,
    /// Extra `ClipProjectItem` UIDs (such as Adjustment Layers) placed in Root Bin
    /// so Premiere Pro does not move them into a `Recovered Clips` folder.
    extra_root_cpis: Vec<String>,
}

impl<'a> PrprojBuilder<'a> {
    fn new(project: &Project, options: &'a ConversionOptions) -> Self {
        let mut xml_out = String::with_capacity(64 * 1024);
        xml_out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\" ?>\n");
        xml_out.push_str("<PremiereData Version=\"3\">\n");
        xml_out.push_str("\t<Project ObjectRef=\"1\" />\n");
        let project_color_space = project
            .color_config
            .working_space
            .clone()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                project
                    .color_config
                    .output_space
                    .clone()
                    .filter(|s| !s.trim().is_empty())
            });
        Self {
            options,
            project_color_space,
            next_id: 2, // ObjectID 1 is reserved for <Project ObjectID="1">
            xml_out,
            media_by_id: HashMap::new(),
            media_by_path: HashMap::new(),
            seq_handles: HashMap::new(),
            extra_root_cpis: Vec::new(),
        }
    }

    fn alloc_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    fn push(&mut self, xml: String) {
        self.xml_out.push_str(&xml);
        if !xml.ends_with('\n') {
            self.xml_out.push('\n');
        }
    }

    fn finish_xml(mut self) -> String {
        self.xml_out.push_str("</PremiereData>\n");
        self.xml_out
    }

    fn build(&mut self, project: &Project, sequences: &[&Sequence]) -> NleResult<ConversionReport> {
        let mut report = ConversionReport {
            output_path: String::new(),
            source_format: project.source_format,
            target_format: NleFormat::PremierePro,
            sequences_converted: 0,
            video_clips_converted: 0,
            audio_clips_converted: 0,
            media_assets_linked: 0,
            bins_created: 0,
            markers_written: 0,
            grades_attached: 0,
            effect_markers_injected: 0,
            messages: Vec::new(),
        };

        let root_bin_uid = Uuid::new_v4().to_string();
        let project_guid = Uuid::new_v4().to_string();

        // 1. Pre-assign UUIDs & sequence source IDs so nested/multicam clips can reference any sequence
        // regardless of sequence ordering.
        let mut used_seq_uids: HashSet<String> = HashSet::new();
        let mut seq_handles_by_idx: Vec<SeqHandle> = Vec::with_capacity(sequences.len());
        for seq in sequences {
            let mut seq_uid = normalize_uuid(&seq.id);
            if !used_seq_uids.insert(seq_uid.clone()) {
                seq_uid = Uuid::new_v4().to_string();
                used_seq_uids.insert(seq_uid.clone());
            }
            let master_clip_uid = Uuid::new_v4().to_string();
            let clip_project_item_uid = Uuid::new_v4().to_string();
            let video_source_id = self.alloc_id();
            let audio_source_id = self.alloc_id();
            let track_names = seq.video_tracks.iter().map(|t| t.name.clone()).collect();
            let handle = SeqHandle {
                seq_uid,
                master_clip_uid,
                clip_project_item_uid,
                video_source_id,
                audio_source_id,
                track_names,
            };
            self.seq_handles
                .entry(seq.id.clone())
                .or_insert_with(|| handle.clone());
            seq_handles_by_idx.push(handle);
        }

        // Open sequences: preserve source project's open/active sequence tabs when present,
        // falling back to all regular timelines (or the first converted sequence).
        let mut open_seq_uids: Vec<String> = Vec::new();
        let mut seen_open: HashSet<String> = HashSet::new();
        if let Some(active_id) = project.active_sequence_id()
            && let Some(h) = self.seq_handles.get(active_id)
            && seen_open.insert(h.seq_uid.clone())
        {
            open_seq_uids.push(h.seq_uid.clone());
        }
        for open_id in project.open_sequence_ids() {
            if let Some(h) = self.seq_handles.get(&open_id)
                && seen_open.insert(h.seq_uid.clone())
            {
                open_seq_uids.push(h.seq_uid.clone());
            }
        }
        if open_seq_uids.is_empty() {
            open_seq_uids = sequences
                .iter()
                .zip(seq_handles_by_idx.iter())
                .filter(|(s, _)| s.kind == SequenceKind::Timeline)
                .map(|(_, h)| h.seq_uid.clone())
                .collect();
        }
        if open_seq_uids.is_empty()
            && let Some(first) = seq_handles_by_idx.first()
        {
            open_seq_uids.push(first.seq_uid.clone());
        }

        // Build merged custom metadata schema (declared project schema + any asset/bin custom keys)
        let mut custom_schema = project.custom_metadata_schema.clone();
        for asset in &project.media_assets {
            for key in asset.custom_metadata.keys() {
                if is_valid_xml_tag_name(&escape_premiere_prop_tag(key)) {
                    custom_schema
                        .entry(key.clone())
                        .or_insert_with(|| key.replace(['.', '_'], " "));
                }
            }
        }
        for bin in &project.bins {
            for key in bin.custom_metadata.keys() {
                if is_valid_xml_tag_name(&escape_premiere_prop_tag(key)) {
                    custom_schema
                        .entry(key.clone())
                        .or_insert_with(|| key.replace(['.', '_'], " "));
                }
            }
        }

        // 2. Emit Project root + Settings + CompileSettings + ScratchDiskSettings + Ingest + Workspace
        let primary_fps = sequences
            .first()
            .map(|s| s.frame_rate)
            .unwrap_or(Rational::FPS_25);
        self.emit_project_scaffold(
            &root_bin_uid,
            &project_guid,
            project.scale_to_frame_size,
            primary_fps,
            &open_seq_uids,
            &custom_schema,
            &project.custom_metadata_types,
        );

        // 3. Emit Media assets + MasterClips + ClipProjectItems
        // Collect declared assets (optionally filtering out unplaced media when `include_unused_media == false`)
        // plus any inline clip media paths not listed in media_assets.
        let mut all_assets: Vec<MediaAsset> = if self.options.include_unused_media {
            project.media_assets.clone()
        } else {
            let mut used_ids: HashSet<&str> = HashSet::new();
            let mut used_paths: HashSet<String> = HashSet::new();
            for seq in sequences {
                for track in seq.video_tracks.iter().chain(seq.audio_tracks.iter()) {
                    for clip in &track.clips {
                        if clip.source_kind != ClipSourceKind::Media {
                            continue;
                        }
                        if !clip.media_id.is_empty() {
                            used_ids.insert(clip.media_id.as_str());
                        }
                        if !clip.media_path.is_empty() {
                            used_paths
                                .insert(clip.media_path.replace('\\', "/").to_ascii_lowercase());
                        }
                    }
                }
            }
            project
                .media_assets
                .iter()
                .filter(|a| {
                    (!a.id.is_empty() && used_ids.contains(a.id.as_str()))
                        || (!a.path.is_empty()
                            && used_paths.contains(&a.path.replace('\\', "/").to_ascii_lowercase()))
                })
                .cloned()
                .collect()
        };
        let norm_path = |p: &str| p.replace('\\', "/").to_ascii_lowercase();
        let mut seen_keys: HashSet<String> = all_assets
            .iter()
            .flat_map(|a| {
                let mut v = Vec::new();
                if !a.id.is_empty() {
                    v.push(a.id.clone());
                }
                if !a.path.is_empty() {
                    v.push(norm_path(&a.path));
                }
                v
            })
            .collect();

        for seq in sequences {
            for track in seq.video_tracks.iter().chain(seq.audio_tracks.iter()) {
                for clip in &track.clips {
                    if clip.source_kind != ClipSourceKind::Media {
                        continue;
                    }
                    let norm_clip_path = norm_path(&clip.media_path);
                    let id_key = if !clip.media_id.is_empty() {
                        clip.media_id.clone()
                    } else {
                        norm_clip_path.clone()
                    };
                    if id_key.is_empty()
                        || seen_keys.contains(&id_key)
                        || (!norm_clip_path.is_empty() && seen_keys.contains(&norm_clip_path))
                    {
                        continue;
                    }
                    seen_keys.insert(id_key.clone());
                    if !norm_clip_path.is_empty() {
                        seen_keys.insert(norm_clip_path);
                    }
                    let dur = clip
                        .source_out_frame
                        .max(clip.source_in_frame.saturating_add(clip.duration_frames()))
                        .max(1);
                    all_assets.push(MediaAsset {
                        id: id_key,
                        name: clip.name.clone(),
                        path: clip.media_path.clone(),
                        proxy_path: None,
                        audio_stream_channels: Vec::new(),
                        audio_track_mappings: Vec::new(),
                        media_kind: clip.media_kind,
                        width: clip.source_width,
                        height: clip.source_height,
                        frame_rate: clip.source_fps,
                        duration_frames: dur,
                        source_tc_frame: 0,
                        source_tc_string: "00:00:00:00".into(),
                        audio_channels: 2,
                        audio_sample_rate: 48_000,
                        color_space: None,
                        video_codec: None,
                        audio_codec: None,
                        alpha_mode: AlphaMode::Default,
                        data_levels: DataLevels::Auto,
                        pixel_aspect_ratio: None,
                        rotation_deg: nle_core::probe_mov_mp4_rotation(&clip.media_path),
                        label_name: None,
                        label_preset_index: None,
                        mark_in: None,
                        mark_out: None,
                        markers: Vec::new(),
                        metadata: BTreeMap::new(),
                        custom_metadata: BTreeMap::new(),
                    });
                }
            }
        }

        // Determine which assets have audio clips placed on any sequence (and detect multi-mono
        // discrete channel assignments such as 4x mono MXF tracks A1..A4).
        let stream_ch_by_key: HashMap<String, Vec<u32>> = all_assets
            .iter()
            .filter(|a| !a.audio_stream_channels.is_empty())
            .flat_map(|a| {
                let mut v = Vec::new();
                if !a.id.is_empty() {
                    v.push((a.id.clone(), a.audio_stream_channels.clone()));
                }
                if !a.path.is_empty() {
                    v.push((norm_path(&a.path), a.audio_stream_channels.clone()));
                }
                v
            })
            .collect();
        let mut media_used_as_audio: HashSet<String> = HashSet::new();
        let mut media_max_audio_ch: HashMap<String, u32> = HashMap::new();
        let mut media_uses_discrete_mono: HashSet<String> = HashSet::new();
        for seq in sequences {
            for at in &seq.audio_tracks {
                for clip in &at.clips {
                    if clip.source_kind == ClipSourceKind::Media {
                        let norm_clip_path = norm_path(&clip.media_path);
                        let keys = [clip.media_id.as_str(), norm_clip_path.as_str()];
                        let stream_chs = stream_ch_by_key
                            .get(&clip.media_id)
                            .or_else(|| stream_ch_by_key.get(&norm_clip_path))
                            .map(Vec::as_slice)
                            .unwrap_or(&[]);
                        let explicit_max_ch = clip
                            .audio_source_channels
                            .iter()
                            .map(|&(s, c)| {
                                resolve_source_channel_index(s, c, stream_chs).saturating_add(1)
                            })
                            .max()
                            .unwrap_or(0);
                        let clip_max_ch = clip.audio_channel.max(explicit_max_ch);
                        for k in keys {
                            if k.is_empty() {
                                continue;
                            }
                            media_used_as_audio.insert(k.to_string());
                            if clip_max_ch > 0 {
                                let e = media_max_audio_ch.entry(k.to_string()).or_insert(0);
                                *e = (*e).max(clip_max_ch);
                                if at.audio_channels == 1 {
                                    media_uses_discrete_mono.insert(k.to_string());
                                }
                            }
                        }
                    }
                }
            }
        }

        for asset in &all_assets {
            let norm_asset_path = norm_path(&asset.path);
            let needs_audio = asset.media_kind == MediaKind::Audio
                || asset.audio_channels > 0
                || media_used_as_audio.contains(&asset.id)
                || media_used_as_audio.contains(&norm_asset_path);
            let placed_max_ch = media_max_audio_ch
                .get(&asset.id)
                .copied()
                .or_else(|| media_max_audio_ch.get(&norm_asset_path).copied())
                .unwrap_or(0);
            let effective_ch = asset.audio_channels.max(placed_max_ch).min(64);
            let uses_discrete_mono = media_uses_discrete_mono.contains(&asset.id)
                || media_uses_discrete_mono.contains(&norm_asset_path);
            let has_explicit_51 = asset
                .audio_track_mappings
                .iter()
                .any(|m| m.enabled && m.channels == 6);
            let is_surround_51 = has_explicit_51
                || (effective_ch == 6
                    && !uses_discrete_mono
                    && !asset
                        .audio_track_mappings
                        .iter()
                        .any(|m| m.enabled && m.channels == 1));
            let is_multi_mono = needs_audio
                && !is_surround_51
                && (effective_ch > 2 || (effective_ch >= 2 && uses_discrete_mono));
            let handle =
                self.emit_media_asset(asset, needs_audio, effective_ch, is_multi_mono);
            if !asset.id.is_empty() {
                self.media_by_id.insert(asset.id.clone(), handle.clone());
            }
            if !asset.path.is_empty() {
                self.media_by_path
                    .insert(asset.path.replace('\\', "/").to_ascii_lowercase(), handle);
            }
            report.media_assets_linked += 1;
        }

        // 4. Emit Sequences + their MasterClips + ClipProjectItems
        for (seq, seq_handle) in sequences.iter().zip(seq_handles_by_idx.iter()) {
            self.emit_sequence(seq, seq_handle, &mut report);
            report.sequences_converted += 1;
        }

        // 5. Emit BinProjectItem hierarchy and RootProjectItem
        self.emit_bins_and_root(project, &seq_handles_by_idx, &root_bin_uid, &mut report);

        Ok(report)
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_project_scaffold(
        &mut self,
        root_bin_uid: &str,
        project_guid: &str,
        scale_to_frame_size: bool,
        primary_fps: Rational,
        open_seq_uids: &[String],
        custom_schema: &BTreeMap<String, String>,
        custom_types: &BTreeMap<String, CustomMetadataType>,
    ) {
        let proj_settings_id = self.alloc_id();
        let movie_cs_id = self.alloc_id();
        let still_cs_id = self.alloc_id();
        let audio_cs_id = self.alloc_id();
        let custom_cs_id = self.alloc_id();
        let preview_cs_id = self.alloc_id();
        let scratch_id = self.alloc_id();
        let ingest_id = self.alloc_id();
        let workspace_id = self.alloc_id();

        let mut open_seq_props = String::new();
        for (i, uid) in open_seq_uids.iter().enumerate() {
            open_seq_props.push_str(&format!(
                "\t\t\t\t<MZ.PrefixKey.OpenSequenceGuidList.{idx}>{uid}</MZ.PrefixKey.OpenSequenceGuidList.{idx}>\n",
                idx = i + 1
            ));
        }

        let schema_prop = if custom_schema.is_empty() {
            String::new()
        } else {
            let mut xmp = String::from(
                "<?xml version=\"1.0\" encoding=\"UTF-8\" ?>\n<xmp_definitions>\n\t<xmp_schema namespace=\"http://ns.adobe.com/premierePrivateProjectMetaData/1.0/\" prefix=\"premierePrivateProjectMetaData\" label=\"$$$/Premiere/PrivateProProjectMetaData_label=Premiere Project Metadata\">\n",
            );
            for (name, label) in custom_schema {
                if is_valid_xml_tag_name(&escape_premiere_prop_tag(name)) {
                    let ty = custom_types
                        .get(name)
                        .copied()
                        .unwrap_or(CustomMetadataType::Text)
                        .as_premiere_type();
                    xmp.push_str(&format!(
                        "\t\t<xmp_property category=\"external\" name=\"{}\" type=\"{ty}\" label=\"{}\" />\n",
                        xml_escape(name),
                        xml_escape(label)
                    ));
                }
            }
            xmp.push_str("\t</xmp_schema>\n</xmp_definitions>");
            format!(
                "\t\t\t\t<Project.Metadata.Schema>{}</Project.Metadata.Schema>\n",
                xml_escape(&xmp)
            )
        };

        self.push(format!(
            "\t<Project ObjectID=\"1\" ClassID=\"62ad66dd-0dcd-42da-a660-6d8fbde94876\" Version=\"45\">\n\
             \t\t<Node Version=\"1\">\n\
             \t\t\t<Properties Version=\"1\">\n\
             \t\t\t\t<MZ.Project.GUID>{project_guid}</MZ.Project.GUID>\n\
             \t\t\t\t<MZ.Project.ApplicationID>PremierePro</MZ.Project.ApplicationID>\n\
             \t\t\t\t<TL.PJSnappingState>true</TL.PJSnappingState>\n\
             {schema_prop}\
             {open_seq_props}\
             \t\t\t</Properties>\n\
             \t\t</Node>\n\
             \t\t<RootProjectItem ObjectURef=\"{root_bin_uid}\" />\n\
             \t\t<ProjectSettings ObjectRef=\"{proj_settings_id}\" />\n\
             \t\t<MovieCompileSettings ObjectRef=\"{movie_cs_id}\" />\n\
             \t\t<StillCompileSettings ObjectRef=\"{still_cs_id}\" />\n\
             \t\t<AudioCompileSettings ObjectRef=\"{audio_cs_id}\" />\n\
             \t\t<CustomCompileSettings ObjectRef=\"{custom_cs_id}\" />\n\
             \t\t<VideoPreviewCompileSettings ObjectRef=\"{preview_cs_id}\" />\n\
             \t\t<ScratchDiskSettings ObjectRef=\"{scratch_id}\" />\n\
             \t\t<IngestSettings ObjectRef=\"{ingest_id}\" />\n\
             \t\t<ProjectWorkspace ObjectRef=\"{workspace_id}\" />\n\
             \t\t<NextID>1000001</NextID>\n\
             \t</Project>"
        ));

        // ProjectSettings children
        let ps_vs_id = self.alloc_id();
        let ps_as_id = self.alloc_id();
        let ps_vcs_id = self.alloc_id();
        let ps_acs_id = self.alloc_id();
        let capture_id = self.alloc_id();
        let def_seq_id = self.alloc_id();
        let td = video_time_display_format(primary_fps, None);
        let scale_str = if scale_to_frame_size { "true" } else { "false" };

        self.push(format!(
            "\t<ProjectSettings ObjectID=\"{proj_settings_id}\" ClassID=\"50c16708-a1a1-4d2f-98d5-4e283ae28353\" Version=\"21\">\n\
             \t\t<VideoSettings ObjectRef=\"{ps_vs_id}\" />\n\
             \t\t<AudioSettings ObjectRef=\"{ps_as_id}\" />\n\
             \t\t<VideoCompileSettings ObjectRef=\"{ps_vcs_id}\" />\n\
             \t\t<AudioCompileSettings ObjectRef=\"{ps_acs_id}\" />\n\
             \t\t<CaptureSettings ObjectRef=\"{capture_id}\" />\n\
             \t\t<DefaultSequenceSettings ObjectRef=\"{def_seq_id}\" />\n\
             \t\t<ColorManagementSettings>{COLOR_MGMT_PROJECT}</ColorManagementSettings>\n\
             \t\t<AudioTimeDisplay>200</AudioTimeDisplay>\n\
             \t\t<VideoTimeDisplay>{td}</VideoTimeDisplay>\n\
             \t\t<VideoTimeDisplayInitial>{td}</VideoTimeDisplayInitial>\n\
             \t\t<ActionSafeWidth>10</ActionSafeWidth>\n\
             \t\t<ActionSafeHeight>10</ActionSafeHeight>\n\
             \t\t<TitleSafeWidth>20</TitleSafeWidth>\n\
             \t\t<TitleSafeHeight>20</TitleSafeHeight>\n\
             \t\t<ShouldScaleMedia>{scale_str}</ShouldScaleMedia>\n\
             \t\t<EditingModeID>00000000-0000-0000-0000-000000000000</EditingModeID>\n\
             \t\t<PreviewFileFormatID>00000000-0000-0000-0000-000000000000</PreviewFileFormatID>\n\
             \t\t<UsePreviewCache>false</UsePreviewCache>\n\
             \t\t<ColorAwareEffectsEnabled>0</ColorAwareEffectsEnabled>\n\
             \t</ProjectSettings>"
        ));

        self.emit_empty_video_audio_settings(ps_vs_id, ps_as_id);
        self.emit_video_audio_compile_settings(ps_vcs_id, ps_acs_id);

        for cs_id in [
            movie_cs_id,
            still_cs_id,
            audio_cs_id,
            custom_cs_id,
            preview_cs_id,
        ] {
            let vcs = self.alloc_id();
            let acs = self.alloc_id();
            self.push(format!(
                "\t<CompileSettings ObjectID=\"{cs_id}\" ClassID=\"18a35d66-597e-4157-b783-938b5bec3547\" Version=\"4\">\n\
                 \t\t<VideoCompileSettings ObjectRef=\"{vcs}\" />\n\
                 \t\t<AudioCompileSettings ObjectRef=\"{acs}\" />\n\
                 \t\t<CompilerClassIDFourCC>0</CompilerClassIDFourCC>\n\
                 \t\t<CompilerFourCC>0</CompilerFourCC>\n\
                 \t\t<ExportVideo>true</ExportVideo>\n\
                 \t\t<ExportAudio>true</ExportAudio>\n\
                 \t\t<AddToProjectWhenFinished>true</AddToProjectWhenFinished>\n\
                 \t\t<BeepWhenFinished>false</BeepWhenFinished>\n\
                 \t\t<ExportWorkAreaOnly>false</ExportWorkAreaOnly>\n\
                 \t\t<EmbedProjectLink>false</EmbedProjectLink>\n\
                 \t</CompileSettings>"
            ));
            self.emit_video_audio_compile_settings(vcs, acs);
        }

        self.push(format!(
            "\t<ScratchDiskSettings ObjectID=\"{scratch_id}\" ClassID=\"4c6ed82b-a81c-4df1-8bd0-750504c4b560\" Version=\"4\">\n\
             \t\t<AudioPreviewLocation0>SameAsProject</AudioPreviewLocation0>\n\
             \t\t<VideoPreviewLocation0>SameAsProject</VideoPreviewLocation0>\n\
             \t\t<CapturedVideoLocation0>SameAsProject</CapturedVideoLocation0>\n\
             \t\t<CapsuleMediaLocation0>SameAsProject</CapsuleMediaLocation0>\n\
             \t\t<CCLibrariesLocation0>SameAsProject</CCLibrariesLocation0>\n\
             \t\t<DVDEncodingLocation0>SameAsProject</DVDEncodingLocation0>\n\
             \t\t<AutoSaveLocation0>SameAsProject</AutoSaveLocation0>\n\
             \t\t<TransferMediaLocation0>SameAsProject</TransferMediaLocation0>\n\
             \t</ScratchDiskSettings>"
        ));
        self.push(format!(
            "\t<IngestSettings ObjectID=\"{ingest_id}\" ClassID=\"2db8f76b-2c37-48ee-925d-9a4f7278152d\" Version=\"2\">\n\
             \t\t<Action>copy</Action>\n\
             \t\t<Enabled>false</Enabled>\n\
             \t</IngestSettings>"
        ));
        self.push(format!(
            "\t<WorkspaceSettings ObjectID=\"{workspace_id}\" ClassID=\"c4372273-e1aa-4683-98aa-a2ceadf3066c\" Version=\"1\" />"
        ));
        self.push(format!(
            "\t<DummyCaptureSettings ObjectID=\"{capture_id}\" ClassID=\"328c2aa2-47f9-4211-805b-b6a6dbd4ca29\" Version=\"1\" />"
        ));
        self.push(format!(
            "\t<DefaultSequenceSettings ObjectID=\"{def_seq_id}\" ClassID=\"567bdf53-d6d9-4d61-b2f1-f4834bebea9b\" Version=\"2\">\n\
             \t\t<TotalVideoTracks>1</TotalVideoTracks>\n\
             \t\t<DefaultAudioStandardMonoTracks>0</DefaultAudioStandardMonoTracks>\n\
             \t\t<DefaultAudioStandardStereoTracks>1</DefaultAudioStandardStereoTracks>\n\
             \t\t<DefaultAudioStandard51Tracks>0</DefaultAudioStandard51Tracks>\n\
             \t\t<DefaultAudioSubmixMonoTracks>0</DefaultAudioSubmixMonoTracks>\n\
             \t\t<DefaultAudioSubmixStereoTracks>0</DefaultAudioSubmixStereoTracks>\n\
             \t\t<DefaultAudioSubmix51Tracks>0</DefaultAudioSubmix51Tracks>\n\
             \t</DefaultSequenceSettings>"
        ));
    }

    fn emit_empty_video_audio_settings(&mut self, vs_id: u64, as_id: u64) {
        self.push(format!(
            "\t<VideoSettings ObjectID=\"{vs_id}\" ClassID=\"58474264-30c4-43a2-bba5-dc0812df8a3a\" Version=\"10\" />"
        ));
        self.push(format!(
            "\t<AudioSettings ObjectID=\"{as_id}\" ClassID=\"6baf5521-b132-4634-840e-13cec5bc86a4\" Version=\"8\" />"
        ));
    }

    fn emit_video_audio_compile_settings(&mut self, vcs_id: u64, acs_id: u64) {
        let vs_id = self.alloc_id();
        let as_id = self.alloc_id();
        self.emit_empty_video_audio_settings(vs_id, as_id);
        self.push(format!(
            "\t<VideoCompileSettings ObjectID=\"{vcs_id}\" ClassID=\"db372db5-7de2-4d3c-98ae-f42659d77b22\" Version=\"9\">\n\
             \t\t<VideoSettings ObjectRef=\"{vs_id}\" />\n\
             \t\t<Compressor>1685480224</Compressor>\n\
             \t\t<VideoCompilerClassIDFourCC>1061109567</VideoCompilerClassIDFourCC>\n\
             \t\t<VideoFileTypeFourCC>1299148630</VideoFileTypeFourCC>\n\
             \t\t<Depth>24</Depth>\n\
             \t\t<RenderDepth>0</RenderDepth>\n\
             \t\t<Aspect43>false</Aspect43>\n\
             \t\t<Quality>100</Quality>\n\
             \t\t<UseDataRate>false</UseDataRate>\n\
             \t\t<DataRate>3500</DataRate>\n\
             \t\t<ForceRecompress>true</ForceRecompress>\n\
             \t\t<ForceRecompressValue>2</ForceRecompressValue>\n\
             \t\t<Deinterlace>false</Deinterlace>\n\
             \t\t<IgnoreVideoFilters>false</IgnoreVideoFilters>\n\
             \t\t<OptimizeStills>false</OptimizeStills>\n\
             \t\t<FramesAtMarkers>false</FramesAtMarkers>\n\
             \t\t<RealTimePreview>true</RealTimePreview>\n\
             \t\t<VideoFieldType>0</VideoFieldType>\n\
             \t\t<DoKeyframeEveryNFrames>false</DoKeyframeEveryNFrames>\n\
             \t\t<DoKeyframeEveryNFramesValue>0</DoKeyframeEveryNFramesValue>\n\
             \t\t<AddKeyframesAtMarkers>false</AddKeyframesAtMarkers>\n\
             \t\t<AddKeyframesAtEdits>false</AddKeyframesAtEdits>\n\
             \t\t<RelativeFrameSize>1</RelativeFrameSize>\n\
             \t</VideoCompileSettings>"
        ));
        self.push(format!(
            "\t<AudioCompileSettings ObjectID=\"{acs_id}\" ClassID=\"34b10007-ab6d-49a7-bac5-7b60d919e387\" Version=\"6\">\n\
             \t\t<AudioSettings ObjectRef=\"{as_id}\" />\n\
             \t\t<Interleave>1</Interleave>\n\
             \t\t<SampleType>3</SampleType>\n\
             \t\t<Compressor>1380013856</Compressor>\n\
             \t</AudioCompileSettings>"
        ));
    }

    fn emit_media_asset(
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

    fn emit_secondary_contents_for_channels(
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

    fn emit_secondary_contents(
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

    fn emit_multi_mono_channel_groups(&mut self, channel_count: u32) -> u64 {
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

    fn emit_channel_groups(&mut self, channels: u32) -> u64 {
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

    fn emit_sequence(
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

        // Wire submix-to-submix or submix-to-master routing into their parent Inlet Sources
        for bus in &submix_buses {
            let child_obj = submix_obj_id_by_bus_id[bus.id.as_str()].to_string();
            if let Some(pid) = bus.parent_bus_id.as_deref().filter(|pid| {
                *pid != bus.id.as_str() && submix_track_num_by_bus_id.contains_key(*pid)
            }) {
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
                let assign_parent = bus
                    .parent_bus_id
                    .as_deref()
                    .filter(|pid| *pid != bus.id.as_str())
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
    fn emit_video_track(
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
    fn emit_audio_track(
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
    fn emit_audio_mix_track(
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

    fn emit_audio_track_mixer_components(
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

    fn emit_track_transitions(
        &mut self,
        track: &Track,
        kind: TrackKind,
        fps: Rational,
    ) -> (Vec<u64>, HashMap<usize, u64>, HashMap<usize, u64>) {
        let mut trans_ids = Vec::new();
        let mut head_by_clip: HashMap<usize, u64> = HashMap::new();
        let mut tail_by_clip: HashMap<usize, u64> = HashMap::new();

        // Combine explicit track transitions with synthesized head/tail fade transitions
        // from clip-level fade handles (`fade_in_frames` / `fade_out_frames`).
        let mut all_transitions = track.transitions.clone();
        for clip in &track.clips {
            let clip_dur = clip.duration_frames();
            if clip_dur <= 1 {
                continue;
            }
            if clip.fade_in_frames > 0 {
                let has_head = all_transitions.iter().any(|t| {
                    t.start_frame <= clip.start_frame + 1 && t.end_frame > clip.start_frame
                });
                if !has_head {
                    let dur = clip.fade_in_frames.min(clip_dur);
                    let (name, eff_id) = if kind == TrackKind::Audio {
                        ("Constant Power", "Constant Power")
                    } else {
                        ("Cross Dissolve", "AE.ADBE Cross Dissolve")
                    };
                    all_transitions.push(Transition {
                        name: name.into(),
                        effect_id: eff_id.into(),
                        start_frame: clip.start_frame,
                        end_frame: clip.start_frame + dur,
                        alignment: "start".into(),
                        ..Default::default()
                    });
                }
            }
            if clip.fade_out_frames > 0 {
                let has_tail = all_transitions
                    .iter()
                    .any(|t| t.end_frame >= clip.end_frame - 1 && t.start_frame < clip.end_frame);
                if !has_tail {
                    let dur = clip.fade_out_frames.min(clip_dur);
                    let (name, eff_id) = if kind == TrackKind::Audio {
                        ("Constant Power", "Constant Power")
                    } else {
                        ("Cross Dissolve", "AE.ADBE Cross Dissolve")
                    };
                    all_transitions.push(Transition {
                        name: name.into(),
                        effect_id: eff_id.into(),
                        start_frame: clip.end_frame - dur,
                        end_frame: clip.end_frame,
                        alignment: "end".into(),
                        ..Default::default()
                    });
                }
            }
        }

        for tr in &all_transitions {
            if tr.end_frame <= tr.start_frame || tr.end_frame <= 0 {
                continue;
            }
            let start_f = tr.start_frame.max(0);
            let end_f = tr.end_frame.max(start_f.saturating_add(1));
            let start_ticks = fps.frames_to_adobe_ticks(start_f);
            let end_ticks = fps.frames_to_adobe_ticks(end_f);
            let dur_ticks = end_ticks.saturating_sub(start_ticks).max(1);

            // Find outgoing / incoming clips touching this transition's cut point.
            let cut_frame = match tr.alignment.as_str() {
                "start" => tr.start_frame,
                "end" => tr.end_frame,
                _ => (tr.start_frame + tr.end_frame) / 2,
            };
            let mut out_idx: Option<usize> = None;
            let mut in_idx: Option<usize> = None;
            for (ci, clip) in track.clips.iter().enumerate() {
                if (clip.end_frame - cut_frame).abs() <= 1
                    || (tr.alignment == "center"
                        && clip.end_frame >= tr.start_frame
                        && clip.end_frame <= tr.end_frame
                        && out_idx.is_none())
                {
                    out_idx = Some(ci);
                }
                if (clip.start_frame - cut_frame).abs() <= 1
                    || (tr.alignment == "center"
                        && clip.start_frame >= tr.start_frame
                        && clip.start_frame <= tr.end_frame
                        && in_idx.is_none())
                {
                    in_idx = Some(ci);
                }
            }

            let (has_out, has_in, alignment_ticks) = match (out_idx.is_some(), in_idx.is_some()) {
                (false, true) => (false, true, 0),
                (true, false) => (true, false, dur_ticks),
                (true, true) => {
                    let align = match tr.alignment.as_str() {
                        "start" => 0,
                        "end" => dur_ticks,
                        _ => dur_ticks / 2,
                    };
                    (true, true, align)
                }
                (false, false) => {
                    let ho = matches!(tr.alignment.as_str(), "center" | "end");
                    let hi = matches!(tr.alignment.as_str(), "center" | "start");
                    let align = match tr.alignment.as_str() {
                        "start" => 0,
                        "end" => dur_ticks,
                        _ => dur_ticks / 2,
                    };
                    (ho, hi, align)
                }
            };

            let ti_id = match kind {
                TrackKind::Video => self.emit_video_transition(
                    tr,
                    start_ticks,
                    end_ticks,
                    alignment_ticks,
                    has_out,
                    has_in,
                ),
                TrackKind::Audio => self.emit_audio_transition(
                    tr,
                    start_ticks,
                    end_ticks,
                    alignment_ticks,
                    has_out,
                    has_in,
                ),
            };

            if let Some(ci) = out_idx {
                tail_by_clip.entry(ci).or_insert(ti_id);
            }
            if let Some(ci) = in_idx {
                head_by_clip.entry(ci).or_insert(ti_id);
            }
            trans_ids.push(ti_id);
        }

        (trans_ids, head_by_clip, tail_by_clip)
    }

    fn emit_video_transition(
        &mut self,
        tr: &Transition,
        start_ticks: i64,
        end_ticks: i64,
        alignment_ticks: i64,
        has_out: bool,
        has_in: bool,
    ) -> u64 {
        let (display_name, match_name) =
            map_video_transition(&tr.name, &tr.effect_id, &tr.parameters);
        let ti_id = self.alloc_id();
        let start_el = if start_ticks > 0 {
            format!("\t\t\t\t<Start>{start_ticks}</Start>\n")
        } else {
            String::new()
        };
        self.push(format!(
            "\t<VideoTransitionTrackItem ObjectID=\"{ti_id}\" ClassID=\"3eeaed31-f78e-4144-b8e8-077656517181\" Version=\"6\">\n\
             \t\t<TransitionTrackItem Version=\"3\">\n\
             \t\t\t<TrackItem Version=\"4\">\n\
             {start_el}\
             \t\t\t\t<End>{end_ticks}</End>\n\
             \t\t\t</TrackItem>\n\
             \t\t\t<HasOutgoingClip>{has_out}</HasOutgoingClip>\n\
             \t\t\t<HasIncomingClip>{has_in}</HasIncomingClip>\n\
             \t\t\t<DisplayName>{}</DisplayName>\n\
             \t\t\t<MatchName>{}</MatchName>\n\
             \t\t\t<Alignment>{alignment_ticks}</Alignment>\n\
             \t\t</TransitionTrackItem>\n\
             \t</VideoTransitionTrackItem>",
            xml_escape(display_name),
            xml_escape(match_name)
        ));
        ti_id
    }

    fn emit_audio_transition(
        &mut self,
        tr: &Transition,
        start_ticks: i64,
        end_ticks: i64,
        alignment_ticks: i64,
        has_out: bool,
        has_in: bool,
    ) -> u64 {
        let (display_name, match_name) = map_audio_transition(&tr.name, &tr.effect_id);
        let ti_id = self.alloc_id();
        let start_el = if start_ticks > 0 {
            format!("\t\t\t\t<Start>{start_ticks}</Start>\n")
        } else {
            String::new()
        };
        self.push(format!(
            "\t<AudioTransitionTrackItem ObjectID=\"{ti_id}\" ClassID=\"23f687b6-9c5a-42f4-bea1-e7b3e28e7082\" Version=\"4\">\n\
             \t\t<TransitionTrackItem Version=\"3\">\n\
             \t\t\t<TrackItem Version=\"4\">\n\
             {start_el}\
             \t\t\t\t<End>{end_ticks}</End>\n\
             \t\t\t</TrackItem>\n\
             \t\t\t<HasOutgoingClip>{has_out}</HasOutgoingClip>\n\
             \t\t\t<HasIncomingClip>{has_in}</HasIncomingClip>\n\
             \t\t\t<DisplayName>{}</DisplayName>\n\
             \t\t\t<MatchName>{}</MatchName>\n\
             \t\t\t<Alignment>{alignment_ticks}</Alignment>\n\
             \t\t</TransitionTrackItem>\n\
             \t\t<AudioChannelLayout>{LAYOUT_STEREO}</AudioChannelLayout>\n\
             \t</AudioTransitionTrackItem>",
            xml_escape(display_name),
            xml_escape(match_name)
        ));
        ti_id
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_video_clip_item(
        &mut self,
        clip: &Clip,
        seq: &Sequence,
        fps: Rational,
        seq_w: u32,
        seq_h: u32,
        head_tr: Option<u64>,
        tail_tr: Option<u64>,
        report: &mut ConversionReport,
    ) -> Option<u64> {
        let (source_id, master_clip_uid, base_markers_id, asset_dur_ticks, mc_selected_idx) =
            if clip.source_kind == ClipSourceKind::AdjustmentLayer {
                let (sid, muid, mid, dur) = self.emit_synthetic_video_source(
                    "1112293707",
                    "Black Video",
                    if clip.name.is_empty() {
                        "Adjustment Layer"
                    } else {
                        &clip.name
                    },
                    true,
                    true,
                    None,
                    fps,
                    seq_w,
                    seq_h,
                );
                (sid, muid, mid, dur, None)
            } else if clip.source_kind == ClipSourceKind::SolidColor {
                let solid = clip.solid_color.unwrap_or_default();
                let is_transparent = solid.alpha.is_finite() && solid.alpha <= 1e-4;
                let (sid, muid, mid, dur) = if is_transparent {
                    self.emit_synthetic_video_source(
                        "1414680150",
                        "Transparent Video",
                        if clip.name.is_empty() {
                            "Transparent Video"
                        } else {
                            &clip.name
                        },
                        false,
                        true,
                        None,
                        fps,
                        seq_w,
                        seq_h,
                    )
                } else {
                    let [r, g, b] = solid.color_rgb;
                    let prefs_bytes = [r, g, b, 0x00, 0x01, 0x00, 0x00, 0x00];
                    let prefs_b64 = base64::engine::general_purpose::STANDARD.encode(prefs_bytes);
                    let prefs_hash = premiere_binary_hash(&prefs_bytes);
                    self.emit_synthetic_video_source(
                        "1129270354",
                        "Color Matte",
                        if clip.name.is_empty() {
                            "Color Matte"
                        } else {
                            &clip.name
                        },
                        false,
                        true,
                        Some((prefs_b64, prefs_hash)),
                        fps,
                        seq_w,
                        seq_h,
                    )
                };
                (sid, muid, mid, dur, None)
            } else if clip.source_kind == ClipSourceKind::Title {
                let (sid, muid, mid, dur) = self.emit_synthetic_video_source(
                    "1196574294",
                    "Graphic",
                    "Graphic",
                    false,
                    false,
                    None,
                    fps,
                    seq_w,
                    seq_h,
                );
                (sid, muid, mid, dur, None)
            } else {
                self.resolve_clip_source(clip, TrackKind::Video)?
            };

        let start_f = clip.start_frame.max(0);
        let end_f = clip.end_frame.max(start_f.saturating_add(1));
        let start_ticks = fps.frames_to_adobe_ticks(start_f);
        let end_ticks = fps
            .frames_to_adobe_ticks(end_f)
            .max(start_ticks.saturating_add(1));
        let clip_dur_sec = (end_f.saturating_sub(start_f).max(1) as f64) / fps.as_f64().max(1.0);
        let is_synthetic = clip.source_kind.is_synthetic();
        let native_tr = if is_synthetic {
            None
        } else {
            self.emit_native_time_remapping(&clip.speed_keyframes, clip_dur_sec, asset_dur_ticks)
        };
        let (in_ticks, out_ticks, speed_xml, reverse_xml, time_remap_xml) =
            if is_synthetic {
                // Premiere Pro 2026 places infinite synthetic video clips (Adjustment Layers &
                // Essential Graphics) at a 01:00:00:00 base offset inside their 12h media duration
                // so head/tail dissolves have full handles and no time-remapping is inferred.
                const SYNTH_ORIGIN_TICKS: i64 = 914_457_600_000_000;
                let base_in = SYNTH_ORIGIN_TICKS.saturating_add(start_ticks);
                let base_out = base_in
                    .saturating_add(end_ticks.saturating_sub(start_ticks).max(fps.frames_to_adobe_ticks(1)));
                (base_in, base_out, String::new(), String::new(), String::new())
            } else if let Some(ref tr) = native_tr {
                let rev_xml = if tr.reversed {
                    "\t\t\t<PlayBackwards>true</PlayBackwards>\n".to_string()
                } else {
                    String::new()
                };
                (
                    tr.in_ticks,
                    tr.out_ticks,
                    "\t\t\t<PlaybackSpeed>1</PlaybackSpeed>\n".to_string(),
                    rev_xml,
                    format!("\t\t\t<TimeRemapping ObjectRef=\"{}\" />\n", tr.tr_id),
                )
            } else {
                let (i, o, s, r) = self.compute_clip_source_timing(
                    clip,
                    fps,
                    end_ticks.saturating_sub(start_ticks),
                    asset_dur_ticks,
                );
                (i, o, s, r, String::new())
            };

        // Clip markers (if present and enabled)
        let markers_id = if self.options.include_markers && !clip.markers.is_empty() {
            report.markers_written += clip.markers.len();
            self.emit_markers(&clip.markers, fps)
        } else {
            base_markers_id
        };

        let mut label_xml = self.clip_label_xml(clip, seq_is_container(clip.source_kind));
        if is_synthetic {
            if label_xml.is_empty() {
                label_xml = "\t\t\t<Node Version=\"1\">\n\
                             \t\t\t\t<Properties Version=\"1\">\n\
                             \t\t\t\t\t<BE.Prefs.SyntheticMedia.DefaultIsDropFrame>false</BE.Prefs.SyntheticMedia.DefaultIsDropFrame>\n\
                             \t\t\t\t</Properties>\n\
                             \t\t\t</Node>\n"
                    .to_string();
            } else if let Some(pos) = label_xml.rfind("</Properties>") {
                label_xml.insert_str(
                    pos,
                    "\t\t\t\t<BE.Prefs.SyntheticMedia.DefaultIsDropFrame>false</BE.Prefs.SyntheticMedia.DefaultIsDropFrame>\n\t\t\t",
                );
            }
        }
        let multicam_xml = if clip.source_kind == ClipSourceKind::MulticamClip {
            let idx = mc_selected_idx.unwrap_or(0);
            format!(
                "\t\t\t<SelectedTrackIndex>{idx}</SelectedTrackIndex>\n\t\t\t<IsMulticam>true</IsMulticam>\n"
            )
        } else {
            String::new()
        };

        let time_interp_xml = match clip.retime_interpolation {
            RetimeInterpolation::FrameSampling => {
                "\t\t<TimeInterpolationType>0</TimeInterpolationType>\n"
            }
            RetimeInterpolation::FrameBlending => {
                "\t\t<TimeInterpolationType>1</TimeInterpolationType>\n"
            }
            RetimeInterpolation::OpticalFlow => {
                "\t\t<TimeInterpolationType>2</TimeInterpolationType>\n"
            }
            RetimeInterpolation::Default => "",
        };
        if let Some(ref tr) = native_tr {
            report.messages.push(ConversionMessage {
                severity: Severity::Info,
                code: "SPEED_RAMP_NATIVE".into(),
                sequence: Some(seq.name.clone()),
                clip: Some(clip.name.clone()),
                message: format!(
                    "Encoded variable speed ramp ({} keyframes, {} segment(s){}) natively as Premiere <TimeRemapping>.",
                    clip.speed_keyframes.len(),
                    tr.segment_count,
                    if tr.reversed { ", reversed" } else { "" }
                ),
            });
            if tr.has_mixed_direction {
                report.messages.push(ConversionMessage {
                    severity: Severity::Warning,
                    code: "SPEED_RAMP_MIXED_DIRECTION".into(),
                    sequence: Some(seq.name.clone()),
                    clip: Some(clip.name.clone()),
                    message: "Speed ramp mixes forward and reverse segments; Premiere Pro <TimeRemapping> may clamp reverse segments inside a forward clip.".into(),
                });
            }
        }

        let adj_xml = if clip.source_kind == ClipSourceKind::AdjustmentLayer {
            "\t\t<AdjustmentLayer>true</AdjustmentLayer>\n"
        } else {
            ""
        };

        let vc_id = self.alloc_id();
        self.push(format!(
            "\t<VideoClip ObjectID=\"{vc_id}\" ClassID=\"9308dbef-2440-4acb-9ab2-953b9a4e82ec\" Version=\"11\">\n\
             \t\t<Clip Version=\"18\">\n\
             {label_xml}\
             \t\t\t<MarkerOwner Version=\"1\"><Markers ObjectRef=\"{markers_id}\" /></MarkerOwner>\n\
             \t\t\t<Source ObjectRef=\"{source_id}\" />\n\
             {time_remap_xml}\
             \t\t\t<ClipID>{}</ClipID>\n\
             {speed_xml}\
             {reverse_xml}\
             {multicam_xml}\
             \t\t\t<InPoint>{in_ticks}</InPoint>\n\
             \t\t\t<OutPoint>{out_ticks}</OutPoint>\n\
             \t\t</Clip>\n\
             {adj_xml}\
             {time_interp_xml}\
             \t</VideoClip>",
            Uuid::new_v4()
        ));

        let subclip_name = if clip.source_kind == ClipSourceKind::Title {
            "Graphic"
        } else {
            clip.name.as_str()
        };
        let subclip_id = self.alloc_id();
        self.push(format!(
            "\t<SubClip ObjectID=\"{subclip_id}\" ClassID=\"e0c58dc9-dbdd-4166-aef7-5db7e3f22e84\" Version=\"6\">\n\
             \t\t<Clip ObjectRef=\"{vc_id}\" />\n\
             \t\t<MasterClip ObjectURef=\"{master_clip_uid}\" />\n\
             \t\t<Name>{}</Name>\n\
             \t\t<OrigChGrp>0</OrigChGrp>\n\
             \t</SubClip>",
            xml_escape(subclip_name)
        ));

        let speed_factor = if native_tr.is_some() {
            1.0
        } else if clip.speed_percent.is_finite() && clip.speed_percent.abs() > 1e-3 {
            clip.speed_percent.abs() / 100.0
        } else {
            1.0
        };
        let chain_id = self.emit_video_component_chain(
            clip,
            in_ticks,
            speed_factor,
            clip_dur_sec,
            seq_w,
            seq_h,
            report,
        );

        let ti_id = self.alloc_id();
        let start_el = if start_ticks > 0 {
            format!("\t\t\t\t<Start>{start_ticks}</Start>\n")
        } else {
            String::new()
        };
        let deact_el = if !clip.enabled {
            "\t\t\t\t<Deactivated>true</Deactivated>\n"
        } else {
            ""
        };
        let head_el = head_tr
            .map(|id| format!("\t\t\t<HeadTransition ObjectRef=\"{id}\" />\n"))
            .unwrap_or_default();
        let tail_el = tail_tr
            .map(|id| format!("\t\t\t<TailTransition ObjectRef=\"{id}\" />\n"))
            .unwrap_or_default();
        self.push(format!(
            "\t<VideoClipTrackItem ObjectID=\"{ti_id}\" ClassID=\"368b0406-29e3-4923-9fcd-094fbf9a1089\" Version=\"8\">\n\
             \t\t<ClipTrackItem Version=\"8\">\n\
             \t\t\t<ComponentOwner Version=\"1\">\n\
             \t\t\t\t<Components ObjectRef=\"{chain_id}\" />\n\
             \t\t\t</ComponentOwner>\n\
             \t\t\t<TrackItem Version=\"4\">\n\
             {start_el}\
             \t\t\t\t<End>{end_ticks}</End>\n\
             {deact_el}\
             \t\t\t</TrackItem>\n\
             \t\t\t<SubClip ObjectRef=\"{subclip_id}\" />\n\
             {head_el}\
             {tail_el}\
             \t\t</ClipTrackItem>\n\
             \t\t<ToneMapSettings>{{\"peak\":-1,\"version\":3}}</ToneMapSettings>\n\
             \t\t<FrameRect>0,0,{seq_w},{seq_h}</FrameRect>\n\
             \t\t<PixelAspectRatio>1,1</PixelAspectRatio>\n\
             \t</VideoClipTrackItem>"
        ));

        let _ = seq;
        Some(ti_id)
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_audio_clip_item(
        &mut self,
        clip: &Clip,
        _seq: &Sequence,
        fps: Rational,
        track_channels: u32,
        head_tr: Option<u64>,
        tail_tr: Option<u64>,
        report: &mut ConversionReport,
    ) -> Option<u64> {
        let (source_id, master_clip_uid, base_markers_id, asset_dur_ticks, mc_selected_idx) =
            self.resolve_clip_source(clip, TrackKind::Audio)?;

        let start_f = clip.start_frame.max(0);
        let end_f = clip.end_frame.max(start_f.saturating_add(1));
        let start_ticks = clip
            .start_ticks
            .filter(|&t| t >= 0)
            .unwrap_or_else(|| fps.frames_to_adobe_ticks(start_f));
        let end_ticks = clip
            .end_ticks
            .filter(|&t| t > start_ticks)
            .unwrap_or_else(|| {
                fps.frames_to_adobe_ticks(end_f)
                    .max(start_ticks.saturating_add(1))
            });
        let (in_ticks, out_ticks, speed_xml, reverse_xml) = self.compute_clip_source_timing(
            clip,
            fps,
            end_ticks.saturating_sub(start_ticks),
            asset_dur_ticks,
        );
        if clip.speed_keyframes.len() > 2 {
            report.messages.push(ConversionMessage {
                severity: Severity::Warning,
                code: "AUDIO_SPEED_RAMP".into(),
                sequence: None,
                clip: Some(clip.name.clone()),
                message: format!(
                    "Premiere Pro does not support variable speed ramps on audio clips; approximated with average constant speed ({:.1}%).",
                    clip.speed_percent
                ),
            });
        }

        let markers_id = if self.options.include_markers && !clip.markers.is_empty() {
            report.markers_written += clip.markers.len();
            self.emit_markers(&clip.markers, fps)
        } else {
            base_markers_id
        };

        let media_handle = self
            .media_by_id
            .get(&clip.media_id)
            .or_else(|| {
                self.media_by_path
                    .get(&clip.media_path.replace('\\', "/").to_ascii_lowercase())
            });
        let is_stereo = media_handle.map(|h| h.is_stereo).unwrap_or(true);
        let is_multi_mono = media_handle.map(|h| h.is_multi_mono).unwrap_or(false);
        let asset_ch = media_handle.map(|h| h.audio_channels).unwrap_or(2).max(1);
        let stream_chs = media_handle
            .map(|h| h.audio_stream_channels.as_slice())
            .unwrap_or(&[]);
        let (ch_count, start_ch, channel_indices) = if !clip.audio_source_channels.is_empty() {
            let n = clip.audio_source_channels.len() as u32;
            let desired_ch = if n >= 6 && track_channels == 6 {
                6
            } else if n >= 2 && track_channels >= 2 {
                2
            } else {
                1
            };
            let resolved: Vec<u32> = clip
                .audio_source_channels
                .iter()
                .take(desired_ch as usize)
                .map(|&(s, c)| resolve_source_channel_index(s, c, stream_chs).min(asset_ch - 1))
                .collect();
            let count = (resolved.len() as u32).max(1);
            let first = resolved.first().copied().unwrap_or(0);
            (count, first, resolved)
        } else {
            let start_ch = clip.audio_channel.saturating_sub(1).min(asset_ch - 1);
            let avail_ch = asset_ch.saturating_sub(start_ch).max(1);
            let desired_ch = if track_channels == 6 && clip.audio_channel <= 1 && avail_ch >= 6 {
                6
            } else if track_channels == 1 || is_multi_mono {
                1
            } else if track_channels >= 2 {
                if is_stereo && start_ch == 0 && avail_ch >= 2 {
                    2
                } else {
                    1
                }
            } else if is_stereo && start_ch == 0 && avail_ch >= 2 {
                2
            } else {
                1
            };
            let ch_count = desired_ch.min(avail_ch).max(1);
            let indices: Vec<u32> = (0..ch_count).map(|o| start_ch + o).collect();
            (ch_count, start_ch, indices)
        };
        let (_, audio_layout) = premiere_channel_type_and_layout(ch_count);
        let secondary_idx_xml = if ch_count == 1 && start_ch > 0 {
            format!("\t\t<SecondaryIndex>{start_ch}</SecondaryIndex>\n")
        } else {
            String::new()
        };
        let orig_ch_grp = if is_multi_mono || start_ch > 0 {
            start_ch
        } else {
            0
        };
        let sec_ids = self.emit_secondary_contents_for_channels(source_id, &channel_indices);
        let mut sec_xml = String::new();
        for (i, sid) in sec_ids.iter().enumerate() {
            sec_xml.push_str(&format!(
                "\t\t\t<SecondaryContentItem Index=\"{i}\" ObjectRef=\"{sid}\" />\n"
            ));
        }

        let label_xml = self.clip_label_xml(clip, seq_is_container(clip.source_kind));
        let multicam_xml = if clip.source_kind == ClipSourceKind::MulticamClip
            && clip.active_angle.is_some()
        {
            let idx = mc_selected_idx.unwrap_or(0);
            format!(
                "\t\t\t<SelectedTrackIndex>{idx}</SelectedTrackIndex>\n\t\t\t<IsMulticam>true</IsMulticam>\n"
            )
        } else {
            String::new()
        };

        let maintain_pitch_xml = if clip.maintain_audio_pitch == Some(true) {
            "\t\t\t<MaintainAudioPitch>true</MaintainAudioPitch>\n"
        } else {
            ""
        };
        let audio_scaler_xml = match clip.maintain_audio_pitch {
            Some(true) => {
                "\t\t<AudioTimeScalerSettings>{\"m\":2,\"mp\":true,\"p\":0,\"t\":0,\"v\":1}</AudioTimeScalerSettings>\n"
            }
            Some(false) => {
                "\t\t<AudioTimeScalerSettings>{\"m\":2,\"mp\":false,\"p\":0,\"t\":0,\"v\":1}</AudioTimeScalerSettings>\n"
            }
            None => "",
        };

        let ac_id = self.alloc_id();
        self.push(format!(
            "\t<AudioClip ObjectID=\"{ac_id}\" ClassID=\"b8830d03-de02-41ee-84ec-fe566dc70cd9\" Version=\"8\">\n\
             \t\t<Clip Version=\"18\">\n\
             {label_xml}\
             \t\t\t<MarkerOwner Version=\"1\"><Markers ObjectRef=\"{markers_id}\" /></MarkerOwner>\n\
             \t\t\t<Source ObjectRef=\"{source_id}\" />\n\
             \t\t\t<ClipID>{}</ClipID>\n\
             {maintain_pitch_xml}\
             {speed_xml}\
             {reverse_xml}\
             {multicam_xml}\
             \t\t\t<InPoint>{in_ticks}</InPoint>\n\
             \t\t\t<OutPoint>{out_ticks}</OutPoint>\n\
             \t\t</Clip>\n\
             \t\t<SecondaryContents Version=\"1\">\n\
             {sec_xml}\
             \t\t</SecondaryContents>\n\
             \t\t<AudioChannelLayout>{audio_layout}</AudioChannelLayout>\n\
             {secondary_idx_xml}\
             {audio_scaler_xml}\
             \t</AudioClip>",
            Uuid::new_v4()
        ));

        let subclip_id = self.alloc_id();
        self.push(format!(
            "\t<SubClip ObjectID=\"{subclip_id}\" ClassID=\"e0c58dc9-dbdd-4166-aef7-5db7e3f22e84\" Version=\"6\">\n\
             \t\t<Clip ObjectRef=\"{ac_id}\" />\n\
             \t\t<MasterClip ObjectURef=\"{master_clip_uid}\" />\n\
             \t\t<Name>{}</Name>\n\
             \t\t<OrigChGrp>{orig_ch_grp}</OrigChGrp>\n\
             \t</SubClip>",
            xml_escape(&clip.name)
        ));

        let speed_factor = if clip.speed_percent.is_finite() && clip.speed_percent.abs() > 1e-3 {
            clip.speed_percent.abs() / 100.0
        } else {
            1.0
        };
        let clip_dur_sec =
            (end_f.saturating_sub(start_f).max(1) as f64) / fps.as_f64().max(1.0);
        let chain_id = self.emit_audio_component_chain(
            clip,
            ch_count,
            audio_layout,
            in_ticks,
            speed_factor,
            clip_dur_sec,
        );

        let ti_id = self.alloc_id();
        let start_el = if start_ticks > 0 {
            format!("\t\t\t\t<Start>{start_ticks}</Start>\n")
        } else {
            String::new()
        };
        let deact_el = if !clip.enabled {
            "\t\t\t\t<Deactivated>true</Deactivated>\n"
        } else {
            ""
        };
        let head_el = head_tr
            .map(|id| format!("\t\t\t<HeadTransition ObjectRef=\"{id}\" />\n"))
            .unwrap_or_default();
        let tail_el = tail_tr
            .map(|id| format!("\t\t\t<TailTransition ObjectRef=\"{id}\" />\n"))
            .unwrap_or_default();

        self.push(format!(
            "\t<AudioClipTrackItem ObjectID=\"{ti_id}\" ClassID=\"064ec682-9ba6-11d5-af2d-9ca32c7d6164\" Version=\"11\">\n\
             \t\t<ClipTrackItem Version=\"8\">\n\
             \t\t\t<ComponentOwner Version=\"1\">\n\
             \t\t\t\t<Components ObjectRef=\"{chain_id}\" />\n\
             \t\t\t</ComponentOwner>\n\
             \t\t\t<TrackItem Version=\"4\">\n\
             {start_el}\
             \t\t\t\t<End>{end_ticks}</End>\n\
             {deact_el}\
             \t\t\t</TrackItem>\n\
             \t\t\t<SubClip ObjectRef=\"{subclip_id}\" />\n\
             {head_el}\
             {tail_el}\
             \t\t</ClipTrackItem>\n\
             \t\t<ID>{}</ID>\n\
             \t\t<PreRenderComponentChainHashVersion>1</PreRenderComponentChainHashVersion>\n\
             \t</AudioClipTrackItem>",
            Uuid::new_v4()
        ));

        Some(ti_id)
    }

    /// Resolve `(source_id, master_clip_uid, base_markers_id, asset_dur_ticks, multicam_angle_idx)`.
    fn resolve_clip_source(
        &mut self,
        clip: &Clip,
        kind: TrackKind,
    ) -> Option<(u64, String, u64, i64, Option<u32>)> {
        if clip.source_kind.is_nested_container()
            && let Some(sh) = self.seq_handles.get(&clip.media_id).cloned()
        {
            let src_id = if kind == TrackKind::Video {
                sh.video_source_id
            } else {
                sh.audio_source_id
            };
            let angle_idx = if clip.source_kind == ClipSourceKind::MulticamClip {
                Some(resolve_multicam_angle_index(
                    clip.active_angle.as_deref(),
                    &sh.track_names,
                ))
            } else {
                None
            };
            let empty_markers = self.emit_markers(&[], Rational::FPS_25);
            return Some((src_id, sh.master_clip_uid, empty_markers, 0, angle_idx));
        }

        let norm_clip_path = clip.media_path.replace('\\', "/").to_ascii_lowercase();
        let handle = self
            .media_by_id
            .get(&clip.media_id)
            .or_else(|| self.media_by_path.get(&norm_clip_path))
            .cloned()?;
        let src_id = if kind == TrackKind::Video {
            handle.video_source_id.or(handle.audio_source_id)?
        } else {
            handle.audio_source_id.or(handle.video_source_id)?
        };
        Some((
            src_id,
            handle.master_clip_uid,
            handle.markers_id,
            handle.asset_duration_ticks,
            None,
        ))
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_synthetic_video_source(
        &mut self,
        fourcc_path: &str,
        media_title: &str,
        master_name: &str,
        is_adjustment_layer: bool,
        add_to_bin: bool,
        importer_prefs: Option<(String, String)>,
        fps: Rational,
        w: u32,
        h: u32,
    ) -> (u64, String, u64, i64) {
        let frame_ticks = fps.frames_to_adobe_ticks(1);
        let dur_ticks = 10_973_491_200_000_000i64; // 12h synthetic infinite duration (matches Premiere Pro 2026)

        let vs_id = self.alloc_id();
        let alpha_xml = if !is_adjustment_layer && importer_prefs.is_none() {
            "\t\t<AlphaInfoIsUncertain>true</AlphaInfoIsUncertain>\n\t\t<AlphaType>1</AlphaType>\n"
        } else {
            ""
        };
        self.push(format!(
            "\t<VideoStream ObjectID=\"{vs_id}\" ClassID=\"a36e4719-3ec6-4a0c-ab11-8b4aab377aa5\" Version=\"23\">\n\
             \t\t<Duration>{dur_ticks}</Duration>\n\
             \t\t<CodecType>1431194446</CodecType>\n\
             \t\t<IsStill>true</IsStill>\n\
             \t\t<IsContinuousTime>true</IsContinuousTime>\n\
             \t\t<OriginalColorSpace>{{\"baseColorProfile\":{{\"colorProfileName\":\"BT.709 RGB Full\"}},\"baseProfileType\":1}}</OriginalColorSpace>\n\
             {alpha_xml}\
             \t\t<FieldTypeIsUncertain>true</FieldTypeIsUncertain>\n\
             \t\t<FrameRate>{frame_ticks}</FrameRate>\n\
             \t\t<FrameRect>0,0,{w},{h}</FrameRect>\n\
             \t</VideoStream>"
        ));

        let prefs_xml = importer_prefs
            .map(|(b64, hash)| {
                format!("\t\t<ImporterPrefs Encoding=\"base64\" BinaryHash=\"{hash}\">{b64}</ImporterPrefs>\n")
            })
            .unwrap_or_default();
        let media_uid = Uuid::new_v4().to_string();
        self.push(format!(
            "\t<Media ObjectUID=\"{media_uid}\" ClassID=\"7a5c103e-f3ac-4391-b6b4-7cc3d2f9a7ff\" Version=\"30\">\n\
             \t\t<VideoStream ObjectRef=\"{vs_id}\" />\n\
             \t\t<ImplementationID>42008e7a-de6f-4270-96de-7e287abb9b4b</ImplementationID>\n\
             \t\t<Infinite>true</Infinite>\n\
             {prefs_xml}\
             \t\t<ActualMediaFilePath>{fourcc_path}</ActualMediaFilePath>\n\
             \t\t<FilePath>{fourcc_path}</FilePath>\n\
             \t\t<Title>{}</Title>\n\
             \t</Media>",
            xml_escape(media_title)
        ));

        let vms_id = self.alloc_id();
        self.push(format!(
            "\t<VideoMediaSource ObjectID=\"{vms_id}\" ClassID=\"e64ddf74-8fac-4682-8aa8-0e0ca2248949\" Version=\"2\">\n\
             \t\t<MediaSource Version=\"4\">\n\
             \t\t\t<Content Version=\"10\">\n\
             \t\t\t</Content>\n\
             \t\t\t<Media ObjectURef=\"{media_uid}\" />\n\
             \t\t</MediaSource>\n\
             \t\t<OriginalDuration>{dur_ticks}</OriginalDuration>\n\
             \t</VideoMediaSource>"
        ));

        let log_id = self.alloc_id();
        let td = video_time_display_format(fps, None);
        self.push(format!(
            "\t<ClipLoggingInfo ObjectID=\"{log_id}\" ClassID=\"77ab7fdd-dcdf-465d-9906-7a330ca1e738\" Version=\"10\">\n\
             \t\t<CaptureMode>2</CaptureMode>\n\
             \t\t<ClipName>{}</ClipName>\n\
             \t\t<MediaFrameRate>{frame_ticks}</MediaFrameRate>\n\
             \t\t<TimecodeFormat>{td}</TimecodeFormat>\n\
             \t</ClipLoggingInfo>",
            xml_escape(master_name)
        ));

        let mc_vc_id = self.alloc_id();
        self.push(format!(
            "\t<VideoClip ObjectID=\"{mc_vc_id}\" ClassID=\"9308dbef-2440-4acb-9ab2-953b9a4e82ec\" Version=\"11\">\n\
             \t\t<Clip Version=\"18\">\n\
             \t\t\t<Node Version=\"1\">\n\
             \t\t\t\t<Properties Version=\"1\">\n\
             \t\t\t\t\t<BE.Prefs.SyntheticMedia.DefaultIsDropFrame>false</BE.Prefs.SyntheticMedia.DefaultIsDropFrame>\n\
             \t\t\t\t</Properties>\n\
             \t\t\t</Node>\n\
             \t\t\t<Source ObjectRef=\"{vms_id}\" />\n\
             \t\t\t<ClipID>{}</ClipID>\n\
             \t\t\t<InUse>false</InUse>\n\
             \t\t\t<InPoint>0</InPoint>\n\
             \t\t\t<OutPoint>1270080000000</OutPoint>\n\
             \t\t</Clip>\n\
             \t</VideoClip>",
            Uuid::new_v4()
        ));

        let ch_grp_id = self.alloc_id();
        self.push(format!(
            "\t<ClipChannelGroupVectorSerializer ObjectID=\"{ch_grp_id}\" ClassID=\"a3127a8c-95d4-456e-a7f5-171b3f922426\" Version=\"1\">\n\
             \t\t<ClipChannelVectors Version=\"1\">\n\
             \t\t</ClipChannelVectors>\n\
             \t</ClipChannelGroupVectorSerializer>"
        ));

        let mc_uid = Uuid::new_v4().to_string();
        let adj_flag = if is_adjustment_layer {
            "\t\t<IsAdjustmentLayer>true</IsAdjustmentLayer>\n"
        } else {
            ""
        };
        self.push(format!(
            "\t<MasterClip ObjectUID=\"{mc_uid}\" ClassID=\"fb11c33a-b0a9-4465-aa94-b6d5db2628cf\" Version=\"12\">\n\
             \t\t<LoggingInfo ObjectRef=\"{log_id}\" />\n\
             \t\t<Clips Version=\"1\">\n\
             \t\t\t<Clip Index=\"0\" ObjectRef=\"{mc_vc_id}\" />\n\
             \t\t</Clips>\n\
             \t\t<AudioClipChannelGroups ObjectRef=\"{ch_grp_id}\" />\n\
             \t\t<Name>{}</Name>\n\
             {adj_flag}\
             \t\t<MasterClipChangeVersion>1</MasterClipChangeVersion>\n\
             \t</MasterClip>",
            xml_escape(master_name)
        ));

        // Premiere Pro stores Adjustment Layer & Color Matte MasterClips in a bin ClipProjectItem
        // (unlike Essential Graphics & Captions). Omitting this causes Premiere to create a
        // "Recovered Clips" bin on open.
        if is_adjustment_layer || add_to_bin {
            let cpi_uid = Uuid::new_v4().to_string();
            self.push(format!(
                "\t<ClipProjectItem ObjectUID=\"{cpi_uid}\" ClassID=\"cb4e0ed7-aca1-4171-8525-e3658dec06dd\" Version=\"1\">\n\
                 \t\t<ProjectItem Version=\"1\">\n\
                 \t\t\t<Node Version=\"1\">\n\
                 \t\t\t\t<Properties Version=\"1\">\n\
                 \t\t\t\t\t<Column.PropertyText.Label>BE.Prefs.LabelColors.3</Column.PropertyText.Label>\n\
                 \t\t\t\t</Properties>\n\
                 \t\t\t</Node>\n\
                 \t\t\t<Name>{}</Name>\n\
                 \t\t</ProjectItem>\n\
                 \t\t<MasterClip ObjectURef=\"{mc_uid}\" />\n\
                 \t</ClipProjectItem>",
                xml_escape(master_name)
            ));
            self.extra_root_cpis.push(cpi_uid);
        }

        let markers_id = self.emit_markers(&[], fps);
        (vms_id, mc_uid, markers_id, dur_ticks)
    }

    /// Emit a native Premiere Pro 2026 Essential Graphics `AE.ADBE Text` `VideoFilterComponent`.
    fn emit_text_component(
        &mut self,
        title: &TitleData,
        comp_id_num: u32,
        seq_w: u32,
        seq_h: u32,
    ) -> u64 {
        let (fb_b64, fb_hash) =
            encode_premiere_formatted_text_b64_with_hash(&title.text, &title.style, false);
        let p_src = self.alloc_id();
        self.push(format!(
            "\t<ArbVideoComponentParam ObjectID=\"{p_src}\" ClassID=\"313e54d4-6903-49ad-b0bf-8262cdd10f4e\" Version=\"3\">\n\
             \t\t<Node Version=\"1\">\n\
             \t\t\t<Properties Version=\"1\">\n\
             \t\t\t\t<ECP.Graphics.Expanded>true</ECP.Graphics.Expanded>\n\
             \t\t\t</Properties>\n\
             \t\t</Node>\n\
             \t\t<Name>Source Text</Name>\n\
             \t\t<ParameterControlType>9</ParameterControlType>\n\
             \t\t<ParameterID>1</ParameterID>\n\
             \t\t<StartKeyframePosition>{START_KF_SENTINEL}</StartKeyframePosition>\n\
             \t\t<StartKeyframeValue Encoding=\"base64\" BinaryHash=\"{fb_hash}\">{fb_b64}</StartKeyframeValue>\n\
             \t</ArbVideoComponentParam>"
        ));

        let p_tr = self.emit_bool_video_param(Some("Transform"), 2, false, Some(11), Some(false));
        // `AE.ADBE Text` places the TOP-LEFT corner of the `PREMIERE_TITLE_BOX_W × PREMIERE_TITLE_BOX_H`
        // paragraph box at `Position` (with `Anchor Point = 0:0`), whereas canonical `TextStyle`
        // stores the normalized center `(0.5, 0.5)` = frame center.
        let cx = title
            .style
            .position_x
            .filter(|v| v.is_finite())
            .unwrap_or(0.5)
            .clamp(-2.0, 3.0);
        let cy = title
            .style
            .position_y
            .filter(|v| v.is_finite())
            .unwrap_or(0.5)
            .clamp(-2.0, 3.0);
        let half_box_w = PREMIERE_TITLE_BOX_W / (2.0 * (seq_w.max(1) as f64));
        let half_box_h = PREMIERE_TITLE_BOX_H / (2.0 * (seq_h.max(1) as f64));
        let px = (cx - half_box_w).clamp(-4.0, 4.0);
        let py = (cy - half_box_h).clamp(-4.0, 4.0);
        let p_pos = self.emit_point_video_param("Position", 3, px, py);
        let p_scale = self.emit_float_video_param("Scale", 4, 100.0, None, 0.0, 4000.0);
        let p_hscale = self.emit_float_video_param("Horizontal Scale", 5, 100.0, None, 0.0, 4000.0);
        let p_uni = self.emit_bool_video_param(Some(" "), 6, true, None, None);
        let p_rot = self.emit_float_video_param("Rotation", 7, 0.0, Some(3), -32768.0, 32767.0);
        let p_op = self.emit_float_video_param("Opacity", 8, 100.0, None, 0.0, 100.0);
        let p_anc = self.emit_point_video_param("Anchor Point", 9, 0.0, 0.0);
        let p_tr_end = self.emit_bool_video_param(None, 10, false, Some(12), Some(false));
        let p_11 = self.emit_int_float_video_param(" ", 11, 0.0, 0, 32768);
        let p_12 = self.emit_int_float_video_param(" ", 12, 0.0, 0, 32768);
        let p_13 = self.emit_int_float_video_param("start", 13, 2.0, -100, 1_000_000_000);
        let p_14 = self.emit_int_float_video_param("end", 14, 2.0, -100, 1_000_000_000);
        let p_15 = self.emit_bool_video_param(Some(" "), 15, false, None, None);
        let p_16 = self.emit_bool_video_param(Some(" "), 16, false, None, None);
        let p_17 = self.emit_bool_video_param(Some(" "), 17, false, None, None);
        let p_18 = self.emit_bool_video_param(Some(" "), 18, false, None, None);
        let p_19 = self.emit_float_video_param("Parent Width", 19, 0.0, None, 0.0, 20000.0);
        let p_20 = self.emit_float_video_param("Parent Height", 20, 0.0, None, 0.0, 20000.0);
        let p_21 =
            self.emit_float_video_param("Parent Rotation", 21, 0.0, Some(3), -32768.0, 32767.0);
        let p_22 = self.emit_bool_video_param(Some(" "), 22, false, None, None);

        let params = [
            p_src, p_tr, p_pos, p_scale, p_hscale, p_uni, p_rot, p_op, p_anc, p_tr_end, p_11,
            p_12, p_13, p_14, p_15, p_16, p_17, p_18, p_19, p_20, p_21, p_22,
        ];
        let mut params_xml = String::new();
        for (idx, pid) in params.iter().enumerate() {
            params_xml.push_str(&format!(
                "\t\t\t\t<Param Index=\"{idx}\" ObjectRef=\"{pid}\" />\n"
            ));
        }

        let instance_name = title
            .text
            .lines()
            .next()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Text");
        let cid = self.alloc_id();
        let priv_hash = premiere_binary_hash(&[0u8]);
        self.push(format!(
            "\t<VideoFilterComponent ObjectID=\"{cid}\" ClassID=\"d10da199-beea-4dd1-b941-ed3a78766d50\" Version=\"9\">\n\
             \t\t<Component Version=\"7\">\n\
             \t\t\t<Node Version=\"1\">\n\
             \t\t\t\t<Properties Version=\"1\">\n\
             \t\t\t\t\t<BE.VideoComponentChain.ChildPinID>{comp_id_num}</BE.VideoComponentChain.ChildPinID>\n\
             \t\t\t\t\t<ECP.Filter.Expanded>true</ECP.Filter.Expanded>\n\
             \t\t\t\t</Properties>\n\
             \t\t\t</Node>\n\
             \t\t\t<Params Version=\"1\">\n\
             {params_xml}\
             \t\t\t</Params>\n\
             \t\t\t<ID>{comp_id_num}</ID>\n\
             \t\t\t<DisplayName>Text</DisplayName>\n\
             \t\t\t<InstanceName>{}</InstanceName>\n\
             \t\t</Component>\n\
             \t\t<PremiereFilterPrivateData Encoding=\"base64\" BinaryHash=\"{priv_hash}\">AA==</PremiereFilterPrivateData>\n\
             \t\t<VideoFilterType>2</VideoFilterType>\n\
             \t\t<MatchName>AE.ADBE Text</MatchName>\n\
             \t</VideoFilterComponent>",
            xml_escape(instance_name)
        ));
        cid
    }

    fn emit_bool_video_param(
        &mut self,
        name: Option<&str>,
        param_id: i32,
        val: bool,
        control_type: Option<i32>,
        upper_bound: Option<bool>,
    ) -> u64 {
        let id = self.alloc_id();
        let v = if val { "true" } else { "false" };
        let name_el = name
            .map(|n| format!("\t\t<Name>{}</Name>\n", xml_escape(n)))
            .unwrap_or_default();
        let ctl_el = control_type
            .map(|c| format!("\t\t<ParameterControlType>{c}</ParameterControlType>\n"))
            .unwrap_or_default();
        let ub_el = upper_bound
            .map(|b| {
                format!(
                    "\t\t<UpperBound>{}</UpperBound>\n",
                    if b { "true" } else { "false" }
                )
            })
            .unwrap_or_default();
        self.push(format!(
            "\t<VideoComponentParam ObjectID=\"{id}\" ClassID=\"cc12343e-f113-4d3b-ae05-b287db77d461\" Version=\"10\">\n\
             {name_el}\
             {ctl_el}\
             \t\t<ParameterID>{param_id}</ParameterID>\n\
             \t\t<StartKeyframe>{START_KF_SENTINEL},{v},0,0,0,0,0,0</StartKeyframe>\n\
             {ub_el}\
             \t</VideoComponentParam>"
        ));
        id
    }

    fn emit_float_video_param(
        &mut self,
        name: &str,
        param_id: i32,
        val: f64,
        control_type: Option<i32>,
        lower: f64,
        upper: f64,
    ) -> u64 {
        let id = self.alloc_id();
        let val = finite_or(val, 0.0);
        let ctl_el = control_type
            .map(|c| format!("\t\t<ParameterControlType>{c}</ParameterControlType>\n"))
            .unwrap_or_default();
        self.push(format!(
            "\t<VideoComponentParam ObjectID=\"{id}\" ClassID=\"fe47129e-6c94-4fc0-95d5-c056a517aaf3\" Version=\"10\">\n\
             \t\t<Name>{}</Name>\n\
             {ctl_el}\
             \t\t<ParameterID>{param_id}</ParameterID>\n\
             \t\t<StartKeyframe>{START_KF_SENTINEL},{val:.6},0,0,0,0,0,0</StartKeyframe>\n\
             \t\t<LowerBound>{lower}</LowerBound>\n\
             \t\t<UpperBound>{upper}</UpperBound>\n\
             \t</VideoComponentParam>",
            xml_escape(name)
        ));
        id
    }

    fn emit_int_float_video_param(
        &mut self,
        name: &str,
        param_id: i32,
        val: f64,
        lower: i64,
        upper: i64,
    ) -> u64 {
        let id = self.alloc_id();
        let val = finite_or(val, 0.0);
        self.push(format!(
            "\t<VideoComponentParam ObjectID=\"{id}\" ClassID=\"a4ff2d6e-7ac2-44f8-9d52-17d9ca50e542\" Version=\"10\">\n\
             \t\t<Name>{}</Name>\n\
             \t\t<ParameterID>{param_id}</ParameterID>\n\
             \t\t<StartKeyframe>{START_KF_SENTINEL},{val:.1},0,0,0,0,0,0</StartKeyframe>\n\
             \t\t<LowerBound>{lower}</LowerBound>\n\
             \t\t<UpperBound>{upper}</UpperBound>\n\
             \t</VideoComponentParam>",
            xml_escape(name)
        ));
        id
    }

    fn emit_point_video_param(&mut self, name: &str, param_id: i32, x: f64, y: f64) -> u64 {
        let id = self.alloc_id();
        let x = finite_or(x, 0.5);
        let y = finite_or(y, 0.5);
        self.push(format!(
            "\t<PointComponentParam ObjectID=\"{id}\" ClassID=\"ca81d347-309b-44d2-acc7-1c572efb973c\" Version=\"4\">\n\
             \t\t<Name>{}</Name>\n\
             \t\t<ParameterID>{param_id}</ParameterID>\n\
             \t\t<StartKeyframe>{START_KF_SENTINEL},{x:.6}:{y:.6},0,0,0,0,0,0,5,4,0,0,0,0</StartKeyframe>\n\
             \t</PointComponentParam>",
            xml_escape(name)
        ));
        id
    }

    /// Emit a native Premiere Pro 2026 `<CaptionDataClipTrack>` and all of its `<CaptionDataClipTrackItem>`
    /// + `<Block><FormattedTextData>` objects.
    fn emit_caption_track(&mut self, track: &SubtitleTrack, track_idx: usize, fps: Rational) -> String {
        let frame_ticks = fps.frames_to_adobe_ticks(1);
        let synth_dur = 10_973_491_200_000_000i64;
        let zero_ticks = 914_457_600_000_000i64; // 01:00:00:00 base offset for SyntheticCaption InPoint

        let mut item_ids: Vec<u64> = Vec::new();
        for cue in &track.cues {
            if cue.end_frame <= cue.start_frame || cue.text.trim().is_empty() {
                continue;
            }
            let start_f = cue.start_frame.max(0);
            let end_f = cue.end_frame.max(start_f.saturating_add(1));
            let start_ticks = fps.frames_to_adobe_ticks(start_f);
            let end_ticks = fps.frames_to_adobe_ticks(end_f);

            let ds_id = self.alloc_id();
            self.push(format!(
                "\t<DataStream ObjectID=\"{ds_id}\" ClassID=\"9e4e76eb-b72f-4b9b-9ea8-2887b1cc24fd\" Version=\"1\">\n\
                 \t\t<Duration>{synth_dur}</Duration>\n\
                 \t\t<FrameRate>{frame_ticks}</FrameRate>\n\
                 \t</DataStream>"
            ));

            let media_uid = Uuid::new_v4().to_string();
            self.push(format!(
                "\t<Media ObjectUID=\"{media_uid}\" ClassID=\"7a5c103e-f3ac-4391-b6b4-7cc3d2f9a7ff\" Version=\"30\">\n\
                 \t\t<DataStream ObjectRef=\"{ds_id}\" />\n\
                 \t\t<ImplementationID>42008e7a-de6f-4270-96de-7e287abb9b4b</ImplementationID>\n\
                 \t\t<Infinite>true</Infinite>\n\
                 \t\t<ActualMediaFilePath>1396920390</ActualMediaFilePath>\n\
                 \t\t<FilePath>1396920390</FilePath>\n\
                 \t\t<Title>SyntheticCaption</Title>\n\
                 \t</Media>"
            ));

            let dms_id = self.alloc_id();
            self.push(format!(
                "\t<DataMediaSource ObjectID=\"{dms_id}\" ClassID=\"ff36343e-4ece-4d37-ab61-e99b758f9d30\" Version=\"1\">\n\
                 \t\t<MediaSource Version=\"4\">\n\
                 \t\t\t<Content Version=\"10\">\n\
                 \t\t\t</Content>\n\
                 \t\t\t<Media ObjectURef=\"{media_uid}\" />\n\
                 \t\t</MediaSource>\n\
                 \t\t<OriginalDuration>{synth_dur}</OriginalDuration>\n\
                 \t</DataMediaSource>"
            ));

            let log_id = self.alloc_id();
            self.push(format!(
                "\t<ClipLoggingInfo ObjectID=\"{log_id}\" ClassID=\"77ab7fdd-dcdf-465d-9906-7a330ca1e738\" Version=\"10\">\n\
                 \t</ClipLoggingInfo>"
            ));
            let mc_clip_id = self.alloc_id();
            self.push(format!(
                "\t<TranscriptClip ObjectID=\"{mc_clip_id}\" ClassID=\"9e0179bb-153c-4884-b34b-eb7082f34384\" Version=\"2\">\n\
                 \t\t<DataClip Version=\"1\">\n\
                 \t\t\t<Clip Version=\"18\">\n\
                 \t\t\t\t<Source ObjectRef=\"{dms_id}\" />\n\
                 \t\t\t\t<ClipID>{}</ClipID>\n\
                 \t\t\t\t<InUse>false</InUse>\n\
                 \t\t\t</Clip>\n\
                 \t\t</DataClip>\n\
                 \t</TranscriptClip>",
                Uuid::new_v4()
            ));
            let ch_grp_id = self.alloc_id();
            self.push(format!(
                "\t<ClipChannelGroupVectorSerializer ObjectID=\"{ch_grp_id}\" ClassID=\"a3127a8c-95d4-456e-a7f5-171b3f922426\" Version=\"1\">\n\
                 \t\t<ClipChannelVectors Version=\"1\">\n\
                 \t\t</ClipChannelVectors>\n\
                 \t</ClipChannelGroupVectorSerializer>"
            ));
            let mc_uid = Uuid::new_v4().to_string();
            self.push(format!(
                "\t<MasterClip ObjectUID=\"{mc_uid}\" ClassID=\"fb11c33a-b0a9-4465-aa94-b6d5db2628cf\" Version=\"12\">\n\
                 \t\t<LoggingInfo ObjectRef=\"{log_id}\" />\n\
                 \t\t<Clips Version=\"1\">\n\
                 \t\t\t<Clip Index=\"0\" ObjectRef=\"{mc_clip_id}\" />\n\
                 \t\t</Clips>\n\
                 \t\t<AudioClipChannelGroups ObjectRef=\"{ch_grp_id}\" />\n\
                 \t\t<Name>SyntheticCaption</Name>\n\
                 \t\t<MasterClipChangeVersion>0</MasterClipChangeVersion>\n\
                 \t</MasterClip>"
            ));

            let tc_id = self.alloc_id();
            self.push(format!(
                "\t<TranscriptClip ObjectID=\"{tc_id}\" ClassID=\"9e0179bb-153c-4884-b34b-eb7082f34384\" Version=\"2\">\n\
                 \t\t<DataClip Version=\"1\">\n\
                 \t\t\t<Clip Version=\"18\">\n\
                 \t\t\t\t<Node Version=\"1\">\n\
                 \t\t\t\t\t<Properties Version=\"1\">\n\
                 \t\t\t\t\t\t<asl.clip.label.name>BE.Prefs.LabelColors.7</asl.clip.label.name>\n\
                 \t\t\t\t\t</Properties>\n\
                 \t\t\t\t</Node>\n\
                 \t\t\t\t<Source ObjectRef=\"{dms_id}\" />\n\
                 \t\t\t\t<ClipID>{}</ClipID>\n\
                 \t\t\t\t<InPoint>{}</InPoint>\n\
                 \t\t\t\t<OutPoint>{}</OutPoint>\n\
                 \t\t\t</Clip>\n\
                 \t\t</DataClip>\n\
                 \t</TranscriptClip>",
                Uuid::new_v4(),
                zero_ticks.saturating_add(start_ticks),
                zero_ticks.saturating_add(end_ticks)
            ));

            let sc_id = self.alloc_id();
            self.push(format!(
                "\t<SubClip ObjectID=\"{sc_id}\" ClassID=\"e0c58dc9-dbdd-4166-aef7-5db7e3f22e84\" Version=\"6\">\n\
                 \t\t<Clip ObjectRef=\"{tc_id}\" />\n\
                 \t\t<MasterClip ObjectURef=\"{mc_uid}\" />\n\
                 \t\t<Name>SyntheticCaption</Name>\n\
                 \t\t<OrigChGrp>0</OrigChGrp>\n\
                 \t</SubClip>"
            ));

            let chain_id = self.alloc_id();
            self.push(format!(
                "\t<DataComponentChain ObjectID=\"{chain_id}\" ClassID=\"1d83b349-453e-4099-801d-6b23edae1724\" Version=\"1\">\n\
                 \t\t<ComponentChain Version=\"3\">\n\
                 \t\t</ComponentChain>\n\
                 \t</DataComponentChain>"
            ));

            let cue_style = cue.style_override.as_ref().unwrap_or(&track.style);
            let (ftd_b64, ftd_hash) =
                encode_premiere_formatted_text_b64_with_hash(&cue.text, cue_style, true);
            let blk_id = self.alloc_id();
            self.push(format!(
                "\t<Block ObjectID=\"{blk_id}\" ClassID=\"d3782b80-516f-47e3-a7e8-e83779f0ed01\" Version=\"1\">\n\
                 \t\t<FormattedTextData Encoding=\"base64\" BinaryHash=\"{ftd_hash}\">{ftd_b64}</FormattedTextData>\n\
                 \t</Block>"
            ));

            let ti_id = self.alloc_id();
            let start_el = if start_ticks > 0 {
                format!("\t\t\t\t\t<Start>{start_ticks}</Start>\n")
            } else {
                String::new()
            };
            let dis_el = if !cue.enabled {
                "\t\t\t\t\t<Disabled>true</Disabled>\n"
            } else {
                ""
            };
            self.push(format!(
                "\t<CaptionDataClipTrackItem ObjectID=\"{ti_id}\" ClassID=\"541ba122-fe61-4350-abe5-040ed395006e\" Version=\"3\">\n\
                 \t\t<DataClipTrackItem Version=\"1\">\n\
                 \t\t\t<ClipTrackItem Version=\"8\">\n\
                 \t\t\t\t<ComponentOwner Version=\"1\">\n\
                 \t\t\t\t\t<Components ObjectRef=\"{chain_id}\" />\n\
                 \t\t\t\t</ComponentOwner>\n\
                 \t\t\t\t<TrackItem Version=\"4\">\n\
                 {start_el}\
                 \t\t\t\t\t<End>{end_ticks}</End>\n\
                 {dis_el}\
                 \t\t\t\t</TrackItem>\n\
                 \t\t\t\t<SubClip ObjectRef=\"{sc_id}\" />\n\
                 \t\t\t</ClipTrackItem>\n\
                 \t\t</DataClipTrackItem>\n\
                 \t\t<BlockVector Version=\"1\">\n\
                 \t\t\t<BlockVectorItem Index=\"0\" ObjectRef=\"{blk_id}\" />\n\
                 \t\t</BlockVector>\n\
                 \t</CaptionDataClipTrackItem>"
            ));
            item_ids.push(ti_id);
        }

        let mut items_xml = String::new();
        for (i, id) in item_ids.iter().enumerate() {
            items_xml.push_str(&format!(
                "\t\t\t\t\t\t<TrackItem Index=\"{i}\" ObjectRef=\"{id}\" />\n"
            ));
        }

        let track_uid = Uuid::new_v4().to_string();
        let (tpl_b64, tpl_hash) =
            encode_premiere_formatted_text_b64_with_hash("a", &track.style, true);
        let name_prop = if !track.name.is_empty() {
            format!(
                "\t\t\t\t\t\t\t<MZ.TrackName>{}</MZ.TrackName>\n",
                xml_escape(&track.name)
            )
        } else {
            String::new()
        };
        let muted_el = if !track.enabled {
            "\t\t\t\t\t<IsMuted>true</IsMuted>\n"
        } else {
            ""
        };
        let locked_el = if track.locked {
            "\t\t\t\t\t<IsLocked>true</IsLocked>\n"
        } else {
            ""
        };
        let lang_code = track
            .language
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or("en-us");
        let lang_el = format!("\t\t<LanguageCodeISO>{}</LanguageCodeISO>\n", xml_escape(lang_code));

        self.push(format!(
            "\t<CaptionDataClipTrack ObjectUID=\"{track_uid}\" ClassID=\"b9d20db2-f229-482d-87fd-10f1fa157107\" Version=\"1\">\n\
             \t\t<DataClipTrack Version=\"1\">\n\
             \t\t\t<ClipTrack Version=\"2\">\n\
             \t\t\t\t<Track Version=\"4\">\n\
             \t\t\t\t\t<Node Version=\"1\">\n\
             \t\t\t\t\t\t<Properties Version=\"1\">\n\
             {name_prop}\
             \t\t\t\t\t\t\t<TL.SQTrackExpanded>0</TL.SQTrackExpanded>\n\
             \t\t\t\t\t\t\t<TL.SQTrackExpandedHeight>25</TL.SQTrackExpandedHeight>\n\
             \t\t\t\t\t\t\t<TL.SQTrackShy>0</TL.SQTrackShy>\n\
             \t\t\t\t\t\t</Properties>\n\
             \t\t\t\t\t</Node>\n\
             {muted_el}\
             {locked_el}\
             \t\t\t\t\t<ID>{}</ID>\n\
             \t\t\t\t\t<MediaType>{MEDIA_TYPE_DATA}</MediaType>\n\
             \t\t\t\t\t<Index>{track_idx}</Index>\n\
             \t\t\t\t</Track>\n\
             \t\t\t\t<ClipItems Version=\"3\">\n\
             \t\t\t\t\t<TrackItems Version=\"1\">\n\
             {items_xml}\
             \t\t\t\t\t</TrackItems>\n\
             \t\t\t\t\t<MediaType>{MEDIA_TYPE_DATA}</MediaType>\n\
             \t\t\t\t\t<Index>{track_idx}</Index>\n\
             \t\t\t\t</ClipItems>\n\
             \t\t\t\t<TransitionItems Version=\"3\">\n\
             \t\t\t\t\t<MediaType>{MEDIA_TYPE_DATA}</MediaType>\n\
             \t\t\t\t\t<Index>{track_idx}</Index>\n\
             \t\t\t\t</TransitionItems>\n\
             \t\t\t</ClipTrack>\n\
             \t\t</DataClipTrack>\n\
             \t\t<CaptionDataTemplateStyle Encoding=\"base64\" BinaryHash=\"{tpl_hash}\">{tpl_b64}</CaptionDataTemplateStyle>\n\
             {lang_el}\
             \t</CaptionDataClipTrack>",
            track_idx + 1
        ));

        track_uid
    }

    fn compute_clip_source_timing(
        &self,
        clip: &Clip,
        seq_fps: Rational,
        timeline_dur_ticks: i64,
        _asset_dur_ticks: i64,
    ) -> (i64, i64, String, String) {
        let is_reversed = clip.reversed || clip.speed_percent < 0.0;
        let abs_speed = clip.speed_percent.abs();
        let is_freeze = abs_speed < 0.01;
        let speed_factor = if is_freeze {
            0.005
        } else if abs_speed.is_finite() && abs_speed > 0.0 {
            abs_speed / 100.0
        } else {
            1.0
        };

        let speed_xml = if (speed_factor - 1.0).abs() > 1e-4 {
            format!("\t\t\t<PlaybackSpeed>{speed_factor:.6}</PlaybackSpeed>\n")
        } else {
            String::new()
        };
        let reverse_xml = if is_reversed {
            "\t\t\t<PlayBackwards>true</PlayBackwards>\n".to_string()
        } else {
            String::new()
        };

        if !is_freeze
            && let (Some(in_t), Some(out_t)) = (clip.source_in_ticks, clip.source_out_ticks)
            && out_t > in_t
        {
            return (in_t, out_t, speed_xml, reverse_xml);
        }

        let source_span = ((timeline_dur_ticks as f64) * speed_factor)
            .round()
            .max(1.0) as i64;
        // All format readers (including `nle-resolve`) normalize `clip.source_in_frame` into
        // canonical source-media frames at `clip.source_fps`.
        let in_rate = if clip.source_fps.num > 0 && clip.source_fps.den > 0 {
            clip.source_fps
        } else {
            seq_fps
        };
        let raw_in_ticks = clip
            .source_in_ticks
            .filter(|&t| t >= 0)
            .unwrap_or_else(|| in_rate.frames_to_adobe_ticks(clip.source_in_frame.max(0)));

        (raw_in_ticks, raw_in_ticks.saturating_add(source_span), speed_xml, reverse_xml)
    }

    fn clip_label_xml(&self, clip: &Clip, is_container: bool) -> String {
        if !self.options.include_clip_colors {
            return String::new();
        }
        let preset_idx = clip.label_preset_index.or_else(|| {
            clip.label_name
                .as_deref()
                .and_then(|s| s.rsplit('.').next()?.parse::<u8>().ok())
        });
        let Some(idx) = preset_idx else {
            if is_container {
                return "\t\t\t<Node Version=\"1\"><Properties Version=\"1\">\n\
                        \t\t\t\t<asl.clip.label.color>19005</asl.clip.label.color>\n\
                        \t\t\t\t<asl.clip.label.name>BE.Prefs.LabelColors.5</asl.clip.label.name>\n\
                        \t\t\t</Properties></Node>\n"
                    .to_string();
            }
            return String::new();
        };
        let color_int = premiere_label_color_int(idx);
        format!(
            "\t\t\t<Node Version=\"1\"><Properties Version=\"1\">\n\
             \t\t\t\t<asl.clip.label.color>{color_int}</asl.clip.label.color>\n\
             \t\t\t\t<asl.clip.label.name>BE.Prefs.LabelColors.{idx}</asl.clip.label.name>\n\
             \t\t\t</Properties></Node>\n"
        )
    }

    fn emit_audio_component_chain(
        &mut self,
        clip: &Clip,
        channels: u32,
        audio_layout: &str,
        in_ticks: i64,
        speed_factor: f64,
        clip_dur_sec: f64,
    ) -> u64 {
        let has_volume = clip.volume_db.abs() > 0.05 || clip.volume_keyframes.len() > 1;
        let has_pan = clip.pan.abs() > 1e-3 || clip.pan_keyframes.len() > 1;
        let has_pitch = clip.pitch_semitones.is_finite() && clip.pitch_semitones.abs() > 1e-4;
        if !has_volume && !has_pan && !has_pitch {
            let chain_id = self.alloc_id();
            self.push(format!(
                "\t<AudioComponentChain ObjectID=\"{chain_id}\" ClassID=\"3cb131d1-d3c0-47ae-a19a-bdf75ea11674\" Version=\"4\">\n\
                 \t\t<DefaultVol>true</DefaultVol>\n\
                 \t\t<DefaultVolumeComponentID>1</DefaultVolumeComponentID>\n\
                 \t\t<ComponentChain Version=\"3\">\n\
                 \t\t\t<Node Version=\"1\">\n\
                 \t\t\t\t<Properties Version=\"1\">\n\
                 \t\t\t\t\t<MZ.ComponentChain.ActiveComponentID>1</MZ.ComponentChain.ActiveComponentID>\n\
                 \t\t\t\t\t<MZ.ComponentChain.ActiveComponentParamIndex>4294967295</MZ.ComponentChain.ActiveComponentParamIndex>\n\
                 \t\t\t\t</Properties>\n\
                 \t\t\t</Node>\n\
                 \t\t</ComponentChain>\n\
                 \t</AudioComponentChain>"
            ));
            return chain_id;
        }

        // Verified against live Premiere Pro 2026 (`Keyframe_Test.prproj`):
        // Clip Volume uses `AudioFilterComponent` (`d77a90a0-6c9e-44bf-9b20-de8c21168fe1`, v4)
        // with `<FilterMatchName>Internal Volume Stereo|Mono</FilterMatchName>`,
        // Param[0] = `Mute` (`32657501-3aa4-445f-a49b-d09ecb9fa1ae`),
        // Param[1] = `Level` (`a714635e-a628-4b27-9d59-77eba47dbc1a`),
        // where `0 dB = 10^(-15/20) ≈ 0.177827941` and `+15 dB = 1.0`.
        let mute_param_id = self.alloc_id();
        self.push(format!(
            "\t<AudioComponentParam ObjectID=\"{mute_param_id}\" ClassID=\"32657501-3aa4-445f-a49b-d09ecb9fa1ae\" Version=\"10\">\n\
             \t\t<IsTimeVarying>false</IsTimeVarying>\n\
             \t\t<Name>Mute</Name>\n\
             \t\t<RangeLocked>false</RangeLocked>\n\
             \t</AudioComponentParam>"
        ));

        let level_param_id = self.alloc_id();
        let valid_vol_kfs: Vec<&ScalarKeyframe> = clip
            .volume_keyframes
            .iter()
            .filter(|kf| kf.time_sec.is_finite() && kf.value.is_finite())
            .collect();
        if valid_vol_kfs.len() > 1 {
            let mut kfs_str = String::new();
            for kf in &valid_vol_kfs {
                let t = in_ticks.saturating_add(
                    (kf.time_sec.clamp(0.0, clip_dur_sec)
                        * speed_factor.max(1e-4)
                        * ADOBE_TICKS_PER_SECOND as f64)
                        .round() as i64,
                );
                let amp = finite_or(db_to_premiere_clip_level(kf.value), 1.0);
                let suffix = premiere_scalar_kf_suffix(kf.interpolation);
                kfs_str.push_str(&format!("{t},{amp:.12},{suffix};"));
            }
            let cur_amp = finite_or(db_to_premiere_clip_level(valid_vol_kfs[0].value), 1.0);
            self.push(format!(
                "\t<AudioComponentParam ObjectID=\"{level_param_id}\" ClassID=\"a714635e-a628-4b27-9d59-77eba47dbc1a\" Version=\"10\">\n\
                 \t\t<CurrentValue>{cur_amp:.12}</CurrentValue>\n\
                 \t\t<IsTimeVarying>true</IsTimeVarying>\n\
                 \t\t<Keyframes>{kfs_str}</Keyframes>\n\
                 \t\t<Name>Level</Name>\n\
                 \t\t<UnitsString>dB</UnitsString>\n\
                 \t</AudioComponentParam>"
            ));
        } else {
            let amp = finite_or(
                db_to_premiere_clip_level(if has_volume {
                    finite_or(clip.volume_db, 0.0)
                } else {
                    0.0
                }),
                1.0,
            );
            self.push(format!(
                "\t<AudioComponentParam ObjectID=\"{level_param_id}\" ClassID=\"a714635e-a628-4b27-9d59-77eba47dbc1a\" Version=\"10\">\n\
                 \t\t<StartKeyframe>{START_KF_SENTINEL},{amp:.12},0,0,0,0,0,0</StartKeyframe>\n\
                 \t\t<CurrentValue>{amp:.12}</CurrentValue>\n\
                 \t\t<IsTimeVarying>false</IsTimeVarying>\n\
                 \t\t<Name>Level</Name>\n\
                 \t\t<UnitsString>dB</UnitsString>\n\
                 \t</AudioComponentParam>"
            ));
        }

        let (channel_type, filter_match_name, channel_config) = match channels {
            6 => (
                2,
                "Internal Volume 5.1",
                r#"{"in":[{"layout":[100,101,102,103,104,105],"name":"5.1 In","type":0}],"out":[{"layout":[100,101,102,103,104,105],"name":"5.1 Out","type":0}]}"#,
            ),
            2.. => (
                1,
                "Internal Volume Stereo",
                r#"{"in":[{"layout":[100,101],"name":"Stereo In","type":0}],"out":[{"layout":[100,101],"name":"Stereo Out","type":0}]}"#,
            ),
            _ => (
                0,
                "Internal Volume Mono",
                r#"{"in":[{"layout":[0],"name":"Mono In","type":0}],"out":[{"layout":[0],"name":"Mono Out","type":0}]}"#,
            ),
        };

        let mut audio_comp_ids: Vec<u64> = Vec::new();
        let vol_comp_id = self.alloc_id();
        self.push(format!(
            "\t<AudioFilterComponent ObjectID=\"{vol_comp_id}\" ClassID=\"d77a90a0-6c9e-44bf-9b20-de8c21168fe1\" Version=\"4\">\n\
             \t\t<AudioComponent Version=\"3\">\n\
             \t\t\t<Component Version=\"7\">\n\
             \t\t\t\t<Params Version=\"1\">\n\
             \t\t\t\t\t<Param Index=\"0\" ObjectRef=\"{mute_param_id}\" />\n\
             \t\t\t\t\t<Param Index=\"1\" ObjectRef=\"{level_param_id}\" />\n\
             \t\t\t\t</Params>\n\
             \t\t\t\t<ID>1</ID>\n\
             \t\t\t\t<Intrinsic>true</Intrinsic>\n\
             \t\t\t</Component>\n\
             \t\t\t<AudioChannelLayout>{audio_layout}</AudioChannelLayout>\n\
             \t\t\t<AudioComponentType>0</AudioComponentType>\n\
             \t\t\t<FrameRate>{TICKS_PER_48KHZ_SAMPLE}</FrameRate>\n\
             \t\t\t<ChannelType>{channel_type}</ChannelType>\n\
             \t\t</AudioComponent>\n\
             \t\t<FilterPreset>0</FilterPreset>\n\
             \t\t<ChannelConfigData>{channel_config}</ChannelConfigData>\n\
             \t\t<FilterMatchName>{filter_match_name}</FilterMatchName>\n\
             \t\t<FilterIndex>-1</FilterIndex>\n\
             \t</AudioFilterComponent>"
        ));
        audio_comp_ids.push(vol_comp_id);

        let mut next_audio_comp_id = 3u32;
        if has_pan {
            let pan_param_id = self.alloc_id();
            let valid_pan_kfs: Vec<&ScalarKeyframe> = clip
                .pan_keyframes
                .iter()
                .filter(|kf| kf.time_sec.is_finite() && kf.value.is_finite())
                .collect();
            if valid_pan_kfs.len() > 1 {
                let mut kfs_str = String::new();
                for kf in &valid_pan_kfs {
                    let t = in_ticks.saturating_add(
                        (kf.time_sec.clamp(0.0, clip_dur_sec)
                            * speed_factor.max(1e-4)
                            * ADOBE_TICKS_PER_SECOND as f64)
                            .round() as i64,
                    );
                    let v = kf.value.clamp(-100.0, 100.0);
                    let suffix = premiere_scalar_kf_suffix(kf.interpolation);
                    kfs_str.push_str(&format!("{t},{v:.6},{suffix};"));
                }
                let cur_v = valid_pan_kfs[0].value.clamp(-100.0, 100.0);
                self.push(format!(
                    "\t<AudioComponentParam ObjectID=\"{pan_param_id}\" ClassID=\"a714635e-a628-4b27-9d59-77eba47dbc1a\" Version=\"10\">\n\
                     \t\t<CurrentValue>{cur_v:.6}</CurrentValue>\n\
                     \t\t<IsTimeVarying>true</IsTimeVarying>\n\
                     \t\t<Keyframes>{kfs_str}</Keyframes>\n\
                     \t\t<Name>Balance</Name>\n\
                     \t\t<ParameterID>1</ParameterID>\n\
                     \t\t<UnitsString>%</UnitsString>\n\
                     \t\t<LowerBound>-100</LowerBound>\n\
                     \t\t<UpperBound>100</UpperBound>\n\
                     \t</AudioComponentParam>"
                ));
            } else {
                let v = finite_or(clip.pan, 0.0).clamp(-100.0, 100.0);
                self.push(format!(
                    "\t<AudioComponentParam ObjectID=\"{pan_param_id}\" ClassID=\"a714635e-a628-4b27-9d59-77eba47dbc1a\" Version=\"10\">\n\
                     \t\t<StartKeyframe>{START_KF_SENTINEL},{v:.6},0,0,0,0,0,0</StartKeyframe>\n\
                     \t\t<CurrentValue>{v:.6}</CurrentValue>\n\
                     \t\t<IsTimeVarying>false</IsTimeVarying>\n\
                     \t\t<Name>Balance</Name>\n\
                     \t\t<ParameterID>1</ParameterID>\n\
                     \t\t<UnitsString>%</UnitsString>\n\
                     \t\t<LowerBound>-100</LowerBound>\n\
                     \t\t<UpperBound>100</UpperBound>\n\
                     \t</AudioComponentParam>"
                ));
            }
            let pan_comp_id = self.alloc_id();
            self.push(format!(
                "\t<AudioFilterComponent ObjectID=\"{pan_comp_id}\" ClassID=\"d77a90a0-6c9e-44bf-9b20-de8c21168fe1\" Version=\"4\">\n\
                 \t\t<AudioComponent Version=\"3\">\n\
                 \t\t\t<Component Version=\"7\">\n\
                 \t\t\t\t<Params Version=\"1\">\n\
                 \t\t\t\t\t<Param Index=\"0\" ObjectRef=\"{pan_param_id}\" />\n\
                 \t\t\t\t</Params>\n\
                 \t\t\t\t<ID>{next_audio_comp_id}</ID>\n\
                 \t\t\t\t<DisplayName>Panner</DisplayName>\n\
                 \t\t\t\t<Intrinsic>true</Intrinsic>\n\
                 \t\t\t</Component>\n\
                 \t\t\t<AudioChannelLayout>{audio_layout}</AudioChannelLayout>\n\
                 \t\t\t<AudioComponentType>0</AudioComponentType>\n\
                 \t\t\t<FrameRate>{TICKS_PER_48KHZ_SAMPLE}</FrameRate>\n\
                 \t\t\t<ChannelType>{channel_type}</ChannelType>\n\
                 \t\t</AudioComponent>\n\
                 \t\t<FilterPreset>0</FilterPreset>\n\
                 \t\t<ChannelConfigData>{channel_config}</ChannelConfigData>\n\
                 \t\t<FilterMatchName>AE.ADBE Panner</FilterMatchName>\n\
                 \t\t<FilterIndex>-1</FilterIndex>\n\
                 \t</AudioFilterComponent>"
            ));
            audio_comp_ids.push(pan_comp_id);
            next_audio_comp_id += 1;
        }

        if has_pitch {
            let clamped = finite_or(clip.pitch_semitones, 0.0).clamp(-24.0, 24.0);
            let semi = clamped.trunc();
            let cents = (clamped - semi) * 100.0;
            let semi_param_id = self.alloc_id();
            self.push(format!(
                "\t<AudioComponentParam ObjectID=\"{semi_param_id}\" ClassID=\"a714635e-a628-4b27-9d59-77eba47dbc1a\" Version=\"10\">\n\
                 \t\t<StartKeyframe>{START_KF_SENTINEL},{semi:.6},0,0,0,0,0,0</StartKeyframe>\n\
                 \t\t<CurrentValue>{semi:.6}</CurrentValue>\n\
                 \t\t<IsTimeVarying>false</IsTimeVarying>\n\
                 \t\t<Name>Semi-tones</Name>\n\
                 \t\t<ParameterID>1</ParameterID>\n\
                 \t\t<LowerBound>-24</LowerBound>\n\
                 \t\t<UpperBound>24</UpperBound>\n\
                 \t</AudioComponentParam>"
            ));
            let cents_param_id = self.alloc_id();
            self.push(format!(
                "\t<AudioComponentParam ObjectID=\"{cents_param_id}\" ClassID=\"a714635e-a628-4b27-9d59-77eba47dbc1a\" Version=\"10\">\n\
                 \t\t<StartKeyframe>{START_KF_SENTINEL},{cents:.6},0,0,0,0,0,0</StartKeyframe>\n\
                 \t\t<CurrentValue>{cents:.6}</CurrentValue>\n\
                 \t\t<IsTimeVarying>false</IsTimeVarying>\n\
                 \t\t<Name>Cents</Name>\n\
                 \t\t<ParameterID>2</ParameterID>\n\
                 \t\t<LowerBound>-100</LowerBound>\n\
                 \t\t<UpperBound>100</UpperBound>\n\
                 \t</AudioComponentParam>"
            ));
            let pitch_comp_id = self.alloc_id();
            self.push(format!(
                "\t<AudioFilterComponent ObjectID=\"{pitch_comp_id}\" ClassID=\"d77a90a0-6c9e-44bf-9b20-de8c21168fe1\" Version=\"4\">\n\
                 \t\t<AudioComponent Version=\"3\">\n\
                 \t\t\t<Component Version=\"7\">\n\
                 \t\t\t\t<Params Version=\"1\">\n\
                 \t\t\t\t\t<Param Index=\"0\" ObjectRef=\"{semi_param_id}\" />\n\
                 \t\t\t\t\t<Param Index=\"1\" ObjectRef=\"{cents_param_id}\" />\n\
                 \t\t\t\t</Params>\n\
                 \t\t\t\t<ID>{next_audio_comp_id}</ID>\n\
                 \t\t\t\t<DisplayName>Pitch Shifter</DisplayName>\n\
                 \t\t\t</Component>\n\
                 \t\t\t<AudioChannelLayout>{audio_layout}</AudioChannelLayout>\n\
                 \t\t\t<AudioComponentType>0</AudioComponentType>\n\
                 \t\t\t<FrameRate>{TICKS_PER_48KHZ_SAMPLE}</FrameRate>\n\
                 \t\t\t<ChannelType>{channel_type}</ChannelType>\n\
                 \t\t</AudioComponent>\n\
                 \t\t<FilterPreset>0</FilterPreset>\n\
                 \t\t<ChannelConfigData>{channel_config}</ChannelConfigData>\n\
                 \t\t<FilterMatchName>AE.ADBE PitchShifter</FilterMatchName>\n\
                 \t\t<FilterIndex>-1</FilterIndex>\n\
                 \t</AudioFilterComponent>"
            ));
            audio_comp_ids.push(pitch_comp_id);
        }

        let mut comps_xml = String::new();
        for (i, cid) in audio_comp_ids.iter().enumerate() {
            comps_xml.push_str(&format!(
                "\t\t\t\t<Component Index=\"{i}\" ObjectRef=\"{cid}\" />\n"
            ));
        }

        let chain_id = self.alloc_id();
        self.push(format!(
            "\t<AudioComponentChain ObjectID=\"{chain_id}\" ClassID=\"3cb131d1-d3c0-47ae-a19a-bdf75ea11674\" Version=\"4\">\n\
             \t\t<DefaultChannelVolumeComponentID>2</DefaultChannelVolumeComponentID>\n\
             \t\t<ComponentChain Version=\"3\">\n\
             \t\t\t<Node Version=\"1\">\n\
             \t\t\t\t<Properties Version=\"1\">\n\
             \t\t\t\t\t<MZ.ComponentChain.ActiveComponentID>1</MZ.ComponentChain.ActiveComponentID>\n\
             \t\t\t\t\t<MZ.ComponentChain.ActiveComponentParamIndex>4294967295</MZ.ComponentChain.ActiveComponentParamIndex>\n\
             \t\t\t\t</Properties>\n\
             \t\t\t</Node>\n\
             \t\t\t<Components Version=\"1\">\n\
             {comps_xml}\
             \t\t\t</Components>\n\
             \t\t</ComponentChain>\n\
             \t\t<AudioChannelLayout>{audio_layout}</AudioChannelLayout>\n\
             \t\t<ChannelType>{channel_type}</ChannelType>\n\
             \t</AudioComponentChain>"
        ));
        chain_id
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_video_component_chain(
        &mut self,
        clip: &Clip,
        in_ticks: i64,
        speed_factor: f64,
        clip_dur_sec: f64,
        seq_w: u32,
        seq_h: u32,
        report: &mut ConversionReport,
    ) -> u64 {
        let mut comp_ids: Vec<u64> = Vec::new();
        let opacity_masks: Vec<nle_core::MaskLayer> = clip
            .effects
            .iter()
            .filter(|e| {
                e.enabled
                    && e.media_kind == TrackKind::Video
                    && e.match_name.to_ascii_lowercase().contains("adbe opacity")
            })
            .flat_map(|e| e.masks.iter().cloned())
            .collect();
        let has_custom_opacity = (clip.opacity - 100.0).abs() > 1e-3
            || !clip.blend_mode.is_normal()
            || clip.opacity_keyframes.len() > 1
            || !opacity_masks.is_empty();
        let m = &clip.motion;
        let has_custom_motion = (m.scale - 100.0).abs() >= 1e-6
            || m.scale_y.is_some()
            || m.position_x.abs() >= 1e-6
            || m.position_y.abs() >= 1e-6
            || m.rotation.abs() >= 1e-6
            || m.anchor_x.abs() >= 1e-6
            || m.anchor_y.abs() >= 1e-6
            || m.crop_left.abs() >= 1e-6
            || m.crop_right.abs() >= 1e-6
            || m.crop_top.abs() >= 1e-6
            || m.crop_bottom.abs() >= 1e-6
            || m.has_any_keyframes();

        // On Premiere Pro Adjustment Layers, intrinsic `AE.ADBE Motion` only transforms the
        // empty layer itself and does NOT affect clips underneath. Route Adjustment Layer
        // spatial transforms to the applied `AE.ADBE Geometry2` (Distort -> Transform) effect.
        let use_transform_effect =
            clip.source_kind == ClipSourceKind::AdjustmentLayer && has_custom_motion;
        let emit_intrinsic_motion = has_custom_motion && !use_transform_effect;

        if emit_intrinsic_motion {
            comp_ids.push(self.emit_motion_component(
                &clip.motion,
                in_ticks,
                speed_factor,
                clip_dur_sec,
            ));
        }
        if has_custom_opacity {
            comp_ids.push(self.emit_opacity_component(
                clip.opacity,
                &clip.opacity_keyframes,
                clip.blend_mode,
                &opacity_masks,
                in_ticks,
                speed_factor,
                clip_dur_sec,
                seq_w.max(1) as f64,
                seq_h.max(1) as f64,
            ));
        }
        let mut next_comp_id = 4u32;
        let has_crop = m.crop_left.abs() >= 1e-6
            || m.crop_right.abs() >= 1e-6
            || m.crop_top.abs() >= 1e-6
            || m.crop_bottom.abs() >= 1e-6
            || m.crop_softness.abs() >= 1e-6
            || m.crop_left_keyframes.len() > 1
            || m.crop_right_keyframes.len() > 1
            || m.crop_top_keyframes.len() > 1
            || m.crop_bottom_keyframes.len() > 1;
        if use_transform_effect {
            comp_ids.push(self.emit_transform_effect_component(
                &clip.motion,
                next_comp_id,
                in_ticks,
                speed_factor,
                clip_dur_sec,
            ));
            next_comp_id += 1;
            if has_crop {
                comp_ids.push(self.emit_crop_effect_component(
                    &clip.motion,
                    next_comp_id,
                    in_ticks,
                    speed_factor,
                    clip_dur_sec,
                ));
                next_comp_id += 1;
            }
        }
        if clip.source_kind == ClipSourceKind::Title {
            let td = clip.title_data.clone().unwrap_or_else(|| TitleData {
                text: clip.name.clone(),
                kind: TitleKind::EssentialGraphic,
                style: Default::default(),
            });
            comp_ids.push(self.emit_text_component(&td, next_comp_id, seq_w, seq_h));
            next_comp_id += 1;
        }
        if clip.motion.flip_h {
            comp_ids.push(self.emit_generic_video_filter_component(
                "Horizontal Flip",
                "AE.ADBE Horizontal Flip",
                next_comp_id,
            ));
            next_comp_id += 1;
        }
        if clip.motion.flip_v {
            comp_ids.push(self.emit_generic_video_filter_component(
                "Vertical Flip",
                "AE.ADBE Vertical Flip",
                next_comp_id,
            ));
            next_comp_id += 1;
        }
        if self.options.include_lumetri_grades {
            for lum in &clip.lumetri_effects {
                comp_ids.push(self.emit_lumetri_component(
                    lum,
                    next_comp_id,
                    in_ticks,
                    speed_factor,
                    seq_w.max(1) as f64,
                    seq_h.max(1) as f64,
                ));
                next_comp_id += 1;
                report.grades_attached += 1;

                let mut approx_parts: Vec<&str> = Vec::new();
                if lum.hue.is_some_and(|h| h.abs() > 1e-4) {
                    approx_parts.push("Primary Hue Rotation");
                }
                if lum.color_slice.as_ref().is_some_and(|cs| !cs.is_empty()) {
                    approx_parts.push("ColorSlice");
                }
                if !approx_parts.is_empty() {
                    report.messages.push(ConversionMessage {
                        severity: Severity::Warning,
                        code: "COLOR_GRADE_PARTIAL".into(),
                        sequence: None,
                        clip: Some(clip.name.clone()),
                        message: format!(
                            "Lumetri Color attached for '{}', but Resolve-specific {} adjustments do not have a 1:1 Premiere parameter and may need manual refinement.",
                            lum.display_name,
                            approx_parts.join(", ")
                        ),
                    });
                }
            }
        }
        let has_stabilization = clip.effects.iter().any(|e| {
            e.enabled
                && (e.category == nle_core::EffectCategory::Stabilization
                    || e.match_name
                        .to_ascii_lowercase()
                        .contains("subspacestabilizer")
                    || e.match_name.to_ascii_lowercase().contains("stabiliz"))
        });
        if has_stabilization {
            comp_ids.push(self.emit_warp_stabilizer_component(next_comp_id));
            next_comp_id += 1;
        }
        // Attach native censoring effects (Gaussian Blur / Mosaic) and matched third-party
        // Adobe/MediaCore video filter plugins (e.g. `AE.AGDL Multi-Layer Anonymizer`), along with
        // any attached `AE.ADBE AEMask2` shapes & tracking keyframes.
        for eff in &clip.effects {
            if !eff.enabled || eff.is_intrinsic || eff.media_kind != TrackKind::Video {
                continue;
            }
            let lower = eff.match_name.to_ascii_lowercase();
            let dlower = eff.display_name.to_ascii_lowercase();
            if lower.contains("adbe motion")
                || lower.contains("adbe opacity")
                || (use_transform_effect && lower.contains("adbe geometry2"))
                || lower.contains("lumetri")
                || lower.contains("subspacestabilizer")
                || lower.contains("time remapping")
                || lower.contains("horizontal flip")
                || lower.contains("vertical flip")
            {
                continue;
            }

            let is_blur = lower.contains("impact_blur_fx")
                || lower.contains("resolvefx.gaussianblur")
                || lower == "premiere.gaussian_blur"
                || lower.ends_with("gaussian.moef")
                || dlower == "gaussian blur"
                || dlower == "gaussian";
            let is_mosaic = lower.contains("impact_mosaic_fx")
                || lower.contains("resolvefx.mosaicblur")
                || lower == "premiere.mosaic"
                || lower.ends_with("pixellate.moef")
                || dlower == "mosaic"
                || dlower == "mosaic blur"
                || dlower == "pixellate";

            if is_blur {
                comp_ids.push(self.emit_impact_blur_component(
                    eff,
                    next_comp_id,
                    in_ticks,
                    speed_factor,
                    seq_w.max(1) as f64,
                    seq_h.max(1) as f64,
                ));
                next_comp_id += 1;
                continue;
            }
            if is_mosaic {
                comp_ids.push(self.emit_impact_mosaic_component(
                    eff,
                    next_comp_id,
                    in_ticks,
                    speed_factor,
                    seq_w.max(1) as f64,
                    seq_h.max(1) as f64,
                ));
                next_comp_id += 1;
                continue;
            }

            if !eff.match_name.starts_with("AE.") {
                continue;
            }
            comp_ids.push(self.emit_generic_video_filter_with_masks(
                &eff.display_name,
                &eff.match_name,
                eff,
                next_comp_id,
                in_ticks,
                speed_factor,
                seq_w.max(1) as f64,
                seq_h.max(1) as f64,
            ));
            next_comp_id += 1;
        }

        let chain_id = self.alloc_id();
        let mut comp_xml = String::new();
        if !comp_ids.is_empty() {
            comp_xml.push_str("\t\t\t<Components Version=\"1\">\n");
            for (i, cid) in comp_ids.iter().enumerate() {
                comp_xml.push_str(&format!(
                    "\t\t\t\t<Component Index=\"{i}\" ObjectRef=\"{cid}\" />\n"
                ));
            }
            comp_xml.push_str("\t\t\t</Components>\n");
        }
        let default_motion_xml = if !emit_intrinsic_motion {
            "\t\t<DefaultMotion>true</DefaultMotion>\n\t\t<DefaultMotionComponentID>1</DefaultMotionComponentID>\n"
        } else {
            ""
        };
        let default_opacity = if has_custom_opacity { "false" } else { "true" };
        self.push(format!(
            "\t<VideoComponentChain ObjectID=\"{chain_id}\" ClassID=\"0970e08a-f58f-4108-b29a-1a717b8e12e2\" Version=\"3\">\n\
             {default_motion_xml}\
             \t\t<DefaultOpacity>{default_opacity}</DefaultOpacity>\n\
             \t\t<DefaultOpacityComponentID>2</DefaultOpacityComponentID>\n\
             \t\t<ComponentChain Version=\"3\">\n\
             {comp_xml}\
             \t\t</ComponentChain>\n\
             \t</VideoComponentChain>"
        ));
        chain_id
    }

    /// Emit Premiere Pro's Distort -> Transform effect (`AE.ADBE Geometry2`), used on Adjustment
    /// Layers so spatial transforms affect all video tracks underneath.
    ///
    /// Verified against live Adobe Premiere Pro 2026 (`AE.ADBE Geometry2`):
    /// Premiere matches parameters strictly by `ParameterID`, and `Uniform Scale` (added in v2)
    /// sits at `Param Index="2"` with `ParameterID=11` while `Scale/Scale Height`..`Shutter Angle`
    /// occupy `ParameterID=3..10` and `Sampling` is `ParameterID=12`.
    fn emit_transform_effect_component(
        &mut self,
        m: &MotionTransform,
        comp_id_num: u32,
        in_ticks: i64,
        speed_factor: f64,
        clip_dur_sec: f64,
    ) -> u64 {
        let px = 0.5 + m.position_x;
        let py = 0.5 - m.position_y;
        let ax = 0.5 + m.anchor_x;
        let ay = 0.5 + m.anchor_y;
        let uniform = m.scale_y_keyframes.len() <= 1
            && m.scale_y
                .map(|sy| (sy - m.scale).abs() < 1e-4)
                .unwrap_or(true);
        let scale_h = m.scale_y.unwrap_or(m.scale);
        let scale_w = m.scale;

        let pos_kfs: Vec<PointKeyframe> = m
            .position_keyframes
            .iter()
            .map(|kf| PointKeyframe {
                time_sec: kf.time_sec,
                x: 0.5 + kf.x,
                y: 0.5 - kf.y,
                interpolation: kf.interpolation,
            })
            .collect();
        let anchor_kfs: Vec<PointKeyframe> = m
            .anchor_keyframes
            .iter()
            .map(|kf| PointKeyframe {
                time_sec: kf.time_sec,
                x: 0.5 + kf.x,
                y: 0.5 + kf.y,
                interpolation: kf.interpolation,
            })
            .collect();
        let scale_h_kfs: &[ScalarKeyframe] = if !uniform && m.scale_y_keyframes.len() > 1 {
            &m.scale_y_keyframes
        } else if uniform {
            &m.scale_keyframes
        } else {
            &[]
        };
        let scale_w_kfs: &[ScalarKeyframe] = if !uniform { &m.scale_keyframes } else { &[] };

        let p_anchor = self.emit_point_param_kf(
            "Anchor Point",
            1,
            ax,
            ay,
            &anchor_kfs,
            in_ticks,
            speed_factor,
            clip_dur_sec,
        );
        let p_pos = self.emit_point_param_kf(
            "Position",
            2,
            px,
            py,
            &pos_kfs,
            in_ticks,
            speed_factor,
            clip_dur_sec,
        );
        let p_unif = self.emit_bool_param("Uniform Scale", 11, uniform);
        let p_scale_h = self.emit_float_param_kf_ui(
            if uniform { "Scale" } else { "Scale Height" },
            3,
            scale_h,
            -30000.0,
            30000.0,
            Some(-200.0),
            Some(200.0),
            None,
            scale_h_kfs,
            in_ticks,
            speed_factor,
            clip_dur_sec,
        );
        let p_scale_w = self.emit_float_param_kf_ui(
            if uniform { " " } else { "Scale Width" },
            4,
            scale_w,
            -30000.0,
            30000.0,
            Some(-200.0),
            Some(200.0),
            None,
            scale_w_kfs,
            in_ticks,
            speed_factor,
            clip_dur_sec,
        );
        let p_skew = self.emit_float_param("Skew", 5, 0.0, -70.0, 70.0, None, None);
        let p_skew_axis = self.emit_float_param_kf(
            "Skew Axis",
            6,
            0.0,
            -32768.0,
            32767.0,
            None,
            Some(3),
            &[],
            in_ticks,
            speed_factor,
            clip_dur_sec,
        );
        let p_rot = self.emit_float_param_kf(
            "Rotation",
            7,
            m.rotation,
            -32768.0,
            32767.0,
            None,
            Some(3),
            &m.rotation_keyframes,
            in_ticks,
            speed_factor,
            clip_dur_sec,
        );
        let p_opacity = self.emit_float_param("Opacity", 8, 100.0, 0.0, 100.0, None, None);
        let p_use_shutter = self.emit_bool_param("Use Composition's Shutter Angle", 9, true);
        let p_shutter = self.emit_float_param("Shutter Angle", 10, 0.0, 0.0, 360.0, None, None);
        let p_sampling = self.emit_enum_param("Sampling", 12, 0, 0, 1, None);

        let params = [
            p_anchor,
            p_pos,
            p_unif,
            p_scale_h,
            p_scale_w,
            p_skew,
            p_skew_axis,
            p_rot,
            p_opacity,
            p_use_shutter,
            p_shutter,
            p_sampling,
        ];
        let mut params_xml = String::new();
        for (i, pid) in params.iter().enumerate() {
            params_xml.push_str(&format!(
                "\t\t\t\t<Param Index=\"{i}\" ObjectRef=\"{pid}\" />\n"
            ));
        }

        let cid = self.alloc_id();
        self.push(format!(
            "\t<VideoFilterComponent ObjectID=\"{cid}\" ClassID=\"d10da199-beea-4dd1-b941-ed3a78766d50\" Version=\"9\">\n\
             \t\t<Component Version=\"7\">\n\
             \t\t\t<Params Version=\"1\">\n\
             {params_xml}\
             \t\t\t</Params>\n\
             \t\t\t<ID>{comp_id_num}</ID>\n\
             \t\t\t<DisplayName>Transform</DisplayName>\n\
             \t\t</Component>\n\
             \t\t<VideoFilterType>2</VideoFilterType>\n\
             \t\t<MatchName>AE.ADBE Geometry2</MatchName>\n\
             \t</VideoFilterComponent>"
        ));
        cid
    }

    fn emit_crop_effect_component(
        &mut self,
        m: &MotionTransform,
        comp_id_num: u32,
        in_ticks: i64,
        speed_factor: f64,
        clip_dur_sec: f64,
    ) -> u64 {
        let p_left = self.emit_float_param_kf(
            "Left",
            1,
            finite_or(m.crop_left, 0.0).clamp(0.0, 100.0),
            0.0,
            100.0,
            None,
            None,
            &m.crop_left_keyframes,
            in_ticks,
            speed_factor,
            clip_dur_sec,
        );
        let p_top = self.emit_float_param_kf(
            "Top",
            2,
            finite_or(m.crop_top, 0.0).clamp(0.0, 100.0),
            0.0,
            100.0,
            None,
            None,
            &m.crop_top_keyframes,
            in_ticks,
            speed_factor,
            clip_dur_sec,
        );
        let p_right = self.emit_float_param_kf(
            "Right",
            3,
            finite_or(m.crop_right, 0.0).clamp(0.0, 100.0),
            0.0,
            100.0,
            None,
            None,
            &m.crop_right_keyframes,
            in_ticks,
            speed_factor,
            clip_dur_sec,
        );
        let p_bottom = self.emit_float_param_kf(
            "Bottom",
            4,
            finite_or(m.crop_bottom, 0.0).clamp(0.0, 100.0),
            0.0,
            100.0,
            None,
            None,
            &m.crop_bottom_keyframes,
            in_ticks,
            speed_factor,
            clip_dur_sec,
        );
        let p_zoom = self.emit_bool_param("Zoom", 5, false);
        let p_feather = self.emit_float_param(
            "Edge Feather",
            6,
            finite_or(m.crop_softness, 0.0).abs().clamp(0.0, 100.0),
            0.0,
            100.0,
            None,
            None,
        );
        let params = [p_left, p_top, p_right, p_bottom, p_zoom, p_feather];
        let mut params_xml = String::new();
        for (i, pid) in params.iter().enumerate() {
            params_xml.push_str(&format!(
                "\t\t\t\t<Param Index=\"{i}\" ObjectRef=\"{pid}\" />\n"
            ));
        }
        let cid = self.alloc_id();
        self.push(format!(
            "\t<VideoFilterComponent ObjectID=\"{cid}\" ClassID=\"d10da199-beea-4dd1-b941-ed3a78766d50\" Version=\"9\">\n\
             \t\t<Component Version=\"7\">\n\
             \t\t\t<Params Version=\"1\">\n\
             {params_xml}\
             \t\t\t</Params>\n\
             \t\t\t<ID>{comp_id_num}</ID>\n\
             \t\t\t<DisplayName>Crop</DisplayName>\n\
             \t\t</Component>\n\
             \t\t<VideoFilterType>2</VideoFilterType>\n\
             \t\t<MatchName>AE.ADBE AECrop</MatchName>\n\
             \t</VideoFilterComponent>"
        ));
        cid
    }

    fn emit_motion_component(
        &mut self,
        m: &MotionTransform,
        in_ticks: i64,
        speed_factor: f64,
        clip_dur_sec: f64,
    ) -> u64 {
        let px = 0.5 + m.position_x;
        let py = 0.5 - m.position_y;
        let ax = 0.5 + m.anchor_x;
        let ay = 0.5 + m.anchor_y;
        let uniform = m.scale_y_keyframes.len() <= 1
            && m.scale_y
                .map(|sy| (sy - m.scale).abs() < 1e-4)
                .unwrap_or(true);
        let scale_h = m.scale_y.unwrap_or(m.scale);
        let scale_w = m.scale;

        let pos_kfs: Vec<PointKeyframe> = m
            .position_keyframes
            .iter()
            .map(|kf| PointKeyframe {
                time_sec: kf.time_sec,
                x: 0.5 + kf.x,
                y: 0.5 - kf.y,
                interpolation: kf.interpolation,
            })
            .collect();
        let anchor_kfs: Vec<PointKeyframe> = m
            .anchor_keyframes
            .iter()
            .map(|kf| PointKeyframe {
                time_sec: kf.time_sec,
                x: 0.5 + kf.x,
                y: 0.5 + kf.y,
                interpolation: kf.interpolation,
            })
            .collect();
        let scale_h_kfs: &[ScalarKeyframe] = if !uniform && m.scale_y_keyframes.len() > 1 {
            &m.scale_y_keyframes
        } else if uniform {
            &m.scale_keyframes
        } else {
            &[]
        };
        let scale_w_kfs: &[ScalarKeyframe] = if !uniform { &m.scale_keyframes } else { &[] };

        let p_pos = self.emit_point_param_kf(
            "Position",
            1,
            px,
            py,
            &pos_kfs,
            in_ticks,
            speed_factor,
            clip_dur_sec,
        );
        let p_scale = self.emit_float_param_kf(
            "Scale",
            2,
            scale_h,
            0.0,
            10000.0,
            Some(200.0),
            None,
            scale_h_kfs,
            in_ticks,
            speed_factor,
            clip_dur_sec,
        );
        let p_scale_w = self.emit_float_param_kf(
            "Scale Width",
            3,
            scale_w,
            0.0,
            10000.0,
            Some(200.0),
            None,
            scale_w_kfs,
            in_ticks,
            speed_factor,
            clip_dur_sec,
        );
        let p_unif = self.emit_bool_param(" ", 4, uniform);
        let p_rot = self.emit_float_param_kf(
            "Rotation",
            5,
            m.rotation,
            -32768.0,
            32767.0,
            None,
            Some(3),
            &m.rotation_keyframes,
            in_ticks,
            speed_factor,
            clip_dur_sec,
        );
        let p_anchor = self.emit_point_param_kf(
            "Anchor Point",
            6,
            ax,
            ay,
            &anchor_kfs,
            in_ticks,
            speed_factor,
            clip_dur_sec,
        );
        let p_af = self.emit_double_param("Anti-flicker Filter", 7, 0.0, 0.0, 1.0);
        let p_cl = self.emit_float_param_kf(
            "Crop Left",
            8,
            m.crop_left,
            0.0,
            100.0,
            None,
            None,
            &m.crop_left_keyframes,
            in_ticks,
            speed_factor,
            clip_dur_sec,
        );
        let p_ct = self.emit_float_param_kf(
            "Crop Top",
            9,
            m.crop_top,
            0.0,
            100.0,
            None,
            None,
            &m.crop_top_keyframes,
            in_ticks,
            speed_factor,
            clip_dur_sec,
        );
        let p_cr = self.emit_float_param_kf(
            "Crop Right",
            10,
            m.crop_right,
            0.0,
            100.0,
            None,
            None,
            &m.crop_right_keyframes,
            in_ticks,
            speed_factor,
            clip_dur_sec,
        );
        let p_cb = self.emit_float_param_kf(
            "Crop Bottom",
            11,
            m.crop_bottom,
            0.0,
            100.0,
            None,
            None,
            &m.crop_bottom_keyframes,
            in_ticks,
            speed_factor,
            clip_dur_sec,
        );

        let params = [
            p_pos, p_scale, p_scale_w, p_unif, p_rot, p_anchor, p_af, p_cl, p_ct, p_cr, p_cb,
        ];
        let mut params_xml = String::new();
        for (i, pid) in params.iter().enumerate() {
            params_xml.push_str(&format!(
                "\t\t\t\t<Param Index=\"{i}\" ObjectRef=\"{pid}\" />\n"
            ));
        }

        let cid = self.alloc_id();
        let priv_hash = premiere_binary_hash(&[0x01, 0x12]);
        self.push(format!(
            "\t<VideoFilterComponent ObjectID=\"{cid}\" ClassID=\"d10da199-beea-4dd1-b941-ed3a78766d50\" Version=\"9\">\n\
             \t\t<Component Version=\"7\">\n\
             \t\t\t<Params Version=\"1\">\n\
             {params_xml}\
             \t\t\t</Params>\n\
             \t\t\t<ID>1</ID>\n\
             \t\t\t<Intrinsic>true</Intrinsic>\n\
             \t\t\t<DisplayName>Motion</DisplayName>\n\
             \t\t</Component>\n\
             \t\t<PremiereFilterPrivateData Encoding=\"base64\" BinaryHash=\"{priv_hash}\">ARI=</PremiereFilterPrivateData>\n\
             \t\t<VideoFilterType>2</VideoFilterType>\n\
             \t\t<MatchName>AE.ADBE Motion</MatchName>\n\
             \t</VideoFilterComponent>"
        ));
        cid
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_opacity_component(
        &mut self,
        opacity: f64,
        opacity_keyframes: &[ScalarKeyframe],
        blend_mode: BlendMode,
        masks: &[nle_core::MaskLayer],
        in_ticks: i64,
        speed_factor: f64,
        clip_dur_sec: f64,
        frame_w: f64,
        frame_h: f64,
    ) -> u64 {
        let clamped = opacity.clamp(0.0, 100.0);
        let (bm_param2, bm_param3) = blend_mode.to_premiere_params();
        let clamped_kfs: Vec<ScalarKeyframe> = opacity_keyframes
            .iter()
            .map(|kf| ScalarKeyframe {
                time_sec: kf.time_sec,
                value: kf.value.clamp(0.0, 100.0),
                interpolation: kf.interpolation,
            })
            .collect();
        let p_op = self.emit_float_param_kf(
            "Opacity",
            1,
            clamped,
            0.0,
            100.0,
            None,
            None,
            &clamped_kfs,
            in_ticks,
            speed_factor,
            clip_dur_sec,
        );
        let p_bm1 = self.emit_enum_param("Blend Mode", 2, bm_param2 as i32, 0, 27, Some(10));
        let p_bm2 = self.emit_enum_param("Blend Mode", 3, bm_param3 as i32, 0, 31, None);
        let (sub_xml, mask_count) =
            self.emit_mask_subcomponents(masks, in_ticks, speed_factor, frame_w, frame_h);
        let node_props_xml = if mask_count > 0 {
            format!(
                "\t\t\t<Node Version=\"1\">\n\
                 \t\t\t\t<Properties Version=\"1\">\n\
                 \t\t\t\t\t<BE.VideoFilterComponent.NextComponentNumber>{}</BE.VideoFilterComponent.NextComponentNumber>\n\
                 \t\t\t\t</Properties>\n\
                 \t\t\t</Node>\n",
                mask_count + 1
            )
        } else {
            String::new()
        };
        let cid = self.alloc_id();
        self.push(format!(
            "\t<VideoFilterComponent ObjectID=\"{cid}\" ClassID=\"d10da199-beea-4dd1-b941-ed3a78766d50\" Version=\"9\">\n\
             \t\t<Component Version=\"7\">\n\
             {node_props_xml}\
             \t\t\t<Params Version=\"1\">\n\
             \t\t\t\t<Param Index=\"0\" ObjectRef=\"{p_op}\" />\n\
             \t\t\t\t<Param Index=\"1\" ObjectRef=\"{p_bm1}\" />\n\
             \t\t\t\t<Param Index=\"2\" ObjectRef=\"{p_bm2}\" />\n\
             \t\t\t</Params>\n\
             \t\t\t<ID>2</ID>\n\
             \t\t\t<Intrinsic>true</Intrinsic>\n\
             \t\t\t<DisplayName>Opacity</DisplayName>\n\
             \t\t</Component>\n\
             {sub_xml}\
             \t\t<VideoFilterType>2</VideoFilterType>\n\
             \t\t<MatchName>AE.ADBE Opacity</MatchName>\n\
             \t</VideoFilterComponent>"
        ));
        cid
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_lumetri_component(
        &mut self,
        lum: &LumetriData,
        comp_id_num: u32,
        in_ticks: i64,
        speed_factor: f64,
        frame_w: f64,
        frame_h: f64,
    ) -> u64 {
        let mut params = Vec::new();
        // Premiere Lumetri has no standalone 4th Offset wheel or Resolve HDR zone wheels;
        // fold Primary Offset RGB and HDR Global zone gently into Basic Correction.
        let mut temp = lum.temperature.unwrap_or(0.0);
        let mut tint = lum.tint.unwrap_or(0.0);
        let mut exp = lum.exposure.unwrap_or(0.0);
        let mut sat = lum.saturation;
        if let Some([or, og, ob]) = lum.offset_rgb
            && [or, og, ob].iter().all(|v| v.is_finite())
        {
            let oy = 0.2126 * or + 0.7152 * og + 0.0722 * ob;
            exp = (exp + oy * 1.2).clamp(-5.0, 5.0);
            temp = (temp + (or - ob) * 120.0).clamp(-100.0, 100.0);
            tint = (tint + ((or + ob) * 0.5 - og) * 120.0).clamp(-100.0, 100.0);
        }
        if let Some(ref hdr) = lum.hdr_grade
            && let Some(global) = hdr
                .zones
                .iter()
                .find(|z| z.name.eq_ignore_ascii_case("global"))
        {
            if lum.exposure.is_none() && global.exposure.is_finite() && global.exposure.abs() > 1e-4
            {
                exp = (exp + global.exposure).clamp(-5.0, 5.0);
            }
            if lum.temperature.is_none()
                && let Some(ht) = global.temp
                && ht.is_finite()
                && ht.abs() > 1e-4
            {
                temp = (temp + ht * 100.0).clamp(-100.0, 100.0);
            }
            if lum.tint.is_none()
                && let Some(hti) = global.tint
                && hti.is_finite()
                && hti.abs() > 1e-4
            {
                tint = (tint + hti * 100.0).clamp(-100.0, 100.0);
            }
            if sat.is_none()
                && let Some(hs) = global.saturation
                && hs.is_finite()
                && (hs - 1.0).abs() > 1e-4
            {
                sat = Some((hs * 100.0).clamp(0.0, 200.0));
            }
        }
        // Approximate negative Resolve Color-page Blur radius (sharpen) into Lumetri Creative Sharpen
        // when no explicit Mid/Detail Sharpen value is set.
        let eff_sharpen = lum.sharpen.or_else(|| {
            lum.blur_radius_rgb.and_then(|[r, g, b]| {
                let avg = (r + g + b) / 3.0;
                if avg.is_finite() && avg < -1e-4 {
                    Some((-avg * 1000.0).clamp(0.0, 100.0))
                } else {
                    None
                }
            })
        });
        let has_basic = lum.temperature.is_some()
            || temp.abs() > 1e-6
            || lum.tint.is_some()
            || tint.abs() > 1e-6
            || lum.exposure.is_some()
            || exp.abs() > 1e-6
            || lum.contrast.is_some()
            || lum.highlights.is_some()
            || lum.shadows.is_some()
            || lum.whites.is_some()
            || lum.blacks.is_some()
            || sat.is_some();
        if has_basic {
            params.push(self.emit_bool_param(" ", 3, true));
        }
        if lum.temperature.is_some() || temp.abs() > 1e-6 {
            params.push(self.emit_float_param("Temperature", 7, temp, -100.0, 100.0, None, None));
        }
        if lum.tint.is_some() || tint.abs() > 1e-6 {
            params.push(self.emit_float_param("Tint", 8, tint, -100.0, 100.0, None, None));
        }
        if lum.exposure.is_some() || exp.abs() > 1e-6 {
            params.push(self.emit_float_param("Exposure", 11, exp, -5.0, 5.0, None, None));
        }
        if let Some(v) = lum.contrast {
            params.push(self.emit_float_param("Contrast", 12, v, -100.0, 100.0, None, None));
        }
        if let Some(v) = lum.highlights {
            params.push(self.emit_float_param("Highlights", 13, v, -100.0, 100.0, None, None));
        }
        if let Some(v) = lum.shadows {
            params.push(self.emit_float_param("Shadows", 14, v, -100.0, 100.0, None, None));
        }
        if let Some(v) = lum.whites {
            params.push(self.emit_float_param("Whites", 15, v, -100.0, 100.0, None, None));
        }
        if let Some(v) = lum.blacks {
            params.push(self.emit_float_param("Blacks", 16, v, -100.0, 100.0, None, None));
        }
        if let Some(v) = sat {
            params.push(self.emit_float_param("Saturation", 20, v, 0.0, 200.0, None, None));
        }
        if eff_sharpen.is_some() || lum.vibrance.is_some() {
            params.push(self.emit_bool_param(" ", 23, true));
        }
        if let Some(v) = eff_sharpen {
            params.push(self.emit_float_param("Sharpen", 29, v, -100.0, 100.0, None, None));
        }
        if let Some(v) = lum.vibrance {
            params.push(self.emit_float_param("Vibrance", 30, v, -100.0, 100.0, None, None));
        }
        let has_rgb_curves = lum.curves.as_ref().is_some_and(|c| !c.is_empty());
        let has_hue_sat_curves = lum.hue_sat_curves.as_ref().is_some_and(|c| !c.is_empty());
        if has_rgb_curves || has_hue_sat_curves {
            params.push(self.emit_bool_param(" ", 37, true));
        }
        if let Some(ref curves) = lum.curves
            && !curves.is_empty()
        {
            params.push(self.emit_bool_param(" ", 118, true));
            let curves_b64 = crate::lumetri::encode_rgb_curves_param39(curves);
            params.push(self.emit_arb_param(" ", 39, 9, &curves_b64));
        }
        if let Some(ref hs) = lum.hue_sat_curves
            && !hs.is_empty()
        {
            if !hs.hue_vs_sat.is_empty() {
                params.push(self.emit_bool_param(" ", 104, true));
                let b64 = crate::lumetri::encode_hue_sat_curve_520(3, &hs.hue_vs_sat);
                params.push(self.emit_arb_param("Hue vs Sat", 42, 9, &b64));
            }
            if !hs.hue_vs_hue.is_empty() {
                params.push(self.emit_bool_param(" ", 105, true));
                let b64 = crate::lumetri::encode_hue_sat_curve_520(3, &hs.hue_vs_hue);
                params.push(self.emit_arb_param("Hue vs Hue", 106, 9, &b64));
            }
            if !hs.hue_vs_luma.is_empty() {
                params.push(self.emit_bool_param(" ", 107, true));
                let b64 = crate::lumetri::encode_hue_sat_curve_520(3, &hs.hue_vs_luma);
                params.push(self.emit_arb_param("Hue vs Luma", 108, 9, &b64));
            }
            if !hs.luma_vs_sat.is_empty() {
                params.push(self.emit_bool_param(" ", 109, true));
                let b64 = crate::lumetri::encode_hue_sat_curve_520(2, &hs.luma_vs_sat);
                params.push(self.emit_arb_param("Luma vs Sat", 110, 9, &b64));
            }
            if !hs.sat_vs_sat.is_empty() {
                params.push(self.emit_bool_param(" ", 111, true));
                let b64 = crate::lumetri::encode_hue_sat_curve_520(2, &hs.sat_vs_sat);
                params.push(self.emit_arb_param("Sat vs Sat", 112, 9, &b64));
            }
        }
        let has_wheels = lum.shadows_wheel.is_some_and(|w| !w.is_neutral())
            || lum.midtones_wheel.is_some_and(|w| !w.is_neutral())
            || lum.highlights_wheel.is_some_and(|w| !w.is_neutral());
        if has_wheels {
            params.push(self.emit_bool_param(" ", 46, true));
            let wheels_b64 = crate::lumetri::encode_color_wheels_param47(
                lum.shadows_wheel,
                lum.midtones_wheel,
                lum.highlights_wheel,
            );
            params.push(self.emit_arb_param(" ", 47, 9, &wheels_b64));
        }

        let mut params_xml = String::new();
        for (i, pid) in params.iter().enumerate() {
            params_xml.push_str(&format!(
                "\t\t\t\t<Param Index=\"{i}\" ObjectRef=\"{pid}\" />\n"
            ));
        }
        let (sub_xml, mask_count) =
            self.emit_mask_subcomponents(&lum.masks, in_ticks, speed_factor, frame_w, frame_h);
        let node_props_xml = if mask_count > 0 {
            format!(
                "\t\t\t<Node Version=\"1\">\n\
                 \t\t\t\t<Properties Version=\"1\">\n\
                 \t\t\t\t\t<BE.VideoFilterComponent.NextComponentNumber>{}</BE.VideoFilterComponent.NextComponentNumber>\n\
                 \t\t\t\t</Properties>\n\
                 \t\t\t</Node>\n",
                mask_count + 1
            )
        } else {
            String::new()
        };
        let cid = self.alloc_id();
        self.push(format!(
            "\t<VideoFilterComponent ObjectID=\"{cid}\" ClassID=\"d10da199-beea-4dd1-b941-ed3a78766d50\" Version=\"9\">\n\
             \t\t<Component Version=\"7\">\n\
             {node_props_xml}\
             \t\t\t<Params Version=\"1\">\n\
             {params_xml}\
             \t\t\t</Params>\n\
             \t\t\t<ID>{comp_id_num}</ID>\n\
             \t\t\t<DisplayName>{}</DisplayName>\n\
             \t\t</Component>\n\
             {sub_xml}\
             \t\t<VideoFilterType>2</VideoFilterType>\n\
             \t\t<MatchName>AE.ADBE Lumetri</MatchName>\n\
             \t</VideoFilterComponent>",
            xml_escape(&lum.display_name)
        ));
        cid
    }

    /// Emit native Premiere Pro `<TimeRemapping>` + `<TimeComponentParam>` objects referenced from
    /// `<VideoClip><Clip><TimeRemapping ObjectRef="..."/>` (verified against Premiere Pro 2026
    /// `Retime_v1.prproj`).
    ///
    /// Sharp knots emit `ktype=6`; eased knots emit symmetric `ktype=7` (ramp start) and `ktype=8`
    /// (ramp end) pairs whose tangent lines intersect at the exact knot midpoint. Purely reversed
    /// speed ramps are reversed into monotonically non-decreasing `u`-space with `reversed = true`
    /// (`<PlayBackwards>true</PlayBackwards>`), matching Premiere's native representation.
    fn emit_native_time_remapping(
        &mut self,
        keyframes: &[SpeedKeyframe],
        clip_dur_sec: f64,
        asset_dur_ticks: i64,
    ) -> Option<EmittedTimeRemapping> {
        if keyframes.len() <= 2
            || !clip_dur_sec.is_finite()
            || keyframes.iter().any(|k| {
                !k.timeline_sec.is_finite()
                    || !k.source_sec.is_finite()
                    || !k.ease_in_sec.is_finite()
                    || !k.ease_out_sec.is_finite()
            })
        {
            return None;
        }
        let t_origin = keyframes[0].timeline_sec;
        let raw_span = (keyframes.last().unwrap().timeline_sec - t_origin).max(0.0);
        let span = if raw_span > 1e-4 {
            raw_span
        } else {
            clip_dur_sec.max(1e-3)
        };
        let scale = if raw_span > 1e-4 {
            clip_dur_sec.max(1e-3) / raw_span
        } else {
            1.0
        };

        let norm: Vec<SpeedKeyframe> = keyframes
            .iter()
            .map(|k| {
                SpeedKeyframe::eased(
                    ((k.timeline_sec - t_origin) * scale).clamp(0.0, clip_dur_sec.max(1e-3)),
                    k.source_sec.max(0.0),
                    k.ease_in_sec * scale,
                    k.ease_out_sec * scale,
                )
            })
            .collect();
        let _ = span;
        let clip_span = clip_dur_sec.max(1e-3);

        // Check directionality: purely reversed curves use <PlayBackwards>true</PlayBackwards>
        // with a monotonically increasing TimeRemapping curve.
        let all_non_inc = norm
            .windows(2)
            .all(|w| w[1].source_sec <= w[0].source_sec + 1e-5)
            && norm.last().unwrap().source_sec < norm[0].source_sec - 1e-5;
        let all_non_dec = norm
            .windows(2)
            .all(|w| w[1].source_sec >= w[0].source_sec - 1e-5);
        let has_mixed_direction = !all_non_inc && !all_non_dec;

        let (work_kfs, reversed): (Vec<SpeedKeyframe>, bool) = if all_non_inc {
            let rev: Vec<SpeedKeyframe> = norm
                .into_iter()
                .rev()
                .map(|k| {
                    SpeedKeyframe::eased(
                        (clip_span - k.timeline_sec).clamp(0.0, clip_span),
                        k.source_sec,
                        k.ease_out_sec,
                        k.ease_in_sec,
                    )
                })
                .collect();
            (rev, true)
        } else {
            (norm, false)
        };

        // Ensure there are at least 2 distinct speed segments or eased knots.
        let seg_count = work_kfs.len().saturating_sub(1);
        if seg_count < 2 {
            return None;
        }

        let first_src = work_kfs[0].source_sec.max(0.0);
        let last_src = work_kfs.last().unwrap().source_sec.max(0.0);
        let max_src = work_kfs
            .iter()
            .map(|k| k.source_sec.max(0.0))
            .fold(first_src, f64::max);
        let asset_dur_sec = (asset_dur_ticks.max(0) as f64) / (ADOBE_TICKS_PER_SECOND as f64);
        let media_dur = asset_dur_sec.max(max_src).max(0.04);

        // Prepend a 100% head handle [0, first_src] so Premiere's remap-domain u starts at 0.
        let u_offset = if first_src > 1e-4 { first_src } else { 0.0 };
        let in_ticks = (u_offset * ADOBE_TICKS_PER_SECOND as f64).round() as i64;
        let out_ticks = ((u_offset + clip_span) * ADOBE_TICKS_PER_SECOND as f64)
            .round()
            .max(in_ticks.saturating_add(1) as f64) as i64;

        // Premiere's type 7/8 ease pairs are symmetric around the interior knot.
        let raw_eases = clamped_speed_ease_handles(&work_kfs);
        let n = work_kfs.len();
        let mut sym_ease = vec![0.0_f64; n];
        for i in 1..(n - 1) {
            let (ein, eout) = raw_eases[i];
            if ein > 1e-4 || eout > 1e-4 {
                let e = if ein > 1e-4 && eout > 1e-4 {
                    0.5 * (ein + eout)
                } else {
                    ein.max(eout)
                };
                let dt_prev = (work_kfs[i].timeline_sec - work_kfs[i - 1].timeline_sec).max(0.0);
                let dt_next = (work_kfs[i + 1].timeline_sec - work_kfs[i].timeline_sec).max(0.0);
                sym_ease[i] = e.min(dt_prev * 0.49).min(dt_next * 0.49);
            }
        }
        // Guarantee adjacent symmetric ease pairs never overlap.
        for i in 0..(n - 1) {
            let dt = (work_kfs[i + 1].timeline_sec - work_kfs[i].timeline_sec).max(0.0);
            let sum = sym_ease[i] + sym_ease[i + 1];
            if sum > dt * 0.98 && sum > 1e-9 {
                let s = (dt * 0.98) / sum;
                sym_ease[i] *= s;
                sym_ease[i + 1] *= s;
            }
        }

        let mut pr_pts: Vec<(f64, f64, i32)> = Vec::with_capacity(n * 2 + 2);
        if u_offset > 1e-4 {
            pr_pts.push((0.0, 0.0, 6));
        }
        pr_pts.push((u_offset, first_src.clamp(0.0, media_dur), 6));
        for i in 1..(n - 1) {
            let u_i = u_offset + work_kfs[i].timeline_sec;
            let s_i = work_kfs[i].source_sec.clamp(0.0, media_dur);
            let e = sym_ease[i];
            if e > 1e-4 {
                let dt_in = (work_kfs[i].timeline_sec - work_kfs[i - 1].timeline_sec).max(1e-6);
                let dt_out = (work_kfs[i + 1].timeline_sec - work_kfs[i].timeline_sec).max(1e-6);
                let s_in = (work_kfs[i].source_sec - work_kfs[i - 1].source_sec) / dt_in;
                let s_out = (work_kfs[i + 1].source_sec - work_kfs[i].source_sec) / dt_out;
                pr_pts.push((u_i - e, (s_i - e * s_in).clamp(0.0, media_dur), 7));
                pr_pts.push((u_i + e, (s_i + e * s_out).clamp(0.0, media_dur), 8));
            } else {
                pr_pts.push((u_i, s_i, 6));
            }
        }
        pr_pts.push((u_offset + clip_span, last_src.clamp(0.0, media_dur), 6));
        if media_dur - last_src > 1e-4 {
            pr_pts.push((u_offset + clip_span + (media_dur - last_src), media_dur, 6));
        }

        let mut kfs_str = String::new();
        let mut prev_tick: i64 = -1;
        for (u_sec, src_sec, ktype) in pr_pts {
            if !u_sec.is_finite() || !src_sec.is_finite() {
                continue;
            }
            let mut ticks = (u_sec.max(0.0) * ADOBE_TICKS_PER_SECOND as f64).round() as i64;
            if ticks <= prev_tick {
                ticks = prev_tick.saturating_add(1);
            }
            prev_tick = ticks;
            kfs_str.push_str(&format!("{ticks},{src_sec:.12},{ktype},0,0,0,0,0;"));
        }

        let param_id = self.alloc_id();
        self.push(format!(
            "\t<TimeComponentParam ObjectID=\"{param_id}\" ClassID=\"278ae1f9-ab7b-4dff-a53c-21029a399a9d\" Version=\"9\">\n\
             \t\t<Name>Speed</Name>\n\
             \t\t<DiscontinuousInterpolate>false</DiscontinuousInterpolate>\n\
             \t\t<IsTimeVarying>true</IsTimeVarying>\n\
             \t\t<IsLocked>false</IsLocked>\n\
             \t\t<LowerBound>0</LowerBound>\n\
             \t\t<UpperBound>{media_dur:.12}</UpperBound>\n\
             \t\t<StartKeyframe>{START_KF_SENTINEL},0.000000000000000000000000,0,0,0,0,0,0</StartKeyframe>\n\
             \t\t<Keyframes>{kfs_str}</Keyframes>\n\
             \t\t<CurrentValue>{first_src:.12}</CurrentValue>\n\
             \t\t<Node Version=\"1\">\n\
             \t\t\t<Properties Version=\"1\">\n\
             \t\t\t\t<ECP.Slider.Expanded>true</ECP.Slider.Expanded>\n\
             \t\t\t</Properties>\n\
             \t\t</Node>\n\
             \t\t<ParameterID>-1</ParameterID>\n\
             \t</TimeComponentParam>"
        ));

        let tr_id = self.alloc_id();
        self.push(format!(
            "\t<TimeRemapping ObjectID=\"{tr_id}\" ClassID=\"ace5148e-9c9b-40ed-9f82-64cb67308464\" Version=\"2\">\n\
             \t\t<Keyframes ObjectRef=\"{param_id}\" />\n\
             \t</TimeRemapping>"
        ));

        Some(EmittedTimeRemapping {
            tr_id,
            in_ticks,
            out_ticks,
            reversed,
            segment_count: seg_count,
            has_mixed_direction,
        })
    }

    fn emit_warp_stabilizer_component(&mut self, comp_id_num: u32) -> u64 {
        self.emit_generic_video_filter_component(
            "Warp Stabilizer",
            "AE.ADBE SubspaceStabilizer",
            comp_id_num,
        )
    }

    fn emit_generic_video_filter_component(
        &mut self,
        display_name: &str,
        match_name: &str,
        comp_id_num: u32,
    ) -> u64 {
        let cid = self.alloc_id();
        self.push(format!(
            "\t<VideoFilterComponent ObjectID=\"{cid}\" ClassID=\"d10da199-beea-4dd1-b941-ed3a78766d50\" Version=\"9\">\n\
             \t\t<Component Version=\"7\">\n\
             \t\t\t<Params Version=\"1\" />\n\
             \t\t\t<ID>{comp_id_num}</ID>\n\
             \t\t\t<DisplayName>{}</DisplayName>\n\
             \t\t</Component>\n\
             \t\t<VideoFilterType>2</VideoFilterType>\n\
             \t\t<MatchName>{}</MatchName>\n\
             \t</VideoFilterComponent>",
            xml_escape(display_name),
            xml_escape(match_name)
        ));
        cid
    }

    fn emit_mask_subcomponents(
        &mut self,
        masks: &[nle_core::MaskLayer],
        in_ticks: i64,
        speed_factor: f64,
        frame_w: f64,
        frame_h: f64,
    ) -> (String, usize) {
        let mut sub_ids = Vec::new();
        for mask in masks {
            let next_num = (sub_ids.len() + 1) as u32;
            let mut alloc = || self.alloc_id();
            if let Some(emitted) = crate::masks::build_aemask2_subcomponent(
                mask,
                &mut alloc,
                next_num,
                in_ticks,
                speed_factor,
                frame_w,
                frame_h,
            ) {
                for obj in emitted.xml_objects {
                    self.push(obj);
                }
                sub_ids.push(emitted.subcomponent_id);
            }
        }
        if sub_ids.is_empty() {
            (String::new(), 0)
        } else {
            let mut s = String::from("\t\t<SubComponents Version=\"1\">\n");
            for (i, sid) in sub_ids.iter().enumerate() {
                s.push_str(&format!(
                    "\t\t\t<SubComponent Index=\"{i}\" ObjectRef=\"{sid}\" />\n"
                ));
            }
            s.push_str("\t\t</SubComponents>\n");
            (s, sub_ids.len())
        }
    }

    fn emit_impact_blur_component(
        &mut self,
        eff: &nle_core::EffectInstance,
        comp_id_num: u32,
        in_ticks: i64,
        speed_factor: f64,
        frame_w: f64,
        frame_h: f64,
    ) -> u64 {
        let amount = eff
            .parameters
            .iter()
            .find_map(|p| {
                let n = p.name.trim().to_ascii_lowercase();
                let v: f64 = p.value.trim().parse().ok()?;
                if !v.is_finite() {
                    return None;
                }
                if n == "hstrength" {
                    Some((v * 60.0).clamp(1.0, 100.0))
                } else if n == "amount" || n == "blurriness" {
                    Some(if v <= 1.0 {
                        (v * 60.0).clamp(1.0, 100.0)
                    } else {
                        v.clamp(0.0, 200.0)
                    })
                } else {
                    None
                }
            })
            .unwrap_or(20.0);

        let p_amt = self.emit_float_param("Amount", 3, amount, 0.0, 1000.0, Some(100.0), None);
        let p_thick = self.emit_float_param("Thickness", 4, amount, 0.0, 1000.0, Some(100.0), None);
        let p_unif = self.emit_bool_param("Uniform Blur", 5, true);
        let (sub_xml, mask_count) =
            self.emit_mask_subcomponents(&eff.masks, in_ticks, speed_factor, frame_w, frame_h);
        let node_props_xml = if mask_count > 0 {
            format!(
                "\t\t\t<Node Version=\"1\">\n\
                 \t\t\t\t<Properties Version=\"1\">\n\
                 \t\t\t\t\t<BE.VideoFilterComponent.NextComponentNumber>{}</BE.VideoFilterComponent.NextComponentNumber>\n\
                 \t\t\t\t</Properties>\n\
                 \t\t\t</Node>\n",
                mask_count + 1
            )
        } else {
            String::new()
        };

        let cid = self.alloc_id();
        self.push(format!(
            "\t<VideoFilterComponent ObjectID=\"{cid}\" ClassID=\"d10da199-beea-4dd1-b941-ed3a78766d50\" Version=\"9\">\n\
             \t\t<Component Version=\"7\">\n\
             {node_props_xml}\
             \t\t\t<Params Version=\"1\">\n\
             \t\t\t\t<Param Index=\"0\" ObjectRef=\"{p_amt}\" />\n\
             \t\t\t\t<Param Index=\"1\" ObjectRef=\"{p_thick}\" />\n\
             \t\t\t\t<Param Index=\"2\" ObjectRef=\"{p_unif}\" />\n\
             \t\t\t</Params>\n\
             \t\t\t<ID>{comp_id_num}</ID>\n\
             \t\t\t<DisplayName>Gaussian Blur</DisplayName>\n\
             \t\t</Component>\n\
             {sub_xml}\
             \t\t<VideoFilterType>2</VideoFilterType>\n\
             \t\t<MatchName>AE.Impact_Blur_FX</MatchName>\n\
             \t</VideoFilterComponent>"
        ));
        cid
    }

    fn emit_impact_mosaic_component(
        &mut self,
        eff: &nle_core::EffectInstance,
        comp_id_num: u32,
        in_ticks: i64,
        speed_factor: f64,
        frame_w: f64,
        frame_h: f64,
    ) -> u64 {
        let tiles = eff
            .parameters
            .iter()
            .find_map(|p| {
                let n = p.name.trim().to_ascii_lowercase();
                if n == "num. tiles" || n == "pixelfrequency" || n == "scale" {
                    p.value
                        .trim()
                        .parse::<f64>()
                        .ok()
                        .filter(|v| v.is_finite())
                        .map(|v| v.clamp(4.0, 200.0))
                } else {
                    None
                }
            })
            .unwrap_or(48.0);

        let p_tiles = self.emit_float_param("Num. Tiles", 4, tiles, 1.0, 1000.0, Some(200.0), None);
        let p_height =
            self.emit_float_param("Tile Height", 16, 80.0, 1.0, 500.0, Some(200.0), None);
        let p_round =
            self.emit_float_param("Tile Roundness", 15, 20.0, 0.0, 100.0, Some(100.0), None);
        let (sub_xml, mask_count) =
            self.emit_mask_subcomponents(&eff.masks, in_ticks, speed_factor, frame_w, frame_h);
        let node_props_xml = if mask_count > 0 {
            format!(
                "\t\t\t<Node Version=\"1\">\n\
                 \t\t\t\t<Properties Version=\"1\">\n\
                 \t\t\t\t\t<BE.VideoFilterComponent.NextComponentNumber>{}</BE.VideoFilterComponent.NextComponentNumber>\n\
                 \t\t\t\t</Properties>\n\
                 \t\t\t</Node>\n",
                mask_count + 1
            )
        } else {
            String::new()
        };

        let cid = self.alloc_id();
        self.push(format!(
            "\t<VideoFilterComponent ObjectID=\"{cid}\" ClassID=\"d10da199-beea-4dd1-b941-ed3a78766d50\" Version=\"9\">\n\
             \t\t<Component Version=\"7\">\n\
             {node_props_xml}\
             \t\t\t<Params Version=\"1\">\n\
             \t\t\t\t<Param Index=\"0\" ObjectRef=\"{p_tiles}\" />\n\
             \t\t\t\t<Param Index=\"1\" ObjectRef=\"{p_height}\" />\n\
             \t\t\t\t<Param Index=\"2\" ObjectRef=\"{p_round}\" />\n\
             \t\t\t</Params>\n\
             \t\t\t<ID>{comp_id_num}</ID>\n\
             \t\t\t<DisplayName>Mosaic</DisplayName>\n\
             \t\t</Component>\n\
             {sub_xml}\
             \t\t<VideoFilterType>2</VideoFilterType>\n\
             \t\t<MatchName>AE.Impact_Mosaic_FX</MatchName>\n\
             \t</VideoFilterComponent>"
        ));
        cid
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_generic_video_filter_with_masks(
        &mut self,
        display_name: &str,
        match_name: &str,
        eff: &nle_core::EffectInstance,
        comp_id_num: u32,
        in_ticks: i64,
        speed_factor: f64,
        frame_w: f64,
        frame_h: f64,
    ) -> u64 {
        let mut param_ids = Vec::new();
        // Translate cross-NLE Redact / Multi-Layer Anonymizer parameters when present
        if match_name.to_ascii_lowercase().contains("anonymizer") {
            let mut add_mapped = |name: &str, pid: u32, val: &str| {
                if val.eq_ignore_ascii_case("true") {
                    param_ids.push(self.emit_bool_param(name, pid, true));
                } else if val.eq_ignore_ascii_case("false") {
                    param_ids.push(self.emit_bool_param(name, pid, false));
                } else if let Ok(f) = val.parse::<f64>() {
                    param_ids.push(self.emit_float_param(name, pid, f, 0.0, 1000.0, None, None));
                }
            };
            for p in &eff.parameters {
                let n = p.name.trim().to_ascii_lowercase();
                let v = p.value.trim();
                match n.as_str() {
                    "distortamount" | "distortion amount" => add_mapped("Distortion Amount", 1, v),
                    "distortscale" | "distortion scale" => add_mapped("Distortion Scale", 2, v),
                    "blurradius" | "blur radius" => add_mapped("Blur Radius", 3, v),
                    "mosaicblocksize" | "mosaic block size" => {
                        add_mapped("Mosaic Block Size", 4, v)
                    }
                    "randomseed" | "random seed" => add_mapped("Random Seed", 5, v),
                    "temporaljitter" | "temporal jitter" => add_mapped("Temporal Jitter", 6, v),
                    "blackout" => add_mapped("Blackout", 7, v),
                    "bluraftermosaic" | "blur after mosaic" => {
                        add_mapped("Blur After Mosaic", 9, v)
                    }
                    "desaturate" => add_mapped("Desaturate", 10, v),
                    "cellnoise" | "cell noise" => add_mapped("Cell Noise", 13, v),
                    "colournoise" | "colour noise" | "color noise" => {
                        add_mapped("Colour Noise", 14, v)
                    }
                    "enabledistortion" | "enable distortion" => {
                        add_mapped("Enable Distortion", 15, v)
                    }
                    "enableblur" | "enable blur" => add_mapped("Enable Blur", 16, v),
                    "enablemosaic" | "enable mosaic" => add_mapped("Enable Mosaic", 17, v),
                    "smoothjitter" | "smooth jitter" => add_mapped("Smooth Jitter", 18, v),
                    "frostedglass" | "frosted glass" => add_mapped("Frosted Glass", 19, v),
                    "frostamount" | "frost amount" => add_mapped("Frost Amount", 20, v),
                    _ => {}
                }
            }
        }

        let params_xml = if param_ids.is_empty() {
            "\t\t\t<Params Version=\"1\" />\n".to_string()
        } else {
            let mut s = String::from("\t\t\t<Params Version=\"1\">\n");
            for (i, pid) in param_ids.iter().enumerate() {
                s.push_str(&format!(
                    "\t\t\t\t<Param Index=\"{i}\" ObjectRef=\"{pid}\" />\n"
                ));
            }
            s.push_str("\t\t\t</Params>\n");
            s
        };
        let (sub_xml, mask_count) =
            self.emit_mask_subcomponents(&eff.masks, in_ticks, speed_factor, frame_w, frame_h);
        let node_props_xml = if mask_count > 0 {
            format!(
                "\t\t\t<Node Version=\"1\">\n\
                 \t\t\t\t<Properties Version=\"1\">\n\
                 \t\t\t\t\t<BE.VideoFilterComponent.NextComponentNumber>{}</BE.VideoFilterComponent.NextComponentNumber>\n\
                 \t\t\t\t</Properties>\n\
                 \t\t\t</Node>\n",
                mask_count + 1
            )
        } else {
            String::new()
        };

        let cid = self.alloc_id();
        self.push(format!(
            "\t<VideoFilterComponent ObjectID=\"{cid}\" ClassID=\"d10da199-beea-4dd1-b941-ed3a78766d50\" Version=\"9\">\n\
             \t\t<Component Version=\"7\">\n\
             {node_props_xml}\
             {params_xml}\
             \t\t\t<ID>{comp_id_num}</ID>\n\
             \t\t\t<DisplayName>{}</DisplayName>\n\
             \t\t</Component>\n\
             {sub_xml}\
             \t\t<VideoFilterType>2</VideoFilterType>\n\
             \t\t<MatchName>{}</MatchName>\n\
             \t</VideoFilterComponent>",
            xml_escape(display_name),
            xml_escape(match_name)
        ));
        cid
    }

    fn emit_arb_param(&mut self, name: &str, param_id: u32, control_type: u32, b64: &str) -> u64 {
        let oid = self.alloc_id();
        let val_el = if b64.is_empty() {
            "\t\t<StartKeyframeValue Encoding=\"base64\" />\n".to_string()
        } else {
            let bh = premiere_binary_hash_b64(b64);
            format!(
                "\t\t<StartKeyframeValue Encoding=\"base64\" BinaryHash=\"{bh}\">{b64}</StartKeyframeValue>\n"
            )
        };
        self.push(format!(
            "\t<ArbVideoComponentParam ObjectID=\"{oid}\" ClassID=\"313e54d4-6903-49ad-b0bf-8262cdd10f4e\" Version=\"3\">\n\
             \t\t<Name>{}</Name>\n\
             \t\t<ParameterControlType>{control_type}</ParameterControlType>\n\
             \t\t<ParameterID>{param_id}</ParameterID>\n\
             \t\t<StartKeyframePosition>{START_KF_SENTINEL}</StartKeyframePosition>\n\
             {val_el}\
             \t</ArbVideoComponentParam>",
            xml_escape(name)
        ));
        oid
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_point_param_kf(
        &mut self,
        name: &str,
        param_id: u32,
        x: f64,
        y: f64,
        keyframes: &[PointKeyframe],
        in_ticks: i64,
        speed_factor: f64,
        clip_dur_sec: f64,
    ) -> u64 {
        let oid = self.alloc_id();
        let x = finite_or(x, 0.5);
        let y = finite_or(y, 0.5);
        let valid_kfs: Vec<&PointKeyframe> = keyframes
            .iter()
            .filter(|kf| kf.time_sec.is_finite() && kf.x.is_finite() && kf.y.is_finite())
            .collect();
        let (is_tv_xml, kfs_xml) = if valid_kfs.len() > 1 {
            let mut s = String::new();
            for kf in valid_kfs {
                let t = in_ticks.saturating_add(
                    (kf.time_sec.clamp(0.0, clip_dur_sec)
                        * speed_factor.max(1e-4)
                        * ADOBE_TICKS_PER_SECOND as f64)
                        .round() as i64,
                );
                let suffix = premiere_point_kf_suffix(kf.interpolation);
                s.push_str(&format!("{t},{:.6}:{:.6},{suffix};", kf.x, kf.y));
            }
            (
                "\t\t<IsTimeVarying>true</IsTimeVarying>\n".to_string(),
                format!("\t\t<Keyframes>{s}</Keyframes>\n"),
            )
        } else {
            (String::new(), String::new())
        };
        self.push(format!(
            "\t<PointComponentParam ObjectID=\"{oid}\" ClassID=\"ca81d347-309b-44d2-acc7-1c572efb973c\" Version=\"4\">\n\
             \t\t<Name>{}</Name>\n\
             \t\t<ParameterID>{param_id}</ParameterID>\n\
             {is_tv_xml}\
             \t\t<StartKeyframe>{START_KF_SENTINEL},{x:.6}:{y:.6},0,0,0,0,0,0,5,4,0,0,0,0</StartKeyframe>\n\
             {kfs_xml}\
             \t</PointComponentParam>",
            xml_escape(name)
        ));
        oid
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_float_param_kf_ui(
        &mut self,
        name: &str,
        param_id: u32,
        val: f64,
        lower: f64,
        upper: f64,
        lower_ui: Option<f64>,
        upper_ui: Option<f64>,
        control_type: Option<u32>,
        keyframes: &[ScalarKeyframe],
        in_ticks: i64,
        speed_factor: f64,
        clip_dur_sec: f64,
    ) -> u64 {
        let oid = self.alloc_id();
        let val = finite_or(val, 0.0);
        let ct = control_type
            .map(|c| format!("\t\t<ParameterControlType>{c}</ParameterControlType>\n"))
            .unwrap_or_default();
        let lui = lower_ui
            .map(|l| format!("\t\t<LowerUIBound>{l}</LowerUIBound>\n"))
            .unwrap_or_default();
        let uui = upper_ui
            .map(|u| format!("\t\t<UpperUIBound>{u}</UpperUIBound>\n"))
            .unwrap_or_default();
        let valid_kfs: Vec<&ScalarKeyframe> = keyframes
            .iter()
            .filter(|kf| kf.time_sec.is_finite() && kf.value.is_finite())
            .collect();
        let (is_tv_xml, kfs_xml) = if valid_kfs.len() > 1 {
            let mut s = String::new();
            for kf in valid_kfs {
                let t = in_ticks.saturating_add(
                    (kf.time_sec.clamp(0.0, clip_dur_sec)
                        * speed_factor.max(1e-4)
                        * ADOBE_TICKS_PER_SECOND as f64)
                        .round() as i64,
                );
                let suffix = premiere_scalar_kf_suffix(kf.interpolation);
                s.push_str(&format!("{t},{:.6},{suffix};", kf.value));
            }
            (
                "\t\t<IsTimeVarying>true</IsTimeVarying>\n".to_string(),
                format!("\t\t<Keyframes>{s}</Keyframes>\n"),
            )
        } else {
            (String::new(), String::new())
        };
        self.push(format!(
            "\t<VideoComponentParam ObjectID=\"{oid}\" ClassID=\"fe47129e-6c94-4fc0-95d5-c056a517aaf3\" Version=\"10\">\n\
             \t\t<Name>{}</Name>\n\
             {ct}\
             {lui}\
             \t\t<ParameterID>{param_id}</ParameterID>\n\
             {uui}\
             {is_tv_xml}\
             \t\t<StartKeyframe>{START_KF_SENTINEL},{val},0,0,0,0,0,0</StartKeyframe>\n\
             {kfs_xml}\
             \t\t<LowerBound>{lower}</LowerBound>\n\
             \t\t<UpperBound>{upper}</UpperBound>\n\
             \t</VideoComponentParam>",
            xml_escape(name)
        ));
        oid
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_float_param_kf(
        &mut self,
        name: &str,
        param_id: u32,
        val: f64,
        lower: f64,
        upper: f64,
        upper_ui: Option<f64>,
        control_type: Option<u32>,
        keyframes: &[ScalarKeyframe],
        in_ticks: i64,
        speed_factor: f64,
        clip_dur_sec: f64,
    ) -> u64 {
        self.emit_float_param_kf_ui(
            name,
            param_id,
            val,
            lower,
            upper,
            None,
            upper_ui,
            control_type,
            keyframes,
            in_ticks,
            speed_factor,
            clip_dur_sec,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_float_param(
        &mut self,
        name: &str,
        param_id: u32,
        val: f64,
        lower: f64,
        upper: f64,
        upper_ui: Option<f64>,
        control_type: Option<u32>,
    ) -> u64 {
        self.emit_float_param_kf(
            name,
            param_id,
            val,
            lower,
            upper,
            upper_ui,
            control_type,
            &[],
            0,
            1.0,
            1.0,
        )
    }

    fn emit_double_param(
        &mut self,
        name: &str,
        param_id: u32,
        val: f64,
        lower: f64,
        upper: f64,
    ) -> u64 {
        let oid = self.alloc_id();
        let val = finite_or(val, 0.0);
        self.push(format!(
            "\t<VideoComponentParam ObjectID=\"{oid}\" ClassID=\"a4ff2d6e-7ac2-44f8-9d52-17d9ca50e542\" Version=\"10\">\n\
             \t\t<Name>{}</Name>\n\
             \t\t<ParameterID>{param_id}</ParameterID>\n\
             \t\t<StartKeyframe>{START_KF_SENTINEL},{val},0,0,0,0,0,0</StartKeyframe>\n\
             \t\t<LowerBound>{lower}</LowerBound>\n\
             \t\t<UpperBound>{upper}</UpperBound>\n\
             \t</VideoComponentParam>",
            xml_escape(name)
        ));
        oid
    }

    fn emit_bool_param(&mut self, name: &str, param_id: u32, val: bool) -> u64 {
        let oid = self.alloc_id();
        self.push(format!(
            "\t<VideoComponentParam ObjectID=\"{oid}\" ClassID=\"cc12343e-f113-4d3b-ae05-b287db77d461\" Version=\"10\">\n\
             \t\t<Name>{}</Name>\n\
             \t\t<ParameterID>{param_id}</ParameterID>\n\
             \t\t<StartKeyframe>{START_KF_SENTINEL},{val},0,0,0,0,0,0</StartKeyframe>\n\
             \t</VideoComponentParam>",
            xml_escape(name)
        ));
        oid
    }

    fn emit_enum_param(
        &mut self,
        name: &str,
        param_id: u32,
        val: i32,
        lower: i32,
        upper: i32,
        control_type: Option<u32>,
    ) -> u64 {
        let oid = self.alloc_id();
        let ct = control_type
            .map(|c| format!("\t\t<ParameterControlType>{c}</ParameterControlType>\n"))
            .unwrap_or_default();
        self.push(format!(
            "\t<VideoComponentParam ObjectID=\"{oid}\" ClassID=\"6e02e8bb-2569-46b2-8ab1-4ab11c43e9c8\" Version=\"10\">\n\
             \t\t<Name>{}</Name>\n\
             \t\t<DiscontinuousInterpolate>true</DiscontinuousInterpolate>\n\
             {ct}\
             \t\t<ParameterID>{param_id}</ParameterID>\n\
             \t\t<StartKeyframe>{START_KF_SENTINEL},{val},0,0,0,0,0,0</StartKeyframe>\n\
             \t\t<LowerBound>{lower}</LowerBound>\n\
             \t\t<UpperBound>{upper}</UpperBound>\n\
             \t</VideoComponentParam>",
            xml_escape(name)
        ));
        oid
    }

    fn emit_markers(&mut self, markers: &[Marker], fps: Rational) -> u64 {
        let mut entries: Vec<(String, u64)> = Vec::with_capacity(markers.len());
        for m in markers {
            let marker_uid = Uuid::new_v4().to_string();
            let start_ticks = fps.frames_to_adobe_ticks(m.frame.max(0));
            let dur_ticks = if m.duration_frames > 1 {
                fps.frames_to_adobe_ticks(m.duration_frames)
            } else {
                0
            };
            let color_abgr = marker_color_to_premiere_argb(&m.color);
            let mut inner = serde_json::Map::new();
            let comment_text = if m.keywords.is_empty() {
                m.comment.clone()
            } else {
                let kw_line = format!("Keywords: {}", m.keywords.join(", "));
                if m.comment.is_empty() {
                    kw_line
                } else if m.comment.contains(&kw_line) {
                    m.comment.clone()
                } else {
                    format!("{}\n{kw_line}", m.comment)
                }
            };
            if !comment_text.is_empty() {
                inner.insert(
                    "mComment".into(),
                    serde_json::Value::String(comment_text),
                );
            }
            if dur_ticks > 0 {
                inner.insert(
                    "mDuration".into(),
                    serde_json::json!({ "ticks": dur_ticks }),
                );
            }
            let mut cue_list: Vec<serde_json::Value> = Vec::new();
            for (k, v) in &m.extra {
                if let Some(cue_key) = k.strip_prefix("cue:") {
                    cue_list.push(serde_json::json!({
                        "mKey": cue_key,
                        "mValue": v,
                    }));
                }
            }
            if let Some(abgr) = color_abgr {
                cue_list.push(serde_json::json!({
                    "mKey": format!("keywordExtDVAv1_{}", Uuid::new_v4()),
                    "mValue": format!("{{\"color\":{abgr}}}"),
                }));
            }
            if !cue_list.is_empty() {
                inner.insert("mCuePointList".into(), serde_json::Value::Array(cue_list));
            }
            if let Some(cpt) = m.extra.get("cue_point_type").filter(|s| !s.is_empty()) {
                inner.insert(
                    "mCuePointType".into(),
                    serde_json::Value::String(cpt.clone()),
                );
            }
            if let Some(loc) = m.extra.get("location").filter(|s| !s.is_empty()) {
                inner.insert("mLocation".into(), serde_json::Value::String(loc.clone()));
            }
            inner.insert(
                "mMarkerID".into(),
                serde_json::Value::String(marker_uid.clone()),
            );
            inner.insert("mName".into(), serde_json::Value::String(m.name.clone()));
            inner.insert(
                "mStartTime".into(),
                serde_json::json!({ "ticks": start_ticks }),
            );
            if let Some(target) = m.extra.get("target").filter(|s| !s.is_empty()) {
                inner.insert("mTarget".into(), serde_json::Value::String(target.clone()));
            }
            inner.insert(
                "mType".into(),
                serde_json::Value::String(m.marker_type.as_premiere_type().into()),
            );
            let payload = serde_json::json!({ "DVAMarker": inner }).to_string();

            let mid = self.alloc_id();
            self.push(format!(
                "\t<Marker ObjectID=\"{mid}\" ClassID=\"a45508e0-3ff7-4d04-90a7-2e0dfff4c910\" Version=\"3\">\n\
                 \t\t<DVAMarker>{}</DVAMarker>\n\
                 \t</Marker>",
                xml_escape(&payload)
            ));
            entries.push((marker_uid, mid));
        }

        let container_id = self.alloc_id();
        let mut inner_xml = String::new();
        if !entries.is_empty() {
            inner_xml.push_str("\t\t<Markers Version=\"1\">\n");
            for (idx, (uid, mid)) in entries.iter().enumerate() {
                inner_xml.push_str(&format!(
                    "\t\t\t<Marker Version=\"1\" Index=\"{idx}\">\n\
                     \t\t\t\t<First>{uid}</First>\n\
                     \t\t\t\t<Second ObjectRef=\"{mid}\" />\n\
                     \t\t\t</Marker>\n"
                ));
            }
            inner_xml.push_str("\t\t</Markers>\n");
        }
        self.push(format!(
            "\t<Markers ObjectID=\"{container_id}\" ClassID=\"bee50706-b524-416c-9f03-b596ce5f6866\" Version=\"4\">\n\
             {inner_xml}\
             \t\t<ByGUID>byGUID</ByGUID>\n\
             \t\t<LastMetadataState>00000000-0000-0000-0000-000000000000</LastMetadataState>\n\
             \t\t<LastContentState>00000000-0000-0000-0000-000000000000</LastContentState>\n\
             \t</Markers>"
        ));
        container_id
    }

    fn emit_bins_and_root(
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

    fn emit_bin_item(&mut self, uid: &str, bin: &ProjectBin, item_uids: &[String]) {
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

// ── Helpers ────────────────────────────────────────────────────────────

fn empty_track(index: usize, kind: TrackKind, name: &str) -> Track {
    Track {
        index,
        kind,
        name: name.to_string(),
        enabled: true,
        locked: false,
        muted: false,
        solo: false,
        audio_channels: if kind == TrackKind::Audio { 2 } else { 0 },
        output_bus_id: None,
        extra_output_bus_ids: Vec::new(),
        send_bus_ids: Vec::new(),
        volume_db: 0.0,
        pan: 0.0,
        clips: Vec::new(),
        transitions: Vec::new(),
        markers: Vec::new(),
    }
}

fn seq_is_container(kind: ClipSourceKind) -> bool {
    kind.is_nested_container()
}

fn normalize_uuid(raw: &str) -> String {
    Uuid::parse_str(raw.trim())
        .map(|u| u.to_string())
        .unwrap_or_else(|_| Uuid::new_v4().to_string())
}

fn premiere_scalar_kf_suffix(interp: KeyframeInterpolation) -> &'static str {
    match interp {
        KeyframeInterpolation::Linear => "0,0,0,0,0,0",
        KeyframeInterpolation::Hold => "4,0,0,0,0,0",
        KeyframeInterpolation::Bezier => "5,2,0,0.33333333333333331,0,0.33333333333333331",
    }
}

fn premiere_point_kf_suffix(interp: KeyframeInterpolation) -> &'static str {
    match interp {
        KeyframeInterpolation::Linear => "0,0,0,0,0,0,5,4,0,0,0,0",
        KeyframeInterpolation::Hold => "4,0,0,0,0,0,5,4,0,0,0,0",
        KeyframeInterpolation::Bezier => {
            "5,2,0,0.33333333333333331,0,0.33333333333333331,5,4,0,0,0,0"
        }
    }
}

fn premiere_working_color_space_json(cs: &str) -> Option<&'static str> {
    let lower = cs.trim().to_ascii_lowercase();
    if lower.contains("acescct") {
        Some(r#"{"baseColorProfile":{"colorProfileName":"ACEScct"},"baseProfileType":1}"#)
    } else if lower.contains("hlg") {
        Some(
            r#"{"baseColorProfile":{"colorProfileName":"BT.2100 HLG RGB Full"},"baseProfileType":1}"#,
        )
    } else if lower.contains("pq") || lower.contains("2084") {
        Some(
            r#"{"baseColorProfile":{"colorProfileName":"BT.2100 PQ RGB Full"},"baseProfileType":1}"#,
        )
    } else {
        None
    }
}

/// Verified against live Adobe Premiere Pro 2026 (`TimelineFormat.prproj`):
/// - `100` = 24p, `101` = 25p/25i, `102` = 29.97 DF, `103` = 29.97 NDF,
/// - `104` = 30p/15p, `105` = 50p, `106` = 59.94 DF, `107` = 59.94 NDF,
/// - `108` = 60p, `110` = 23.976p, `998` = custom non-standard rate.
fn video_time_display_format(fps: Rational, drop_frame: Option<bool>) -> u32 {
    let tb = fps.timebase();
    let ntsc = fps.is_ntsc();
    match (tb, ntsc) {
        (24, true) => 110,
        (24, false) => 100,
        (25, _) => 101,
        (30, true) => {
            if drop_frame == Some(false) {
                103
            } else {
                102
            }
        }
        (30, false) | (15, false) => 104,
        (50, _) => 105,
        (60, true) => {
            if drop_frame == Some(false) {
                107
            } else {
                106
            }
        }
        (60, false) => 108,
        _ => 998,
    }
}

fn resolve_multicam_angle_index(active_angle: Option<&str>, track_names: &[String]) -> u32 {
    let Some(angle) = active_angle.map(str::trim).filter(|s| !s.is_empty()) else {
        return 0;
    };
    if let Some(pos) = track_names
        .iter()
        .position(|t| t.eq_ignore_ascii_case(angle))
    {
        return pos as u32;
    }
    // Parse trailing 1-based number from e.g. "Camera 3", "Angle 2", "V2", or bare "3"
    if let Some(num) = angle
        .rsplit(|c: char| !c.is_ascii_digit())
        .find(|s| !s.is_empty())
        .and_then(|s| s.parse::<u32>().ok())
    {
        return num.saturating_sub(1);
    }
    0
}

fn map_video_transition<'a>(
    name: &'a str,
    effect_id: &'a str,
    parameters: &BTreeMap<String, String>,
) -> (&'a str, &'a str) {
    let lower = format!("{name} {effect_id}").to_ascii_lowercase();
    let dip_is_white = parameters
        .get("dip_color")
        .map(|c| {
            let lc = c.trim().to_ascii_lowercase();
            lc == "#ffffff" || lc == "#fff" || lc == "white"
        })
        .unwrap_or(false);
    if lower.contains("dip to white") || lower.contains("impact_dip_to_white") {
        ("Dip to White", "AE.ADBE Dip to White")
    } else if lower.contains("dip to black")
        || lower.contains("impact_dip_to_black")
        || lower.contains("dip to color")
        || lower.contains("fade to color")
        || lower.contains("impact_blur_to_color")
    {
        if dip_is_white {
            ("Dip to White", "AE.ADBE Dip to White")
        } else {
            ("Dip to Black", "AE.ADBE Dip to Black")
        }
    } else if lower.contains("non-additive") || lower.contains("non additive") {
        ("Non-Additive Dissolve", "AE.ADBE Non-Additive Dissolve")
    } else if lower.contains("additive") {
        ("Additive Dissolve", "AE.ADBE Additive Dissolve")
    } else if lower.contains("morph cut")
        || lower.contains("morphcut")
        || lower.contains("smooth cut")
        || lower.contains("flow")
    {
        ("Morph Cut", "AE.ADBE MorphCut")
    } else if lower.contains("film dissolve") {
        ("Film Dissolve", "AE.ADBE Film Dissolve")
    } else if lower.contains("wipe") {
        ("Wipe", "AE.ADBE Wipe")
    } else if lower.contains("push") {
        ("Push", "AE.ADBE Push")
    } else if lower.contains("slide") {
        ("Slide", "AE.ADBE Slide")
    } else {
        ("Cross Dissolve", "AE.ADBE Cross Dissolve")
    }
}

fn map_audio_transition<'a>(name: &'a str, effect_id: &'a str) -> (&'a str, &'a str) {
    let lower = format!("{name} {effect_id}").to_ascii_lowercase();
    if lower.contains("0db")
        || lower.contains("0 db")
        || lower.contains("constant gain")
        || lower.contains("custom fade")
    {
        ("Constant Gain", "Constant Gain")
    } else if lower.contains("-3db") || lower.contains("-3 db") || lower.contains("exponential") {
        ("Exponential Fade", "Exponential Fade")
    } else {
        ("Constant Power", "Constant Power")
    }
}

fn premiere_label_color_int(preset_idx: u8) -> u32 {
    match preset_idx {
        0 => 11106954,
        1 => 6769408,
        2 => 480554,
        3 => 4564681,
        4 => 14987615,
        5 => 19005,
        6 => 15451232,
        7 => 11977321,
        8 => 9532833,
        9 => 4614879,
        10 => 15111011,
        11 => 11044699,
        12 => 7522849,
        13 => 3119697,
        14 => 15250085,
        15 => 14539932,
        _ => 6769408,
    }
}

fn marker_color_to_premiere_argb(color: &str) -> Option<u32> {
    // Premiere Pro 2026 DVAMarker colors are 0xFF_BB_GG_RR (ABGR);
    // Green is Premiere's default marker color when omitted from mCuePointList.
    let val = match color.to_ascii_lowercase().as_str() {
        "green" => return None,
        "red" => 4281740498,
        "purple" | "lavender" | "fuchsia" | "pink" | "rose" => 4289825711,
        "orange" | "sand" => 4280578025,
        "yellow" | "lemon" | "cream" => 4281049552,
        "white" => 4294967295,
        "blue" | "sky" => 4294741314,
        "cyan" | "mint" | "teal" => 4292277273,
        _ => return None,
    };
    Some(val)
}

fn is_truthy_meta_flag(val: &str) -> bool {
    matches!(
        val.trim().to_ascii_lowercase().as_str(),
        "true" | "1" | "yes"
    )
}

fn append_premiere_item_metadata_props(
    std_meta: &BTreeMap<String, String>,
    custom_meta: &BTreeMap<String, String>,
    is_clip: bool,
    out: &mut String,
) {
    for (k, v) in std_meta {
        let trimmed = v.trim();
        if trimmed.is_empty() {
            continue;
        }
        match k.trim().to_ascii_lowercase().as_str() {
            "good take" | "good" => {
                if is_truthy_meta_flag(trimmed) {
                    out.push_str("\t\t\t\t\t<Column.PropertyBool.Good>true</Column.PropertyBool.Good>\n");
                }
            }
            "hide" => {
                if is_truthy_meta_flag(trimmed) {
                    out.push_str("\t\t\t\t\t<Column.PropertyBool.Hide>true</Column.PropertyBool.Hide>\n");
                }
            }
            // For clips, Description/LogNote/Scene/ShotTake/TapeName live natively in <ClipLoggingInfo>.
            // For bins (which have no ClipLoggingInfo), emit Column.PropertyText.* if present.
            "description" | "log note" | "scene" | "shot" | "tape name" if is_clip => {}
            _ => {
                if let Some(col_tag) = canonical_meta_to_premiere_column_tag(k) {
                    out.push_str(&format!(
                        "\t\t\t\t\t<{col_tag}>{}</{col_tag}>\n",
                        xml_escape(trimmed)
                    ));
                }
            }
        }
    }
    for (k, v) in custom_meta {
        if v.is_empty() {
            continue;
        }
        let escaped_tag = escape_premiere_prop_tag(k);
        if is_valid_xml_tag_name(&escaped_tag) {
            out.push_str(&format!(
                "\t\t\t\t\t<{escaped_tag}>{}</{escaped_tag}>\n",
                xml_escape(v)
            ));
        }
    }
}

fn canonical_meta_to_premiere_column_tag(key: &str) -> Option<&'static str> {
    match key.trim().to_ascii_lowercase().as_str() {
        "description" => Some("Column.PropertyText.Description"),
        "comments" | "comment" => Some("Column.PropertyText.Comment"),
        "log note" => Some("Column.PropertyText.LogNote"),
        "scene" => Some("Column.PropertyText.Scene"),
        "shot" => Some("Column.PropertyText.Shot"),
        "take" => Some("Column.PropertyText.Take"),
        "keywords" => Some("Column.PropertyText.Keywords"),
        "client" => Some("Column.PropertyText.Client"),
        "tape name" => Some("Column.PropertyText.TapeName"),
        "angle" => Some("Column.PropertyText.CameraAngle"),
        "camera #" => Some("Column.PropertyText.CameraLabel"),
        "sound roll" => Some("Column.PropertyText.SoundRoll"),
        "roll/card" => Some("Column.PropertyText.FilmCameraRoll"),
        "lut used" => Some("Column.PropertyText.Lut"),
        _ => None,
    }
}

struct EmittedTimeRemapping {
    tr_id: u64,
    in_ticks: i64,
    out_ticks: i64,
    reversed: bool,
    segment_count: usize,
    has_mixed_direction: bool,
}

/// Convert canonical dB into Premiere Pro clip `AudioComponentParam` (`Level`) normalized amplitude.
///
/// Verified against live Premiere Pro 2026 (`Keyframe_Test.prproj`) and Adobe ExtendScript:
/// `0.0 dB` maps to `10^(-15/20) ≈ 0.177827941`, and `+15.0 dB` (slider max) maps to `1.0`.
fn db_to_premiere_clip_level(db: f64) -> f64 {
    if !db.is_finite() || db <= AUDIO_SILENCE_DB + 0.5 {
        0.0
    } else {
        10.0_f64.powf((db.clamp(AUDIO_SILENCE_DB, 15.0) - 15.0) / 20.0)
    }
}

fn is_valid_xml_tag_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_') {
        return false;
    }
    chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

/// Returns true for standard broadcast HD anamorphic rasters whose container headers
/// natively carry their PAR (`1440×1080` 4:3, `1280×1080` 3:2, `960×720` 4:3) so we avoid
/// adding an unnecessary Interpret Footage override on native HDV/XDCAM/DVCPRO HD clips.
fn is_native_hd_anamorphic_par(coded_w: u32, coded_h: u32, par: f64) -> bool {
    (coded_w == 1440 && coded_h == 1080 && (par - 4.0 / 3.0).abs() < 1e-3)
        || (coded_w == 1280 && coded_h == 1080 && (par - 1.5).abs() < 1e-3)
        || (coded_w == 960 && coded_h == 720 && (par - 4.0 / 3.0).abs() < 1e-3)
}

/// Format a pixel aspect ratio as an exact Premiere Pro rational `"num,den"`.
///
/// Snaps common broadcast/anamorphic PARs (HDV/XDCAM 4:3, DVCPRO HD 3:2, NTSC/PAL DV, 2× anamorphic)
/// to their exact Premiere Pro rational forms rather than lossy `13333,10000` approximations.
fn format_premiere_par(par: f64) -> String {
    if !par.is_finite() || par <= 0.0 {
        return "1,1".to_string();
    }
    const KNOWN_PARS: &[(i64, i64)] = &[
        (1, 1),
        (4, 3),      // 1.3333 — 1440×1080 HDV / XDCAM / AVC-Intra 16:9
        (3, 2),      // 1.5000 — 1280×1080 DVCPRO HD
        (2, 1),      // 2.0000 — 2× cinema anamorphic
        (10, 11),    // 0.9091 — NTSC DV 4:3
        (40, 33),    // 1.2121 — NTSC DV 16:9
        (768, 702),  // 1.0940 — Premiere D1/DV PAL 4:3
        (1024, 702), // 1.4587 — Premiere D1/DV PAL Widescreen 16:9
        (12, 11),    // 1.0909 — MPEG-2 PAL 4:3
        (16, 11),    // 1.4545 — MPEG-2 PAL 16:9
        (4, 5),      // 0.8000
    ];
    for &(n, d) in KNOWN_PARS {
        if ((n as f64 / d as f64) - par).abs() < 1e-3 {
            return format!("{n},{d}");
        }
    }
    let num = ((par * 10_000.0).round() as i64).max(1);
    format!("{num},10000")
}

fn resolve_source_channel_index(
    stream_1based: u32,
    chan_1based: u32,
    stream_channels: &[u32],
) -> u32 {
    if !stream_channels.is_empty() {
        let prefix: u32 = stream_channels
            .iter()
            .take(stream_1based.saturating_sub(1) as usize)
            .copied()
            .fold(0u32, u32::saturating_add);
        prefix.saturating_add(chan_1based.saturating_sub(1))
    } else {
        stream_1based
            .saturating_sub(1)
            .saturating_add(chan_1based.saturating_sub(1))
    }
}

fn xml_escape(input: &str) -> std::borrow::Cow<'_, str> {
    nle_core::xml_escape(input)
}

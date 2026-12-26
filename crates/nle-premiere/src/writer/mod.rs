mod clips;
mod effects;
mod filters;
mod helpers;
mod media;
mod sequences;
mod titles;
mod transitions;

use crate::escape_premiere_prop_tag;
use flate2::Compression;
use flate2::write::GzEncoder;
use nle_core::{
    AlphaMode, ClipSourceKind, ConversionMessage, ConversionOptions, ConversionReport,
    CustomMetadataType, DataLevels, MediaAsset, MediaKind, NleError, NleFormat, NleResult, Project,
    ProjectWriter, Rational, Sequence, SequenceKind, Severity, flatten_nested_and_multicam_clips,
    xml_escape,
};
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Write;
use std::path::Path;
use uuid::Uuid;

use self::helpers::{
    is_valid_xml_tag_name, normalize_uuid, resolve_source_channel_index, video_time_display_format,
};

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
}

//! Pure-Rust CapCut / JianyingPro (`draft_info.json` / `draft_content.json`) project reader.

use super::discover::{is_capcut_draft_file, resolve_capcut_draft_json};
use nle_core::{
    Clip, ClipSourceKind, ColorConfig, EffectCategory, EffectInstance, EffectParameter,
    LumetriData, Marker, MarkerScope, MediaAsset, MediaKind, MotionTransform, NleError, NleFormat,
    NleResult, PointKeyframe, Project, ProjectBin, ProjectReader, Rational, ScalarKeyframe,
    Sequence, SequenceKind, SpeedKeyframe, SubtitleCue, SubtitleTrack, TextAlignment, TextStyle,
    TitleData, TitleKind, Track, TrackKind, Transition, linear_to_db,
};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

const MAX_COMPOUND_DEPTH: usize = 8;

/// Trait implementation for reading CapCut project folders or `draft_info.json` / `draft_content.json` files.
pub struct CapCutReader;

impl ProjectReader for CapCutReader {
    fn format(&self) -> NleFormat {
        NleFormat::CapCut
    }

    fn read_file(&self, path: &Path) -> NleResult<Project> {
        read_capcut_project(path)
    }
}

/// Read a CapCut project from either a project draft folder (containing `draft_info.json` or
/// `draft_content.json`) or directly from a `draft_info.json` / `draft_content.json` file.
pub fn read_capcut_project(path: &Path) -> NleResult<Project> {
    let draft_json_path = resolve_capcut_draft_json(path).ok_or_else(|| {
        NleError::InvalidFormat(format!(
            "Not a CapCut project folder or draft JSON file: '{}' (expected draft_info.json or draft_content.json)",
            path.display()
        ))
    })?;
    let draft_dir = if is_capcut_draft_file(path) {
        path.parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
    } else {
        path
    };

    let raw_bytes = crate::read_file_bytes_bounded(&draft_json_path, "CapCut draft JSON")?;
    let stripped = raw_bytes
        .strip_prefix(&[0xEF, 0xBB, 0xBF])
        .unwrap_or(&raw_bytes);
    let first_non_ws = stripped.iter().copied().find(|b| !b.is_ascii_whitespace());
    if first_non_ws != Some(b'{') {
        return Err(NleError::InvalidFormat(format!(
            "CapCut draft '{}' appears to be encrypted or binary (does not start with plain JSON). \
             Some CapCut desktop versions encrypt local drafts; only unencrypted draft_info.json / draft_content.json projects can be imported.",
            draft_json_path.display()
        )));
    }
    let raw = std::str::from_utf8(stripped).map_err(|e| {
        NleError::InvalidFormat(format!("CapCut draft JSON is not valid UTF-8: {e}"))
    })?;

    let meta_val = read_optional_json(&draft_dir.join("draft_meta_info.json"));
    let vstore_val = read_optional_json(&draft_dir.join("draft_virtual_store.json"));

    let fallback_name = draft_dir
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("CapCut Project");

    let mut project = parse_capcut_draft_with_sidecars(
        raw,
        fallback_name,
        Some(draft_dir),
        meta_val.as_ref(),
        vstore_val.as_ref(),
    )?;
    project.source_path = Some(draft_dir.to_string_lossy().into_owned());
    Ok(project)
}

/// Parse a standalone CapCut `draft_info.json` / `draft_content.json` string into a canonical [`Project`].
pub fn parse_capcut_draft_str(raw: &str, default_name: &str) -> NleResult<Project> {
    parse_capcut_draft_with_sidecars(raw, default_name, None, None, None)
}

fn read_optional_json(path: &Path) -> Option<Value> {
    if !path.is_file() || !nle_core::local_media_probe_allowed(path) {
        return None;
    }
    let raw = crate::read_file_string_bounded(path, "CapCut sidecar JSON").ok()?;
    serde_json::from_str(&raw).ok()
}

fn parse_capcut_draft_with_sidecars(
    raw: &str,
    default_name: &str,
    draft_dir: Option<&Path>,
    meta_val: Option<&Value>,
    vstore_val: Option<&Value>,
) -> NleResult<Project> {
    let root: Value = serde_json::from_str(raw)
        .map_err(|e| NleError::InvalidFormat(format!("Failed to parse CapCut JSON: {e}")))?;

    let project_name = meta_val
        .and_then(|m| m.get("draft_name"))
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            root.get("name")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
        })
        .unwrap_or(default_name)
        .to_string();

    let main_fps = Rational::from_fps_approx(
        root.get("fps")
            .and_then(Value::as_f64)
            .filter(|v| v.is_finite() && *v > 0.0)
            .unwrap_or(30.0),
    );

    let mut ctx = CapCutParseContext::new(draft_dir);

    // 1. Ingest imported media bin entries from `draft_meta_info.json` (preserves unused media & bin structure).
    let mut local_id_to_path: HashMap<String, String> = HashMap::new();
    if let Some(meta) = meta_val {
        ctx.ingest_draft_meta_materials(meta, main_fps, &mut local_id_to_path);
    }

    // 2. Build bin hierarchy from `draft_virtual_store.json`.
    let bins = vstore_val
        .map(|vs| build_bins_from_virtual_store(vs, &local_id_to_path))
        .unwrap_or_default();

    // 3. Parse primary sequence (and any nested compound clips in `materials.drafts`).
    let main_seq = ctx.parse_draft_sequence(&root, &project_name, SequenceKind::Timeline, 0)?;

    // Put main sequence first, followed by any nested CompoundClip sequences.
    let mut sequences = Vec::with_capacity(1 + ctx.nested_sequences.len());
    sequences.push(main_seq);
    sequences.extend(ctx.nested_sequences);

    // 4. Populate project-level metadata & color config.
    let mut metadata = BTreeMap::new();
    if let Some(ver) = root
        .pointer("/platform/app_version")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        metadata.insert("capcut_app_version".into(), ver.to_string());
    }
    if let Some(new_ver) = root
        .get("new_version")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        metadata.insert("capcut_draft_version".into(), new_ver.to_string());
    }
    if let Some(os) = root
        .pointer("/platform/os")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        metadata.insert("capcut_source_os".into(), os.to_string());
    }
    if let Some(draft_id) = meta_val
        .and_then(|m| m.get("draft_id"))
        .and_then(Value::as_str)
        .or_else(|| root.get("id").and_then(Value::as_str))
        .filter(|s| !s.is_empty())
    {
        metadata.insert("capcut_draft_id".into(), draft_id.to_string());
    }

    let color_space_code = root.get("color_space").and_then(Value::as_i64).unwrap_or(0);
    let working_space = capcut_color_space_name(color_space_code);

    Ok(Project {
        name: project_name,
        source_format: NleFormat::CapCut,
        source_path: None,
        color_config: ColorConfig {
            working_space: Some(working_space.to_string()),
            output_space: Some(working_space.to_string()),
        },
        scale_to_frame_size: true,
        bins,
        media_assets: ctx.media_assets,
        sequences,
        metadata,
        custom_metadata_schema: BTreeMap::new(),
        custom_metadata_types: BTreeMap::new(),
    })
}

struct CapCutParseContext<'a> {
    draft_dir: Option<&'a Path>,
    media_assets: Vec<MediaAsset>,
    path_to_asset_idx: HashMap<String, usize>,
    nested_sequences: Vec<Sequence>,
    seen_seq_ids: std::collections::HashSet<String>,
    next_id: usize,
}

impl<'a> CapCutParseContext<'a> {
    fn new(draft_dir: Option<&'a Path>) -> Self {
        Self {
            draft_dir,
            media_assets: Vec::new(),
            path_to_asset_idx: HashMap::new(),
            nested_sequences: Vec::new(),
            seen_seq_ids: std::collections::HashSet::new(),
            next_id: 1,
        }
    }

    fn alloc_id(&mut self, prefix: &str) -> String {
        let id = format!("{prefix}-{}", self.next_id);
        self.next_id += 1;
        id
    }

    fn resolve_capcut_path(&self, raw: &str) -> String {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return String::new();
        }
        // CapCut embeds `##_draftpath_placeholder_<UUID>_##/...` for project-local generated assets.
        if let Some(rest) = trimmed.strip_prefix("##_draftpath_placeholder_")
            && let Some(idx) = rest.find("_##")
        {
            let suffix_raw = rest[idx + 3..].trim_start_matches(['/', '\\']);
            let mut safe_rel = PathBuf::new();
            for part in suffix_raw.split(['/', '\\']) {
                if part.is_empty() || part == "." {
                    continue;
                }
                if part == ".." || part.contains(':') {
                    // Reject traversal or drive-prefix injection in placeholder suffixes.
                    return String::new();
                }
                safe_rel.push(part);
            }
            if safe_rel.as_os_str().is_empty() {
                return String::new();
            }
            if let Some(dir) = self.draft_dir {
                return dir.join(&safe_rel).to_string_lossy().into_owned();
            }
            return safe_rel.to_string_lossy().into_owned();
        }
        trimmed.to_string()
    }

    #[allow(clippy::too_many_arguments)]
    fn register_media_asset(
        &mut self,
        raw_path: &str,
        fallback_name: &str,
        kind: MediaKind,
        width: u32,
        height: u32,
        fps: Rational,
        duration_us: i64,
        has_audio: bool,
    ) -> (String, String) {
        let resolved_path = self.resolve_capcut_path(raw_path);
        let dedup_key = if resolved_path.is_empty() {
            format!("__capcut_unnamed_{}", self.alloc_id("media"))
        } else {
            resolved_path.clone()
        };

        let duration_frames = us_to_frames(duration_us.max(0), fps).max(0);
        if let Some(&idx) = self.path_to_asset_idx.get(&dedup_key) {
            let asset = &mut self.media_assets[idx];
            if asset.width == 0 && width > 0 {
                asset.width = width;
            }
            if asset.height == 0 && height > 0 {
                asset.height = height;
            }
            if duration_frames > asset.duration_frames {
                asset.duration_frames = duration_frames;
            }
            if has_audio && asset.audio_channels == 0 {
                asset.audio_channels = 2;
                asset.audio_sample_rate = 48000;
            }
            return (asset.id.clone(), asset.path.clone());
        }

        let name = if !resolved_path.is_empty() {
            resolved_path
                .trim_end_matches(['/', '\\'])
                .rsplit(['/', '\\'])
                .next()
                .filter(|s| !s.is_empty())
                .unwrap_or(fallback_name)
                .to_string()
        } else if !fallback_name.trim().is_empty() {
            fallback_name.trim().to_string()
        } else {
            "CapCut Media".to_string()
        };

        let id = self.alloc_id("cc-media");
        let audio_channels = match kind {
            MediaKind::Audio => 2,
            MediaKind::Video if has_audio => 2,
            _ => 0,
        };
        let audio_sample_rate = if audio_channels > 0 { 48000 } else { 0 };
        let asset = MediaAsset {
            id: id.clone(),
            name,
            path: resolved_path.clone(),
            proxy_path: None,
            media_kind: kind,
            width,
            height,
            frame_rate: fps,
            duration_frames,
            source_tc_frame: 0,
            source_tc_string: "00:00:00:00".to_string(),
            audio_channels,
            audio_sample_rate,
            audio_stream_channels: Vec::new(),
            audio_track_mappings: Vec::new(),
            color_space: None,
            video_codec: None,
            audio_codec: None,
            alpha_mode: Default::default(),
            data_levels: Default::default(),
            pixel_aspect_ratio: None,
            rotation_deg: None,
            label_name: None,
            label_preset_index: None,
            mark_in: None,
            mark_out: None,
            markers: Vec::new(),
            metadata: BTreeMap::new(),
            custom_metadata: BTreeMap::new(),
        };
        let idx = self.media_assets.len();
        self.media_assets.push(asset);
        self.path_to_asset_idx.insert(dedup_key, idx);
        (id, resolved_path)
    }

    fn ingest_draft_meta_materials(
        &mut self,
        meta: &Value,
        default_fps: Rational,
        local_id_to_path: &mut HashMap<String, String>,
    ) {
        let Some(groups) = meta.get("draft_materials").and_then(Value::as_array) else {
            return;
        };
        for group in groups {
            let Some(values) = group.get("value").and_then(Value::as_array) else {
                continue;
            };
            for item in values {
                let raw_path = item
                    .get("file_Path")
                    .or_else(|| item.get("file_path"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if raw_path.trim().is_empty() {
                    continue;
                }
                let resolved = self.resolve_capcut_path(raw_path);
                if let Some(lid) = item
                    .get("id")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    local_id_to_path.insert(lid.to_string(), resolved.clone());
                }
                let metetype = item
                    .get("metetype")
                    .and_then(Value::as_str)
                    .unwrap_or("video");
                let kind = capcut_media_kind(metetype);
                let width = item
                    .get("width")
                    .and_then(Value::as_u64)
                    .and_then(|v| u32::try_from(v).ok())
                    .unwrap_or(0);
                let height = item
                    .get("height")
                    .and_then(Value::as_u64)
                    .and_then(|v| u32::try_from(v).ok())
                    .unwrap_or(0);
                let duration_us = item.get("duration").and_then(Value::as_i64).unwrap_or(0);
                let extra_info = item
                    .get("extra_info")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let has_audio = matches!(kind, MediaKind::Video | MediaKind::Audio);
                self.register_media_asset(
                    &resolved,
                    extra_info,
                    kind,
                    width,
                    height,
                    default_fps,
                    duration_us,
                    has_audio,
                );
            }
        }
    }

    fn parse_draft_sequence(
        &mut self,
        draft: &Value,
        seq_name: &str,
        kind: SequenceKind,
        depth: usize,
    ) -> NleResult<Sequence> {
        let fps_f = draft
            .get("fps")
            .and_then(Value::as_f64)
            .filter(|v| v.is_finite() && *v > 0.0)
            .unwrap_or(30.0);
        let fps = Rational::from_fps_approx(fps_f);
        let width = draft
            .pointer("/canvas_config/width")
            .and_then(Value::as_u64)
            .and_then(|v| u32::try_from(v).ok())
            .filter(|&v| v > 0)
            .unwrap_or(1920);
        let height = draft
            .pointer("/canvas_config/height")
            .and_then(Value::as_u64)
            .and_then(|v| u32::try_from(v).ok())
            .filter(|&v| v > 0)
            .unwrap_or(1080);
        let duration_us = draft.get("duration").and_then(Value::as_i64).unwrap_or(0);
        let duration_frames = us_to_frames(duration_us.max(0), fps);

        let raw_seq_id = draft
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(ToString::to_string);
        let seq_id = match raw_seq_id {
            Some(id) if self.seen_seq_ids.insert(id.clone()) => id,
            _ => {
                let id = self.alloc_id("cc-seq");
                self.seen_seq_ids.insert(id.clone());
                id
            }
        };

        // Index all materials by ID for O(1) segment lookup.
        let mats = draft.get("materials");
        let videos_by_id = index_material_array(mats, "videos");
        let audios_by_id = index_material_array(mats, "audios");
        let images_by_id = index_material_array(mats, "images");
        let texts_by_id = index_material_array(mats, "texts");
        let speeds_by_id = index_material_array(mats, "speeds");
        let transitions_by_id = index_material_array(mats, "transitions");
        let audio_fades_by_id = index_material_array(mats, "audio_fades");
        let audio_pannings_by_id = index_material_array(mats, "audio_pannings");
        let audio_pitch_by_id = index_material_array(mats, "audio_pitch_shifts");
        let effects_by_id = index_material_array(mats, "effects");
        let video_effects_by_id = index_material_array(mats, "video_effects");
        let audio_effects_by_id = index_material_array(mats, "audio_effects");
        let vocal_sep_by_id = index_material_array(mats, "vocal_separations");
        let loudnesses_by_id = index_material_array(mats, "loudnesses");
        let chromas_by_id = index_material_array(mats, "chromas");
        let green_screens_by_id = index_material_array(mats, "green_screens");
        let common_masks_by_id = index_material_array(mats, "common_mask");
        // Pre-parse nested compound clips referenced in `materials.drafts` in deterministic array order.
        let mut compound_info_by_draft_mat_id: HashMap<
            String,
            (String, String, bool, u32, u32, Rational),
        > = HashMap::new();
        if depth < MAX_COMPOUND_DEPTH
            && let Some(draft_mats) = mats
                .and_then(|m| m.get("drafts"))
                .and_then(Value::as_array)
        {
            for draft_mat in draft_mats {
                let Some(mat_id) = draft_mat
                    .get("id")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                else {
                    continue;
                };
                if let Some(inner_draft) = draft_mat.get("draft").filter(|v| v.is_object()) {
                    let comp_name = draft_mat
                        .get("name")
                        .and_then(Value::as_str)
                        .filter(|s| !s.trim().is_empty())
                        .map(ToString::to_string)
                        .unwrap_or_else(|| {
                            format!("Compound Clip {}", self.nested_sequences.len() + 1)
                        });
                    if let Ok(inner_seq) = self.parse_draft_sequence(
                        inner_draft,
                        &comp_name,
                        SequenceKind::CompoundClip,
                        depth + 1,
                    ) {
                        let has_audio = !inner_seq.audio_tracks.is_empty();
                        let inner_id = inner_seq.id.clone();
                        let inner_name = inner_seq.name.clone();
                        let inner_w = inner_seq.width;
                        let inner_h = inner_seq.height;
                        let inner_fps = inner_seq.frame_rate;
                        self.nested_sequences.push(inner_seq);
                        compound_info_by_draft_mat_id.insert(
                            mat_id.to_string(),
                            (inner_id, inner_name, has_audio, inner_w, inner_h, inner_fps),
                        );
                    }
                }
            }
        }

        let mut video_tracks: Vec<Track> = Vec::new();
        let mut audio_tracks: Vec<Track> = Vec::new();
        let mut subtitle_tracks: Vec<SubtitleTrack> = Vec::new();
        let mut title_tracks: Vec<Track> = Vec::new();
        let mut adjust_tracks: Vec<Track> = Vec::new();

        let tracks = draft
            .get("tracks")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]);

        for raw_track in tracks {
            let track_type = raw_track
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_ascii_lowercase();
            let track_flag = raw_track.get("flag").and_then(Value::as_i64).unwrap_or(0);
            let track_attr = raw_track
                .get("attribute")
                .and_then(Value::as_i64)
                .unwrap_or(0);
            let track_muted = (track_attr & 1) != 0;
            let segments = raw_track
                .get("segments")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            if segments.is_empty() {
                continue;
            }

            match track_type.as_str() {
                "video" => {
                    let v_idx = video_tracks.len() + 1;
                    let mut v_clips = Vec::new();
                    let mut v_transitions = Vec::new();
                    let mut linked_a_clips = Vec::new();

                    for seg in segments {
                        let Some((start_us, dur_us)) = read_timerange(seg.get("target_timerange"))
                        else {
                            continue;
                        };
                        if dur_us <= 0 {
                            continue;
                        }
                        let start_frame = us_to_frames(start_us, fps);
                        let end_frame = us_to_frames(start_us.saturating_add(dur_us), fps)
                            .max(start_frame.saturating_add(1));
                        let (src_start_us, src_dur_us) =
                            read_timerange(seg.get("source_timerange")).unwrap_or((0, dur_us));

                        let mat_id = seg
                            .get("material_id")
                            .and_then(Value::as_str)
                            .unwrap_or("");
                        let extra_refs = read_str_array(seg.get("extra_material_refs"));

                        // Check if this segment wraps a nested CompoundClip (`materials.drafts`).
                        let compound_ref = extra_refs
                            .iter()
                            .find_map(|r| compound_info_by_draft_mat_id.get(r))
                            .or_else(|| compound_info_by_draft_mat_id.get(mat_id))
                            .cloned();

                        let video_mat = videos_by_id.get(mat_id).copied();
                        let image_mat = images_by_id.get(mat_id).copied();
                        let is_freeze = video_mat
                            .and_then(|v| v.get("freeze"))
                            .is_some_and(|f| !f.is_null());

                        let (
                            clip_name,
                            media_id,
                            media_path,
                            media_kind,
                            source_kind,
                            src_w,
                            src_h,
                            src_fps,
                            has_audio,
                        ) = if let Some((
                            comp_seq_id,
                            comp_default_name,
                            comp_has_audio,
                            comp_w,
                            comp_h,
                            comp_fps,
                        )) = compound_ref
                        {
                            let name = video_mat
                                .and_then(|v| v.get("material_name"))
                                .and_then(Value::as_str)
                                .filter(|s| !s.trim().is_empty())
                                .map(ToString::to_string)
                                .unwrap_or(comp_default_name);
                            // Sync compound sequence's display name with the outer material name if generic.
                            if let Some(seq) = self
                                .nested_sequences
                                .iter_mut()
                                .find(|s| s.id == comp_seq_id)
                                && seq.name.starts_with("Compound Clip ")
                                && !name.trim().is_empty()
                            {
                                seq.name = name.clone();
                            }
                            let seg_has_audio = !is_freeze
                                && comp_has_audio
                                && video_mat
                                    .and_then(|v| v.get("has_audio"))
                                    .and_then(Value::as_bool)
                                    .unwrap_or(true)
                                && !video_mat
                                    .and_then(|v| v.get("has_sound_separated"))
                                    .and_then(Value::as_bool)
                                    .unwrap_or(false);
                            (
                                name,
                                comp_seq_id,
                                String::new(),
                                MediaKind::Video,
                                ClipSourceKind::CompoundClip,
                                comp_w,
                                comp_h,
                                comp_fps,
                                seg_has_audio,
                            )
                        } else if let Some(vm) = video_mat {
                            let raw_path = vm
                                .get("path")
                                .and_then(Value::as_str)
                                .unwrap_or("");
                            let mat_name = vm
                                .get("material_name")
                                .and_then(Value::as_str)
                                .filter(|s| !s.trim().is_empty())
                                .unwrap_or("Video Clip");
                            let v_type = vm.get("type").and_then(Value::as_str).unwrap_or("video");
                            let mk = capcut_media_kind(v_type);
                            let vw = vm
                                .get("width")
                                .and_then(Value::as_u64)
                                .and_then(|v| u32::try_from(v).ok())
                                .unwrap_or(0);
                            let vh = vm
                                .get("height")
                                .and_then(Value::as_u64)
                                .and_then(|v| u32::try_from(v).ok())
                                .unwrap_or(0);
                            let v_dur_us =
                                vm.get("duration").and_then(Value::as_i64).unwrap_or(src_dur_us);
                            let v_has_audio = !is_freeze
                                && mk == MediaKind::Video
                                && vm.get("has_audio").and_then(Value::as_bool).unwrap_or(true)
                                && !vm
                                    .get("has_sound_separated")
                                    .and_then(Value::as_bool)
                                    .unwrap_or(false);
                            let (aid, resolved) = self.register_media_asset(
                                raw_path,
                                mat_name,
                                mk,
                                vw,
                                vh,
                                fps,
                                v_dur_us,
                                v_has_audio,
                            );
                            (
                                mat_name.to_string(),
                                aid,
                                resolved,
                                mk,
                                ClipSourceKind::Media,
                                vw,
                                vh,
                                fps,
                                v_has_audio,
                            )
                        } else if let Some(im) = image_mat {
                            let raw_path = im
                                .get("path")
                                .and_then(Value::as_str)
                                .unwrap_or("");
                            let mat_name = im
                                .get("material_name")
                                .and_then(Value::as_str)
                                .filter(|s| !s.trim().is_empty())
                                .unwrap_or("Image");
                            let iw = im
                                .get("width")
                                .and_then(Value::as_u64)
                                .and_then(|v| u32::try_from(v).ok())
                                .unwrap_or(0);
                            let ih = im
                                .get("height")
                                .and_then(Value::as_u64)
                                .and_then(|v| u32::try_from(v).ok())
                                .unwrap_or(0);
                            let (aid, resolved) = self.register_media_asset(
                                raw_path,
                                mat_name,
                                MediaKind::Image,
                                iw,
                                ih,
                                fps,
                                dur_us,
                                false,
                            );
                            (
                                mat_name.to_string(),
                                aid,
                                resolved,
                                MediaKind::Image,
                                ClipSourceKind::Media,
                                iw,
                                ih,
                                fps,
                                false,
                            )
                        } else {
                            continue;
                        };

                        // Convert source microsecond timestamps at the resolved source FPS (`comp_fps` for compound clips).
                        let source_in_frame = us_to_frames(src_start_us, src_fps);
                        let source_out_frame = if is_freeze {
                            source_in_frame
                        } else {
                            us_to_frames(src_start_us.saturating_add(src_dur_us), src_fps)
                                .max(source_in_frame)
                        };

                        // Transform, crop, opacity, keyframes
                        let (mut motion, opacity, opacity_kfs, volume_kfs) =
                            parse_segment_motion_and_keyframes(seg, video_mat);

                        // Speed / reverse / curve speed
                        let (speed_percent, reversed, speed_keyframes) = parse_segment_speed(
                            seg,
                            &extra_refs,
                            &speeds_by_id,
                            is_freeze,
                            src_start_us,
                            src_dur_us,
                            dur_us,
                        );

                        // Color adjustments & effects
                        let (lumetri_effects, video_fx, audio_fx) = parse_segment_effects(
                            &extra_refs,
                            &effects_by_id,
                            &video_effects_by_id,
                            &audio_effects_by_id,
                            &vocal_sep_by_id,
                            &loudnesses_by_id,
                            &chromas_by_id,
                            &green_screens_by_id,
                            &common_masks_by_id,
                        );

                        // Audio parameters (for linked audio clip)
                        let volume_amp = seg.get("volume").and_then(Value::as_f64).unwrap_or(1.0);
                        let volume_db = linear_to_db(volume_amp);
                        let (fade_in_frames, fade_out_frames) =
                            parse_audio_fades(&extra_refs, &audio_fades_by_id, fps);
                        let pan = parse_audio_pan(&extra_refs, &audio_pannings_by_id);
                        let pitch_semitones = parse_audio_pitch(&extra_refs, &audio_pitch_by_id);

                        let enabled = seg.get("visible").and_then(Value::as_bool).unwrap_or(true);
                        let seg_id = seg
                            .get("id")
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                            .map(ToString::to_string)
                            .unwrap_or_else(|| self.alloc_id("cc-vclip"));

                        let link_group_id = has_audio.then(|| self.alloc_id("cc-link"));

                        if !motion.position_keyframes.is_empty()
                            || !motion.scale_keyframes.is_empty()
                            || !motion.scale_y_keyframes.is_empty()
                            || !motion.rotation_keyframes.is_empty()
                        {
                            motion.has_keyframes = true;
                        }

                        // Transition attached to this segment (at outgoing edit point).
                        for r in &extra_refs {
                            if let Some(&tr_val) = transitions_by_id.get(r.as_str()) {
                                let tr_name = tr_val
                                    .get("name")
                                    .and_then(Value::as_str)
                                    .filter(|s| !s.trim().is_empty())
                                    .unwrap_or("Cross Dissolve");
                                let tr_dur_us =
                                    tr_val.get("duration").and_then(Value::as_i64).unwrap_or(0);
                                let tr_dur_frames = us_to_frames(tr_dur_us.max(0), fps).max(1);
                                let half = tr_dur_frames / 2;
                                let tr_start = end_frame.saturating_sub(half).max(0);
                                let tr_end = tr_start.saturating_add(tr_dur_frames);
                                let effect_id = map_capcut_transition_id(tr_name);
                                v_transitions.push(Transition {
                                    name: tr_name.to_string(),
                                    effect_id,
                                    start_frame: tr_start,
                                    end_frame: tr_end,
                                    alignment: "center".to_string(),
                                    ..Default::default()
                                });
                            }
                        }

                        v_clips.push(Clip {
                            id: seg_id.clone(),
                            name: clip_name.clone(),
                            media_id: media_id.clone(),
                            media_path: media_path.clone(),
                            media_kind,
                            source_kind,
                            solid_color: None,
                            active_angle: None,
                            start_frame,
                            end_frame,
                            source_in_frame,
                            source_out_frame,
                            start_ticks: None,
                            end_ticks: None,
                            source_in_ticks: None,
                            source_out_ticks: None,
                            source_fps: src_fps,
                            source_width: src_w,
                            source_height: src_h,
                            speed_percent,
                            reversed,
                            speed_keyframes: speed_keyframes.clone(),
                            retime_interpolation: Default::default(),
                            maintain_audio_pitch: None,
                            enabled,
                            audio_channel: 0,
                            audio_source_channels: Vec::new(),
                            link_group_id: link_group_id.clone(),
                            label_name: None,
                            label_preset_index: None,
                            motion,
                            opacity,
                            opacity_keyframes: opacity_kfs,
                            blend_mode: Default::default(),
                            volume_db: 0.0,
                            volume_keyframes: Vec::new(),
                            pan: 0.0,
                            pan_keyframes: Vec::new(),
                            pitch_semitones: 0.0,
                            fade_in_frames: 0,
                            fade_out_frames: 0,
                            fade_in_curve: None,
                            fade_out_curve: None,
                            lumetri_effects,
                            effects: video_fx,
                            markers: Vec::new(),
                            title_data: None,
                        });

                        if has_audio {
                            linked_a_clips.push(Clip {
                                id: format!("{seg_id}-audio"),
                                name: clip_name,
                                media_id,
                                media_path,
                                media_kind: MediaKind::Audio,
                                source_kind,
                                solid_color: None,
                                active_angle: None,
                                start_frame,
                                end_frame,
                                source_in_frame,
                                source_out_frame,
                                start_ticks: None,
                                end_ticks: None,
                                source_in_ticks: None,
                                source_out_ticks: None,
                                source_fps: src_fps,
                                source_width: 0,
                                source_height: 0,
                                speed_percent,
                                reversed,
                                speed_keyframes,
                                retime_interpolation: Default::default(),
                                maintain_audio_pitch: None,
                                enabled,
                                audio_channel: 0,
                                audio_source_channels: Vec::new(),
                                link_group_id,
                                label_name: None,
                                label_preset_index: None,
                                motion: MotionTransform::default(),
                                opacity: 100.0,
                                opacity_keyframes: Vec::new(),
                                blend_mode: Default::default(),
                                volume_db,
                                volume_keyframes: volume_kfs,
                                pan,
                                pan_keyframes: Vec::new(),
                                pitch_semitones,
                                fade_in_frames,
                                fade_out_frames,
                                fade_in_curve: None,
                                fade_out_curve: None,
                                lumetri_effects: Vec::new(),
                                effects: audio_fx,
                                markers: Vec::new(),
                                title_data: None,
                            });
                        }
                    }

                    if !v_clips.is_empty() {
                        video_tracks.push(Track {
                            index: v_idx,
                            kind: TrackKind::Video,
                            name: format!("V{v_idx}"),
                            enabled: true,
                            locked: false,
                            muted: track_muted,
                            solo: false,
                            audio_channels: 0,
                            output_bus_id: None,
                            extra_output_bus_ids: Vec::new(),
                            send_bus_ids: Vec::new(),
                            volume_db: 0.0,
                            pan: 0.0,
                            clips: v_clips,
                            transitions: v_transitions,
                            markers: Vec::new(),
                        });
                    }
                    if !linked_a_clips.is_empty() {
                        let a_idx = audio_tracks.len() + 1;
                        audio_tracks.push(Track {
                            index: a_idx,
                            kind: TrackKind::Audio,
                            name: format!("A{a_idx}"),
                            enabled: true,
                            locked: false,
                            muted: track_muted,
                            solo: false,
                            audio_channels: 2,
                            output_bus_id: None,
                            extra_output_bus_ids: Vec::new(),
                            send_bus_ids: Vec::new(),
                            volume_db: 0.0,
                            pan: 0.0,
                            clips: linked_a_clips,
                            transitions: Vec::new(),
                            markers: Vec::new(),
                        });
                    }
                }

                "audio" => {
                    let mut a_clips = Vec::new();
                    for seg in segments {
                        let Some((start_us, dur_us)) = read_timerange(seg.get("target_timerange"))
                        else {
                            continue;
                        };
                        if dur_us <= 0 {
                            continue;
                        }
                        let start_frame = us_to_frames(start_us, fps);
                        let end_frame = us_to_frames(start_us.saturating_add(dur_us), fps)
                            .max(start_frame.saturating_add(1));
                        let (src_start_us, src_dur_us) =
                            read_timerange(seg.get("source_timerange")).unwrap_or((0, dur_us));
                        let source_in_frame = us_to_frames(src_start_us, fps);
                        let source_out_frame =
                            us_to_frames(src_start_us.saturating_add(src_dur_us), fps)
                                .max(source_in_frame);

                        let mat_id = seg
                            .get("material_id")
                            .and_then(Value::as_str)
                            .unwrap_or("");
                        let Some(&am) = audios_by_id.get(mat_id) else {
                            continue;
                        };
                        let raw_path = am.get("path").and_then(Value::as_str).unwrap_or("");
                        let mat_name = am
                            .get("name")
                            .or_else(|| am.get("material_name"))
                            .and_then(Value::as_str)
                            .filter(|s| !s.trim().is_empty())
                            .unwrap_or("Audio Clip");
                        let a_dur_us =
                            am.get("duration").and_then(Value::as_i64).unwrap_or(src_dur_us);
                        let (media_id, media_path) = self.register_media_asset(
                            raw_path,
                            mat_name,
                            MediaKind::Audio,
                            0,
                            0,
                            fps,
                            a_dur_us,
                            true,
                        );

                        let extra_refs = read_str_array(seg.get("extra_material_refs"));
                        let (_, _, _, volume_kfs) = parse_segment_motion_and_keyframes(seg, None);
                        let (speed_percent, reversed, speed_keyframes) = parse_segment_speed(
                            seg,
                            &extra_refs,
                            &speeds_by_id,
                            false,
                            src_start_us,
                            src_dur_us,
                            dur_us,
                        );
                        let (_, _, audio_fx) = parse_segment_effects(
                            &extra_refs,
                            &effects_by_id,
                            &video_effects_by_id,
                            &audio_effects_by_id,
                            &vocal_sep_by_id,
                            &loudnesses_by_id,
                            &chromas_by_id,
                            &green_screens_by_id,
                            &common_masks_by_id,
                        );
                        let volume_amp = seg.get("volume").and_then(Value::as_f64).unwrap_or(1.0);
                        let volume_db = linear_to_db(volume_amp);
                        let (fade_in_frames, fade_out_frames) =
                            parse_audio_fades(&extra_refs, &audio_fades_by_id, fps);
                        let pan = parse_audio_pan(&extra_refs, &audio_pannings_by_id);
                        let pitch_semitones = parse_audio_pitch(&extra_refs, &audio_pitch_by_id);
                        let enabled = seg.get("visible").and_then(Value::as_bool).unwrap_or(true);
                        let seg_id = seg
                            .get("id")
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                            .map(ToString::to_string)
                            .unwrap_or_else(|| self.alloc_id("cc-aclip"));

                        a_clips.push(Clip {
                            id: seg_id,
                            name: mat_name.to_string(),
                            media_id,
                            media_path,
                            media_kind: MediaKind::Audio,
                            source_kind: ClipSourceKind::Media,
                            solid_color: None,
                            active_angle: None,
                            start_frame,
                            end_frame,
                            source_in_frame,
                            source_out_frame,
                            start_ticks: None,
                            end_ticks: None,
                            source_in_ticks: None,
                            source_out_ticks: None,
                            source_fps: fps,
                            source_width: 0,
                            source_height: 0,
                            speed_percent,
                            reversed,
                            speed_keyframes,
                            retime_interpolation: Default::default(),
                            maintain_audio_pitch: None,
                            enabled,
                            audio_channel: 0,
                            audio_source_channels: Vec::new(),
                            link_group_id: None,
                            label_name: None,
                            label_preset_index: None,
                            motion: MotionTransform::default(),
                            opacity: 100.0,
                            opacity_keyframes: Vec::new(),
                            blend_mode: Default::default(),
                            volume_db,
                            volume_keyframes: volume_kfs,
                            pan,
                            pan_keyframes: Vec::new(),
                            pitch_semitones,
                            fade_in_frames,
                            fade_out_frames,
                            fade_in_curve: None,
                            fade_out_curve: None,
                            lumetri_effects: Vec::new(),
                            effects: audio_fx,
                            markers: Vec::new(),
                            title_data: None,
                        });
                    }
                    if !a_clips.is_empty() {
                        let a_idx = audio_tracks.len() + 1;
                        audio_tracks.push(Track {
                            index: a_idx,
                            kind: TrackKind::Audio,
                            name: format!("A{a_idx}"),
                            enabled: true,
                            locked: false,
                            muted: track_muted,
                            solo: false,
                            audio_channels: 2,
                            output_bus_id: None,
                            extra_output_bus_ids: Vec::new(),
                            send_bus_ids: Vec::new(),
                            volume_db: 0.0,
                            pan: 0.0,
                            clips: a_clips,
                            transitions: Vec::new(),
                            markers: Vec::new(),
                        });
                    }
                }

                "text" => {
                    let is_subtitle_track = track_flag == 1
                        || segments.iter().any(|s| {
                            s.get("material_id")
                                .and_then(Value::as_str)
                                .and_then(|id| texts_by_id.get(id))
                                .and_then(|t| t.get("type"))
                                .and_then(Value::as_str)
                                .is_some_and(|ty| ty.eq_ignore_ascii_case("subtitle"))
                        });

                    if is_subtitle_track {
                        let mut cues = Vec::new();
                        let mut detected_lang: Option<String> = None;
                        let mut track_style: Option<TextStyle> = None;

                        for seg in segments {
                            let Some((start_us, dur_us)) =
                                read_timerange(seg.get("target_timerange"))
                            else {
                                continue;
                            };
                            if dur_us <= 0 {
                                continue;
                            }
                            let mat_id = seg
                                .get("material_id")
                                .and_then(Value::as_str)
                                .unwrap_or("");
                            let Some(&tm) = texts_by_id.get(mat_id) else {
                                continue;
                            };
                            let (text, style) = parse_capcut_text_material(tm, seg);
                            if text.trim().is_empty() {
                                continue;
                            }
                            if detected_lang.is_none()
                                && let Some(lang) = tm
                                    .get("language")
                                    .and_then(Value::as_str)
                                    .filter(|s| !s.trim().is_empty())
                            {
                                detected_lang = Some(lang.trim().to_string());
                            }
                            if track_style.is_none() && !style.is_empty() {
                                track_style = Some(style.clone());
                            }
                            let start_frame = us_to_frames(start_us, fps);
                            let end_frame = us_to_frames(start_us.saturating_add(dur_us), fps)
                                .max(start_frame.saturating_add(1));
                            let cue_id = seg
                                .get("id")
                                .and_then(Value::as_str)
                                .filter(|s| !s.is_empty())
                                .map(ToString::to_string)
                                .unwrap_or_else(|| self.alloc_id("cc-sub"));
                            let enabled =
                                seg.get("visible").and_then(Value::as_bool).unwrap_or(true);
                            let style_override = track_style
                                .as_ref()
                                .filter(|ts| *ts != &style && !style.is_empty())
                                .map(|_| style);
                            cues.push(SubtitleCue {
                                id: cue_id,
                                start_frame,
                                end_frame,
                                text,
                                enabled,
                                style_override,
                            });
                        }

                        if !cues.is_empty() {
                            let sub_idx = subtitle_tracks.len() + 1;
                            let name = match &detected_lang {
                                Some(lang) => format!("Subtitles ({lang})"),
                                None => format!("Subtitles {sub_idx}"),
                            };
                            subtitle_tracks.push(SubtitleTrack {
                                index: sub_idx,
                                name,
                                language: detected_lang,
                                enabled: !track_muted,
                                locked: false,
                                style: track_style.unwrap_or_default(),
                                cues,
                            });
                        }
                    } else {
                        let mut t_clips = Vec::new();
                        for seg in segments {
                            let Some((start_us, dur_us)) =
                                read_timerange(seg.get("target_timerange"))
                            else {
                                continue;
                            };
                            if dur_us <= 0 {
                                continue;
                            }
                            let mat_id = seg
                                .get("material_id")
                                .and_then(Value::as_str)
                                .unwrap_or("");
                            let Some(&tm) = texts_by_id.get(mat_id) else {
                                continue;
                            };
                            let (text, style) = parse_capcut_text_material(tm, seg);
                            let start_frame = us_to_frames(start_us, fps);
                            let end_frame = us_to_frames(start_us.saturating_add(dur_us), fps)
                                .max(start_frame.saturating_add(1));
                            let (mut motion, opacity, opacity_kfs, _) =
                                parse_segment_motion_and_keyframes(seg, None);
                            // Static title position is already captured in `title_data.style.position_{x,y}`;
                            // zero static `motion.position_{x,y}` to prevent double-offsetting in downstream writers
                            // while preserving animated position keyframes, scale, rotation, and opacity.
                            motion.position_x = 0.0;
                            motion.position_y = 0.0;
                            if !motion.position_keyframes.is_empty()
                                || !motion.scale_keyframes.is_empty()
                                || !motion.scale_y_keyframes.is_empty()
                                || !motion.rotation_keyframes.is_empty()
                            {
                                motion.has_keyframes = true;
                            }
                            let enabled =
                                seg.get("visible").and_then(Value::as_bool).unwrap_or(true);
                            let seg_id = seg
                                .get("id")
                                .and_then(Value::as_str)
                                .filter(|s| !s.is_empty())
                                .map(ToString::to_string)
                                .unwrap_or_else(|| self.alloc_id("cc-title"));
                            let clip_label: String = text
                                .lines()
                                .next()
                                .unwrap_or("CapCut Title")
                                .chars()
                                .take(40)
                                .collect();
                            t_clips.push(Clip {
                                id: seg_id,
                                name: if clip_label.trim().is_empty() {
                                    "CapCut Title".to_string()
                                } else {
                                    clip_label
                                },
                                media_id: String::new(),
                                media_path: String::new(),
                                media_kind: MediaKind::Video,
                                source_kind: ClipSourceKind::Title,
                                solid_color: None,
                                active_angle: None,
                                start_frame,
                                end_frame,
                                source_in_frame: 0,
                                source_out_frame: end_frame.saturating_sub(start_frame),
                                start_ticks: None,
                                end_ticks: None,
                                source_in_ticks: None,
                                source_out_ticks: None,
                                source_fps: fps,
                                source_width: width,
                                source_height: height,
                                speed_percent: 100.0,
                                reversed: false,
                                speed_keyframes: Vec::new(),
                                retime_interpolation: Default::default(),
                                maintain_audio_pitch: None,
                                enabled,
                                audio_channel: 0,
                                audio_source_channels: Vec::new(),
                                link_group_id: None,
                                label_name: None,
                                label_preset_index: None,
                                motion,
                                opacity,
                                opacity_keyframes: opacity_kfs,
                                blend_mode: Default::default(),
                                volume_db: 0.0,
                                volume_keyframes: Vec::new(),
                                pan: 0.0,
                                pan_keyframes: Vec::new(),
                                pitch_semitones: 0.0,
                                fade_in_frames: 0,
                                fade_out_frames: 0,
                                fade_in_curve: None,
                                fade_out_curve: None,
                                lumetri_effects: Vec::new(),
                                effects: Vec::new(),
                                markers: Vec::new(),
                                title_data: Some(TitleData {
                                    text,
                                    kind: TitleKind::Basic,
                                    style,
                                }),
                            });
                        }
                        if !t_clips.is_empty() {
                            title_tracks.push(Track {
                                index: 0, // Assigned after video tracks are finalized
                                kind: TrackKind::Video,
                                name: String::new(),
                                enabled: true,
                                locked: false,
                                muted: track_muted,
                                solo: false,
                                audio_channels: 0,
                                output_bus_id: None,
                                extra_output_bus_ids: Vec::new(),
                                send_bus_ids: Vec::new(),
                                volume_db: 0.0,
                                pan: 0.0,
                                clips: t_clips,
                                transitions: Vec::new(),
                                markers: Vec::new(),
                            });
                        }
                    }
                }

                "adjust" | "filter" | "effect" => {
                    let mut adj_clips = Vec::new();
                    for seg in segments {
                        let Some((start_us, dur_us)) = read_timerange(seg.get("target_timerange"))
                        else {
                            continue;
                        };
                        if dur_us <= 0 {
                            continue;
                        }
                        let start_frame = us_to_frames(start_us, fps);
                        let end_frame = us_to_frames(start_us.saturating_add(dur_us), fps)
                            .max(start_frame.saturating_add(1));
                        let mut refs = read_str_array(seg.get("extra_material_refs"));
                        if let Some(mid) = seg.get("material_id").and_then(Value::as_str)
                            && !mid.is_empty()
                        {
                            refs.insert(0, mid.to_string());
                        }
                        let (lumetri_effects, video_fx, _) = parse_segment_effects(
                            &refs,
                            &effects_by_id,
                            &video_effects_by_id,
                            &audio_effects_by_id,
                            &vocal_sep_by_id,
                            &loudnesses_by_id,
                            &chromas_by_id,
                            &green_screens_by_id,
                            &common_masks_by_id,
                        );
                        if lumetri_effects.is_empty() && video_fx.is_empty() {
                            continue;
                        }
                        let clip_name = video_fx
                            .first()
                            .map(|f| f.display_name.clone())
                            .unwrap_or_else(|| "Adjustment Layer".to_string());
                        let enabled = seg.get("visible").and_then(Value::as_bool).unwrap_or(true);
                        let seg_id = seg
                            .get("id")
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                            .map(ToString::to_string)
                            .unwrap_or_else(|| self.alloc_id("cc-adj"));
                        adj_clips.push(Clip {
                            id: seg_id,
                            name: clip_name,
                            media_id: String::new(),
                            media_path: String::new(),
                            media_kind: MediaKind::Video,
                            source_kind: ClipSourceKind::AdjustmentLayer,
                            solid_color: None,
                            active_angle: None,
                            start_frame,
                            end_frame,
                            source_in_frame: 0,
                            source_out_frame: end_frame.saturating_sub(start_frame),
                            start_ticks: None,
                            end_ticks: None,
                            source_in_ticks: None,
                            source_out_ticks: None,
                            source_fps: fps,
                            source_width: width,
                            source_height: height,
                            speed_percent: 100.0,
                            reversed: false,
                            speed_keyframes: Vec::new(),
                            retime_interpolation: Default::default(),
                            maintain_audio_pitch: None,
                            enabled,
                            audio_channel: 0,
                            audio_source_channels: Vec::new(),
                            link_group_id: None,
                            label_name: None,
                            label_preset_index: None,
                            motion: MotionTransform::default(),
                            opacity: 100.0,
                            opacity_keyframes: Vec::new(),
                            blend_mode: Default::default(),
                            volume_db: 0.0,
                            volume_keyframes: Vec::new(),
                            pan: 0.0,
                            pan_keyframes: Vec::new(),
                            pitch_semitones: 0.0,
                            fade_in_frames: 0,
                            fade_out_frames: 0,
                            fade_in_curve: None,
                            fade_out_curve: None,
                            lumetri_effects,
                            effects: video_fx,
                            markers: Vec::new(),
                            title_data: None,
                        });
                    }
                    if !adj_clips.is_empty() {
                        adjust_tracks.push(Track {
                            index: 0,
                            kind: TrackKind::Video,
                            name: String::new(),
                            enabled: true,
                            locked: false,
                            muted: track_muted,
                            solo: false,
                            audio_channels: 0,
                            output_bus_id: None,
                            extra_output_bus_ids: Vec::new(),
                            send_bus_ids: Vec::new(),
                            volume_db: 0.0,
                            pan: 0.0,
                            clips: adj_clips,
                            transitions: Vec::new(),
                            markers: Vec::new(),
                        });
                    }
                }

                _ => {}
            }
        }

        // Stack adjustment tracks and title tracks above normal video tracks.
        for mut tr in adjust_tracks.into_iter().chain(title_tracks) {
            let v_idx = video_tracks.len() + 1;
            tr.index = v_idx;
            tr.name = format!("V{v_idx}");
            video_tracks.push(tr);
        }

        // Parse timeline markers (`time_marks.mark_items`).
        let markers = parse_time_marks(draft, fps);

        let mut seq_metadata = BTreeMap::new();
        let color_space_code = draft.get("color_space").and_then(Value::as_i64).unwrap_or(0);
        seq_metadata.insert(
            "color_space".to_string(),
            capcut_color_space_name(color_space_code).to_string(),
        );

        let mut seq = Sequence {
            id: seq_id,
            name: seq_name.to_string(),
            kind,
            width,
            height,
            frame_rate: fps,
            duration_frames,
            start_tc_frame: 0,
            mark_in: None,
            mark_out: None,
            video_tracks,
            audio_tracks,
            subtitle_tracks,
            audio_buses: Vec::new(),
            markers,
            metadata: seq_metadata,
        };
        seq.duration_frames = seq.computed_duration_frames();
        Ok(seq)
    }
}

fn us_to_frames(us: i64, fps: Rational) -> i64 {
    if us <= 0 || fps.num <= 0 || fps.den <= 0 {
        return 0;
    }
    let numerator = (us as i128) * (fps.num as i128);
    let denominator = 1_000_000i128 * (fps.den as i128);
    let rounded = (numerator.saturating_add(denominator / 2)) / denominator;
    rounded.clamp(i64::MIN as i128, i64::MAX as i128) as i64
}

fn read_timerange(val: Option<&Value>) -> Option<(i64, i64)> {
    let obj = val?.as_object()?;
    let start = obj.get("start").and_then(Value::as_i64).unwrap_or(0);
    let duration = obj.get("duration").and_then(Value::as_i64).unwrap_or(0);
    Some((start, duration))
}

fn read_str_array(val: Option<&Value>) -> Vec<String> {
    val.and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn index_material_array<'a>(mats: Option<&'a Value>, key: &str) -> HashMap<String, &'a Value> {
    let mut map = HashMap::new();
    let Some(arr) = mats.and_then(|m| m.get(key)).and_then(Value::as_array) else {
        return map;
    };
    for item in arr {
        if let Some(id) = item
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            map.insert(id.to_string(), item);
        }
    }
    map
}

fn capcut_media_kind(raw: &str) -> MediaKind {
    match raw.trim().to_ascii_lowercase().as_str() {
        "video" => MediaKind::Video,
        "photo" | "image" | "gif" => MediaKind::Image,
        "audio" | "music" | "sound" | "extract_music" | "text_to_audio" | "record" => {
            MediaKind::Audio
        }
        _ => MediaKind::Video,
    }
}

fn capcut_color_space_name(code: i64) -> &'static str {
    match code {
        1 => "Rec.2020 HLG",
        2 => "Rec.2020 PQ",
        _ => "Rec.709",
    }
}

fn build_bins_from_virtual_store(
    vstore: &Value,
    local_id_to_path: &HashMap<String, String>,
) -> Vec<ProjectBin> {
    let Some(entries) = vstore.get("draft_virtual_store").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut folder_defs: Vec<(String, String)> = Vec::new();
    let mut parent_links: Vec<(String, String)> = Vec::new();

    for entry in entries {
        let ty = entry.get("type").and_then(Value::as_i64).unwrap_or(-1);
        let Some(arr) = entry.get("value").and_then(Value::as_array) else {
            continue;
        };
        if ty == 0 {
            for folder in arr {
                let id = folder.get("id").and_then(Value::as_str).unwrap_or("");
                let name = folder
                    .get("display_name")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if !id.is_empty() && !name.trim().is_empty() {
                    folder_defs.push((id.to_string(), name.trim().to_string()));
                }
            }
        } else if ty == 1 {
            for link in arr {
                let child = link.get("child_id").and_then(Value::as_str).unwrap_or("");
                let parent = link.get("parent_id").and_then(Value::as_str).unwrap_or("");
                if !child.is_empty() && !parent.is_empty() {
                    parent_links.push((child.to_string(), parent.to_string()));
                }
            }
        }
    }

    let folder_id_set: HashSet<&str> = folder_defs.iter().map(|(id, _)| id.as_str()).collect();
    let mut folder_parent: HashMap<String, String> = HashMap::new();
    let mut folder_media: HashMap<String, Vec<String>> = HashMap::new();

    for (child, parent) in parent_links {
        if !folder_id_set.contains(parent.as_str()) {
            continue;
        }
        if folder_id_set.contains(child.as_str()) {
            folder_parent.insert(child, parent);
        } else if let Some(media_path) = local_id_to_path.get(&child) {
            let list = folder_media.entry(parent).or_default();
            if !list.contains(media_path) {
                list.push(media_path.clone());
            }
        }
    }

    folder_defs
        .into_iter()
        .map(|(id, name)| {
            let parent_id = folder_parent.get(&id).cloned();
            let media_paths = folder_media.remove(&id).unwrap_or_default();
            ProjectBin {
                id,
                name,
                parent_id,
                media_paths,
                sequence_ids: Vec::new(),
                label_name: None,
                label_preset_index: None,
                metadata: BTreeMap::new(),
                custom_metadata: BTreeMap::new(),
            }
        })
        .collect()
}

fn parse_segment_motion_and_keyframes(
    seg: &Value,
    video_mat: Option<&Value>,
) -> (
    MotionTransform,
    f64,
    Vec<ScalarKeyframe>,
    Vec<ScalarKeyframe>,
) {
    let mut motion = MotionTransform::default();
    let mut opacity = 100.0;

    if let Some(clip) = seg.get("clip").and_then(Value::as_object) {
        if let Some(alpha) = clip.get("alpha").and_then(Value::as_f64)
            && alpha.is_finite()
        {
            opacity = (alpha * 100.0).clamp(0.0, 100.0);
        }
        if let Some(rot) = clip.get("rotation").and_then(Value::as_f64)
            && rot.is_finite()
        {
            motion.rotation = rot;
        }
        if let Some(scale) = clip.get("scale").and_then(Value::as_object) {
            let sx = scale.get("x").and_then(Value::as_f64).unwrap_or(1.0);
            let sy = scale.get("y").and_then(Value::as_f64).unwrap_or(sx);
            if sx.is_finite() {
                motion.scale = sx * 100.0;
            }
            if sy.is_finite() && (sx - sy).abs() > 1e-4 {
                motion.scale_y = Some(sy * 100.0);
            }
        }
        if let Some(tr) = clip.get("transform").and_then(Value::as_object) {
            // CapCut clip.transform is in [-1..+1] (NDC-like: +X right, +Y up).
            // Canonical MotionTransform uses [-0.5..+0.5] (+X right, +Y up).
            let tx = tr.get("x").and_then(Value::as_f64).unwrap_or(0.0);
            let ty = tr.get("y").and_then(Value::as_f64).unwrap_or(0.0);
            if tx.is_finite() {
                motion.position_x = tx * 0.5;
            }
            if ty.is_finite() {
                motion.position_y = ty * 0.5;
            }
        }
        if let Some(flip) = clip.get("flip").and_then(Value::as_object) {
            motion.flip_h = flip
                .get("horizontal")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            motion.flip_v = flip
                .get("vertical")
                .and_then(Value::as_bool)
                .unwrap_or(false);
        }
    }

    if let Some(crop) = video_mat
        .and_then(|v| v.get("crop"))
        .and_then(Value::as_object)
    {
        let ulx = crop
            .get("upper_left_x")
            .and_then(Value::as_f64)
            .unwrap_or(0.0)
            .clamp(0.0, 1.0);
        let uly = crop
            .get("upper_left_y")
            .and_then(Value::as_f64)
            .unwrap_or(0.0)
            .clamp(0.0, 1.0);
        let lrx = crop
            .get("lower_right_x")
            .and_then(Value::as_f64)
            .unwrap_or(1.0)
            .clamp(0.0, 1.0);
        let lry = crop
            .get("lower_right_y")
            .and_then(Value::as_f64)
            .unwrap_or(1.0)
            .clamp(0.0, 1.0);
        motion.crop_left = ulx * 100.0;
        motion.crop_top = uly * 100.0;
        motion.crop_right = (1.0 - lrx) * 100.0;
        motion.crop_bottom = (1.0 - lry) * 100.0;
    }

    let mut opacity_kfs: Vec<ScalarKeyframe> = Vec::new();
    let mut volume_kfs: Vec<ScalarKeyframe> = Vec::new();
    let mut pos_x_kfs: BTreeMap<i64, f64> = BTreeMap::new();
    let mut pos_y_kfs: BTreeMap<i64, f64> = BTreeMap::new();

    if let Some(kfs) = seg.get("common_keyframes").and_then(Value::as_array) {
        for kf_group in kfs {
            let prop = kf_group
                .get("property_type")
                .and_then(Value::as_str)
                .unwrap_or("");
            let Some(list) = kf_group.get("keyframe_list").and_then(Value::as_array) else {
                continue;
            };
            for pt in list {
                let offset_us = pt.get("time_offset").and_then(Value::as_i64).unwrap_or(0);
                let time_sec = (offset_us as f64) / 1_000_000.0;
                let Some(val) = pt
                    .get("values")
                    .and_then(Value::as_array)
                    .and_then(|arr| arr.first())
                    .and_then(Value::as_f64)
                    .filter(|v| v.is_finite())
                else {
                    continue;
                };
                match prop {
                    "KFTypePositionX" => {
                        pos_x_kfs.insert(offset_us, val * 0.5);
                    }
                    "KFTypePositionY" => {
                        pos_y_kfs.insert(offset_us, val * 0.5);
                    }
                    "KFTypeScaleX" | "KFTypeUniformScale" => {
                        motion.scale_keyframes.push(ScalarKeyframe {
                            time_sec,
                            value: val * 100.0,
                            interpolation: Default::default(),
                        });
                    }
                    "KFTypeScaleY" => {
                        motion.scale_y_keyframes.push(ScalarKeyframe {
                            time_sec,
                            value: val * 100.0,
                            interpolation: Default::default(),
                        });
                    }
                    "KFTypeRotation" => {
                        motion.rotation_keyframes.push(ScalarKeyframe {
                            time_sec,
                            value: val,
                            interpolation: Default::default(),
                        });
                    }
                    "KFTypeAlpha" => {
                        opacity_kfs.push(ScalarKeyframe {
                            time_sec,
                            value: (val * 100.0).clamp(0.0, 100.0),
                            interpolation: Default::default(),
                        });
                    }
                    "KFTypeVolume" => {
                        volume_kfs.push(ScalarKeyframe {
                            time_sec,
                            value: linear_to_db(val),
                            interpolation: Default::default(),
                        });
                    }
                    _ => {}
                }
            }
        }
    }

    if !pos_x_kfs.is_empty() || !pos_y_kfs.is_empty() {
        let mut all_times: Vec<i64> = pos_x_kfs
            .keys()
            .chain(pos_y_kfs.keys())
            .copied()
            .collect();
        all_times.sort_unstable();
        all_times.dedup();
        let sample_axis = |track: &BTreeMap<i64, f64>, t_us: i64, fallback: f64| -> f64 {
            if let Some(&v) = track.get(&t_us) {
                return v;
            }
            let prev = track.range(..t_us).next_back();
            let next = track.range(t_us..).next();
            match (prev, next) {
                (Some((&t0, &v0)), Some((&t1, &v1))) if t1 > t0 => {
                    let frac = ((t_us as i128 - t0 as i128) as f64)
                        / ((t1 as i128 - t0 as i128) as f64);
                    v0 + (v1 - v0) * frac
                }
                (Some((_, &v0)), None) => v0,
                (None, Some((_, &v1))) => v1,
                _ => fallback,
            }
        };
        for t_us in all_times {
            let x = sample_axis(&pos_x_kfs, t_us, motion.position_x);
            let y = sample_axis(&pos_y_kfs, t_us, motion.position_y);
            motion.position_keyframes.push(PointKeyframe {
                time_sec: (t_us as f64) / 1_000_000.0,
                x,
                y,
                interpolation: Default::default(),
            });
        }
    }

    motion.scale_keyframes.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
    motion.scale_y_keyframes.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
    motion.rotation_keyframes.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
    opacity_kfs.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
    volume_kfs.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));

    (motion, opacity, opacity_kfs, volume_kfs)
}

fn parse_segment_speed(
    seg: &Value,
    extra_refs: &[String],
    speeds_by_id: &HashMap<String, &Value>,
    is_freeze: bool,
    src_start_us: i64,
    src_dur_us: i64,
    target_dur_us: i64,
) -> (f64, bool, Vec<SpeedKeyframe>) {
    let reversed = seg.get("reverse").and_then(Value::as_bool).unwrap_or(false);
    if is_freeze || src_dur_us <= 0 {
        return (0.0, false, Vec::new());
    }

    let speed_mat = extra_refs
        .iter()
        .find_map(|r| speeds_by_id.get(r.as_str()).copied());

    // Variable speed ramp (`curve_speed.speed_points`: normalized x in 0..=1, y = speed multiplier).
    if let Some(pts) = speed_mat
        .and_then(|s| s.pointer("/curve_speed/speed_points"))
        .and_then(Value::as_array)
        && pts.len() >= 2
    {
        let mut norm_pts: Vec<(f64, f64)> = pts
            .iter()
            .filter_map(|p| {
                let x = p.get("x").and_then(Value::as_f64)?;
                let y = p.get("y").and_then(Value::as_f64)?;
                (x.is_finite() && y.is_finite())
                    .then_some((x.clamp(0.0, 1.0), y.clamp(0.01, 100.0)))
            })
            .collect();
        norm_pts.sort_by(|a, b| a.0.total_cmp(&b.0));
        if norm_pts.len() >= 2 {
            let tgt_sec = (target_dur_us as f64) / 1_000_000.0;
            let src_start_sec = (src_start_us as f64) / 1_000_000.0;
            let src_dur_sec = (src_dur_us as f64) / 1_000_000.0;
            // Integrate instantaneous speed multiplier along x in [0, 1] using trapezoidal rule.
            let mut cum = vec![0.0f64; norm_pts.len()];
            for i in 1..norm_pts.len() {
                let dx = (norm_pts[i].0 - norm_pts[i - 1].0).max(0.0);
                let avg_y = 0.5 * (norm_pts[i].1 + norm_pts[i - 1].1);
                cum[i] = cum[i - 1] + dx * avg_y;
            }
            let total_area = cum.last().copied().unwrap_or(1.0);
            if total_area.is_finite() && total_area > 1e-6 && tgt_sec > 1e-6 {
                let mut kfs = Vec::with_capacity(norm_pts.len());
                for (i, &(x, _)) in norm_pts.iter().enumerate() {
                    let t_sec = x * tgt_sec;
                    let frac = cum[i] / total_area;
                    let s_sec = if reversed {
                        src_start_sec + src_dur_sec * (1.0 - frac)
                    } else {
                        src_start_sec + src_dur_sec * frac
                    };
                    kfs.push(SpeedKeyframe::linear(t_sec, s_sec));
                }
                let avg_speed = (src_dur_sec / tgt_sec) * 100.0;
                let signed_speed = if reversed { -avg_speed } else { avg_speed };
                return (signed_speed, reversed, kfs);
            }
        }
    }

    let speed_mult = speed_mat
        .and_then(|s| s.get("speed"))
        .and_then(Value::as_f64)
        .or_else(|| seg.get("speed").and_then(Value::as_f64))
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(1.0);
    let speed_percent = if reversed {
        -(speed_mult * 100.0)
    } else {
        speed_mult * 100.0
    };
    (speed_percent, reversed, Vec::new())
}

fn parse_audio_fades(
    extra_refs: &[String],
    audio_fades_by_id: &HashMap<String, &Value>,
    fps: Rational,
) -> (i64, i64) {
    for r in extra_refs {
        if let Some(&fade) = audio_fades_by_id.get(r.as_str()) {
            let in_us = fade
                .get("fade_in_duration")
                .and_then(Value::as_i64)
                .unwrap_or(0);
            let out_us = fade
                .get("fade_out_duration")
                .and_then(Value::as_i64)
                .unwrap_or(0);
            return (us_to_frames(in_us, fps), us_to_frames(out_us, fps));
        }
    }
    (0, 0)
}

fn parse_audio_pan(extra_refs: &[String], pannings_by_id: &HashMap<String, &Value>) -> f64 {
    for r in extra_refs {
        if let Some(&pan_obj) = pannings_by_id.get(r.as_str())
            && let Some(v) = pan_obj
                .get("pan")
                .or_else(|| pan_obj.get("value"))
                .and_then(Value::as_f64)
                .filter(|v| v.is_finite())
        {
            return (v * 100.0).clamp(-100.0, 100.0);
        }
    }
    0.0
}

fn parse_audio_pitch(extra_refs: &[String], pitch_by_id: &HashMap<String, &Value>) -> f64 {
    for r in extra_refs {
        if let Some(&pitch_obj) = pitch_by_id.get(r.as_str())
            && let Some(v) = pitch_obj
                .get("pitch")
                .or_else(|| pitch_obj.get("semitones"))
                .and_then(Value::as_f64)
                .filter(|v| v.is_finite())
        {
            return v.clamp(-24.0, 24.0);
        }
    }
    0.0
}

#[allow(clippy::too_many_arguments)]
fn parse_segment_effects(
    extra_refs: &[String],
    effects_by_id: &HashMap<String, &Value>,
    video_effects_by_id: &HashMap<String, &Value>,
    audio_effects_by_id: &HashMap<String, &Value>,
    vocal_sep_by_id: &HashMap<String, &Value>,
    loudnesses_by_id: &HashMap<String, &Value>,
    chromas_by_id: &HashMap<String, &Value>,
    green_screens_by_id: &HashMap<String, &Value>,
    common_masks_by_id: &HashMap<String, &Value>,
) -> (Vec<LumetriData>, Vec<EffectInstance>, Vec<EffectInstance>) {
    let mut lumetri = LumetriData {
        order: 0,
        display_name: "CapCut Color Adjustments".to_string(),
        ..Default::default()
    };
    let mut video_fx = Vec::new();
    let mut audio_fx = Vec::new();

    for r in extra_refs {
        // 1. `materials.effects` (color adjustment sliders, LUTs, filters)
        if let Some(&eff) = effects_by_id.get(r.as_str()) {
            let eff_type = eff.get("type").and_then(Value::as_str).unwrap_or("");
            let name = eff
                .get("name")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(eff_type);
            let value = eff.get("value").and_then(Value::as_f64).unwrap_or(0.0);

            if eff_type.eq_ignore_ascii_case("adjust") || is_capcut_color_slider(name) {
                apply_capcut_color_slider(&mut lumetri, name, value);
            } else if !name.trim().is_empty() {
                video_fx.push(EffectInstance {
                    id: r.clone(),
                    match_name: format!("CapCut.Filter.{name}"),
                    display_name: name.to_string(),
                    category: EffectCategory::Color,
                    media_kind: TrackKind::Video,
                    enabled: true,
                    is_intrinsic: false,
                    is_animated: false,
                    parameters: vec![EffectParameter {
                        id: "value".into(),
                        name: "Intensity".into(),
                        value: format!("{value:.3}"),
                        is_animated: false,
                    }],
                    masks: Vec::new(),
                });
            }
        }

        // 2. `materials.video_effects`
        if let Some(&ve) = video_effects_by_id.get(r.as_str()) {
            let name = ve
                .get("name")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("CapCut Video Effect");
            let category = guess_capcut_effect_category(name);
            let mut params = Vec::new();
            if let Some(adjust_params) = ve.get("adjust_params").and_then(Value::as_array) {
                for ap in adjust_params {
                    if let Some(pname) = ap.get("name").and_then(Value::as_str) {
                        let pval = ap.get("value").and_then(Value::as_f64).unwrap_or(0.0);
                        params.push(EffectParameter {
                            id: pname.to_string(),
                            name: pname.to_string(),
                            value: format!("{pval:.3}"),
                            is_animated: false,
                        });
                    }
                }
            }
            video_fx.push(EffectInstance {
                id: r.clone(),
                match_name: format!("CapCut.VideoEffect.{name}"),
                display_name: name.to_string(),
                category,
                media_kind: TrackKind::Video,
                enabled: true,
                is_intrinsic: false,
                is_animated: false,
                parameters: params,
                masks: Vec::new(),
            });
        }

        // 3. Chroma key / green screen
        if let Some(&ck) = chromas_by_id
            .get(r.as_str())
            .or_else(|| green_screens_by_id.get(r.as_str()))
        {
            let strength = ck.get("strength").and_then(Value::as_f64).unwrap_or(0.0);
            video_fx.push(EffectInstance {
                id: r.clone(),
                match_name: "CapCut.ChromaKey".into(),
                display_name: "Chroma Key (CapCut)".into(),
                category: EffectCategory::Keying,
                media_kind: TrackKind::Video,
                enabled: true,
                is_intrinsic: false,
                is_animated: false,
                parameters: vec![EffectParameter {
                    id: "strength".into(),
                    name: "Strength".into(),
                    value: format!("{strength:.3}"),
                    is_animated: false,
                }],
                masks: Vec::new(),
            });
        }

        // 4. Common masks
        if let Some(&mask) = common_masks_by_id.get(r.as_str()) {
            let mask_name = mask
                .get("name")
                .or_else(|| mask.get("resource_type"))
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("Mask");
            video_fx.push(EffectInstance {
                id: r.clone(),
                match_name: format!("CapCut.Mask.{mask_name}"),
                display_name: format!("Mask: {mask_name} (CapCut)"),
                category: EffectCategory::Stylize,
                media_kind: TrackKind::Video,
                enabled: true,
                is_intrinsic: false,
                is_animated: false,
                parameters: Vec::new(),
                masks: Vec::new(),
            });
        }

        // 5. Audio effects
        if let Some(&ae) = audio_effects_by_id.get(r.as_str()) {
            let name = ae
                .get("name")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("CapCut Audio Effect");
            audio_fx.push(EffectInstance {
                id: r.clone(),
                match_name: format!("CapCut.AudioEffect.{name}"),
                display_name: name.to_string(),
                category: EffectCategory::Audio,
                media_kind: TrackKind::Audio,
                enabled: true,
                is_intrinsic: false,
                is_animated: false,
                parameters: Vec::new(),
                masks: Vec::new(),
            });
        }

        // 6. Active Vocal Separation (`choice != 0`)
        if let Some(&vs) = vocal_sep_by_id.get(r.as_str()) {
            let choice = vs.get("choice").and_then(Value::as_i64).unwrap_or(0);
            if choice != 0 {
                let mode = match choice {
                    1 => "Keep Vocals",
                    2 => "Remove Vocals / Instruments",
                    _ => "Vocal Isolation",
                };
                audio_fx.push(EffectInstance {
                    id: r.clone(),
                    match_name: "CapCut.VocalSeparation".into(),
                    display_name: format!("Vocal Isolation ({mode})"),
                    category: EffectCategory::Audio,
                    media_kind: TrackKind::Audio,
                    enabled: true,
                    is_intrinsic: false,
                    is_animated: false,
                    parameters: vec![EffectParameter {
                        id: "choice".into(),
                        name: "Mode".into(),
                        value: mode.to_string(),
                        is_animated: false,
                    }],
                    masks: Vec::new(),
                });
            }
        }

        // 7. Enabled Loudness Normalization
        if let Some(&lo) = loudnesses_by_id.get(r.as_str())
            && lo.get("enable").and_then(Value::as_bool).unwrap_or(false)
        {
            let target_lufs = lo
                .get("target_loudness")
                .and_then(Value::as_f64)
                .unwrap_or(-23.0);
            audio_fx.push(EffectInstance {
                id: r.clone(),
                match_name: "CapCut.LoudnessNormalize".into(),
                display_name: "Loudness Normalization (CapCut)".into(),
                category: EffectCategory::Audio,
                media_kind: TrackKind::Audio,
                enabled: true,
                is_intrinsic: false,
                is_animated: false,
                parameters: vec![EffectParameter {
                    id: "target_loudness".into(),
                    name: "Target LUFS".into(),
                    value: format!("{target_lufs:.1}"),
                    is_animated: false,
                }],
                masks: Vec::new(),
            });
        }
    }

    let lumetri_vec = if lumetri.has_primary_adjustments() {
        vec![lumetri]
    } else {
        Vec::new()
    };
    (lumetri_vec, video_fx, audio_fx)
}

fn is_capcut_color_slider(name: &str) -> bool {
    matches!(
        name.trim().to_ascii_lowercase().as_str(),
        "brightness"
            | "exposure"
            | "contrast"
            | "saturation"
            | "temperature"
            | "temp"
            | "tint"
            | "tone"
            | "hue"
            | "highlight"
            | "highlights"
            | "shadow"
            | "shadows"
            | "white"
            | "whites"
            | "black"
            | "blacks"
            | "sharpen"
            | "vibrance"
    )
}

fn apply_capcut_color_slider(lum: &mut LumetriData, name: &str, value: f64) {
    if !value.is_finite() || value.abs() < 1e-6 {
        return;
    }
    // CapCut basic color adjust sliders are typically in [-1.0, +1.0] (or [-0.5, +0.5]).
    match name.trim().to_ascii_lowercase().as_str() {
        "brightness" | "exposure" => lum.exposure = Some(value * 2.0),
        "contrast" => lum.contrast = Some(value * 100.0),
        "saturation" => lum.saturation = Some((100.0 + value * 100.0).clamp(0.0, 200.0)),
        "temperature" | "temp" => lum.temperature = Some(value * 100.0),
        "tint" | "tone" => lum.tint = Some(value * 100.0),
        "hue" => lum.hue = Some(value * 180.0),
        "highlight" | "highlights" => lum.highlights = Some(value * 100.0),
        "shadow" | "shadows" => lum.shadows = Some(value * 100.0),
        "white" | "whites" => lum.whites = Some(value * 100.0),
        "black" | "blacks" => lum.blacks = Some(value * 100.0),
        "sharpen" => lum.sharpen = Some(value * 100.0),
        "vibrance" => lum.vibrance = Some(value * 100.0),
        _ => {}
    }
}

fn guess_capcut_effect_category(name: &str) -> EffectCategory {
    let lower = name.to_ascii_lowercase();
    if lower.contains("blur") || lower.contains("bokeh") || lower.contains("focus") {
        EffectCategory::Blur
    } else if lower.contains("chroma") || lower.contains("key") || lower.contains("matting") {
        EffectCategory::Keying
    } else if lower.contains("stabiliz") {
        EffectCategory::Stabilization
    } else if lower.contains("warp") || lower.contains("distort") || lower.contains("shake") {
        EffectCategory::Distort
    } else if lower.contains("color") || lower.contains("lut") || lower.contains("grade") {
        EffectCategory::Color
    } else {
        EffectCategory::Stylize
    }
}

fn map_capcut_transition_id(name: &str) -> String {
    let lower = name.trim().to_ascii_lowercase();
    match lower.as_str() {
        "mix" | "dissolve" | "cross dissolve" | "superimpose" | "overlay" | "fade" => {
            "AE.ADBE Cross Dissolve".to_string()
        }
        "black fade" | "fade to black" | "dip to black" | "fade black" => {
            "AE.ADBE Dip To Black".to_string()
        }
        "white flash" | "white fade" | "fade to white" | "dip to white" => {
            "AE.ADBE Dip To White".to_string()
        }
        _ => format!("CapCut.Transition.{}", name.trim()),
    }
}

fn parse_capcut_text_material(tm: &Value, seg: &Value) -> (String, TextStyle) {
    let raw_content = tm
        .get("content")
        .and_then(Value::as_str)
        .unwrap_or("");

    let parsed_content: Option<Value> = serde_json::from_str(raw_content).ok();
    let text = parsed_content
        .as_ref()
        .and_then(|c| c.get("text"))
        .and_then(Value::as_str)
        .map(ToString::to_string)
        .unwrap_or_else(|| raw_content.to_string())
        .replace("\r\n", "\n")
        .replace('\r', "\n");

    let first_style = parsed_content
        .as_ref()
        .and_then(|c| c.get("styles"))
        .and_then(Value::as_array)
        .and_then(|arr| arr.first());

    let mut style = TextStyle::default();

    // Font family
    let font_title = tm
        .get("font_title")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("none"));
    let font_name = tm
        .get("font_name")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    if let Some(f) = font_title.or(font_name) {
        style.font_family = Some(f.to_string());
    }

    // Font size (CapCut uses relative scale units: ~5–7 for subtitles, ~15 for titles → scale to 1080p px)
    let raw_size = first_style
        .and_then(|s| s.get("size"))
        .and_then(Value::as_f64)
        .or_else(|| tm.get("font_size").and_then(Value::as_f64));
    if let Some(sz) = raw_size.filter(|v| v.is_finite() && *v > 0.0) {
        style.font_size = Some((sz * 6.5).clamp(12.0, 240.0));
    }

    // Fill color: prefer `styles[0].fill.content.solid.color` ([r, g, b] in 0..=1), fallback to `#RRGGBB`.
    let rgb_from_style = first_style
        .and_then(|s| s.pointer("/fill/content/solid/color"))
        .and_then(Value::as_array)
        .and_then(|arr| {
            if arr.len() >= 3 {
                let r = (arr[0].as_f64()?.clamp(0.0, 1.0) * 255.0).round() as u8;
                let g = (arr[1].as_f64()?.clamp(0.0, 1.0) * 255.0).round() as u8;
                let b = (arr[2].as_f64()?.clamp(0.0, 1.0) * 255.0).round() as u8;
                Some([r, g, b])
            } else {
                None
            }
        });
    style.color_rgb = rgb_from_style.or_else(|| {
        tm.get("text_color")
            .and_then(Value::as_str)
            .and_then(parse_hex_rgb)
    });

    // Alignment (`0` = Left, `1` = Center, `2` = Right)
    style.alignment = match tm.get("alignment").and_then(Value::as_i64).unwrap_or(1) {
        0 => TextAlignment::Left,
        2 => TextAlignment::Right,
        _ => TextAlignment::Center,
    };

    // Position from segment `clip.transform` (`x, y` in [-1..+1], +Y up → TextStyle [0..1], +Y down)
    if let Some(tr) = seg.pointer("/clip/transform").and_then(Value::as_object) {
        let tx = tr.get("x").and_then(Value::as_f64).unwrap_or(0.0);
        let ty = tr.get("y").and_then(Value::as_f64).unwrap_or(0.0);
        if tx.is_finite() && ty.is_finite() && (tx.abs() > 1e-4 || ty.abs() > 1e-4) {
            style.position_x = Some((0.5 + tx * 0.5).clamp(0.0, 1.0));
            style.position_y = Some((0.5 - ty * 0.5).clamp(0.0, 1.0));
        }
    }

    // Background & shadow
    if let Some(bg_hex) = tm
        .get("background_color")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        && let Some(bg_rgb) = parse_hex_rgb(bg_hex)
    {
        let bg_alpha = tm
            .get("background_alpha")
            .and_then(Value::as_f64)
            .unwrap_or(1.0);
        if bg_alpha > 0.01 {
            style.background_enabled = true;
            style.background_rgb = Some(bg_rgb);
        }
    }
    style.shadow_enabled = tm
        .get("has_shadow")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    style.vertical_text = tm.get("typesetting").and_then(Value::as_i64).unwrap_or(0) == 1;

    (text, style)
}

fn parse_hex_rgb(raw: &str) -> Option<[u8; 3]> {
    let hex = raw.trim().trim_start_matches('#');
    if hex.is_ascii() && hex.len() == 6 {
        let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
        let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
        let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
        Some([r, g, b])
    } else {
        None
    }
}

fn parse_time_marks(draft: &Value, fps: Rational) -> Vec<Marker> {
    let mut out = Vec::new();
    let Some(items) = draft
        .pointer("/time_marks/mark_items")
        .and_then(Value::as_array)
    else {
        return out;
    };
    for item in items {
        let Some((start_us, dur_us)) = read_timerange(item.get("time_range")) else {
            continue;
        };
        let frame = us_to_frames(start_us, fps);
        let duration_frames = us_to_frames(dur_us.max(0), fps);
        let name = item
            .get("title")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("Marker")
            .to_string();
        let raw_color = item.get("color").and_then(Value::as_str).unwrap_or("");
        let color = map_capcut_marker_color(raw_color);
        out.push(Marker {
            frame,
            duration_frames,
            name,
            comment: String::new(),
            color,
            scope: MarkerScope::Sequence,
            ..Default::default()
        });
    }
    out
}

fn map_capcut_marker_color(raw: &str) -> String {
    let Some([r, g, b]) = parse_hex_rgb(raw) else {
        return if raw.trim().is_empty() {
            "Cyan".to_string()
        } else {
            raw.trim().to_string()
        };
    };
    // Map RGB to nearest standard NLE marker color name.
    let palette: &[(&str, [u8; 3])] = &[
        ("Cyan", [0, 193, 205]),
        ("Blue", [59, 130, 246]),
        ("Green", [34, 197, 94]),
        ("Yellow", [234, 179, 8]),
        ("Orange", [249, 115, 22]),
        ("Red", [239, 68, 68]),
        ("Pink", [236, 72, 153]),
        ("Purple", [168, 85, 247]),
    ];
    palette
        .iter()
        .min_by_key(|(_, [pr, pg, pb])| {
            let dr = r as i32 - *pr as i32;
            let dg = g as i32 - *pg as i32;
            let db = b as i32 - *pb as i32;
            dr * dr + dg * dg + db * db
        })
        .map(|(name, _)| (*name).to_string())
        .unwrap_or_else(|| "Cyan".to_string())
}

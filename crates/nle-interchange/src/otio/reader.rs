use crate::fcpxml::time::file_url_to_path;
use nle_core::{
    AlphaMode, BlendMode, Clip, ClipSourceKind, ColorConfig, DataLevels, EffectCategory,
    EffectInstance, EffectParameter, Marker, MarkerScope, MediaAsset, MediaKind, MotionTransform,
    NleError, NleFormat, NleResult, Project, ProjectReader, Rational, RetimeInterpolation,
    Sequence, SequenceKind, SolidColorData, TextAlignment, TextStyle, TitleData, TitleKind, Track,
    TrackKind, Transition, frames_to_timecode,
};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Component, Path, PathBuf};
use uuid::Uuid;

pub struct OtioReader;

impl ProjectReader for OtioReader {
    fn format(&self) -> NleFormat {
        NleFormat::OpenTimelineIo
    }

    fn read_file(&self, path: &Path) -> NleResult<Project> {
        read_otio_file(path)
    }
}

/// Read an OpenTimelineIO file (`.otio`), bundle directory (`.otiod`), or zip archive (`.otioz`)
/// into the canonical `Project` IR.
pub fn read_otio_file(path: &Path) -> NleResult<Project> {
    let default_name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("OpenTimelineIO Project")
        .to_string();

    if fs::symlink_metadata(path).is_ok() && !nle_core::local_media_probe_allowed(path) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            format!(
                ".otio path '{}' is outside allowed root directories",
                path.display()
            ),
        )
        .into());
    }

    if path.is_dir() {
        let content_path = resolve_otiod_content(path)?;
        let json_str = crate::read_file_string_bounded(&content_path, ".otiod content.otio")?;
        let mut project = parse_otio_str_with_base(&json_str, &default_name, Some(path))?;
        project.source_path = Some(path.to_string_lossy().into_owned());
        return Ok(project);
    }

    let is_otioz = path
        .extension()
        .and_then(|s| s.to_str())
        .map(|e| e.eq_ignore_ascii_case("otioz"))
        .unwrap_or(false);

    if is_otioz {
        let bundle = read_otioz_bundle(path)?;
        let effective_base = pick_otioz_media_base(path, &bundle.embedded_entries);
        let mut project =
            parse_otio_str_with_base(&bundle.content_json, &default_name, effective_base.as_deref())?;
        project.source_path = Some(path.to_string_lossy().into_owned());
        if let Some(ver) = bundle.bundle_version {
            project
                .metadata
                .insert("otioz_bundle_version".into(), ver);
        }
        if !bundle.embedded_entries.is_empty() {
            let mut matched = 0usize;
            for asset in &mut project.media_assets {
                if let Some(entry_name) =
                    match_embedded_otioz_entry(&asset.path, effective_base.as_deref(), &bundle.embedded_entries)
                {
                    asset
                        .metadata
                        .insert("otioz_archive_entry".into(), entry_name.to_string());
                    matched += 1;
                }
            }
            if matched > 0 {
                project.metadata.insert(
                    "otioz_embedded_media_count".into(),
                    matched.to_string(),
                );
            }
        }
        return Ok(project);
    }

    let json_str = crate::read_file_string_bounded(path, ".otio file")?;
    let mut project = parse_otio_str_with_base(&json_str, &default_name, path.parent())?;
    project.source_path = Some(path.to_string_lossy().into_owned());
    Ok(project)
}

/// Parse an OpenTimelineIO JSON string (`Timeline.1`, `SerializableCollection.1`, or `Stack.1`)
/// into the canonical `Project` IR.
pub fn parse_otio_str(json_str: &str, default_name: &str) -> NleResult<Project> {
    parse_otio_str_with_base(json_str, default_name, None)
}

fn resolve_otiod_content(bundle_dir: &Path) -> NleResult<PathBuf> {
    let content = bundle_dir.join("content.otio");
    if content.is_file() {
        return Ok(content);
    }
    if let Ok(entries) = fs::read_dir(bundle_dir) {
        let mut candidates: Vec<PathBuf> = entries
            .filter_map(|e| e.ok().map(|de| de.path()))
            .filter(|p| {
                p.is_file()
                    && p.extension()
                        .and_then(|e| e.to_str())
                        .map(|e| e.eq_ignore_ascii_case("otio"))
                        .unwrap_or(false)
            })
            .collect();
        candidates.sort();
        if let Some(first) = candidates.into_iter().next() {
            return Ok(first);
        }
    }
    Err(NleError::InvalidFormat(format!(
        "No content.otio found inside OTIO bundle '{}'",
        bundle_dir.display()
    )))
}

struct OtiozBundle {
    content_json: String,
    bundle_version: Option<String>,
    /// Map of normalized relative path (relative to `content.otio`'s directory inside the zip,
    /// e.g. `"media/clip.mxf"`) -> raw zip entry name.
    embedded_entries: HashMap<String, String>,
}

fn normalize_zip_rel_path(raw: &str) -> String {
    raw.replace('\\', "/").trim_start_matches("./").to_string()
}

fn is_apple_double_zip_entry(norm: &str) -> bool {
    norm.starts_with("__MACOSX/")
        || norm
            .rsplit('/')
            .next()
            .is_some_and(|fname| fname.starts_with("._"))
}

fn is_safe_zip_rel_path(rel: &str) -> bool {
    if rel.is_empty() || rel.starts_with('/') || rel.starts_with("__MACOSX/") {
        return false;
    }
    let p = Path::new(rel);
    if p.is_absolute() {
        return false;
    }
    !p.components().any(|c| {
        matches!(
            c,
            std::path::Component::ParentDir
                | std::path::Component::RootDir
                | std::path::Component::Prefix(_)
        )
    })
}

fn read_otioz_bundle(path: &Path) -> NleResult<OtiozBundle> {
    if !nle_core::local_media_probe_allowed(path) {
        return Err(NleError::Io(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            format!("Path '{}' is outside allowed root directories", path.display()),
        )));
    }
    let file = fs::File::open(path)?;
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|e| NleError::Archive(format!("Invalid .otioz archive: {e}")))?;

    let mut target_idx: Option<usize> = None;
    let mut target_name = String::new();
    let mut version_idx: Option<usize> = None;
    let mut all_file_entries: Vec<String> = Vec::new();

    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|e| NleError::Archive(format!("Failed reading .otioz entry: {e}")))?;
        let name = entry.name().to_string();
        if entry.is_dir() {
            continue;
        }
        let norm = normalize_zip_rel_path(&name);
        if is_apple_double_zip_entry(&norm) {
            continue;
        }
        let is_root_content = norm == "content.otio";
        let is_nested_content = norm.ends_with("/content.otio");
        if is_root_content
            || (is_nested_content && target_name != "content.otio")
            || (target_idx.is_none() && norm.to_ascii_lowercase().ends_with(".otio"))
        {
            target_idx = Some(i);
            target_name = norm.clone();
        }
        if norm == "version.txt" || (norm.ends_with("/version.txt") && version_idx.is_none()) {
            version_idx = Some(i);
        }
        all_file_entries.push(name);
    }

    let idx = target_idx.ok_or_else(|| {
        NleError::InvalidFormat(format!("No content.otio found inside '{}'", path.display()))
    })?;

    let prefix = match target_name.rfind('/') {
        Some(pos) => &target_name[..=pos],
        None => "",
    };

    let mut embedded_entries = HashMap::new();
    for raw_name in all_file_entries {
        let norm = normalize_zip_rel_path(&raw_name);
        if norm == target_name || norm == format!("{prefix}version.txt") {
            continue;
        }
        let rel = norm.strip_prefix(prefix).unwrap_or(&norm);
        if is_safe_zip_rel_path(rel) {
            embedded_entries.insert(rel.to_string(), raw_name);
        }
    }

    const MAX_OTIO_JSON_BYTES: usize = 128 * 1024 * 1024;
    const MAX_OTIO_VERSION_BYTES: usize = 64 * 1024;

    let content_json = {
        let mut entry = archive
            .by_index(idx)
            .map_err(|e| NleError::Archive(format!("Failed opening content.otio: {e}")))?;
        nle_core::read_to_string_bounded(&mut entry, MAX_OTIO_JSON_BYTES, ".otioz content.otio")?
    };

    let bundle_version = if let Some(v_idx) = version_idx {
        if let Ok(mut ve) = archive.by_index(v_idx)
            && let Ok(v_str) = nle_core::read_to_string_bounded(
                &mut ve,
                MAX_OTIO_VERSION_BYTES,
                ".otioz version.txt",
            )
        {
            let trimmed = v_str.trim().to_string();
            (!trimmed.is_empty()).then_some(trimmed)
        } else {
            None
        }
    } else {
        None
    };

    Ok(OtiozBundle {
        content_json,
        bundle_version,
        embedded_entries,
    })
}

fn list_otioz_embedded_entries(
    archive: &mut zip::ZipArchive<fs::File>,
    path: &Path,
) -> NleResult<HashMap<String, String>> {
    let mut target_name = String::new();
    let mut has_target = false;
    let mut all_file_entries: Vec<String> = Vec::new();

    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|e| NleError::Archive(format!("Failed reading .otioz entry: {e}")))?;
        let name = entry.name().to_string();
        if entry.is_dir() {
            continue;
        }
        let norm = normalize_zip_rel_path(&name);
        if is_apple_double_zip_entry(&norm) {
            continue;
        }
        let is_root_content = norm == "content.otio";
        let is_nested_content = norm.ends_with("/content.otio");
        if is_root_content
            || (is_nested_content && target_name != "content.otio")
            || (!has_target && norm.to_ascii_lowercase().ends_with(".otio"))
        {
            has_target = true;
            target_name = norm.clone();
        }
        all_file_entries.push(name);
    }

    if !has_target {
        return Err(NleError::InvalidFormat(format!(
            "No content.otio found inside '{}'",
            path.display()
        )));
    }

    let prefix = match target_name.rfind('/') {
        Some(pos) => &target_name[..=pos],
        None => "",
    };

    let mut embedded_entries = HashMap::new();
    for raw_name in all_file_entries {
        let norm = normalize_zip_rel_path(&raw_name);
        if norm == target_name || norm == format!("{prefix}version.txt") {
            continue;
        }
        let rel = norm.strip_prefix(prefix).unwrap_or(&norm);
        if is_safe_zip_rel_path(rel) {
            embedded_entries.insert(rel.to_string(), raw_name);
        }
    }
    Ok(embedded_entries)
}

fn pick_otioz_media_base(
    otioz_path: &Path,
    embedded_entries: &HashMap<String, String>,
) -> Option<PathBuf> {
    let parent = otioz_path.parent()?;
    if embedded_entries.is_empty() {
        return Some(parent.to_path_buf());
    }
    let stem = otioz_path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
    let candidates = [
        parent.join(format!("{stem}.otiod")),
        parent.join(stem),
        parent.to_path_buf(),
    ];
    for dir in &candidates {
        if nle_core::local_media_probe_allowed(dir)
            && dir.is_dir()
            && embedded_entries.keys().any(|rel| {
                if !is_safe_zip_rel_path(rel) {
                    return false;
                }
                let candidate = dir.join(rel);
                nle_core::local_media_probe_allowed(&candidate) && candidate.is_file()
            })
        {
            return Some(dir.clone());
        }
    }
    Some(parent.to_path_buf())
}

fn match_embedded_otioz_entry<'a>(
    asset_path: &str,
    base_dir: Option<&Path>,
    embedded_entries: &'a HashMap<String, String>,
) -> Option<&'a str> {
    if asset_path.is_empty() || embedded_entries.is_empty() {
        return None;
    }
    let rel_str = if let Some(base) = base_dir
        && let Ok(stripped) = Path::new(asset_path).strip_prefix(base)
    {
        normalize_zip_rel_path(&stripped.to_string_lossy())
    } else {
        normalize_zip_rel_path(asset_path)
    };
    embedded_entries.get(&rel_str).map(String::as_str)
}

/// Extract embedded media files from an OpenTimelineIO `.otioz` zip bundle into `dest_dir`,
/// preserving their relative paths (e.g. `media/clip.mxf`). Returns a map from zip entry name
/// (as stored in `MediaAsset.metadata["otioz_archive_entry"]`) to the extracted file path.
pub fn extract_otioz_media(
    otioz_path: &Path,
    dest_dir: &Path,
) -> NleResult<HashMap<String, PathBuf>> {
    const MAX_OTIOZ_ENTRY_BYTES: u64 = 4 * 1024 * 1024 * 1024; // 4 GiB per media file
    const MAX_OTIOZ_TOTAL_BYTES: u64 = 16 * 1024 * 1024 * 1024; // 16 GiB total

    if !nle_core::local_media_probe_allowed(otioz_path) {
        return Err(NleError::Io(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            format!(
                "Path '{}' is outside allowed root directories",
                otioz_path.display()
            ),
        )));
    }
    let file = fs::File::open(otioz_path)?;
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|e| NleError::Archive(format!("Invalid .otioz archive: {e}")))?;
    let embedded_entries = list_otioz_embedded_entries(&mut archive, otioz_path)?;
    if embedded_entries.is_empty() {
        return Ok(HashMap::new());
    }
    fs::create_dir_all(dest_dir)?;
    let canon_dest = fs::canonicalize(dest_dir)?;

    let mut extracted = HashMap::new();
    let mut total_extracted = 0u64;
    for (rel_path, raw_entry_name) in &embedded_entries {
        let rel = Path::new(rel_path);
        // Guard against zip-slip path traversal
        if rel.is_absolute()
            || rel.components().any(|c| {
                matches!(
                    c,
                    Component::ParentDir | Component::RootDir | Component::Prefix(_)
                )
            })
        {
            return Err(NleError::InvalidFormat(format!(
                "Unsafe embedded path '{rel_path}' in .otioz bundle"
            )));
        }
        // Walk parent directory components one by one, refusing to traverse or create
        // directories through any pre-existing symlink inside `canon_dest`.
        let mut cur_dir = canon_dest.clone();
        if let Some(rel_parent) = rel.parent() {
            for comp in rel_parent.components() {
                let Component::Normal(seg) = comp else {
                    continue;
                };
                cur_dir.push(seg);
                match fs::symlink_metadata(&cur_dir) {
                    Ok(meta) => {
                        if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
                            return Err(NleError::InvalidFormat(format!(
                                "Symlink or non-directory component detected while extracting '{rel_path}'"
                            )));
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                        fs::create_dir(&cur_dir)?;
                    }
                    Err(e) => return Err(e.into()),
                }
            }
            let canon_parent = fs::canonicalize(&cur_dir)?;
            if !canon_parent.starts_with(&canon_dest) {
                return Err(NleError::InvalidFormat(format!(
                    "Symlink escape detected while extracting '{rel_path}'"
                )));
            }
        }
        let target = canon_dest.join(rel);
        if let Ok(meta) = fs::symlink_metadata(&target)
            && meta.file_type().is_symlink()
        {
            return Err(NleError::InvalidFormat(format!(
                "Refusing to overwrite symlink target '{}'",
                target.display()
            )));
        }
        let remaining = MAX_OTIOZ_TOTAL_BYTES.saturating_sub(total_extracted);
        let limit = remaining.min(MAX_OTIOZ_ENTRY_BYTES);
        let mut entry = archive.by_name(raw_entry_name).map_err(|e| {
            NleError::Archive(format!(
                "Failed reading embedded .otioz entry '{raw_entry_name}': {e}"
            ))
        })?;
        let mut out_file = fs::File::create(&target)?;
        let written = nle_core::copy_bounded(&mut entry, &mut out_file, limit, raw_entry_name)?;
        total_extracted = total_extracted.saturating_add(written);
        extracted.insert(raw_entry_name.clone(), target);
    }

    Ok(extracted)
}

fn parse_otio_str_with_base(
    json_str: &str,
    default_name: &str,
    base_dir: Option<&Path>,
) -> NleResult<Project> {
    let root: Value = serde_json::from_str(json_str)?;
    let schema = schema_base(&root).ok_or_else(|| {
        NleError::InvalidFormat("Missing OTIO_SCHEMA field in OpenTimelineIO JSON".into())
    })?;

    let mut ctx = OtioParseCtx::new(base_dir);
    let mut project_name = default_name.to_string();
    let mut sequences: Vec<Sequence> = Vec::new();

    match schema {
        "Timeline" => {
            if let Some(pname) = root
                .pointer("/metadata/aagedal_nle_converter/project_name")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
            {
                project_name = pname.to_string();
            } else if let Some(tname) = root
                .get("name")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                && (project_name.is_empty() || project_name == "content")
            {
                project_name = tname.to_string();
            }
            let seq = ctx.parse_timeline(&root, SequenceKind::Timeline, &project_name);
            sequences.push(seq);
        }
        "SerializableCollection" => {
            if let Some(cname) = root
                .get("name")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
            {
                project_name = cname.to_string();
            }
            if let Some(children) = root.get("children").and_then(Value::as_array) {
                for (idx, child) in children.iter().enumerate() {
                    let fallback = format!("Timeline_{}", idx + 1);
                    match schema_base(child) {
                        Some("Timeline") => {
                            let seq = ctx.parse_timeline(child, SequenceKind::Timeline, &fallback);
                            sequences.push(seq);
                        }
                        Some("Stack") => {
                            let seq = ctx.parse_stack_as_sequence(
                                child,
                                SequenceKind::Timeline,
                                &fallback,
                                infer_fps_from_node(child).unwrap_or(Rational::FPS_25),
                                1920,
                                1080,
                            );
                            sequences.push(seq);
                        }
                        _ => {}
                    }
                }
            }
        }
        "Stack" => {
            let seq = ctx.parse_stack_as_sequence(
                &root,
                SequenceKind::Timeline,
                &project_name,
                infer_fps_from_node(&root).unwrap_or(Rational::FPS_25),
                1920,
                1080,
            );
            sequences.push(seq);
        }
        other => {
            return Err(NleError::InvalidFormat(format!(
                "Unsupported OpenTimelineIO root schema '{other}'. Expected Timeline, SerializableCollection, or Stack."
            )));
        }
    }

    // Append any nested compound sequences discovered inside tracks
    sequences.extend(ctx.extra_sequences);

    let mut metadata = BTreeMap::new();
    if let Some(raw_schema) = root.get("OTIO_SCHEMA").and_then(Value::as_str) {
        metadata.insert("otio_schema".into(), raw_schema.to_string());
    }

    Ok(Project {
        name: project_name,
        source_format: NleFormat::OpenTimelineIo,
        source_path: None,
        color_config: ColorConfig::default(),
        scale_to_frame_size: true,
        bins: Vec::new(),
        media_assets: ctx.media_assets,
        sequences,
        metadata,
        custom_metadata_schema: BTreeMap::new(),
        custom_metadata_types: BTreeMap::new(),
    })
}

// ── Internal Parsing Context ────────────────────────────────────────────

struct OtioParseCtx<'a> {
    base_dir: Option<&'a Path>,
    media_assets: Vec<MediaAsset>,
    asset_index_by_key: HashMap<(String, MediaKind), usize>,
    extra_sequences: Vec<Sequence>,
    next_clip_id: usize,
}

impl<'a> OtioParseCtx<'a> {
    fn new(base_dir: Option<&'a Path>) -> Self {
        Self {
            base_dir,
            media_assets: Vec::new(),
            asset_index_by_key: HashMap::new(),
            extra_sequences: Vec::new(),
            next_clip_id: 1,
        }
    }

    fn alloc_clip_id(&mut self) -> String {
        let id = format!("otio-clip-{}", self.next_clip_id);
        self.next_clip_id += 1;
        id
    }

    fn parse_timeline(
        &mut self,
        node: &Value,
        kind: SequenceKind,
        fallback_name: &str,
    ) -> Sequence {
        let name = node
            .get("name")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(fallback_name)
            .to_string();

        let global_start = node.get("global_start_time").and_then(OtioTime::from_json);
        let seq_fps = global_start
            .filter(|t| t.rate > 0.0)
            .map(|t| Rational::from_fps_approx(t.rate))
            .or_else(|| {
                node.pointer("/metadata/Resolve_OTIO/TimelineFrameRate")
                    .and_then(|v| {
                        v.as_f64()
                            .or_else(|| v.as_str().and_then(|s| s.parse::<f64>().ok()))
                    })
                    .filter(|&r| r > 0.0)
                    .map(Rational::from_fps_approx)
            })
            .or_else(|| infer_fps_from_node(node))
            .unwrap_or(Rational::FPS_25);

        let start_tc_frame = global_start
            .map(|t| t.to_frames(seq_fps).max(0))
            .unwrap_or(0);

        let (width, height) = infer_resolution_from_timeline(node);

        let mut seq = if let Some(tracks_stack) = node.get("tracks") {
            self.parse_stack_as_sequence(tracks_stack, kind, &name, seq_fps, width, height)
        } else {
            Sequence {
                id: Uuid::new_v4().to_string(),
                name: name.clone(),
                kind,
                width,
                height,
                frame_rate: seq_fps,
                duration_frames: 0,
                start_tc_frame,
                mark_in: None,
                mark_out: None,
                video_tracks: Vec::new(),
                audio_tracks: Vec::new(),
                subtitle_tracks: Vec::new(),
                audio_buses: Vec::new(),
                markers: Vec::new(),
                metadata: BTreeMap::new(),
            }
        };

        seq.name = name;
        seq.start_tc_frame = start_tc_frame;
        // Also collect markers placed directly on Timeline (if any)
        if let Some(mk_arr) = node.get("markers").and_then(Value::as_array) {
            for m in mk_arr {
                if let Some(parsed) = parse_marker(m, seq_fps, MarkerScope::Sequence, 0) {
                    seq.markers.push(parsed);
                }
            }
        }
        seq.duration_frames = seq.computed_duration_frames();
        seq
    }

    fn parse_stack_as_sequence(
        &mut self,
        stack: &Value,
        kind: SequenceKind,
        fallback_name: &str,
        seq_fps: Rational,
        width: u32,
        height: u32,
    ) -> Sequence {
        let name = stack
            .get("name")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty() && !s.eq_ignore_ascii_case("tracks"))
            .unwrap_or(fallback_name)
            .to_string();

        let mut video_tracks = Vec::new();
        let mut audio_tracks = Vec::new();
        let mut max_track_end: i64 = 0;

        if let Some(children) = stack.get("children").and_then(Value::as_array) {
            for child in children {
                if schema_base(child) == Some("Track") {
                    let is_audio = child
                        .get("kind")
                        .and_then(Value::as_str)
                        .map(|k| k.eq_ignore_ascii_case("audio"))
                        .unwrap_or(false);
                    let track_kind = if is_audio {
                        TrackKind::Audio
                    } else {
                        TrackKind::Video
                    };
                    let idx = if is_audio {
                        audio_tracks.len() + 1
                    } else {
                        video_tracks.len() + 1
                    };
                    let (track, end_cursor) =
                        self.parse_track(child, track_kind, idx, seq_fps, width, height);
                    max_track_end = max_track_end.max(end_cursor);
                    if is_audio {
                        audio_tracks.push(track);
                    } else {
                        video_tracks.push(track);
                    }
                }
            }
        }

        let mut markers = Vec::new();
        if let Some(mk_arr) = stack.get("markers").and_then(Value::as_array) {
            for m in mk_arr {
                if let Some(parsed) = parse_marker(m, seq_fps, MarkerScope::Sequence, 0) {
                    markers.push(parsed);
                }
            }
        }

        let mut seq = Sequence {
            id: Uuid::new_v4().to_string(),
            name,
            kind,
            width,
            height,
            frame_rate: seq_fps,
            duration_frames: max_track_end,
            start_tc_frame: 0,
            mark_in: None,
            mark_out: None,
            video_tracks,
            audio_tracks,
            subtitle_tracks: Vec::new(),
            audio_buses: Vec::new(),
            markers,
            metadata: BTreeMap::new(),
        };
        seq.duration_frames = seq.computed_duration_frames();
        seq
    }

    fn parse_track(
        &mut self,
        node: &Value,
        kind: TrackKind,
        index: usize,
        seq_fps: Rational,
        seq_w: u32,
        seq_h: u32,
    ) -> (Track, i64) {
        let default_name = match kind {
            TrackKind::Video => format!("V{index}"),
            TrackKind::Audio => format!("A{index}"),
        };
        let name = node
            .get("name")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&default_name)
            .to_string();
        let enabled = node.get("enabled").and_then(Value::as_bool).unwrap_or(true);
        let locked = node
            .pointer("/metadata/Resolve_OTIO/Locked")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let solo = node
            .pointer("/metadata/Resolve_OTIO/SoloOn")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let audio_channels = if kind == TrackKind::Audio {
            node.pointer("/metadata/aagedal_nle_converter/audio_channels")
                .and_then(Value::as_u64)
                .map(|c| c as u32)
                .or_else(|| {
                    node.pointer("/metadata/Resolve_OTIO/Audio Type")
                        .and_then(Value::as_str)
                        .and_then(|s| match s.trim().to_ascii_lowercase().as_str() {
                            "mono" => Some(1),
                            "stereo" => Some(2),
                            "5.1" | "5.1 film" => Some(6),
                            "7.1" | "7.1 film" => Some(8),
                            _ => None,
                        })
                })
                .unwrap_or(2)
        } else {
            0
        };

        let mut clips = Vec::new();
        let mut transitions = Vec::new();
        let mut cursor: i64 = 0;

        if let Some(children) = node.get("children").and_then(Value::as_array) {
            for child in children {
                match schema_base(child) {
                    Some("Gap") => {
                        let dur = child
                            .pointer("/source_range/duration")
                            .and_then(OtioTime::from_json)
                            .map(|t| t.to_frames(seq_fps).max(0))
                            .unwrap_or(0);
                        cursor = cursor.saturating_add(dur);
                    }
                    Some("Transition") => {
                        let in_frames = child
                            .get("in_offset")
                            .and_then(OtioTime::from_json)
                            .map(|t| t.to_frames(seq_fps).max(0))
                            .unwrap_or(0);
                        let out_frames = child
                            .get("out_offset")
                            .and_then(OtioTime::from_json)
                            .map(|t| t.to_frames(seq_fps).max(0))
                            .unwrap_or(0);
                        let total = in_frames.saturating_add(out_frames);
                        if total > 0 {
                            let start_frame = cursor.saturating_sub(in_frames).max(0);
                            let end_frame = cursor
                                .saturating_add(out_frames)
                                .max(start_frame.saturating_add(1));
                            let alignment = if in_frames == 0 && out_frames > 0 {
                                "start"
                            } else if out_frames == 0 && in_frames > 0 {
                                "end"
                            } else {
                                "center"
                            };
                            let tr_type = child
                                .get("transition_type")
                                .and_then(Value::as_str)
                                .unwrap_or("SMPTE_Dissolve");
                            let resolve_tr_type = child
                                .pointer("/metadata/Resolve_OTIO/Transition Type")
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .filter(|s| !s.is_empty());
                            let raw_name = child
                                .get("name")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .trim();
                            let eff_raw_name = if !raw_name.is_empty() {
                                raw_name
                            } else {
                                resolve_tr_type.unwrap_or("")
                            };
                            let eff_tr_type = if tr_type.eq_ignore_ascii_case("Custom_Transition") {
                                resolve_tr_type.unwrap_or(tr_type)
                            } else {
                                tr_type
                            };
                            let (tr_name, effect_id) =
                                map_otio_transition(eff_raw_name, eff_tr_type, kind);
                            transitions.push(Transition {
                                name: tr_name,
                                effect_id,
                                start_frame,
                                end_frame,
                                alignment: alignment.to_string(),
                                ..Default::default()
                            });
                        }
                    }
                    Some("Clip") => {
                        if let Some((clip, dur_frames)) =
                            self.parse_clip(child, kind, cursor, seq_fps, seq_w, seq_h)
                        {
                            clips.push(clip);
                            cursor = cursor.saturating_add(dur_frames);
                        }
                    }
                    Some("Stack") | Some("Timeline") => {
                        let nested_fallback =
                            format!("Compound_{}", self.extra_sequences.len() + 1);
                        let nested_seq = if schema_base(child) == Some("Timeline") {
                            self.parse_timeline(child, SequenceKind::CompoundClip, &nested_fallback)
                        } else {
                            self.parse_stack_as_sequence(
                                child,
                                SequenceKind::CompoundClip,
                                &nested_fallback,
                                seq_fps,
                                seq_w,
                                seq_h,
                            )
                        };
                        let src_start = child
                            .pointer("/source_range/start_time")
                            .and_then(OtioTime::from_json)
                            .map(|t| t.to_frames(seq_fps).max(0))
                            .unwrap_or(0);
                        let dur_frames = child
                            .pointer("/source_range/duration")
                            .and_then(OtioTime::from_json)
                            .map(|t| t.to_frames(seq_fps).max(1))
                            .unwrap_or_else(|| nested_seq.computed_duration_frames().max(1));
                        let nested_id = nested_seq.id.clone();
                        let nested_name = nested_seq.name.clone();
                        self.extra_sequences.push(nested_seq);

                        let clip = Clip {
                            id: self.alloc_clip_id(),
                            name: nested_name,
                            media_id: nested_id,
                            media_path: String::new(),
                            media_kind: if kind == TrackKind::Audio {
                                MediaKind::Audio
                            } else {
                                MediaKind::Video
                            },
                            source_kind: ClipSourceKind::CompoundClip,
                            solid_color: None,
                            active_angle: None,
                            start_frame: cursor,
                            end_frame: cursor.saturating_add(dur_frames),
                            source_in_frame: src_start,
                            source_out_frame: src_start.saturating_add(dur_frames),
                            start_ticks: None,
                            end_ticks: None,
                            source_in_ticks: None,
                            source_out_ticks: None,
                            source_fps: seq_fps,
                            source_width: if kind == TrackKind::Video { seq_w } else { 0 },
                            source_height: if kind == TrackKind::Video { seq_h } else { 0 },
                            speed_percent: 100.0,
                            reversed: false,
                            speed_keyframes: Vec::new(),
                            retime_interpolation: RetimeInterpolation::Default,
                            maintain_audio_pitch: None,
                            enabled: child
                                .get("enabled")
                                .and_then(Value::as_bool)
                                .unwrap_or(true),
                            audio_channel: if kind == TrackKind::Audio { 1 } else { 0 },
                            audio_source_channels: Vec::new(),
                            link_group_id: None,
                            label_name: None,
                            label_preset_index: None,
                            motion: MotionTransform::default(),
                            opacity: 100.0,
                            opacity_keyframes: Vec::new(),
                            blend_mode: BlendMode::Normal,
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
                            title_data: None,
                        };
                        clips.push(clip);
                        cursor = cursor.saturating_add(dur_frames);
                    }
                    _ => {}
                }
            }
        }

        let mut track_markers = Vec::new();
        if let Some(mk_arr) = node.get("markers").and_then(Value::as_array) {
            for m in mk_arr {
                if let Some(parsed) = parse_marker(m, seq_fps, MarkerScope::Track, 0) {
                    track_markers.push(parsed);
                }
            }
        }

        (
            Track {
                index,
                kind,
                name,
                enabled,
                locked,
                muted: false,
                solo,
                audio_channels,
                output_bus_id: None,
                extra_output_bus_ids: Vec::new(),
                send_bus_ids: Vec::new(),
                volume_db: 0.0,
                pan: 0.0,
                clips,
                transitions,
                markers: track_markers,
            },
            cursor,
        )
    }

    fn parse_clip(
        &mut self,
        node: &Value,
        track_kind: TrackKind,
        cursor: i64,
        seq_fps: Rational,
        seq_w: u32,
        seq_h: u32,
    ) -> Option<(Clip, i64)> {
        let media_ref = active_media_reference(node);
        let ref_info =
            parse_media_reference(media_ref, track_kind, self.base_dir, seq_fps, seq_w, seq_h);

        let name = node
            .get("name")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(ToString::to_string)
            .or_else(|| (!ref_info.name.is_empty()).then(|| ref_info.name.clone()))
            .or_else(|| {
                Path::new(&ref_info.path)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .map(ToString::to_string)
            })
            .unwrap_or_else(|| "Clip".to_string());

        let src_start_otio = node
            .pointer("/source_range/start_time")
            .and_then(OtioTime::from_json);
        let src_dur_otio = node
            .pointer("/source_range/duration")
            .and_then(OtioTime::from_json);

        let tl_dur_frames = src_dur_otio
            .map(|t| t.to_frames(seq_fps))
            .or_else(|| {
                ref_info
                    .avail_dur_frames
                    .filter(|&d| d > 0)
                    .map(|d| convert_frames(d, ref_info.source_fps, seq_fps))
            })
            .unwrap_or(0);
        if tl_dur_frames <= 0 {
            return None;
        }

        let source_fps = if ref_info.has_explicit_fps {
            ref_info.source_fps
        } else if let Some(st) = src_start_otio.filter(|t| (1.0..=240.0).contains(&t.rate)) {
            Rational::from_fps_approx(st.rate)
        } else {
            seq_fps
        };

        let asset_tc = ref_info.source_tc_frame;
        let raw_src_start = src_start_otio
            .map(|t| t.to_frames(source_fps))
            .unwrap_or(asset_tc);
        let source_in_frame = if ref_info.has_available_range && raw_src_start >= asset_tc {
            (raw_src_start - asset_tc).max(0)
        } else {
            raw_src_start.max(0)
        };

        // Parse clip metadata first so Resolve_OTIO effects can populate or supplement transform/opacity/fades
        let mut clip_meta = parse_clip_metadata(node);

        // Parse effects: FreezeFrame, LinearTimeWarp, Resolve_OTIO inspector effects, and custom Effects
        let mut speed_percent = 100.0f64;
        let mut reversed = false;
        let mut is_freeze = false;
        let mut has_resolve_adj_effect = false;
        let mut effects = Vec::new();

        if let Some(eff_arr) = node.get("effects").and_then(Value::as_array) {
            for (ei, eff) in eff_arr.iter().enumerate() {
                match schema_base(eff) {
                    Some("FreezeFrame") => {
                        is_freeze = true;
                        speed_percent = 0.0;
                    }
                    Some("LinearTimeWarp") => {
                        if let Some(scalar) = eff.get("time_scalar").and_then(Value::as_f64) {
                            if scalar.abs() < 1e-4 {
                                is_freeze = true;
                                speed_percent = 0.0;
                            } else {
                                reversed = scalar < 0.0;
                                speed_percent = scalar.abs() * 100.0;
                            }
                        }
                    }
                    Some("TimeEffect") => {}
                    Some(_) => {
                        if let Some(r_meta) = eff.pointer("/metadata/Resolve_OTIO")
                            && apply_resolve_otio_effect(
                                r_meta,
                                ei,
                                track_kind,
                                &mut clip_meta,
                                &mut has_resolve_adj_effect,
                                &mut effects,
                            )
                        {
                            continue;
                        }
                        let eff_name = eff
                            .get("effect_name")
                            .and_then(Value::as_str)
                            .filter(|s| !s.trim().is_empty())
                            .or_else(|| eff.get("name").and_then(Value::as_str))
                            .unwrap_or("OTIO Effect");
                        let display_name = eff
                            .get("name")
                            .and_then(Value::as_str)
                            .filter(|s| !s.trim().is_empty())
                            .unwrap_or(eff_name);
                        let mut params = Vec::new();
                        if let Some(meta_obj) = eff.get("metadata").and_then(Value::as_object) {
                            for (k, v) in meta_obj {
                                let val_str = match v {
                                    Value::String(s) => s.clone(),
                                    Value::Number(n) => n.to_string(),
                                    Value::Bool(b) => b.to_string(),
                                    _ => continue,
                                };
                                params.push(EffectParameter {
                                    id: k.clone(),
                                    name: k.clone(),
                                    value: val_str,
                                    is_animated: false,
                                });
                            }
                        }
                        effects.push(EffectInstance {
                            id: format!("otio-fx-{}", ei + 1),
                            match_name: eff_name.to_string(),
                            display_name: display_name.to_string(),
                            category: guess_effect_category(eff_name, display_name, track_kind),
                            media_kind: track_kind,
                            enabled: true,
                            is_intrinsic: false,
                            is_animated: false,
                            parameters: params,
                            masks: Vec::new(),
                        });
                    }
                    None => {}
                }
            }
        }

        let tl_dur_in_src = convert_frames(tl_dur_frames, seq_fps, source_fps).max(1);
        let source_out_frame = if is_freeze {
            source_in_frame
        } else {
            let consumed = ((tl_dur_in_src as f64) * (speed_percent / 100.0))
                .round()
                .max(1.0) as i64;
            source_in_frame.saturating_add(consumed)
        };

        // Detect synthetic Resolve OTIO clips (Rich Basic Title, Text+ Fusion Title, Adjustment Clip)
        let ref_schema = media_ref.and_then(schema_base);
        let mut source_kind = ClipSourceKind::Media;
        let mut title_data: Option<TitleData> = None;
        let mut solid_color: Option<SolidColorData> = None;
        let mut clip_name = name;

        if track_kind == TrackKind::Video {
            if ref_schema == Some("GeneratorReference")
                && let Some(mref) = media_ref
            {
                let gen_kind = mref
                    .get("generator_kind")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if gen_kind.eq_ignore_ascii_case("SolidColor") {
                    source_kind = ClipSourceKind::SolidColor;
                    solid_color = Some(parse_otio_solid_color(mref));
                } else if let Some(td) = parse_resolve_otio_generator_title(mref, &clip_name) {
                    if let Some(first_line) = td
                        .text
                        .lines()
                        .next()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        clip_name = first_line.to_string();
                    }
                    title_data = Some(td);
                    source_kind = ClipSourceKind::Title;
                }
            } else if ref_schema == Some("MissingReference") {
                if has_resolve_adj_effect
                    || clip_name.eq_ignore_ascii_case("Adjustment Clip")
                    || clip_name.eq_ignore_ascii_case("Adjustment Layer")
                {
                    source_kind = ClipSourceKind::AdjustmentLayer;
                } else if clip_name.eq_ignore_ascii_case("Text+")
                    || clip_name.eq_ignore_ascii_case("Fusion Title")
                {
                    source_kind = ClipSourceKind::Title;
                    title_data = Some(TitleData {
                        text: clip_name.clone(),
                        kind: TitleKind::FusionTextPlus,
                        style: TextStyle::default(),
                    });
                }
            }
        }

        let (media_id, media_path) = if source_kind.is_synthetic() {
            (String::new(), String::new())
        } else {
            let mid = self.register_asset(
                &clip_name,
                &ref_info.path,
                ref_info.media_kind,
                ref_info.width,
                ref_info.height,
                source_fps,
                ref_info
                    .avail_dur_frames
                    .unwrap_or(source_out_frame)
                    .max(source_out_frame),
                asset_tc,
                ref_info.audio_channels,
            );
            (mid, ref_info.path)
        };

        let mut clip_markers = Vec::new();
        if let Some(mk_arr) = node.get("markers").and_then(Value::as_array) {
            let subtract_tc = if ref_info.has_available_range {
                asset_tc
            } else {
                0
            };
            for m in mk_arr {
                if let Some(parsed) = parse_marker(m, source_fps, MarkerScope::Clip, subtract_tc) {
                    clip_markers.push(parsed);
                }
            }
        }

        let audio_channel = if track_kind == TrackKind::Audio {
            clip_meta.audio_channel.unwrap_or(1)
        } else {
            0
        };

        let clip = Clip {
            id: self.alloc_clip_id(),
            name: clip_name,
            media_id,
            media_path,
            media_kind: ref_info.media_kind,
            source_kind,
            solid_color,
            active_angle: None,
            start_frame: cursor,
            end_frame: cursor.saturating_add(tl_dur_frames),
            source_in_frame,
            source_out_frame,
            start_ticks: None,
            end_ticks: None,
            source_in_ticks: None,
            source_out_ticks: None,
            source_fps,
            source_width: ref_info.width,
            source_height: ref_info.height,
            speed_percent,
            reversed,
            speed_keyframes: Vec::new(),
            retime_interpolation: clip_meta.retime_interpolation,
            maintain_audio_pitch: None,
            enabled: node.get("enabled").and_then(Value::as_bool).unwrap_or(true),
            audio_channel,
            audio_source_channels: Vec::new(),
            link_group_id: clip_meta.link_group_id,
            label_name: clip_meta.label_name,
            label_preset_index: None,
            motion: clip_meta.motion,
            opacity: clip_meta.opacity,
            opacity_keyframes: clip_meta.opacity_keyframes,
            blend_mode: clip_meta.blend_mode,
            volume_db: clip_meta.volume_db,
            volume_keyframes: clip_meta.volume_keyframes,
            pan: clip_meta.pan,
            pan_keyframes: clip_meta.pan_keyframes,
            pitch_semitones: clip_meta.pitch_semitones,
            fade_in_frames: clip_meta.fade_in_frames,
            fade_out_frames: clip_meta.fade_out_frames,
            fade_in_curve: None,
            fade_out_curve: None,
            lumetri_effects: Vec::new(),
            effects,
            markers: clip_markers,
            title_data,
        };

        Some((clip, tl_dur_frames))
    }

    #[allow(clippy::too_many_arguments)]
    fn register_asset(
        &mut self,
        name: &str,
        path: &str,
        media_kind: MediaKind,
        width: u32,
        height: u32,
        fps: Rational,
        duration_frames: i64,
        source_tc_frame: i64,
        audio_channels: u32,
    ) -> String {
        let key_str = if path.is_empty() {
            format!("offline:{name}")
        } else {
            path.to_string()
        };
        if let Some(&idx) = self.asset_index_by_key.get(&(key_str.clone(), media_kind)) {
            let asset = &mut self.media_assets[idx];
            if duration_frames > asset.duration_frames {
                asset.duration_frames = duration_frames;
            }
            if asset.source_tc_frame == 0 && source_tc_frame > 0 {
                asset.source_tc_frame = source_tc_frame;
                asset.source_tc_string = frames_to_timecode(source_tc_frame, asset.frame_rate);
            }
            return asset.id.clone();
        }
        // Also share asset when a video file is referenced on both video and audio tracks
        if media_kind == MediaKind::Audio
            && !path.is_empty()
            && let Some(&idx) = self
                .asset_index_by_key
                .get(&(key_str.clone(), MediaKind::Video))
        {
            let asset = &mut self.media_assets[idx];
            if asset.audio_channels == 0 {
                asset.audio_channels = audio_channels.max(2);
                asset.audio_sample_rate = 48_000;
            }
            return asset.id.clone();
        }

        let id = format!("otio-asset-{}", self.media_assets.len() + 1);
        let asset_name = if !path.is_empty() {
            Path::new(path)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(name)
                .to_string()
        } else {
            name.to_string()
        };
        let asset = MediaAsset {
            id: id.clone(),
            name: asset_name,
            path: path.to_string(),
            proxy_path: None,
            audio_stream_channels: Vec::new(),
            audio_track_mappings: Vec::new(),
            media_kind,
            width,
            height,
            frame_rate: fps,
            duration_frames: duration_frames.max(0),
            source_tc_frame: source_tc_frame.max(0),
            source_tc_string: frames_to_timecode(source_tc_frame.max(0), fps),
            audio_channels,
            audio_sample_rate: if audio_channels > 0 { 48_000 } else { 0 },
            color_space: None,
            video_codec: None,
            audio_codec: None,
            alpha_mode: AlphaMode::Default,
            data_levels: DataLevels::Auto,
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
        self.asset_index_by_key.insert((key_str, media_kind), idx);
        id
    }
}

// ── Helpers ─────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy)]
struct OtioTime {
    value: f64,
    rate: f64,
}

impl OtioTime {
    fn from_json(v: &Value) -> Option<Self> {
        let value = v.get("value").and_then(Value::as_f64)?;
        let rate = v.get("rate").and_then(Value::as_f64)?;
        if !value.is_finite() || !rate.is_finite() || rate <= 0.0 {
            return None;
        }
        Some(Self { value, rate })
    }

    fn to_frames(self, target_fps: Rational) -> i64 {
        let target = target_fps.as_f64();
        if (self.rate - target).abs() < 0.015 {
            self.value.round() as i64
        } else {
            (self.value * target / self.rate).round() as i64
        }
    }
}

struct ParsedMediaRef {
    name: String,
    path: String,
    media_kind: MediaKind,
    width: u32,
    height: u32,
    source_fps: Rational,
    has_explicit_fps: bool,
    source_tc_frame: i64,
    avail_dur_frames: Option<i64>,
    has_available_range: bool,
    audio_channels: u32,
}

fn schema_base(v: &Value) -> Option<&str> {
    let raw = v.get("OTIO_SCHEMA")?.as_str()?;
    Some(raw.split('.').next().unwrap_or(raw))
}

fn active_media_reference(clip: &Value) -> Option<&Value> {
    if let Some(refs) = clip.get("media_references").and_then(Value::as_object) {
        let active_key = clip
            .get("active_media_reference_key")
            .and_then(Value::as_str)
            .unwrap_or("DEFAULT_MEDIA");
        if let Some(found) = refs.get(active_key) {
            return Some(found);
        }
        if let Some(first) = refs.values().next() {
            return Some(first);
        }
    }
    clip.get("media_reference")
}

fn parse_media_reference(
    media_ref: Option<&Value>,
    track_kind: TrackKind,
    base_dir: Option<&Path>,
    seq_fps: Rational,
    seq_w: u32,
    seq_h: u32,
) -> ParsedMediaRef {
    let default_kind = if track_kind == TrackKind::Audio {
        MediaKind::Audio
    } else {
        MediaKind::Video
    };
    let mut out = ParsedMediaRef {
        name: String::new(),
        path: String::new(),
        media_kind: default_kind,
        width: if track_kind == TrackKind::Video {
            seq_w
        } else {
            0
        },
        height: if track_kind == TrackKind::Video {
            seq_h
        } else {
            0
        },
        source_fps: seq_fps,
        has_explicit_fps: false,
        source_tc_frame: 0,
        avail_dur_frames: None,
        has_available_range: false,
        audio_channels: if track_kind == TrackKind::Audio { 2 } else { 0 },
    };

    let Some(mref) = media_ref else {
        return out;
    };

    if let Some(n) = mref.get("name").and_then(Value::as_str) {
        out.name = n.to_string();
    }

    if let Some(avail) = mref.get("available_range") {
        let start = avail.get("start_time").and_then(OtioTime::from_json);
        let dur = avail.get("duration").and_then(OtioTime::from_json);
        if let Some(rate) = dur
            .or(start)
            .map(|t| t.rate)
            .filter(|&r| (1.0..=240.0).contains(&r))
        {
            out.source_fps = Rational::from_fps_approx(rate);
            out.has_explicit_fps = true;
        }
        if let Some(st) = start {
            out.source_tc_frame = st.to_frames(out.source_fps).max(0);
            out.has_available_range = true;
        }
        if let Some(du) = dur {
            out.avail_dur_frames = Some(du.to_frames(out.source_fps).max(0));
            out.has_available_range = true;
        }
    }

    match schema_base(mref) {
        Some("ExternalReference") => {
            if let Some(raw_url) = mref
                .get("target_url")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
            {
                let decoded = file_url_to_path(raw_url);
                out.path = resolve_possibly_relative_path(&decoded, base_dir);
                out.media_kind = infer_media_kind_from_path(&out.path, track_kind);
            }
        }
        Some("ImageSequenceReference") => {
            let base = mref
                .get("target_url_base")
                .and_then(Value::as_str)
                .unwrap_or("");
            let prefix = mref
                .get("name_prefix")
                .and_then(Value::as_str)
                .unwrap_or("");
            let suffix = mref
                .get("name_suffix")
                .and_then(Value::as_str)
                .unwrap_or("");
            let start_frame = mref.get("start_frame").and_then(Value::as_i64).unwrap_or(0);
            let pad = (mref
                .get("frame_zero_padding")
                .and_then(Value::as_u64)
                .unwrap_or(0)
                .min(32)) as usize;
            let frame_str = if pad > 0 {
                format!("{start_frame:0pad$}")
            } else {
                start_frame.to_string()
            };
            let decoded_base = file_url_to_path(base);
            let joined = if decoded_base.is_empty() {
                format!("{prefix}{frame_str}{suffix}")
            } else {
                format!(
                    "{}/{prefix}{frame_str}{suffix}",
                    decoded_base.trim_end_matches('/')
                )
            };
            out.path = resolve_possibly_relative_path(&joined, base_dir);
            out.media_kind = MediaKind::Image;
        }
        _ => {}
    }

    // Check available_image_bounds for pixel dimensions if sensible
    if let Some((w, h)) = parse_image_bounds(mref.get("available_image_bounds")) {
        out.width = w;
        out.height = h;
    }

    out
}

fn resolve_possibly_relative_path(path: &str, base_dir: Option<&Path>) -> String {
    let p = path.trim();
    if p.is_empty() {
        return String::new();
    }
    let bytes = p.as_bytes();
    let is_windows_abs = bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':';
    if p.starts_with('/') || p.starts_with("\\\\") || is_windows_abs {
        return p.to_string();
    }
    if let Some(dir) = base_dir {
        return dir.join(p).to_string_lossy().into_owned();
    }
    p.to_string()
}

fn infer_media_kind_from_path(path: &str, track_kind: TrackKind) -> MediaKind {
    if let Some(ext) = Path::new(path).extension().and_then(|s| s.to_str()) {
        match ext.to_ascii_lowercase().as_str() {
            "png" | "jpg" | "jpeg" | "tif" | "tiff" | "psd" | "bmp" | "webp" | "heic" | "exr"
            | "dpx" | "tga" => return MediaKind::Image,
            "wav" | "aif" | "aiff" | "mp3" | "m4a" | "aac" | "flac" | "ogg" | "opus" | "bwf" => {
                return MediaKind::Audio;
            }
            _ => {}
        }
    }
    if track_kind == TrackKind::Audio {
        MediaKind::Audio
    } else {
        MediaKind::Video
    }
}

fn parse_image_bounds(bounds: Option<&Value>) -> Option<(u32, u32)> {
    let b = bounds?;
    let min_x = b.pointer("/min/x").and_then(Value::as_f64)?;
    let min_y = b.pointer("/min/y").and_then(Value::as_f64)?;
    let max_x = b.pointer("/max/x").and_then(Value::as_f64)?;
    let max_y = b.pointer("/max/y").and_then(Value::as_f64)?;
    let w = (max_x - min_x).abs().round() as u32;
    let h = (max_y - min_y).abs().round() as u32;
    if w >= 64 && h >= 64 {
        Some((w, h))
    } else {
        None
    }
}

fn infer_resolution_from_timeline(timeline: &Value) -> (u32, u32) {
    if let (Some(w), Some(h)) = (
        timeline
            .pointer("/metadata/aagedal_nle_converter/width")
            .and_then(Value::as_u64),
        timeline
            .pointer("/metadata/aagedal_nle_converter/height")
            .and_then(Value::as_u64),
    ) && (64..=65536).contains(&w)
        && (64..=65536).contains(&h)
    {
        return (w as u32, h as u32);
    }

    // Scan tracks for first clip with available_image_bounds
    if let Some(tracks) = timeline
        .pointer("/tracks/children")
        .and_then(Value::as_array)
    {
        for tr in tracks {
            if let Some(items) = tr.get("children").and_then(Value::as_array) {
                for item in items {
                    if let Some(mref) = active_media_reference(item)
                        && let Some(dims) = parse_image_bounds(mref.get("available_image_bounds"))
                    {
                        return dims;
                    }
                }
            }
        }
    }
    (1920, 1080)
}

fn infer_fps_from_node(node: &Value) -> Option<Rational> {
    if let Some(rt) = node
        .pointer("/source_range/duration")
        .or_else(|| node.pointer("/source_range/start_time"))
        .or_else(|| node.get("in_offset"))
        .and_then(OtioTime::from_json)
        .filter(|t| (1.0..=240.0).contains(&t.rate))
    {
        return Some(Rational::from_fps_approx(rt.rate));
    }
    if let Some(mref) = active_media_reference(node)
        && let Some(rt) = mref
            .pointer("/available_range/duration")
            .or_else(|| mref.pointer("/available_range/start_time"))
            .and_then(OtioTime::from_json)
            .filter(|t| (1.0..=240.0).contains(&t.rate))
    {
        return Some(Rational::from_fps_approx(rt.rate));
    }
    if let Some(tracks) = node.get("tracks")
        && let Some(fps) = infer_fps_from_node(tracks)
    {
        return Some(fps);
    }
    if let Some(children) = node.get("children").and_then(Value::as_array) {
        for ch in children {
            if let Some(fps) = infer_fps_from_node(ch) {
                return Some(fps);
            }
        }
    }
    None
}

fn parse_marker(
    node: &Value,
    fps: Rational,
    scope: MarkerScope,
    subtract_tc: i64,
) -> Option<Marker> {
    let start = node
        .pointer("/marked_range/start_time")
        .and_then(OtioTime::from_json)?;
    let dur = node
        .pointer("/marked_range/duration")
        .and_then(OtioTime::from_json);

    let raw_frame = start.to_frames(fps);
    let frame = if subtract_tc > 0 && raw_frame >= subtract_tc {
        (raw_frame - subtract_tc).max(0)
    } else {
        raw_frame.max(0)
    };
    let duration_frames = dur.map(|d| d.to_frames(fps).max(1)).unwrap_or(1);
    let name = node
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let comment = node
        .get("comment")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            node.pointer("/metadata/Resolve_OTIO/Note")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
        })
        .unwrap_or("")
        .to_string();
    let color = normalize_otio_color(node.get("color").and_then(Value::as_str).unwrap_or("BLUE"));

    Some(Marker {
        frame,
        duration_frames,
        name,
        comment,
        color,
        scope,
        ..Default::default()
    })
}

fn normalize_otio_color(raw: &str) -> String {
    match raw.trim().to_ascii_uppercase().as_str() {
        "RED" => "Red".into(),
        "GREEN" => "Green".into(),
        "BLUE" => "Blue".into(),
        "CYAN" => "Cyan".into(),
        "YELLOW" => "Yellow".into(),
        "ORANGE" => "Orange".into(),
        "PURPLE" => "Purple".into(),
        "MAGENTA" | "PINK" => "Pink".into(),
        "WHITE" => "White".into(),
        "BLACK" => "Black".into(),
        other if !other.is_empty() => {
            let mut chars = other.chars();
            match chars.next() {
                Some(first) => {
                    format!("{}{}", first, chars.as_str().to_ascii_lowercase())
                }
                None => "Blue".into(),
            }
        }
        _ => "Blue".into(),
    }
}

struct OtioClipMeta {
    motion: MotionTransform,
    opacity: f64,
    opacity_keyframes: Vec<nle_core::ScalarKeyframe>,
    blend_mode: BlendMode,
    volume_db: f64,
    volume_keyframes: Vec<nle_core::ScalarKeyframe>,
    pan: f64,
    pan_keyframes: Vec<nle_core::ScalarKeyframe>,
    pitch_semitones: f64,
    retime_interpolation: RetimeInterpolation,
    fade_in_frames: i64,
    fade_out_frames: i64,
    label_name: Option<String>,
    link_group_id: Option<String>,
    audio_channel: Option<u32>,
}

fn parse_clip_metadata(node: &Value) -> OtioClipMeta {
    let mut motion = MotionTransform::default();
    let mut opacity = 100.0;
    let mut opacity_keyframes: Vec<nle_core::ScalarKeyframe> = Vec::new();
    let mut blend_mode = BlendMode::Normal;
    let mut volume_db = 0.0;
    let mut volume_keyframes: Vec<nle_core::ScalarKeyframe> = Vec::new();
    let mut fade_in_frames = 0i64;
    let mut fade_out_frames = 0i64;
    let mut label_name: Option<String> = None;
    let mut link_group_id: Option<String> = None;

    if let Some(meta) = node.pointer("/metadata/aagedal_nle_converter") {
        if let Some(m) = meta.get("motion") {
            if let Some(v) = m.get("scale").and_then(Value::as_f64) {
                motion.scale = v;
            }
            if let Some(v) = m.get("scale_y").and_then(Value::as_f64) {
                motion.scale_y = Some(v);
            }
            if let Some(v) = m.get("position_x").and_then(Value::as_f64) {
                motion.position_x = v;
            }
            if let Some(v) = m.get("position_y").and_then(Value::as_f64) {
                motion.position_y = v;
            }
            if let Some(v) = m.get("rotation").and_then(Value::as_f64) {
                motion.rotation = v;
            }
            if let Some(v) = m.get("anchor_x").and_then(Value::as_f64) {
                motion.anchor_x = v;
            }
            if let Some(v) = m.get("anchor_y").and_then(Value::as_f64) {
                motion.anchor_y = v;
            }
            if let Some(v) = m.get("crop_left").and_then(Value::as_f64) {
                motion.crop_left = v;
            }
            if let Some(v) = m.get("crop_right").and_then(Value::as_f64) {
                motion.crop_right = v;
            }
            if let Some(v) = m.get("crop_top").and_then(Value::as_f64) {
                motion.crop_top = v;
            }
            if let Some(v) = m.get("crop_bottom").and_then(Value::as_f64) {
                motion.crop_bottom = v;
            }
            if let Some(arr) = m.get("position_keyframes")
                && let Ok(kfs) = serde_json::from_value::<Vec<nle_core::PointKeyframe>>(arr.clone())
                && kfs.len() > 1
            {
                motion.position_keyframes = kfs;
                motion.has_keyframes = true;
            }
            if let Some(arr) = m.get("scale_keyframes")
                && let Ok(kfs) =
                    serde_json::from_value::<Vec<nle_core::ScalarKeyframe>>(arr.clone())
                && kfs.len() > 1
            {
                motion.scale_keyframes = kfs;
                motion.has_keyframes = true;
            }
            if let Some(arr) = m.get("scale_y_keyframes")
                && let Ok(kfs) =
                    serde_json::from_value::<Vec<nle_core::ScalarKeyframe>>(arr.clone())
                && kfs.len() > 1
            {
                motion.scale_y_keyframes = kfs;
                motion.has_keyframes = true;
            }
            if let Some(arr) = m.get("rotation_keyframes")
                && let Ok(kfs) =
                    serde_json::from_value::<Vec<nle_core::ScalarKeyframe>>(arr.clone())
                && kfs.len() > 1
            {
                motion.rotation_keyframes = kfs;
                motion.has_keyframes = true;
            }
            if let Some(arr) = m.get("anchor_keyframes")
                && let Ok(kfs) = serde_json::from_value::<Vec<nle_core::PointKeyframe>>(arr.clone())
                && kfs.len() > 1
            {
                motion.anchor_keyframes = kfs;
                motion.has_keyframes = true;
            }
            if let Some(arr) = m.get("crop_left_keyframes")
                && let Ok(kfs) =
                    serde_json::from_value::<Vec<nle_core::ScalarKeyframe>>(arr.clone())
                && kfs.len() > 1
            {
                motion.crop_left_keyframes = kfs;
                motion.has_keyframes = true;
            }
            if let Some(arr) = m.get("crop_right_keyframes")
                && let Ok(kfs) =
                    serde_json::from_value::<Vec<nle_core::ScalarKeyframe>>(arr.clone())
                && kfs.len() > 1
            {
                motion.crop_right_keyframes = kfs;
                motion.has_keyframes = true;
            }
            if let Some(arr) = m.get("crop_top_keyframes")
                && let Ok(kfs) =
                    serde_json::from_value::<Vec<nle_core::ScalarKeyframe>>(arr.clone())
                && kfs.len() > 1
            {
                motion.crop_top_keyframes = kfs;
                motion.has_keyframes = true;
            }
            if let Some(arr) = m.get("crop_bottom_keyframes")
                && let Ok(kfs) =
                    serde_json::from_value::<Vec<nle_core::ScalarKeyframe>>(arr.clone())
                && kfs.len() > 1
            {
                motion.crop_bottom_keyframes = kfs;
                motion.has_keyframes = true;
            }
        }
        if let Some(v) = meta.get("opacity").and_then(Value::as_f64) {
            opacity = v.clamp(0.0, 100.0);
        }
        if let Some(arr) = meta.get("opacity_keyframes")
            && let Ok(kfs) = serde_json::from_value::<Vec<nle_core::ScalarKeyframe>>(arr.clone())
            && kfs.len() > 1
        {
            opacity_keyframes = kfs;
        }
        if let Some(bm) = meta
            .get("blend_mode")
            .and_then(Value::as_str)
            .and_then(BlendMode::parse_name)
        {
            blend_mode = bm;
        }
        if let Some(v) = meta.get("volume_db").and_then(Value::as_f64) {
            volume_db = v.clamp(nle_core::AUDIO_SILENCE_DB, 24.0);
        }
        if let Some(arr) = meta.get("volume_keyframes")
            && let Ok(kfs) = serde_json::from_value::<Vec<nle_core::ScalarKeyframe>>(arr.clone())
            && kfs.len() > 1
        {
            volume_keyframes = kfs;
        }
        if let Some(v) = meta.get("fade_in_frames").and_then(Value::as_i64) {
            fade_in_frames = v.max(0);
        }
        if let Some(v) = meta.get("fade_out_frames").and_then(Value::as_i64) {
            fade_out_frames = v.max(0);
        }
        if let Some(lbl) = meta
            .get("label_name")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
        {
            label_name = Some(lbl.to_string());
        }
        if let Some(lg) = meta
            .get("link_group_id")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
        {
            link_group_id = Some(lg.to_string());
        }
    }

    // Fallback: Resolve OTIO clip metadata (Color, Link Group ID, Channels)
    if label_name.is_none()
        && let Some(col) = node
            .pointer("/metadata/Resolve_OTIO/Color")
            .or_else(|| node.pointer("/metadata/Resolve_OTIO/ClipColor"))
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
    {
        label_name = Some(col.to_string());
    }
    if link_group_id.is_none()
        && let Some(lg_val) = node.pointer("/metadata/Resolve_OTIO/Link Group ID")
    {
        if let Some(n) = lg_val.as_i64() {
            link_group_id = Some(format!("resolve-otio-link-{n}"));
        } else if let Some(s) = lg_val.as_str().filter(|s| !s.trim().is_empty()) {
            link_group_id = Some(format!("resolve-otio-link-{s}"));
        }
    }
    let audio_channel = node
        .pointer("/metadata/Resolve_OTIO/Channels")
        .and_then(Value::as_array)
        .and_then(|arr| arr.first())
        .and_then(|ch| {
            ch.get("Source Track ID")
                .and_then(Value::as_u64)
                .and_then(|id| u32::try_from(id).ok())
                .map(|id| id.saturating_add(1))
        });

    OtioClipMeta {
        motion,
        opacity,
        opacity_keyframes,
        blend_mode,
        volume_db,
        volume_keyframes,
        pan: 0.0,
        pan_keyframes: Vec::new(),
        pitch_semitones: 0.0,
        retime_interpolation: RetimeInterpolation::Default,
        fade_in_frames,
        fade_out_frames,
        label_name,
        link_group_id,
        audio_channel,
    }
}

/// Apply a DaVinci Resolve `Resolve_OTIO` effect entry into canonical `OtioClipMeta` fields
/// (Transform, Composite, Crop, Video Faders, Fairlight Volume/Fades) or push a named effect.
/// Returns `true` if the effect was handled (either applied natively, skipped as disabled,
/// or converted into a named `EffectInstance`).
fn apply_resolve_otio_effect(
    r_meta: &Value,
    idx: usize,
    track_kind: TrackKind,
    clip_meta: &mut OtioClipMeta,
    has_adj_effect: &mut bool,
    effects: &mut Vec<EffectInstance>,
) -> bool {
    let enabled = r_meta
        .get("Enabled")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    if !enabled {
        return true;
    }

    let eff_name = r_meta
        .get("Effect Name")
        .or_else(|| r_meta.get("Name"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let eff_type = r_meta.get("Type").and_then(Value::as_u64).unwrap_or(0);
    let params = r_meta.get("Parameters").and_then(Value::as_array);

    match eff_type {
        // Type 2: Transform
        2 => {
            if let Some(arr) = params {
                let mut zx: Option<f64> = None;
                let mut zy: Option<f64> = None;
                for p in arr {
                    let pid = p
                        .get("Parameter ID")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let val = p.get("Parameter Value");
                    match pid {
                        "transformationZoomX" => zx = val.and_then(Value::as_f64),
                        "transformationZoomY" => zy = val.and_then(Value::as_f64),
                        "transformationPan" => {
                            if let Some(v) = val.and_then(Value::as_f64) {
                                clip_meta.motion.position_x = v;
                            }
                        }
                        "transformationTilt" => {
                            if let Some(v) = val.and_then(Value::as_f64) {
                                clip_meta.motion.position_y = v;
                            }
                        }
                        "transformationRotationAngle" => {
                            if let Some(v) = val.and_then(Value::as_f64) {
                                clip_meta.motion.rotation = -v;
                            }
                        }
                        "transformationAnchorPoint" => {
                            if let Some(pt) = val.and_then(Value::as_array)
                                && pt.len() >= 2
                                && let (Some(x), Some(y)) = (pt[0].as_f64(), pt[1].as_f64())
                            {
                                clip_meta.motion.anchor_x = x;
                                clip_meta.motion.anchor_y = -y;
                            }
                        }
                        "transformationFlipH" => {
                            if let Some(b) = val.and_then(Value::as_bool) {
                                clip_meta.motion.flip_h = b;
                            }
                        }
                        "transformationFlipV" => {
                            if let Some(b) = val.and_then(Value::as_bool) {
                                clip_meta.motion.flip_v = b;
                            }
                        }
                        _ => {}
                    }
                }
                if let Some(x) = zx {
                    clip_meta.motion.scale = x * 100.0;
                    if let Some(y) = zy
                        && (y - x).abs() > 1e-4
                    {
                        clip_meta.motion.scale_y = Some(y * 100.0);
                    }
                } else if let Some(y) = zy {
                    clip_meta.motion.scale_y = Some(y * 100.0);
                }
            }
            return true;
        }
        // Type 1: Composite (blend mode + opacity)
        1 => {
            if let Some(arr) = params {
                for p in arr {
                    let pid = p
                        .get("Parameter ID")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let val = p.get("Parameter Value");
                    match pid {
                        "composite mode" => {
                            if let Some(code) = val.and_then(Value::as_u64)
                                && let Some(bm) = BlendMode::from_resolve_code(code)
                            {
                                clip_meta.blend_mode = bm;
                            }
                        }
                        "opacity" => {
                            if let Some(v) = val.and_then(Value::as_f64) {
                                clip_meta.opacity = v.clamp(0.0, 100.0);
                            }
                        }
                        _ => {}
                    }
                }
            }
            return true;
        }
        // Type 3: Cropping
        3 => {
            if let Some(arr) = params {
                for p in arr {
                    let pid = p
                        .get("Parameter ID")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    if let Some(v) = p.get("Parameter Value").and_then(Value::as_f64) {
                        let pct = if v <= 1.0 { v * 100.0 } else { v }.clamp(0.0, 100.0);
                        match pid {
                            "cropLeft" => clip_meta.motion.crop_left = pct,
                            "cropRight" => clip_meta.motion.crop_right = pct,
                            "cropTop" => clip_meta.motion.crop_top = pct,
                            "cropBottom" => clip_meta.motion.crop_bottom = pct,
                            _ => {}
                        }
                    }
                }
            }
            return true;
        }
        // Type 36: Video Faders
        36 => {
            if let Some(arr) = params {
                for p in arr {
                    let pid = p
                        .get("Parameter ID")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    if let Some(v) = p.get("Parameter Value").and_then(Value::as_f64) {
                        let fr = v.round().max(0.0) as i64;
                        match pid {
                            "videoFaderIn" => clip_meta.fade_in_frames = fr,
                            "videoFaderOut" => clip_meta.fade_out_frames = fr,
                            _ => {}
                        }
                    }
                }
            }
            return true;
        }
        // Type 62: Fairlight Clip Volume and Fades
        62 => {
            if let Some(arr) = params {
                for p in arr {
                    let pid = p
                        .get("Parameter ID")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    if let Some(v) = p.get("Parameter Value").and_then(Value::as_f64) {
                        match pid {
                            "faderIn" => clip_meta.fade_in_frames = v.round().max(0.0) as i64,
                            "faderOut" => clip_meta.fade_out_frames = v.round().max(0.0) as i64,
                            "gain" | "volume" => {
                                clip_meta.volume_db = v.clamp(nle_core::AUDIO_SILENCE_DB, 24.0);
                            }
                            _ => {}
                        }
                    }
                }
            }
            return true;
        }
        // Type 22: Retime and Scaling
        22 => {
            if let Some(arr) = params {
                for p in arr {
                    let pid = p
                        .get("Parameter ID")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    if pid == "retime process"
                        && let Some(code) = p.get("Parameter Value").and_then(Value::as_u64)
                    {
                        clip_meta.retime_interpolation = match code {
                            1 => RetimeInterpolation::FrameSampling,
                            2 => RetimeInterpolation::FrameBlending,
                            3 => RetimeInterpolation::OpticalFlow,
                            _ => RetimeInterpolation::Default,
                        };
                    }
                }
            }
            return true;
        }
        // Type 67: Fairlight Clip Pitch
        67 => {
            if let Some(arr) = params {
                let mut semi = 0.0_f64;
                let mut cents = 0.0_f64;
                for p in arr {
                    let pid = p
                        .get("Parameter ID")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    if let Some(v) = p.get("Parameter Value").and_then(Value::as_f64) {
                        match pid {
                            "semitones" | "pitch" | "audioPitchSemitones" => semi = v,
                            "cents" | "audioPitchCents" => cents = v,
                            _ => {}
                        }
                    }
                }
                let total = semi + cents / 100.0;
                if total.abs() > 1e-4 {
                    clip_meta.pitch_semitones = total.clamp(-24.0, 24.0);
                }
            }
            return true;
        }
        // Type 72: Fairlight Clip Pan
        72 => {
            if let Some(arr) = params {
                for p in arr {
                    let pid = p
                        .get("Parameter ID")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    if pid == "pan"
                        && let Some(v) = p.get("Parameter Value").and_then(Value::as_f64)
                    {
                        clip_meta.pan = v.clamp(-100.0, 100.0);
                    }
                }
            }
            return true;
        }
        // Type 74: Adjustment Clip marker effect (empty parameters)
        74 => {
            *has_adj_effect = true;
            return true;
        }
        // Type 59: Dynamic Zoom (skip if still disabled or default no-op)
        59 => {
            return true;
        }
        _ => {}
    }

    // Any other enabled Resolve_OTIO effect: expose under its real Resolve Effect Name
    if !eff_name.is_empty() {
        let mut fx_params = Vec::new();
        if let Some(arr) = params {
            for p in arr {
                let pid = p
                    .get("Parameter ID")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if pid.is_empty() {
                    continue;
                }
                let val_str = match p.get("Parameter Value") {
                    Some(Value::String(s)) => s.clone(),
                    Some(Value::Number(n)) => n.to_string(),
                    Some(Value::Bool(b)) => b.to_string(),
                    _ => continue,
                };
                fx_params.push(EffectParameter {
                    id: pid.to_string(),
                    name: pid.to_string(),
                    value: val_str,
                    is_animated: false,
                });
            }
        }
        effects.push(EffectInstance {
            id: format!("otio-resolve-fx-{}", idx + 1),
            match_name: eff_name.to_string(),
            display_name: eff_name.to_string(),
            category: guess_effect_category(eff_name, eff_name, track_kind),
            media_kind: track_kind,
            enabled: true,
            is_intrinsic: false,
            is_animated: false,
            parameters: fx_params,
            masks: Vec::new(),
        });
        return true;
    }

    false
}

/// Parse an OTIO `GeneratorReference.1` (`generator_kind: "SolidColor"`) into `SolidColorData`.
fn parse_otio_solid_color(mref: &Value) -> SolidColorData {
    if let Some(arr) = mref
        .pointer("/parameters/color")
        .and_then(Value::as_array)
        .filter(|a| a.len() >= 3)
    {
        let nums: Vec<f64> = arr
            .iter()
            .filter_map(Value::as_f64)
            .filter(|v| v.is_finite())
            .collect();
        if nums.len() >= 3 {
            let is_byte_scale = nums.iter().any(|&v| v > 1.0);
            let to_u8 = |v: f64| -> u8 {
                if is_byte_scale {
                    v.clamp(0.0, 255.0).round() as u8
                } else {
                    (v.clamp(0.0, 1.0) * 255.0).round() as u8
                }
            };
            let alpha = match nums.get(3).copied() {
                Some(a) if is_byte_scale => (a / 255.0).clamp(0.0, 1.0),
                Some(a) => a.clamp(0.0, 1.0),
                None => 1.0,
            };
            return SolidColorData {
                color_rgb: [to_u8(nums[0]), to_u8(nums[1]), to_u8(nums[2])],
                alpha,
            };
        }
    }
    SolidColorData::default()
}

/// Parse a Resolve OTIO `GeneratorReference.1` (`generator_kind: "Rich"`) into `TitleData`.
fn parse_resolve_otio_generator_title(mref: &Value, fallback_name: &str) -> Option<TitleData> {
    let gen_kind = mref
        .get("generator_kind")
        .and_then(Value::as_str)
        .unwrap_or("");
    let is_rich = gen_kind.eq_ignore_ascii_case("Rich")
        || mref
            .pointer("/metadata/Resolve_OTIO/Generator Type")
            .and_then(Value::as_str)
            .is_some_and(|s| s.eq_ignore_ascii_case("Rich"));
    if !is_rich {
        return None;
    }

    let mut text = String::new();
    let mut style = TextStyle::default();

    if let Some(resolve_arr) = mref
        .pointer("/parameters/Resolve_OTIO")
        .and_then(Value::as_array)
    {
        for block in resolve_arr {
            let bname = block
                .get("Effect Name")
                .or_else(|| block.get("Name"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let b_enabled = block
                .get("Enabled")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let Some(params) = block.get("Parameters").and_then(Value::as_array) else {
                continue;
            };
            if bname.eq_ignore_ascii_case("Rich Text") {
                for p in params {
                    let pid = p.get("Parameter ID").and_then(Value::as_str).unwrap_or("");
                    match pid {
                        "title blob" => {
                            if let Some(html) = p.get("Title HTML").and_then(Value::as_str) {
                                let (parsed_txt, parsed_style) = parse_qt_title_html(html);
                                if !parsed_txt.is_empty() {
                                    text = parsed_txt;
                                }
                                if parsed_style.font_family.is_some() {
                                    style.font_family = parsed_style.font_family;
                                }
                                if parsed_style.font_style.is_some() {
                                    style.font_style = parsed_style.font_style;
                                }
                                if parsed_style.font_size.is_some() {
                                    style.font_size = parsed_style.font_size;
                                }
                                if parsed_style.color_rgb.is_some() {
                                    style.color_rgb = parsed_style.color_rgb;
                                }
                                style.alignment = parsed_style.alignment;
                            }
                        }
                        "rich text" if text.is_empty() => {
                            if let Some(s) = p
                                .get("Parameter Value")
                                .and_then(Value::as_str)
                                .filter(|s| !s.trim().is_empty())
                            {
                                text = s.to_string();
                            }
                        }
                        "position" => {
                            if let Some(pt) = p.get("Parameter Value").and_then(Value::as_array)
                                && pt.len() >= 2
                                && let (Some(x), Some(y)) = (pt[0].as_f64(), pt[1].as_f64())
                            {
                                style.position_x = Some(x);
                                style.position_y = Some(1.0 - y);
                            }
                        }
                        _ => {}
                    }
                }
            } else if bname.eq_ignore_ascii_case("Drop Shadow") && b_enabled {
                let has_nonzero_shadow = params.iter().any(|p| {
                    let pid = p.get("Parameter ID").and_then(Value::as_str).unwrap_or("");
                    if pid.contains("offset") {
                        p.get("Parameter Value")
                            .and_then(Value::as_array)
                            .is_some_and(|a| a.iter().any(|v| v.as_f64().unwrap_or(0.0).abs() > 1e-4))
                    } else {
                        false
                    }
                });
                if has_nonzero_shadow {
                    style.shadow_enabled = true;
                }
            } else if bname.eq_ignore_ascii_case("Background") && b_enabled {
                let mut bg_h = 0.0f64;
                let mut bg_col: Option<[u8; 3]> = None;
                for p in params {
                    let pid = p.get("Parameter ID").and_then(Value::as_str).unwrap_or("");
                    if pid == "backgroundHeight" {
                        bg_h = p.get("Parameter Value").and_then(Value::as_f64).unwrap_or(0.0);
                    } else if pid == "backgroundColor"
                        && let Some(hex) = p.get("Parameter Value").and_then(Value::as_str)
                    {
                        bg_col = parse_hex_rgb(hex);
                    }
                }
                if bg_h > 1e-4 {
                    style.background_enabled = true;
                    style.background_rgb = bg_col;
                }
            }
        }
    }

    if text.is_empty() {
        text = fallback_name.to_string();
    }

    Some(TitleData {
        text,
        kind: TitleKind::Basic,
        style,
    })
}

fn parse_qt_title_html(html: &str) -> (String, TextStyle) {
    let mut style = TextStyle::default();
    let body = if let Some(b_start) = html.find("<body") {
        let after = &html[b_start..];
        after.find('>').map(|i| &after[i + 1..]).unwrap_or(html)
    } else {
        html
    };
    let body = body.split("</body>").next().unwrap_or(body);

    // Alignment from `<p align="...">`
    if let Some(pos) = body.find("align=\"") {
        let rest = &body[pos + 7..];
        if let Some(end) = rest.find('"') {
            match rest[..end].to_ascii_lowercase().as_str() {
                "left" => style.alignment = TextAlignment::Left,
                "right" => style.alignment = TextAlignment::Right,
                _ => style.alignment = TextAlignment::Center,
            }
        }
    }

    // Extract typography from first `<span style="...">`
    if let Some(sp) = body.find("<span")
        && let Some(st_pos) = body[sp..].find("style=\"")
    {
        let css_start = sp + st_pos + 7;
        if let Some(css_end) = body[css_start..].find('"') {
            let css = &body[css_start..css_start + css_end];
            for decl in css.split(';') {
                let Some((k, v)) = decl.split_once(':') else {
                    continue;
                };
                let key = k.trim().to_ascii_lowercase();
                let val = v.trim().trim_matches('\'').trim_matches('"').trim();
                match key.as_str() {
                    "font-family" if !val.is_empty() => {
                        style.font_family = Some(val.to_string());
                    }
                    "font-size" => {
                        let num_str = val.trim_end_matches("pt").trim_end_matches("px").trim();
                        if let Ok(sz) = num_str.parse::<f64>()
                            && sz.is_finite()
                            && sz > 0.0
                        {
                            style.font_size = Some(sz);
                        }
                    }
                    "font-weight" => {
                        if let Ok(w) = val.parse::<u32>() {
                            if w >= 700 {
                                style.font_style = Some("Bold".to_string());
                            } else if w >= 500 {
                                style.font_style = Some("Semibold".to_string());
                            }
                        } else if val.eq_ignore_ascii_case("bold") {
                            style.font_style = Some("Bold".to_string());
                        }
                    }
                    "color" => {
                        if let Some(rgb) = parse_hex_rgb(val) {
                            style.color_rgb = Some(rgb);
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    // Strip tags, preserving paragraph / `<br>` line breaks
    let normalized = body
        .replace("<br/>", "\n")
        .replace("<br />", "\n")
        .replace("<br>", "\n")
        .replace("</p>", "\n");
    let mut plain = String::with_capacity(normalized.len());
    let mut in_tag = false;
    for ch in normalized.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => plain.push(ch),
            _ => {}
        }
    }
    let decoded = plain
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&amp;", "&");
    let cleaned = decoded.trim().to_string();
    (cleaned, style)
}

fn parse_hex_rgb(raw: &str) -> Option<[u8; 3]> {
    let h = raw.trim().trim_start_matches('#');
    if h.len() == 6 && h.is_ascii() {
        let r = u8::from_str_radix(&h[0..2], 16).ok()?;
        let g = u8::from_str_radix(&h[2..4], 16).ok()?;
        let b = u8::from_str_radix(&h[4..6], 16).ok()?;
        Some([r, g, b])
    } else {
        None
    }
}

fn map_otio_transition(raw_name: &str, tr_type: &str, track_kind: TrackKind) -> (String, String) {
    let lower_type = tr_type.to_ascii_lowercase();
    if lower_type == "smpte_dissolve" || lower_type.is_empty() {
        if track_kind == TrackKind::Audio {
            let name = if raw_name.is_empty() {
                "Constant Power".to_string()
            } else {
                raw_name.to_string()
            };
            (name, "Constant Power".to_string())
        } else {
            let name = if raw_name.is_empty() {
                "Cross Dissolve".to_string()
            } else {
                raw_name.to_string()
            };
            (name, "AE.ADBE Cross Dissolve".to_string())
        }
    } else {
        let name = if raw_name.is_empty() {
            tr_type.to_string()
        } else {
            raw_name.to_string()
        };
        (name, tr_type.to_string())
    }
}

fn convert_frames(frames: i64, from_fps: Rational, to_fps: Rational) -> i64 {
    nle_core::convert_frames(frames, from_fps, to_fps)
}

fn guess_effect_category(match_name: &str, display_name: &str, kind: TrackKind) -> EffectCategory {
    if kind == TrackKind::Audio {
        return EffectCategory::Audio;
    }
    let s = format!(
        "{} {}",
        match_name.to_ascii_lowercase(),
        display_name.to_ascii_lowercase()
    );
    if s.contains("blur") {
        EffectCategory::Blur
    } else if s.contains("key") {
        EffectCategory::Keying
    } else if s.contains("stabiliz") {
        EffectCategory::Stabilization
    } else if s.contains("color")
        || s.contains("lumetri")
        || s.contains("grade")
        || s.contains("lut")
    {
        EffectCategory::Color
    } else if s.contains("transform") || s.contains("crop") || s.contains("motion") {
        EffectCategory::Transform
    } else if s.contains("distort") || s.contains("warp") || s.contains("pin") {
        EffectCategory::Distort
    } else if s.contains("title") || s.contains("text") {
        EffectCategory::Title
    } else {
        EffectCategory::Other
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn convert_frames_clamps_overflow_and_rejects_nonpositive_fps() {
        assert_eq!(
            convert_frames(i64::MAX, Rational::new(1, 1), Rational::new(1000, 1)),
            i64::MAX
        );
        assert_eq!(
            convert_frames(i64::MIN, Rational::new(1, 1), Rational::new(1000, 1)),
            i64::MIN
        );
        assert_eq!(
            convert_frames(50, Rational::new(0, 1), Rational::FPS_25),
            50
        );
        assert_eq!(
            convert_frames(50, Rational::new(-25, 1), Rational::FPS_25),
            50
        );
    }

    #[test]
    fn parse_otio_solid_color_uses_consistent_byte_vs_unit_scale() {
        let byte_ref = serde_json::json!({
            "parameters": { "color": [1, 128, 0] }
        });
        let sc = parse_otio_solid_color(&byte_ref);
        assert_eq!(sc.color_rgb, [1, 128, 0]);
        assert!((sc.alpha - 1.0).abs() < 1e-6);

        let byte_rgba = serde_json::json!({
            "parameters": { "color": [1, 128, 255, 128] }
        });
        let sc_rgba = parse_otio_solid_color(&byte_rgba);
        assert_eq!(sc_rgba.color_rgb, [1, 128, 255]);
        assert!((sc_rgba.alpha - (128.0 / 255.0)).abs() < 1e-4);

        let unit_ref = serde_json::json!({
            "parameters": { "color": [1.0, 0.5, 0.0, 0.5] }
        });
        let sc_unit = parse_otio_solid_color(&unit_ref);
        assert_eq!(sc_unit.color_rgb, [255, 128, 0]);
        assert!((sc_unit.alpha - 0.5).abs() < 1e-6);
    }

    #[cfg(unix)]
    #[test]
    fn otioz_extract_rejects_preexisting_dir_symlink_before_creating_subdir() {
        use std::io::Write;

        let base = std::env::temp_dir().join(format!(
            "nle_otioz_symlink_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let outside = base.join("outside");
        let dest = base.join("dest");
        fs::create_dir_all(&outside).unwrap();
        fs::create_dir_all(&dest).unwrap();

        // Pre-existing symlink `dest/media -> outside`
        std::os::unix::fs::symlink(&outside, dest.join("media")).unwrap();

        // Create a minimal .otioz archive containing `media/escape/evil.txt`
        let zip_path = base.join("bundle.otioz");
        {
            let file = fs::File::create(&zip_path).unwrap();
            let mut zw = zip::ZipWriter::new(file);
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file("content.otio", opts).unwrap();
            zw.write_all(b"{}").unwrap();
            zw.start_file("media/escape/evil.txt", opts).unwrap();
            zw.write_all(b"pwned").unwrap();
            zw.finish().unwrap();
        }

        let err = extract_otioz_media(&zip_path, &dest).unwrap_err();
        assert!(
            err.to_string().contains("Symlink"),
            "expected symlink error, got: {err}"
        );
        assert!(
            !outside.join("escape").exists(),
            "must NOT create subdirectory outside dest via pre-existing symlink"
        );
        let _ = fs::remove_dir_all(&base);
    }
}

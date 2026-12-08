pub mod bplist;
pub mod sqlite;

use crate::fcpxml::audio::{
    FcpAudioTrackPool, compose_fcp_volume_curves, map_fcp_src_channels, slice_db_curve,
};
use crate::fcpxml::color::{
    FCP_COLOR_CORRECTION_UID, invert_masks_for_outside_grade, is_fcp_color_effect_uid,
    parse_ozml_color_effect,
};
use crate::fcpxml::time::FcpTime;
use bplist::{PlistValue, parse_bplist_nskeyed};
use nle_core::{
    AiMaskKind, AlphaMode, AudioBus, BlendMode, Clip, ClipSourceKind, ColorConfig, DataLevels,
    EffectCategory, EffectInstance, EffectParameter, LumetriData, Marker, MarkerScope, MarkerType,
    MaskBlendMode, MaskGeometry, MaskKeyframe, MaskLayer, MediaAsset, MediaKind, MotionTransform,
    NleError, NleFormat, NleResult, Project, ProjectBin, ProjectReader, Rational,
    RetimeInterpolation, ScalarKeyframe, Sequence, SequenceKind, SolidColorData, SpeedKeyframe,
    SubtitleCue, SubtitleTrack, TextAlignment, TextStyle, TitleData, TitleKind, Track, TrackKind,
    Transition, eval_speed_curve, frames_to_timecode, linear_to_db, slice_speed_curve,
};
use roxmltree::Document;
use sqlite::{SqlValue, SqliteDb};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use uuid::Uuid;

pub struct FcpBundleReader;

impl ProjectReader for FcpBundleReader {
    fn format(&self) -> NleFormat {
        NleFormat::FinalCutPro
    }

    fn read_file(&self, path: &Path) -> NleResult<Project> {
        read_fcpbundle_file(path)
    }
}

/// Read a native Final Cut Pro library package (`.fcpbundle`) directly in pure Rust
/// by parsing its CoreData SQLite `CurrentVersion.fcpevent` databases and embedded
/// `NSKeyedArchiver` binary plists — without needing Final Cut Pro or FCPXML export.
pub fn read_fcpbundle_file(path: &Path) -> NleResult<Project> {
    if !path.is_dir() {
        return Err(NleError::InvalidFormat(format!(
            "Expected .fcpbundle package directory at '{}'",
            path.display()
        )));
    }

    let library_name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("Final Cut Pro Library")
        .to_string();

    let mut assets_by_id: HashMap<String, BundleAsset> = HashMap::new();
    let mut asset_order: Vec<String> = Vec::new();
    let mut containers_by_id: HashMap<String, BundleContainerDef> = HashMap::new();
    let mut container_seq_order: Vec<String> = Vec::new();
    let mut bins: Vec<ProjectBin> = Vec::new();
    let mut sequences: Vec<Sequence> = Vec::new();
    if !nle_core::local_media_probe_allowed(path) {
        return Err(NleError::Io(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            format!("Path '{}' is outside allowed media roots", path.display()),
        )));
    }
    let canon_bundle_root = fs::canonicalize(path)?;
    let within_bundle = |p: &Path| -> bool {
        fs::canonicalize(p).is_ok_and(|cp| cp.starts_with(&canon_bundle_root))
    };

    let mut primary_color_space: Option<String> = None;
    let role_map = read_library_role_map(path, &canon_bundle_root);

    // Discover Event folders inside the .fcpbundle (directories containing `CurrentVersion.fcpevent`,
    // skipping internal `__Trash`, `__Temp`, `.fcpcache`, `Motion Templates.localized`, etc.)
    let mut event_dirs: Vec<PathBuf> = fs::read_dir(path)?
        .filter_map(|e| e.ok().map(|de| de.path()))
        .filter(|p| {
            let db_path = p.join("CurrentVersion.fcpevent");
            p.is_dir()
                && !p
                    .file_name()
                    .and_then(|s| s.to_str())
                    .map(|n| n.starts_with('.') || n.starts_with("__") || n.ends_with(".localized"))
                    .unwrap_or(true)
                && db_path.is_file()
                && within_bundle(p)
                && within_bundle(&db_path)
        })
        .collect();
    event_dirs.sort();

    if event_dirs.is_empty() {
        return Err(NleError::InvalidFormat(format!(
            "No Final Cut Pro events (CurrentVersion.fcpevent) found in '{}'",
            path.display()
        )));
    }

    struct EventContext {
        event_name: String,
        bin_media_paths: Vec<String>,
        referenced_media_ids: Vec<String>,
        bin_seq_ids: Vec<String>,
        project_dirs: Vec<PathBuf>,
    }

    // Pass A: discover all Event assets + Event/subdir Compound & Multicam definitions
    // across every Event first so cross-event references resolve regardless of Event order.
    let mut event_contexts: Vec<EventContext> = Vec::with_capacity(event_dirs.len());
    let mut all_event_meta_by_id: HashMap<String, BTreeMap<String, String>> = HashMap::new();
    let mut all_event_markers_by_id: HashMap<String, Vec<Marker>> = HashMap::new();
    let mut all_event_marks_by_id: HashMap<String, (Option<i64>, Option<i64>)> = HashMap::new();
    for event_dir in &event_dirs {
        let event_name = event_dir
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("Event")
            .to_string();

        let event_db_path = event_dir.join("CurrentVersion.fcpevent");
        let ev_read = read_event_assets_and_containers(&event_db_path, event_dir, &role_map)?;
        for (mid, meta) in ev_read.meta_by_media_id {
            let entry = all_event_meta_by_id.entry(mid).or_default();
            for (k, v) in meta {
                if k == "Keywords" {
                    let existing = entry.entry(k).or_default();
                    for kw in v.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                        if !existing
                            .split(',')
                            .any(|e| e.trim().eq_ignore_ascii_case(kw))
                        {
                            if !existing.is_empty() {
                                existing.push_str(", ");
                            }
                            existing.push_str(kw);
                        }
                    }
                } else {
                    entry.entry(k).or_insert(v);
                }
            }
        }
        for (mid, markers) in ev_read.markers_by_media_id {
            let entry = all_event_markers_by_id.entry(mid).or_default();
            for m in markers {
                let dup = entry
                    .iter()
                    .any(|e| e.frame == m.frame && e.name == m.name && e.comment == m.comment);
                if !dup {
                    entry.push(m);
                }
            }
        }
        for (mid, marks) in ev_read.marks_by_media_id {
            all_event_marks_by_id.entry(mid).or_insert(marks);
        }
        let mut bin_media_paths = Vec::new();
        for a in ev_read.assets {
            if !a.path.is_empty() && !bin_media_paths.contains(&a.path) {
                bin_media_paths.push(a.path.clone());
            }
            if !assets_by_id.contains_key(&a.id) {
                asset_order.push(a.id.clone());
            }
            assets_by_id.insert(a.id.clone(), a);
        }
        let mut bin_seq_ids = Vec::new();
        for (keys, def) in ev_read.containers {
            let sid = def.sequence().id.clone();
            if !bin_seq_ids.contains(&sid) {
                bin_seq_ids.push(sid.clone());
            }
            if !container_seq_order.contains(&sid) {
                container_seq_order.push(sid.clone());
            }
            for k in keys {
                if !k.is_empty() {
                    containers_by_id.insert(k, def.clone());
                }
            }
            containers_by_id.insert(sid, def);
        }

        // Discover Project / Compound / Multicam subdirectories inside this Event
        let mut project_dirs: Vec<PathBuf> = fs::read_dir(event_dir)?
            .filter_map(|e| e.ok().map(|de| de.path()))
            .filter(|p| {
                let db_path = p.join("CurrentVersion.fcpevent");
                p.is_dir()
                    && !p
                        .file_name()
                        .and_then(|s| s.to_str())
                        .map(|n| {
                            n.starts_with('.')
                                || n.starts_with("__")
                                || matches!(
                                    n,
                                    "Original Media"
                                        | "Transcoded Media"
                                        | "Render Files"
                                        | "Analysis Files"
                                        | "Shared Items"
                                )
                        })
                        .unwrap_or(true)
                    && db_path.is_file()
                    && within_bundle(p)
                    && within_bundle(&db_path)
            })
            .collect();
        project_dirs.sort();

        // Register any standalone compound/multicam subdirectories before parsing project timelines.
        for proj_dir in &project_dirs {
            let fallback_name = proj_dir
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("Untitled");
            let proj_db_path = proj_dir.join("CurrentVersion.fcpevent");
            if let Ok(extra_defs) = read_standalone_subdir_containers(
                &proj_db_path,
                fallback_name,
                &assets_by_id,
                &role_map,
            ) {
                for (keys, def) in extra_defs {
                    let sid = def.sequence().id.clone();
                    if !bin_seq_ids.contains(&sid) {
                        bin_seq_ids.push(sid.clone());
                    }
                    if !container_seq_order.contains(&sid) {
                        container_seq_order.push(sid.clone());
                    }
                    for k in keys {
                        if !k.is_empty() {
                            containers_by_id.insert(k, def.clone());
                        }
                    }
                    containers_by_id.insert(sid, def);
                }
            }
        }

        event_contexts.push(EventContext {
            event_name,
            bin_media_paths,
            referenced_media_ids: ev_read.referenced_media_ids,
            bin_seq_ids,
            project_dirs,
        });
    }

    // Merge FFAnchoredCollection & FFMediaRep metadata, source clip markers, and selection marks
    // collected across all events onto their resolved FFAsset entries, and include cross-event
    // referenced media in each event's bin.
    for (mid, meta) in all_event_meta_by_id {
        if let Some(asset) = assets_by_id.get_mut(&mid) {
            for (k, v) in meta {
                if k == "Keywords" {
                    let existing = asset.metadata.entry(k).or_default();
                    for kw in v.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                        if !existing
                            .split(',')
                            .any(|e| e.trim().eq_ignore_ascii_case(kw))
                        {
                            if !existing.is_empty() {
                                existing.push_str(", ");
                            }
                            existing.push_str(kw);
                        }
                    }
                } else {
                    asset.metadata.entry(k).or_insert(v);
                }
            }
        }
    }
    for (mid, mut markers) in all_event_markers_by_id {
        if let Some(asset) = assets_by_id.get_mut(&mid) {
            markers.sort_by_key(|m| m.frame);
            for m in markers {
                let dup = asset
                    .markers
                    .iter()
                    .any(|e| e.frame == m.frame && e.name == m.name && e.comment == m.comment);
                if !dup {
                    asset.markers.push(m);
                }
            }
            asset.markers.sort_by_key(|m| m.frame);
        }
    }
    for (mid, (mi, mo)) in all_event_marks_by_id {
        if let Some(asset) = assets_by_id.get_mut(&mid) {
            if asset.mark_in.is_none() {
                asset.mark_in = mi;
            }
            if asset.mark_out.is_none() {
                asset.mark_out = mo;
            }
        }
    }
    for ctx in &mut event_contexts {
        for mid in &ctx.referenced_media_ids {
            if let Some(asset) = assets_by_id.get(mid)
                && !asset.path.is_empty()
                && !ctx.bin_media_paths.contains(&asset.path)
            {
                ctx.bin_media_paths.push(asset.path.clone());
            }
        }
    }

    // Pass B: read project timelines across all Events (resolving compound & multicam references).
    let mut seen_seq_ids: HashSet<String> = HashSet::new();
    for mut ctx in event_contexts {
        for proj_dir in &ctx.project_dirs {
            let proj_fallback_name = proj_dir
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("Untitled Project");
            let proj_db_path = proj_dir.join("CurrentVersion.fcpevent");
            let mut inline_compounds = Vec::new();
            if let Ok(Some((mut seq, color_space))) = read_project_sequence(
                &proj_db_path,
                proj_fallback_name,
                &assets_by_id,
                &containers_by_id,
                &role_map,
                &mut inline_compounds,
            ) {
                if primary_color_space.is_none() {
                    primary_color_space = color_space;
                }
                // Duplicated projects inside an FCP event can share the same internal
                // FFAnchoredSequence identifier; guarantee a unique ID per timeline.
                if !seen_seq_ids.insert(seq.id.clone()) {
                    seq.id = Uuid::new_v4().to_string();
                    seen_seq_ids.insert(seq.id.clone());
                }
                ctx.bin_seq_ids.push(seq.id.clone());
                sequences.push(seq);
                for comp in inline_compounds {
                    if !ctx.bin_seq_ids.contains(&comp.id) {
                        ctx.bin_seq_ids.push(comp.id.clone());
                    }
                    seen_seq_ids.insert(comp.id.clone());
                    sequences.push(comp);
                }
            }
        }

        bins.push(ProjectBin {
            id: Uuid::new_v4().to_string(),
            name: ctx.event_name,
            parent_id: None,
            media_paths: ctx.bin_media_paths,
            sequence_ids: ctx.bin_seq_ids,
            label_name: None,
            label_preset_index: None,
            metadata: BTreeMap::new(),
            custom_metadata: BTreeMap::new(),
        });
    }

    // Append Event-level Compound & Multicam sequences so Resolve/Premiere/FCPXML writers
    // can resolve every CompoundClip / MulticamClip reference.
    let mut existing_seq_ids: HashSet<String> = sequences.iter().map(|s| s.id.clone()).collect();
    for sid in &container_seq_order {
        if let Some(def) = containers_by_id.get(sid)
            && existing_seq_ids.insert(def.sequence().id.clone())
        {
            sequences.push(def.sequence().clone());
        }
    }

    let media_assets: Vec<MediaAsset> = asset_order
        .iter()
        .filter_map(|id| assets_by_id.get(id))
        .map(BundleAsset::to_media_asset)
        .collect();

    let color_config = ColorConfig {
        working_space: primary_color_space.clone(),
        output_space: primary_color_space,
    };

    let mut metadata = BTreeMap::new();
    metadata.insert("fcp_source".to_string(), "fcpbundle".to_string());

    Ok(Project {
        name: library_name,
        source_format: NleFormat::FinalCutPro,
        source_path: Some(path.to_string_lossy().into_owned()),
        color_config,
        scale_to_frame_size: true,
        bins,
        media_assets,
        sequences,
        metadata,
        custom_metadata_schema: BTreeMap::new(),
        custom_metadata_types: BTreeMap::new(),
    })
}

// ── Event Graph Loader (FFAsset + FFMediaRep) ───────────────────────────

#[derive(Debug, Clone)]
struct BundleAsset {
    id: String,
    name: String,
    path: String,
    proxy_path: Option<String>,
    media_kind: MediaKind,
    has_video: bool,
    has_audio: bool,
    width: u32,
    height: u32,
    fps: Rational,
    start: FcpTime,
    duration: FcpTime,
    audio_channels: u32,
    audio_stream_channels: Vec<u32>,
    audio_sample_rate: u32,
    color_space: Option<String>,
    pixel_aspect_ratio: Option<f64>,
    mark_in: Option<i64>,
    mark_out: Option<i64>,
    markers: Vec<Marker>,
    metadata: BTreeMap<String, String>,
}

#[derive(Debug, Clone)]
enum BundleContainerDef {
    Compound(Sequence),
    Multicam {
        seq: Sequence,
        /// `angle_id -> angle display name`
        angle_names: HashMap<String, String>,
    },
}

impl BundleContainerDef {
    fn sequence(&self) -> &Sequence {
        match self {
            BundleContainerDef::Compound(seq) => seq,
            BundleContainerDef::Multicam { seq, .. } => seq,
        }
    }

    fn resolve_angle_name(&self, raw_angle: Option<&str>) -> Option<String> {
        let BundleContainerDef::Multicam { seq, angle_names } = self else {
            return None;
        };
        if let Some(raw) = raw_angle.map(str::trim).filter(|s| !s.is_empty()) {
            if let Some(name) = angle_names.get(raw) {
                return Some(name.clone());
            }
            if let Some(t) = seq
                .video_tracks
                .iter()
                .find(|t| t.name.eq_ignore_ascii_case(raw))
            {
                return Some(t.name.clone());
            }
            if let Ok(idx) = raw.parse::<usize>()
                && let Some(t) = seq.video_tracks.get(idx)
            {
                return Some(t.name.clone());
            }
            return Some(raw.to_string());
        }
        seq.video_tracks.first().map(|t| t.name.clone())
    }
}

impl BundleAsset {
    fn to_media_asset(&self) -> MediaAsset {
        let source_tc_frame = self.start.to_frames(self.fps).max(0);
        let duration_frames = if self.media_kind == MediaKind::Image {
            0
        } else {
            self.duration.to_frames(self.fps).max(0)
        };
        MediaAsset {
            id: self.id.clone(),
            name: self.name.clone(),
            path: self.path.clone(),
            proxy_path: self.proxy_path.clone(),
            audio_stream_channels: self.audio_stream_channels.clone(),
            audio_track_mappings: Vec::new(),
            media_kind: self.media_kind,
            width: if self.has_video { self.width } else { 0 },
            height: if self.has_video { self.height } else { 0 },
            frame_rate: self.fps,
            duration_frames,
            source_tc_frame,
            source_tc_string: frames_to_timecode(source_tc_frame, self.fps),
            audio_channels: self.audio_channels,
            audio_sample_rate: self.audio_sample_rate,
            color_space: self.color_space.clone(),
            video_codec: None,
            audio_codec: None,
            alpha_mode: AlphaMode::Default,
            data_levels: DataLevels::Auto,
            pixel_aspect_ratio: self.pixel_aspect_ratio,
            rotation_deg: None,
            label_name: None,
            label_preset_index: None,
            mark_in: self.mark_in,
            mark_out: self.mark_out,
            markers: self.markers.clone(),
            metadata: self.metadata.clone(),
            custom_metadata: BTreeMap::new(),
        }
    }
}

struct EventGraph {
    nodes: HashMap<i64, GraphNode>,
    children: HashMap<i64, Vec<i64>>,
}

struct GraphNode {
    pk: i64,
    ztype: String,
    zname: String,
    zident: String,
    plist: Option<PlistValue>,
}

impl EventGraph {
    fn load(db_path: &Path) -> NleResult<Self> {
        let db = SqliteDb::open(db_path)?;

        // ZCOLLECTIONMD: Z_PK(0), Z_ENT(1), Z_OPT(2), ZCOLLECTION(3), ZIDENTIFIER(4), ZDICTIONARYDATA(5)
        let mut md_by_pk: HashMap<i64, Vec<u8>> = HashMap::new();
        for (rowid, cols) in db.read_table("ZCOLLECTIONMD")? {
            let pk = cols.first().and_then(SqlValue::as_i64).unwrap_or(rowid);
            if let Some(blob) = cols.get(5).and_then(SqlValue::as_bytes) {
                md_by_pk.insert(pk, blob.to_vec());
            }
        }

        // ZCOLLECTION: Z_PK(0), Z_ENT(1), Z_OPT(2), ZFLAGS(3), ZCATALOG(4), ZMETADATA(5), ZIDENTIFIER(6), ZNAME(7), ZTYPE(8)
        let mut nodes = HashMap::new();
        for (rowid, cols) in db.read_table("ZCOLLECTION")? {
            let pk = cols.first().and_then(SqlValue::as_i64).unwrap_or(rowid);
            let md_pk = cols.get(5).and_then(SqlValue::as_i64);
            let zident = cols
                .get(6)
                .and_then(SqlValue::as_str)
                .unwrap_or("")
                .to_string();
            let zname = cols
                .get(7)
                .and_then(SqlValue::as_str)
                .unwrap_or("")
                .to_string();
            let ztype = cols
                .get(8)
                .and_then(SqlValue::as_str)
                .unwrap_or("")
                .to_string();
            let plist = md_pk
                .and_then(|mpk| md_by_pk.get(&mpk))
                .and_then(|blob| parse_bplist_nskeyed(blob));

            nodes.insert(
                pk,
                GraphNode {
                    pk,
                    ztype,
                    zname,
                    zident,
                    plist,
                },
            );
        }

        // Z_3CHILDCOLLECTIONS: Z_3PARENTCOLLECTIONS(0), Z_3CHILDCOLLECTIONS(1)
        let mut children: HashMap<i64, Vec<i64>> = HashMap::new();
        for (_rowid, cols) in db.read_table("Z_3CHILDCOLLECTIONS")? {
            if let (Some(p), Some(c)) = (
                cols.first().and_then(SqlValue::as_i64),
                cols.get(1).and_then(SqlValue::as_i64),
            ) {
                children.entry(p).or_default().push(c);
            }
        }

        Ok(Self { nodes, children })
    }

    fn named_child_items(&self, parent_pk: i64, relation_name: &str) -> Vec<i64> {
        let Some(direct) = self.children.get(&parent_pk) else {
            return Vec::new();
        };
        for &cid in direct {
            if let Some(node) = self.nodes.get(&cid)
                && node.zname == relation_name
            {
                let raw_children = self.children.get(&cid).cloned().unwrap_or_default();
                // If this NSArray carries an explicit `$order` UUID array, sort children by it!
                if let Some(order_ids) = node
                    .plist
                    .as_ref()
                    .and_then(|p| p.get("$order"))
                    .and_then(PlistValue::as_array)
                {
                    let mut by_ident: HashMap<&str, i64> = HashMap::new();
                    for &item_pk in &raw_children {
                        if let Some(item) = self.nodes.get(&item_pk)
                            && !item.zident.is_empty()
                        {
                            by_ident.insert(item.zident.as_str(), item_pk);
                        }
                    }
                    let mut ordered = Vec::with_capacity(raw_children.len());
                    let mut used = HashSet::new();
                    for oid in order_ids {
                        if let Some(s) = oid.as_str()
                            && let Some(&pk) = by_ident.get(s)
                            && used.insert(pk)
                        {
                            ordered.push(pk);
                        }
                    }
                    for pk in raw_children {
                        if used.insert(pk) {
                            ordered.push(pk);
                        }
                    }
                    return ordered;
                }
                return raw_children;
            }
        }
        Vec::new()
    }
}

struct EventReadResult {
    assets: Vec<BundleAsset>,
    containers: Vec<(Vec<String>, BundleContainerDef)>,
    meta_by_media_id: HashMap<String, BTreeMap<String, String>>,
    markers_by_media_id: HashMap<String, Vec<Marker>>,
    marks_by_media_id: HashMap<String, (Option<i64>, Option<i64>)>,
    referenced_media_ids: Vec<String>,
}

fn extract_fcp_metadata_dict(md: &PlistValue, out: &mut BTreeMap<String, String>) {
    for (plist_key, canon) in [
        ("reel", "Tape Name"),
        ("scene", "Scene"),
        ("shot", "Shot"),
        ("take", "Take"),
        ("cameraName", "Camera #"),
        ("com.apple.proapps.cameraName", "Camera #"),
        ("angle", "Angle"),
        ("cameraAngle", "Angle"),
        ("notes", "Description"),
    ] {
        if let Some(v) = md
            .get(plist_key)
            .and_then(PlistValue::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            out.entry(canon.to_string()).or_insert_with(|| v.to_string());
        }
    }
    // IPTC StarRating (e.g. still images in FFMediaRep metadata) -> canonical Rating ("1".."5").
    if let Some(rating) = md
        .get("{IPTC}.StarRating")
        .and_then(|v| v.as_f64().or_else(|| v.as_i64().map(|i| i as f64)))
        && rating.is_finite()
        && rating >= 0.5
    {
        let stars = rating.round().clamp(1.0, 5.0) as u8;
        out.entry("Rating".to_string())
            .or_insert_with(|| stars.to_string());
    }
}

fn read_event_assets_and_containers(
    event_db_path: &Path,
    event_dir: &Path,
    role_map: &HashMap<String, String>,
) -> NleResult<EventReadResult> {
    let graph = EventGraph::load(event_db_path)?;

    // Map md5Seed -> resolved path & FFMediaRep metadata (e.g. com.apple.proapps.cameraName, IPTC StarRating)
    let mut rep_paths: HashMap<String, String> = HashMap::new();
    let mut proxy_rep_paths: HashMap<String, String> = HashMap::new();
    let mut meta_by_media_id: HashMap<String, BTreeMap<String, String>> = HashMap::new();
    for node in graph.nodes.values() {
        if node.ztype != "FFMediaRep" {
            continue;
        }
        let Some(pl) = &node.plist else {
            continue;
        };
        let Some(md5) = pl.get("md5Seed").and_then(PlistValue::as_str) else {
            continue;
        };
        if let Some(md) = pl.get("metadata") {
            extract_fcp_metadata_dict(md, meta_by_media_id.entry(md5.to_string()).or_default());
        }
        let rep_type = pl.get("repType").and_then(PlistValue::as_str).unwrap_or("");
        let is_original = rep_type == "originalMediaRep" || rep_type.is_empty();
        let is_proxy = rep_type == "proxyMediaRep";

        if let Some(rel) = pl
            .get("projectRelativePath")
            .and_then(PlistValue::as_str)
            .filter(|s| !s.trim().is_empty())
        {
            let full = event_dir.join(rel);
            let full_str = full.to_string_lossy().into_owned();
            if is_proxy {
                proxy_rep_paths.insert(md5.to_string(), full_str);
            } else if is_original || !rep_paths.contains_key(md5) {
                rep_paths.insert(md5.to_string(), full_str);
            }
        }
    }

    let resolve_child_media_rep = |asset_pk: i64, relation: &str| -> Option<String> {
        for rep_pk in graph.named_child_items(asset_pk, relation) {
            let Some(rep_node) = graph.nodes.get(&rep_pk) else {
                continue;
            };
            if rep_node.ztype != "FFMediaRep" {
                continue;
            }
            if let Some(rel) = rep_node
                .plist
                .as_ref()
                .and_then(|p| p.get("projectRelativePath"))
                .and_then(PlistValue::as_str)
                .filter(|s| !s.trim().is_empty())
            {
                return Some(event_dir.join(rel).to_string_lossy().into_owned());
            }
        }
        None
    };

    // Map lowercased event keyword names to their original display casing from FFMediaEventKeyword.
    let mut keyword_casing: HashMap<String, String> = HashMap::new();
    for node in graph.nodes.values() {
        if node.ztype == "FFMediaEventKeyword"
            && let Some(kw) = node
                .plist
                .as_ref()
                .and_then(|p| p.get("name"))
                .and_then(PlistValue::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        {
            keyword_casing
                .entry(kw.to_ascii_lowercase())
                .or_insert_with(|| kw.to_string());
        }
    }

    // Collect videoProps, user-editable clip metadata, source clip markers (FFAnchoredTimeMarker),
    // Favorite/Rejected ratings (FFAnchoredFavoriteMarker), Keywords (FFAnchoredKeywordMarker),
    // and selection In/Out ranges (FFAnchoredSelectionMarker) from FFAnchoredCollection nodes.
    let mut props_by_name: HashMap<String, (u32, u32, Rational, Option<String>)> = HashMap::new();
    let mut markers_by_media_id: HashMap<String, Vec<Marker>> = HashMap::new();
    let mut marks_by_media_id: HashMap<String, (Option<i64>, Option<i64>)> = HashMap::new();
    let mut referenced_media_ids: Vec<String> = Vec::new();
    for node in graph.nodes.values() {
        if node.ztype == "FFAssetRef"
            && let Some(mid) = node
                .plist
                .as_ref()
                .and_then(|p| p.get("mediaIdentifier"))
                .and_then(PlistValue::as_str)
                .filter(|s| !s.is_empty())
            && !referenced_media_ids.iter().any(|existing| existing == mid)
        {
            referenced_media_ids.push(mid.to_string());
        }
        if node.ztype != "FFAnchoredCollection" {
            continue;
        }
        let Some(pl) = &node.plist else {
            continue;
        };
        if pl
            .get("isProject")
            .and_then(PlistValue::as_bool)
            .unwrap_or(false)
            || pl
                .get("isMultiAngle")
                .and_then(PlistValue::as_bool)
                .unwrap_or(false)
        {
            continue;
        }
        let mut clip_fps = Rational::FPS_25;
        if let Some(vp) = pl.get("videoProps")
            && let Some(parsed) = parse_video_props(vp)
        {
            clip_fps = parsed.2;
            if let Some(name) = pl.get("displayName").and_then(PlistValue::as_str) {
                props_by_name.insert(name.to_string(), parsed);
            }
        }

        // Trace containedItems -> FFAnchoredMediaComponent -> media -> FFAssetRef (mediaIdentifier)
        let mut linked_media_ids: Vec<String> = Vec::new();
        let mut clip_origin: Option<FcpTime> = None;
        let mut clip_dur: Option<FcpTime> = None;
        for comp_pk in graph.named_child_items(node.pk, "containedItems") {
            if clip_origin.is_none()
                && let Some(cnode) = graph.nodes.get(&comp_pk)
                && let Some((s, d)) = cnode
                    .plist
                    .as_ref()
                    .and_then(|p| p.get("clippedRange"))
                    .and_then(PlistValue::as_str)
                    .and_then(parse_fcp_range)
            {
                clip_origin = Some(s);
                clip_dur = Some(d);
            }
            for media_pk in graph.named_child_items(comp_pk, "media") {
                if let Some(mnode) = graph.nodes.get(&media_pk)
                    && let Some(mid) = mnode
                        .plist
                        .as_ref()
                        .and_then(|p| p.get("mediaIdentifier").or_else(|| p.get("md5String")))
                        .and_then(PlistValue::as_str)
                        .filter(|s| !s.is_empty())
                    && !linked_media_ids.iter().any(|x| x == mid)
                {
                    linked_media_ids.push(mid.to_string());
                }
            }
        }
        if linked_media_ids.is_empty() {
            continue;
        }

        let origin = clip_origin
            .or_else(|| {
                pl.get("unclippedStart")
                    .and_then(PlistValue::as_str)
                    .and_then(FcpTime::parse)
            })
            .unwrap_or(FcpTime::ZERO);

        let mut extracted = BTreeMap::new();
        if let Some(md) = pl.get("metadata") {
            extract_fcp_metadata_dict(md, &mut extracted);
        }

        // Extract anchored source clip markers, ratings, keywords, and selection marks.
        let mut clip_markers: Vec<Marker> = Vec::new();
        extract_bundle_markers(
            &graph,
            node.pk,
            origin,
            FcpTime::ZERO,
            clip_fps,
            MarkerScope::Clip,
            &mut clip_markers,
        );
        let mut has_favorite = false;
        let mut has_reject = false;
        let mut clip_keywords: Vec<String> = Vec::new();
        let mut clip_selection: Option<(Option<i64>, Option<i64>)> = None;
        let clip_dur_frames = clip_dur
            .map(|d| d.to_frames(clip_fps).max(0))
            .unwrap_or(0);

        for apk in graph.named_child_items(node.pk, "anchoredItems") {
            let Some(anode) = graph.nodes.get(&apk) else {
                continue;
            };
            let Some(apl) = &anode.plist else {
                continue;
            };
            match anode.ztype.as_str() {
                "FFAnchoredFavoriteMarker" => {
                    let cat = apl
                        .get("metadata")
                        .and_then(|m| m.get("category"))
                        .and_then(PlistValue::as_str)
                        .or_else(|| apl.get("displayName").and_then(PlistValue::as_str))
                        .unwrap_or("")
                        .trim()
                        .to_ascii_lowercase();
                    if cat == "favorite" {
                        has_favorite = true;
                    } else if cat == "reject" || cat == "rejected" {
                        has_reject = true;
                    }
                }
                "FFAnchoredKeywordMarker" => {
                    if let Some(kws) = apl
                        .get("metadata")
                        .and_then(|m| m.get("keywords"))
                        .and_then(PlistValue::as_array)
                    {
                        for kw_val in kws {
                            if let Some(raw_kw) = kw_val.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                                let display_kw = keyword_casing
                                    .get(&raw_kw.to_ascii_lowercase())
                                    .cloned()
                                    .unwrap_or_else(|| raw_kw.to_string());
                                if !clip_keywords
                                    .iter()
                                    .any(|k| k.eq_ignore_ascii_case(&display_kw))
                                {
                                    clip_keywords.push(display_kw);
                                }
                            }
                        }
                    }
                }
                "FFAnchoredSelectionMarker" => {
                    if let Some(dur_t) = apl
                        .get("duration")
                        .and_then(PlistValue::as_str)
                        .and_then(FcpTime::parse)
                    {
                        let sel_start = apl
                            .get("anchorPair")
                            .and_then(PlistValue::as_str)
                            .and_then(parse_fcp_range)
                            .map(|(_, parent_anchor)| parent_anchor)
                            .unwrap_or(origin);
                        let mi = (sel_start - origin).to_frames(clip_fps).max(0);
                        let sel_dur = dur_t.to_frames(clip_fps).max(0);
                        let mo = mi + sel_dur;
                        let is_full_clip = mi == 0
                            && (clip_dur_frames == 0 || (mo - clip_dur_frames).abs() <= 1);
                        if sel_dur > 0 && !is_full_clip {
                            clip_selection = Some((Some(mi), Some(mo)));
                        }
                    }
                }
                _ => {}
            }
        }

        if has_favorite {
            extracted
                .entry("Good Take".to_string())
                .or_insert_with(|| "true".to_string());
        }
        if has_reject && !has_favorite {
            extracted
                .entry("Hide".to_string())
                .or_insert_with(|| "true".to_string());
        }
        if !clip_keywords.is_empty() {
            extracted
                .entry("Keywords".to_string())
                .or_insert_with(|| clip_keywords.join(", "));
        }

        for mid in linked_media_ids {
            if !extracted.is_empty() {
                let entry = meta_by_media_id.entry(mid.clone()).or_default();
                for (k, v) in &extracted {
                    if k == "Keywords" {
                        let existing = entry.entry(k.clone()).or_default();
                        for kw in v.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                            if !existing
                                .split(',')
                                .any(|e| e.trim().eq_ignore_ascii_case(kw))
                            {
                                if !existing.is_empty() {
                                    existing.push_str(", ");
                                }
                                existing.push_str(kw);
                            }
                        }
                    } else {
                        entry.entry(k.clone()).or_insert_with(|| v.clone());
                    }
                }
            }
            if !clip_markers.is_empty() {
                let entry = markers_by_media_id.entry(mid.clone()).or_default();
                for m in &clip_markers {
                    let dup = entry
                        .iter()
                        .any(|e| e.frame == m.frame && e.name == m.name && e.comment == m.comment);
                    if !dup {
                        entry.push(m.clone());
                    }
                }
            }
            if let Some(sel) = clip_selection {
                marks_by_media_id.entry(mid).or_insert(sel);
            }
        }
    }

    let mut out = Vec::new();
    let mut asset_pks: Vec<i64> = graph
        .nodes
        .values()
        .filter(|n| n.ztype == "FFAsset")
        .map(|n| n.pk)
        .collect();
    asset_pks.sort();

    // Lazily scan `Original Media/` at most once per event instead of per asset.
    let mut original_media_by_stem: Option<HashMap<String, String>> = None;

    for pk in asset_pks {
        let node = &graph.nodes[&pk];
        let Some(pl) = &node.plist else {
            continue;
        };
        let id = pl
            .get("mediaIdentifier")
            .or_else(|| pl.get("md5String"))
            .and_then(PlistValue::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or(&node.zident)
            .to_string();
        if id.is_empty() {
            continue;
        }
        let name = pl
            .get("displayName")
            .and_then(PlistValue::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or(&id)
            .to_string();

        let proxy_path = resolve_child_media_rep(pk, "proxyMediaRep")
            .or_else(|| proxy_rep_paths.get(&id).cloned());

        let path = resolve_child_media_rep(pk, "originalMediaRep")
            .or_else(|| rep_paths.get(&id).cloned())
            .or_else(|| {
                // Fallback: look in Original Media/ for a file whose stem matches displayName
                let cache = original_media_by_stem
                    .get_or_insert_with(|| index_original_media_stems(event_dir));
                cache.get(&name).cloned()
            })
            .or_else(|| proxy_path.clone())
            .unwrap_or_default();

        let (start, duration) = pl
            .get("mediaRange")
            .and_then(PlistValue::as_str)
            .and_then(parse_fcp_range)
            .unwrap_or((FcpTime::ZERO, FcpTime::ZERO));

        let has_audio = pl
            .get("hasAudio")
            .and_then(PlistValue::as_bool)
            .unwrap_or(false);
        let audio_sources = pl
            .get("audioSourceCount")
            .and_then(PlistValue::as_i64)
            .unwrap_or(if has_audio { 1 } else { 0 })
            .clamp(0, 64) as u32;
        let audio_sample_rate = pl
            .get("audioSampleRate")
            .and_then(PlistValue::as_f64)
            .map(|r| r.round() as u32)
            .unwrap_or(if has_audio { 48_000 } else { 0 });

        // Count channels and per-stream widths across audioSourceDict if present (a1, a2, ...)
        let mut total_audio_ch = 0u32;
        let mut audio_stream_channels: Vec<u32> = Vec::new();
        if let Some(asd) = pl.get("audioSourceDict").and_then(PlistValue::as_dict) {
            let mut entries: Vec<(u32, &str, u32)> = asd
                .iter()
                .map(|(k, src_val)| {
                    let ord = k
                        .strip_prefix('a')
                        .and_then(|n| n.parse::<u32>().ok())
                        .unwrap_or(u32::MAX);
                    let ch = src_val
                        .get("FFMediaAudioSourceChannelCountKey")
                        .and_then(PlistValue::as_i64)
                        .unwrap_or(1)
                        .clamp(1, 64) as u32;
                    (ord, k.as_str(), ch)
                })
                .collect();
            entries.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(b.1)));
            for (_, _, ch) in entries.into_iter().take(64) {
                total_audio_ch = total_audio_ch.saturating_add(ch).min(64);
                audio_stream_channels.push(ch);
            }
        }
        let per_source_ch = pl
            .get("audioChannelCount")
            .and_then(PlistValue::as_i64)
            .filter(|&c| c > 0)
            .map(|c| c.clamp(1, 64) as u32);
        let audio_channels = if !has_audio {
            0
        } else if total_audio_ch > 0 {
            total_audio_ch.min(64)
        } else if let Some(ch) = per_source_ch {
            let srcs = audio_sources.clamp(1, 64);
            audio_stream_channels = vec![ch; srcs as usize];
            ch.saturating_mul(srcs).min(64)
        } else {
            let ch = audio_sources.clamp(2, 64);
            audio_stream_channels = vec![ch];
            ch
        };

        let fmt_name = pl
            .get("videoFormatName")
            .and_then(PlistValue::as_str)
            .unwrap_or("");
        let (width, height, fps, color_space) = parse_video_format_name(fmt_name)
            .or_else(|| props_by_name.get(&name).cloned())
            .unwrap_or((1920, 1080, Rational::FPS_25, None));
        let pixel_aspect_ratio = match (width, height) {
            // Standard broadcast HD anamorphic 16:9 raster formats (AVC-Intra 50 / HDV / DVCPRO HD)
            (1440, 1080) | (960, 720) if fmt_name.contains("1440x1080") || fmt_name.contains("960x720") || path.to_ascii_lowercase().ends_with(".mxf") => {
                Some(4.0 / 3.0)
            }
            (1280, 1080) if fmt_name.contains("1280x1080") || path.to_ascii_lowercase().ends_with(".mxf") => {
                Some(1.5)
            }
            _ => None,
        };

        let is_image_ext = Path::new(&path)
            .extension()
            .and_then(|s| s.to_str())
            .map(|ext| {
                matches!(
                    ext.to_ascii_lowercase().as_str(),
                    "png"
                        | "jpg"
                        | "jpeg"
                        | "tif"
                        | "tiff"
                        | "psd"
                        | "bmp"
                        | "webp"
                        | "heic"
                        | "exr"
                )
            })
            .unwrap_or(false);
        let is_audio_only_ext = Path::new(&path)
            .extension()
            .and_then(|s| s.to_str())
            .map(|ext| {
                matches!(
                    ext.to_ascii_lowercase().as_str(),
                    "wav" | "aif" | "aiff" | "mp3" | "m4a" | "aac" | "flac" | "ogg"
                )
            })
            .unwrap_or(false);

        let has_video = !is_audio_only_ext;
        let media_kind = if is_image_ext || (has_video && duration == FcpTime::ZERO && !has_audio) {
            MediaKind::Image
        } else if has_video {
            MediaKind::Video
        } else if has_audio {
            MediaKind::Audio
        } else {
            MediaKind::Unknown
        };

        let mut asset_meta = BTreeMap::new();
        if let Some(ev_meta) = meta_by_media_id.get(&id) {
            asset_meta.extend(ev_meta.clone());
        }
        if let Some(md) = pl.get("metadata") {
            extract_fcp_metadata_dict(md, &mut asset_meta);
        }
        extract_fcp_metadata_dict(pl, &mut asset_meta);

        let mut asset_markers = markers_by_media_id.get(&id).cloned().unwrap_or_default();
        asset_markers.sort_by_key(|m| m.frame);
        let (asset_mark_in, asset_mark_out) =
            marks_by_media_id.get(&id).copied().unwrap_or((None, None));

        out.push(BundleAsset {
            id,
            name,
            path,
            proxy_path,
            media_kind,
            has_video,
            has_audio,
            width,
            height,
            fps,
            start,
            duration,
            audio_channels,
            audio_stream_channels,
            audio_sample_rate,
            color_space,
            pixel_aspect_ratio,
            mark_in: asset_mark_in,
            mark_out: asset_mark_out,
            markers: asset_markers,
            metadata: asset_meta,
        });
    }

    let local_assets: HashMap<String, BundleAsset> =
        out.iter().map(|a| (a.id.clone(), a.clone())).collect();
    let containers = extract_graph_container_defs(&graph, None, &local_assets, role_map);

    Ok(EventReadResult {
        assets: out,
        containers,
        meta_by_media_id,
        markers_by_media_id,
        marks_by_media_id,
        referenced_media_ids,
    })
}

fn read_standalone_subdir_containers(
    db_path: &Path,
    fallback_name: &str,
    assets_by_id: &HashMap<String, BundleAsset>,
    role_map: &HashMap<String, String>,
) -> NleResult<Vec<(Vec<String>, BundleContainerDef)>> {
    let graph = EventGraph::load(db_path)?;
    // Skip regular project timelines (`isProject == true`) here; those are read in pass 2.
    let has_project_root = graph.nodes.values().any(|n| {
        n.ztype == "FFAnchoredCollection"
            && n.plist
                .as_ref()
                .and_then(|p| p.get("isProject"))
                .and_then(PlistValue::as_bool)
                .unwrap_or(false)
    });
    if has_project_root {
        return Ok(Vec::new());
    }
    Ok(extract_graph_container_defs(
        &graph,
        Some(fallback_name),
        assets_by_id,
        role_map,
    ))
}

/// Discover compound clip (`SequenceKind::CompoundClip`) and multicam clip
/// (`SequenceKind::MulticamClip`) definitions inside a CoreData `EventGraph`.
fn extract_graph_container_defs(
    graph: &EventGraph,
    fallback_name: Option<&str>,
    assets_by_id: &HashMap<String, BundleAsset>,
    role_map: &HashMap<String, String>,
) -> Vec<(Vec<String>, BundleContainerDef)> {
    let mut defs: Vec<(Vec<String>, BundleContainerDef)> = Vec::new();
    let mut consumed_pks: HashSet<i64> = HashSet::new();

    // Map any FFAnchoredCollection PK -> parent FFAnchoredSequence identifiers (if wrapped)
    let mut parent_seq_keys: HashMap<i64, Vec<String>> = HashMap::new();
    let mut parent_seq_names: HashMap<i64, String> = HashMap::new();
    for node in graph.nodes.values() {
        if matches!(
            node.ztype.as_str(),
            "FFAnchoredSequence" | "FFCompoundClip" | "FFMulticamMedia" | "FFMediaEventProject"
        ) {
            let mut keys = Vec::new();
            if !node.zident.is_empty() {
                keys.push(node.zident.clone());
            }
            if let Some(mid) = node
                .plist
                .as_ref()
                .and_then(|p| p.get("mediaIdentifier").or_else(|| p.get("uid")))
                .and_then(PlistValue::as_str)
                .filter(|s| !s.is_empty())
            {
                keys.push(mid.to_string());
            }
            let pname = node
                .plist
                .as_ref()
                .and_then(|p| p.get("displayName"))
                .and_then(PlistValue::as_str)
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string());

            for rel in [
                "primaryObject",
                "anchoredCollection",
                "rootCollection",
                "sequence",
                "containedItems",
            ] {
                for cpk in graph.named_child_items(node.pk, rel) {
                    parent_seq_keys.entry(cpk).or_default().extend(keys.clone());
                    if let Some(ref pn) = pname {
                        parent_seq_names.entry(cpk).or_insert_with(|| pn.clone());
                    }
                }
            }
            if let Some(direct) = graph.children.get(&node.pk) {
                for &cpk in direct {
                    if graph
                        .nodes
                        .get(&cpk)
                        .is_some_and(|n| n.ztype == "FFAnchoredCollection")
                    {
                        parent_seq_keys.entry(cpk).or_default().extend(keys.clone());
                        if let Some(ref pn) = pname {
                            parent_seq_names.entry(cpk).or_insert_with(|| pn.clone());
                        }
                    }
                }
            }
        }
    }

    let mut all_pks: Vec<i64> = graph.nodes.keys().copied().collect();
    all_pks.sort();

    // Pass 1: Multicam definitions:
    // - Real FCP 11: FFAnchoredCollection with `isMultiAngle == true`, containing an
    //   FFAnchoredGapGeneratorComponent whose `anchoredItems` are per-angle FFAnchoredCollection
    //   spines (`isSpine == true`, `anchoredLane = 1, 2, ...`, `angleID = "..."`).
    // - Legacy/synthetic: FFMulticamMedia / FFAnchoredMulticam / FFAnchoredCollection with
    //   `angles` or `FFAnchoredAngle` children.
    for &pk in &all_pks {
        let Some(node) = graph.nodes.get(&pk) else {
            continue;
        };
        let is_project = node
            .plist
            .as_ref()
            .and_then(|p| p.get("isProject"))
            .and_then(PlistValue::as_bool)
            .unwrap_or(false);
        if is_project {
            continue;
        }
        let is_multi_angle = node
            .plist
            .as_ref()
            .and_then(|p| p.get("isMultiAngle"))
            .and_then(PlistValue::as_bool)
            .unwrap_or(false);
        let mut angle_entries: Vec<(i64, Option<FcpTime>)> = graph
            .named_child_items(pk, "angles")
            .into_iter()
            .map(|apk| (apk, None))
            .collect();
        let mut gap_pks_to_consume: Vec<i64> = Vec::new();
        for cpk in graph.named_child_items(pk, "containedItems") {
            let Some(cnode) = graph.nodes.get(&cpk) else {
                continue;
            };
            if cnode.ztype == "FFAnchoredAngle" && !angle_entries.iter().any(|(a, _)| *a == cpk) {
                angle_entries.push((cpk, None));
            } else if is_multi_angle && cnode.ztype == "FFAnchoredGapGeneratorComponent" {
                gap_pks_to_consume.push(cpk);
                let gap_start = cnode
                    .plist
                    .as_ref()
                    .and_then(|p| p.get("clippedRange"))
                    .and_then(PlistValue::as_str)
                    .and_then(parse_fcp_range)
                    .map(|(s, _)| s)
                    .unwrap_or(FcpTime::ZERO);
                let mut lane_angles: Vec<(i64, i64, Option<FcpTime>)> = Vec::new();
                for apk in graph.named_child_items(cpk, "anchoredItems") {
                    let Some(anode) = graph.nodes.get(&apk) else {
                        continue;
                    };
                    if anode.ztype != "FFAnchoredCollection" {
                        continue;
                    }
                    let apl = anode.plist.as_ref();
                    let lane = apl
                        .and_then(|p| p.get("anchoredLane"))
                        .and_then(PlistValue::as_i64)
                        .unwrap_or(1);
                    if lane == 999999 {
                        continue;
                    }
                    let is_spine = apl
                        .and_then(|p| p.get("isSpine"))
                        .and_then(PlistValue::as_bool)
                        .unwrap_or(false);
                    let has_angle_id = apl
                        .and_then(|p| p.get("angleID"))
                        .and_then(PlistValue::as_str)
                        .is_some_and(|s| !s.is_empty());
                    if is_spine || has_angle_id {
                        let rel_offset = apl
                            .and_then(|p| p.get("anchorPair"))
                            .and_then(PlistValue::as_str)
                            .and_then(parse_fcp_range)
                            .map(|(child_anchor, parent_anchor)| {
                                (parent_anchor - gap_start) - child_anchor
                            });
                        lane_angles.push((lane, apk, rel_offset));
                    }
                }
                lane_angles.sort_by_key(|(lane, apk, _)| (*lane, *apk));
                for (_, apk, rel_off) in lane_angles {
                    if !angle_entries.iter().any(|(a, _)| *a == apk) {
                        angle_entries.push((apk, rel_off));
                    }
                }
            }
        }
        let is_mc_node = is_multi_angle
            || matches!(
                node.ztype.as_str(),
                "FFMulticamMedia" | "FFAnchoredMulticam"
            )
            || !angle_entries.is_empty()
            || node
                .plist
                .as_ref()
                .and_then(|p| p.get("isMulticam"))
                .and_then(PlistValue::as_bool)
                .unwrap_or(false);
        if !is_mc_node || angle_entries.is_empty() {
            continue;
        }

        consumed_pks.insert(pk);
        for gpk in gap_pks_to_consume {
            consumed_pks.insert(gpk);
        }
        for &(apk, _) in &angle_entries {
            consumed_pks.insert(apk);
        }

        let pl = node.plist.as_ref();
        let name = pl
            .and_then(|p| p.get("displayName"))
            .and_then(PlistValue::as_str)
            .filter(|s| !s.is_empty())
            .or_else(|| parent_seq_names.get(&pk).map(String::as_str))
            .or(fallback_name)
            .unwrap_or("Multicam Clip")
            .to_string();

        let mut keys = parent_seq_keys.get(&pk).cloned().unwrap_or_default();
        if !node.zident.is_empty() && !keys.contains(&node.zident) {
            keys.push(node.zident.clone());
        }
        if let Some(mid) = pl
            .and_then(|p| p.get("mediaIdentifier").or_else(|| p.get("uid")))
            .and_then(PlistValue::as_str)
            .filter(|s| !s.is_empty())
            && !keys.contains(&mid.to_string())
        {
            keys.push(mid.to_string());
        }
        let seq_id = keys
            .first()
            .cloned()
            .unwrap_or_else(|| Uuid::new_v4().to_string());

        let (width, height, fps, _) = pl
            .and_then(|p| p.get("videoProps"))
            .and_then(parse_video_props)
            .unwrap_or((1920, 1080, Rational::FPS_25, None));
        let tc_start = pl
            .and_then(|p| p.get("unclippedStart"))
            .and_then(PlistValue::as_str)
            .and_then(FcpTime::parse)
            .or_else(|| {
                pl.and_then(|p| p.get("mediaRange"))
                    .and_then(PlistValue::as_str)
                    .and_then(parse_fcp_range)
                    .map(|(s, _)| s)
            })
            .unwrap_or(FcpTime::ZERO);

        let mut video_tracks = Vec::new();
        let mut audio_tracks = Vec::new();
        let mut angle_names = HashMap::new();
        let mut markers = Vec::new();
        let mut next_id = 1usize;
        let empty_containers = HashMap::new();
        let mut extra_seqs = Vec::new();

        for (idx, &(apk, rel_off)) in angle_entries.iter().enumerate() {
            let Some(anode) = graph.nodes.get(&apk) else {
                continue;
            };
            let apl = anode.plist.as_ref();
            let angle_name = apl
                .and_then(|p| p.get("displayName").or_else(|| p.get("angleName")))
                .and_then(PlistValue::as_str)
                .filter(|s| !s.is_empty())
                .or_else(|| (!anode.zname.is_empty()).then_some(anode.zname.as_str()))
                .map(|s| s.to_string())
                .unwrap_or_else(|| format!("Camera {}", idx + 1));

            for aid_opt in [
                apl.and_then(|p| p.get("angleID"))
                    .and_then(PlistValue::as_str),
                apl.and_then(|p| p.get("mediaIdentifier"))
                    .and_then(PlistValue::as_str),
                (!anode.zident.is_empty()).then_some(anode.zident.as_str()),
            ] {
                if let Some(aid) = aid_opt.filter(|s| !s.is_empty()) {
                    angle_names.insert(aid.to_string(), angle_name.clone());
                }
            }

            let angle_start = rel_off.map(|off| tc_start + off).unwrap_or(tc_start);
            let mut tb = BundleTrackBuilder::new(width, height, fps, tc_start, role_map.clone());
            walk_bundle_spine_items(
                graph,
                apk,
                angle_start,
                0,
                assets_by_id,
                &empty_containers,
                &mut tb,
                &mut markers,
                &mut extra_seqs,
                &mut next_id,
            );
            let (mut vt, at, _st, _buses) = tb.finish();
            let v_clips = if !vt.is_empty() {
                vt.remove(0).clips
            } else {
                Vec::new()
            };
            video_tracks.push(Track {
                index: idx + 1,
                kind: TrackKind::Video,
                name: angle_name.clone(),
                enabled: true,
                locked: false,
                muted: false,
                solo: false,
                audio_channels: 0,
                output_bus_id: None,
                extra_output_bus_ids: Vec::new(),
                send_bus_ids: Vec::new(),
                volume_db: 0.0,
                pan: 0.0,
                clips: v_clips,
                transitions: Vec::new(),
                markers: Vec::new(),
            });
            for mut a_track in at {
                if a_track.clips.is_empty() {
                    continue;
                }
                a_track.index = audio_tracks.len() + 1;
                a_track.name = angle_name.clone();
                audio_tracks.push(a_track);
            }
        }

        let mut seq = Sequence {
            id: seq_id,
            name,
            kind: SequenceKind::MulticamClip,
            width,
            height,
            frame_rate: fps,
            duration_frames: 0,
            start_tc_frame: tc_start.to_frames(fps).max(0),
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
        defs.push((keys, BundleContainerDef::Multicam { seq, angle_names }));
    }

    // Pass 2: Compound clip definitions (FFAnchoredCollection with isCompoundClip==true or nested timeline items)
    let mut existing_containers: HashMap<String, BundleContainerDef> = HashMap::new();
    for (keys, def) in &defs {
        for k in keys {
            existing_containers.insert(k.clone(), def.clone());
        }
        existing_containers.insert(def.sequence().id.clone(), def.clone());
    }

    // Determine which FFAnchoredCollection nodes are children of another container's containedItems/anchoredItems
    let mut nested_collection_pks: HashSet<i64> = HashSet::new();
    for node in graph.nodes.values() {
        if matches!(
            node.ztype.as_str(),
            "FFAnchoredCollection"
                | "FFAnchoredAngle"
                | "FFAnchoredClip"
                | "FFAnchoredGapGeneratorComponent"
        ) {
            for cpk in graph.named_child_items(node.pk, "containedItems") {
                nested_collection_pks.insert(cpk);
            }
            for cpk in graph.named_child_items(node.pk, "anchoredItems") {
                nested_collection_pks.insert(cpk);
            }
        }
    }

    for &pk in &all_pks {
        if consumed_pks.contains(&pk) || nested_collection_pks.contains(&pk) {
            continue;
        }
        let Some(node) = graph.nodes.get(&pk) else {
            continue;
        };
        if node.ztype != "FFAnchoredCollection" {
            continue;
        }
        let pl = node.plist.as_ref();
        if pl
            .and_then(|p| p.get("isProject"))
            .and_then(PlistValue::as_bool)
            .unwrap_or(false)
            || pl
                .and_then(|p| p.get("isMultiAngle"))
                .and_then(PlistValue::as_bool)
                .unwrap_or(false)
            || pl
                .and_then(|p| p.get("isSpine"))
                .and_then(PlistValue::as_bool)
                .unwrap_or(false)
        {
            continue;
        }
        let contained = graph.named_child_items(pk, "containedItems");
        let has_timeline_children = contained.iter().any(|cpk| {
            graph.nodes.get(cpk).is_some_and(|n| {
                matches!(
                    n.ztype.as_str(),
                    "FFAnchoredCollection"
                        | "FFAnchoredAngle"
                        | "FFAnchoredClip"
                        | "FFAnchoredGapGeneratorComponent"
                        | "FFAnchoredTransition"
                        | "FFAnchoredMulticamComponent"
                )
            })
        });
        let explicit_compound = pl
            .and_then(|p| p.get("isCompoundClip"))
            .and_then(PlistValue::as_bool)
            .unwrap_or(false);
        if !explicit_compound && !has_timeline_children {
            continue;
        }

        let name = pl
            .and_then(|p| p.get("displayName"))
            .and_then(PlistValue::as_str)
            .filter(|s| !s.is_empty())
            .or_else(|| parent_seq_names.get(&pk).map(String::as_str))
            .or(fallback_name)
            .unwrap_or("Compound Clip")
            .to_string();

        let mut keys = parent_seq_keys.get(&pk).cloned().unwrap_or_default();
        if !node.zident.is_empty() && !keys.contains(&node.zident) {
            keys.push(node.zident.clone());
        }
        if let Some(mid) = pl
            .and_then(|p| p.get("mediaIdentifier").or_else(|| p.get("uid")))
            .and_then(PlistValue::as_str)
            .filter(|s| !s.is_empty())
            && !keys.contains(&mid.to_string())
        {
            keys.push(mid.to_string());
        }
        let seq_id = keys
            .first()
            .cloned()
            .unwrap_or_else(|| Uuid::new_v4().to_string());

        let (width, height, fps, _) = pl
            .and_then(|p| p.get("videoProps"))
            .and_then(parse_video_props)
            .unwrap_or((1920, 1080, Rational::FPS_25, None));
        let tc_start = pl
            .and_then(|p| p.get("unclippedStart"))
            .and_then(PlistValue::as_str)
            .and_then(FcpTime::parse)
            .or_else(|| {
                pl.and_then(|p| p.get("mediaRange"))
                    .and_then(PlistValue::as_str)
                    .and_then(parse_fcp_range)
                    .map(|(s, _)| s)
            })
            .unwrap_or(FcpTime::ZERO);

        let mut tb = BundleTrackBuilder::new(width, height, fps, tc_start, role_map.clone());
        let mut markers = Vec::new();
        let mut extra_seqs = Vec::new();
        let mut next_id = 1usize;
        extract_bundle_markers(
            graph,
            pk,
            tc_start,
            tc_start,
            fps,
            MarkerScope::Sequence,
            &mut markers,
        );
        walk_bundle_spine_items(
            graph,
            pk,
            tc_start,
            0,
            assets_by_id,
            &existing_containers,
            &mut tb,
            &mut markers,
            &mut extra_seqs,
            &mut next_id,
        );
        let (video_tracks, audio_tracks, subtitle_tracks, audio_buses) = tb.finish();
        let mut seq = Sequence {
            id: seq_id,
            name,
            kind: SequenceKind::CompoundClip,
            width,
            height,
            frame_rate: fps,
            duration_frames: 0,
            start_tc_frame: tc_start.to_frames(fps).max(0),
            mark_in: None,
            mark_out: None,
            video_tracks,
            audio_tracks,
            subtitle_tracks,
            audio_buses,
            markers,
            metadata: BTreeMap::new(),
        };
        seq.duration_frames = seq.computed_duration_frames();
        let def = BundleContainerDef::Compound(seq);
        for k in &keys {
            existing_containers.insert(k.clone(), def.clone());
        }
        existing_containers.insert(def.sequence().id.clone(), def.clone());
        defs.push((keys, def));
    }

    defs
}

fn index_original_media_stems(event_dir: &Path) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let om = event_dir.join("Original Media");
    let Ok(entries) = fs::read_dir(om) else {
        return map;
    };
    for e in entries.filter_map(|e| e.ok()) {
        let p = e.path();
        if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
            map.entry(stem.to_string())
                .or_insert_with(|| p.to_string_lossy().into_owned());
        }
    }
    map
}

// ── Library Role Set Loader (`CurrentVersion.flexolibrary`) ──────────────

/// Parse `FFLibrary.roleSetData` inside `<bundle>/CurrentVersion.flexolibrary` into a
/// `roleUID -> canonical FCP role string` map (e.g. `"music.music-1"`, `"effects.effects-1"`,
/// `"dialogue.dialogue-2"`, `"Custom Sound Role"`).
fn read_library_role_map(bundle_path: &Path, canon_bundle_root: &Path) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let lib_db_path = bundle_path.join("CurrentVersion.flexolibrary");
    if !lib_db_path.is_file() {
        return map;
    }
    if !fs::canonicalize(&lib_db_path).is_ok_and(|cp| cp.starts_with(canon_bundle_root)) {
        return map;
    }
    let Ok(graph) = EventGraph::load(&lib_db_path) else {
        return map;
    };
    for node in graph.nodes.values() {
        if node.ztype != "FFLibrary" {
            continue;
        }
        let Some(role_bytes) = node
            .plist
            .as_ref()
            .and_then(|p| p.get("roleSetData"))
            .and_then(PlistValue::as_bytes)
        else {
            continue;
        };
        let Some(PlistValue::Array(main_roles)) = parse_bplist_nskeyed(role_bytes) else {
            continue;
        };
        for role_val in main_roles {
            let Some(main_name) = role_val
                .get("name")
                .and_then(PlistValue::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            if let Some(uid) = role_val
                .get("uuid")
                .and_then(PlistValue::as_str)
                .filter(|s| !s.is_empty())
            {
                map.insert(uid.to_string(), main_name.to_string());
            }
            if let Some(sub_roles) = role_val.get("subRoles").and_then(PlistValue::as_array) {
                for sub in sub_roles {
                    let Some(sub_uid) = sub
                        .get("uuid")
                        .and_then(PlistValue::as_str)
                        .filter(|s| !s.is_empty())
                    else {
                        continue;
                    };
                    let custom_name = sub
                        .get("name")
                        .and_then(PlistValue::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty());
                    let is_sys = sub
                        .get("isSystemGeneratedSubRole")
                        .and_then(PlistValue::as_bool)
                        .unwrap_or(false);
                    let sys_idx = sub
                        .get("systemGeneratedSubRoleIndex")
                        .and_then(PlistValue::as_i64)
                        .unwrap_or(0)
                        .max(0);
                    let resolved = if let Some(cn) = custom_name {
                        format!("{main_name}.{cn}")
                    } else if is_sys {
                        format!("{main_name}.{main_name}-{}", sys_idx + 1)
                    } else {
                        main_name.to_string()
                    };
                    map.insert(sub_uid.to_string(), resolved);
                }
            }
        }
    }
    map
}

// ── Project Sequence Loader ─────────────────────────────────────────────

fn read_project_sequence(
    proj_db_path: &Path,
    fallback_name: &str,
    assets_by_id: &HashMap<String, BundleAsset>,
    containers_by_id: &HashMap<String, BundleContainerDef>,
    role_map: &HashMap<String, String>,
    inline_compounds: &mut Vec<Sequence>,
) -> NleResult<Option<(Sequence, Option<String>)>> {
    let graph = EventGraph::load(proj_db_path)?;

    // Locate root project FFAnchoredCollection (`isProject == true`)
    let Some(root_col) = graph.nodes.values().find(|n| {
        n.ztype == "FFAnchoredCollection"
            && n.plist
                .as_ref()
                .and_then(|p| p.get("isProject"))
                .and_then(PlistValue::as_bool)
                .unwrap_or(false)
    }) else {
        return Ok(None);
    };

    let root_pl = root_col.plist.as_ref();
    let seq_name = root_pl
        .and_then(|p| p.get("displayName"))
        .and_then(PlistValue::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            graph
                .nodes
                .values()
                .find(|n| n.ztype == "FFAnchoredSequence")
                .and_then(|n| n.plist.as_ref())
                .and_then(|p| p.get("displayName"))
                .and_then(PlistValue::as_str)
        })
        .unwrap_or(fallback_name)
        .to_string();

    let seq_id = graph
        .nodes
        .values()
        .find(|n| n.ztype == "FFAnchoredSequence")
        .map(|n| {
            if !n.zident.is_empty() {
                n.zident.clone()
            } else {
                Uuid::new_v4().to_string()
            }
        })
        .unwrap_or_else(|| Uuid::new_v4().to_string());

    let (width, height, seq_fps, color_space) = root_pl
        .and_then(|p| p.get("videoProps"))
        .and_then(parse_video_props)
        .unwrap_or((1920, 1080, Rational::FPS_25, None));

    let tc_start = graph
        .nodes
        .values()
        .find(|n| n.ztype == "FFSequenceInfo")
        .and_then(|n| n.plist.as_ref())
        .and_then(|p| p.get("mediaRange"))
        .and_then(PlistValue::as_str)
        .and_then(parse_fcp_range)
        .map(|(s, _)| s)
        .or_else(|| {
            root_pl
                .and_then(|p| p.get("unclippedStart"))
                .and_then(PlistValue::as_str)
                .and_then(FcpTime::parse)
        })
        .unwrap_or(FcpTime::ZERO);

    let mut builder = BundleTrackBuilder::new(width, height, seq_fps, tc_start, role_map.clone());
    let mut markers = Vec::new();
    let mut next_id = 1usize;

    // Extract sequence-level markers attached to the root collection
    extract_bundle_markers(
        &graph,
        root_col.pk,
        tc_start,
        tc_start,
        seq_fps,
        MarkerScope::Sequence,
        &mut markers,
    );

    // Walk primary spine `containedItems` in `$order`
    walk_bundle_spine_items(
        &graph,
        root_col.pk,
        tc_start,
        0,
        assets_by_id,
        containers_by_id,
        &mut builder,
        &mut markers,
        inline_compounds,
        &mut next_id,
    );

    let mut metadata = BTreeMap::new();
    if let Some(cs) = color_space.as_ref() {
        metadata.insert("color_space".to_string(), cs.clone());
    }
    let is_interlaced = root_pl
        .and_then(|p| p.get("videoProps"))
        .and_then(|vp| vp.get("FFVideoFormat.name"))
        .and_then(PlistValue::as_str)
        .and_then(|n| n.strip_prefix("FFVideoFormat"))
        .is_some_and(|b| {
            let core = b.split('_').next().unwrap_or(b);
            core.contains('i') && !core.contains('p')
        });
    if is_interlaced {
        metadata.insert("interlaced".to_string(), "true".to_string());
    }

    let (video_tracks, audio_tracks, subtitle_tracks, audio_buses) = builder.finish();
    let mut seq = Sequence {
        id: seq_id,
        name: seq_name,
        kind: SequenceKind::Timeline,
        width,
        height,
        frame_rate: seq_fps,
        duration_frames: 0,
        start_tc_frame: tc_start.to_frames(seq_fps).max(0),
        mark_in: None,
        mark_out: None,
        video_tracks,
        audio_tracks,
        subtitle_tracks,
        audio_buses,
        markers,
        metadata,
    };
    seq.duration_frames = seq.computed_duration_frames();
    Ok(Some((seq, color_space)))
}

#[allow(clippy::too_many_arguments)]
fn walk_bundle_spine_items(
    graph: &EventGraph,
    parent_pk: i64,
    start_offset: FcpTime,
    lane: i32,
    assets_by_id: &HashMap<String, BundleAsset>,
    containers_by_id: &HashMap<String, BundleContainerDef>,
    builder: &mut BundleTrackBuilder,
    markers: &mut Vec<Marker>,
    inline_compounds: &mut Vec<Sequence>,
    next_id: &mut usize,
) {
    if builder.walk_steps >= 200_000
        || builder.active_pks.len() >= 64
        || !builder.active_pks.insert(parent_pk)
    {
        return;
    }
    builder.walk_steps += 1;
    let spine_items = graph.named_child_items(parent_pk, "containedItems");
    let mut cursor = start_offset;
    let is_secondary = lane != 0;
    let prev_last_video_slot = builder.last_video_slot;
    builder.last_video_slot = None;

    struct DeferredBundleTransition {
        video_tr: Option<Transition>,
        audio_tr: Option<Transition>,
        is_primary_spine: bool,
    }
    let mut deferred_transitions: Vec<DeferredBundleTransition> = Vec::new();
    let mut pending_head_expand_for_next: Option<FcpTime> = None;

    for (idx, &item_pk) in spine_items.iter().enumerate() {
        let Some(item) = graph.nodes.get(&item_pk) else {
            continue;
        };
        let item_dur = item
            .plist
            .as_ref()
            .and_then(|p| p.get("clippedRange"))
            .and_then(PlistValue::as_str)
            .and_then(parse_fcp_range)
            .map(|(_, d)| d)
            .unwrap_or(FcpTime::ZERO);

        if item.ztype == "FFAnchoredTransition" {
            // Transitions sit at `cursor` and do not advance the spine cursor.
            // Determine head fade-in ("start"), tail fade-out ("end"), or cut-centered ("center").
            if item_dur.num > 0 {
                let is_media_clip = |pk: i64| {
                    graph.nodes.get(&pk).is_some_and(|n| {
                        !matches!(
                            n.ztype.as_str(),
                            "FFAnchoredGapGeneratorComponent" | "FFAnchoredTransition"
                        )
                    })
                };
                let has_prev = idx > 0 && is_media_clip(spine_items[idx - 1]);
                let has_next = idx + 1 < spine_items.len() && is_media_clip(spine_items[idx + 1]);
                let dur_frames = item_dur.to_frames(builder.seq_fps).max(1);
                let cut_frame = (cursor - builder.tc_start)
                    .to_frames(builder.seq_fps)
                    .max(0);
                let (tr_start, tr_end, alignment) = match (has_prev, has_next) {
                    (false, true) => (cut_frame, cut_frame.saturating_add(dur_frames), "start"),
                    (true, false) => (cut_frame.saturating_sub(dur_frames).max(0), cut_frame, "end"),
                    _ => {
                        let s = cut_frame
                            .saturating_sub(dur_frames.saturating_add(1) / 2)
                            .max(0);
                        (s, s.saturating_add(dur_frames), "center")
                    }
                };
                // In FCP CoreData, a head overlap transition (`has_prev == false && has_next == true`
                // with `transitionOverlapType == 1`) trims the following clip's `clippedRange` by
                // `ceil(dur_frames / 2)` frames relative to its exported FCPXML head.
                let overlap_type = item
                    .plist
                    .as_ref()
                    .and_then(|p| p.get("transitionOverlapType"))
                    .and_then(PlistValue::as_i64)
                    .unwrap_or(0);
                if !has_prev && has_next && overlap_type == 1 {
                    let half_frames = dur_frames.saturating_add(1) / 2;
                    pending_head_expand_for_next =
                        Some(FcpTime::from_frames(half_frames, builder.seq_fps));
                }

                let fallback_name = item
                    .plist
                    .as_ref()
                    .and_then(|p| p.get("displayName"))
                    .and_then(PlistValue::as_str)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("Cross Dissolve")
                    .to_string();
                let (video_fx, audio_fx) = extract_bundle_transition_effects(graph, item_pk);

                let video_tr = if let Some((v_name, v_uid)) = video_fx {
                    let name = if v_name.is_empty() {
                        fallback_name.clone()
                    } else {
                        v_name
                    };
                    let effect_id = if v_uid.is_empty() {
                        name.clone()
                    } else {
                        format!("{name} ({v_uid})")
                    };
                    Some(Transition {
                        name,
                        effect_id,
                        start_frame: tr_start,
                        end_frame: tr_end.max(tr_start.saturating_add(1)),
                        alignment: alignment.to_string(),
                        ..Default::default()
                    })
                } else if audio_fx.is_none() {
                    Some(Transition {
                        name: fallback_name.clone(),
                        effect_id: fallback_name,
                        start_frame: tr_start,
                        end_frame: tr_end.max(tr_start.saturating_add(1)),
                        alignment: alignment.to_string(),
                        ..Default::default()
                    })
                } else {
                    None
                };

                let audio_tr = audio_fx.map(|(a_name, a_uid)| {
                    let name = if a_name.is_empty() {
                        "Audio Crossfade".to_string()
                    } else {
                        a_name
                    };
                    let effect_id = if a_uid.is_empty() {
                        name.clone()
                    } else {
                        format!("{name} ({a_uid})")
                    };
                    Transition {
                        name,
                        effect_id,
                        start_frame: tr_start,
                        end_frame: tr_end.max(tr_start.saturating_add(1)),
                        alignment: alignment.to_string(),
                        ..Default::default()
                    }
                });

                deferred_transitions.push(DeferredBundleTransition {
                    video_tr,
                    audio_tr,
                    is_primary_spine: !is_secondary,
                });
            }
            continue;
        }

        let head_expand = pending_head_expand_for_next.take();
        let actual_expand = if let Some(exp) = head_expand {
            // Clamp head expansion to available pre-roll before `clippedRange.start`
            let avail = item
                .plist
                .as_ref()
                .and_then(|p| {
                    let (cs, _) = p
                        .get("clippedRange")
                        .and_then(PlistValue::as_str)
                        .and_then(parse_fcp_range)?;
                    let us = p
                        .get("unclippedStart")
                        .and_then(PlistValue::as_str)
                        .and_then(FcpTime::parse)?;
                    let diff = cs - us;
                    (diff.as_seconds() > 1e-4).then_some(diff)
                })
                .unwrap_or(FcpTime::ZERO);
            if avail.as_seconds() > 1e-4 {
                if avail.as_seconds() < exp.as_seconds() {
                    avail
                } else {
                    exp
                }
            } else {
                FcpTime::ZERO
            }
        } else {
            FcpTime::ZERO
        };
        if actual_expand.as_seconds() > 1e-4 {
            builder.pending_head_expand = Some(actual_expand);
        }

        parse_bundle_item(
            graph,
            item_pk,
            cursor,
            lane,
            assets_by_id,
            containers_by_id,
            builder,
            markers,
            inline_compounds,
            next_id,
        );
        builder.pending_head_expand = None;
        if item_dur.num > 0 {
            cursor = cursor + item_dur + actual_expand;
        }
    }

    let spine_video_slot = builder.last_video_slot;
    builder.last_video_slot = prev_last_video_slot.or(spine_video_slot);

    for dt in deferred_transitions {
        if let Some(vtr) = dt.video_tr {
            let v_idx = if is_secondary {
                spine_video_slot.unwrap_or_else(|| lane.max(0) as usize)
            } else {
                (lane.max(0) as usize).min(256)
            };
            if !is_secondary || lane >= 0 || spine_video_slot.is_some() {
                builder.add_video_transition(v_idx, vtr);
            } else if dt.audio_tr.is_none() {
                let a_idx = (lane.unsigned_abs().saturating_sub(1)).min(256) as usize;
                builder.add_audio_transition(a_idx, vtr);
            }
        }
        if let Some(atr) = dt.audio_tr {
            // Only emit Audio Crossfade on audio-only transitions or on primary spine cuts where
            // adjacent audio clips actually meet/overlap at the cut without an explicit fade handle.
            let should_emit = if dt.is_primary_spine {
                // Verify via audio_pool clips whether audio clips actually crossfade at this cut
                builder.audio_crossfade_applies(&atr)
            } else {
                spine_video_slot.is_none()
            };
            if should_emit {
                let a_idx = if lane < 0 {
                    (lane.unsigned_abs().saturating_sub(1)).min(256) as usize
                } else {
                    0
                };
                builder.add_audio_transition(a_idx, atr);
            }
        }
    }
    builder.active_pks.remove(&parent_pk);
}

#[allow(clippy::too_many_arguments)]
fn parse_bundle_item(
    graph: &EventGraph,
    pk: i64,
    timeline_offset: FcpTime,
    lane: i32,
    assets_by_id: &HashMap<String, BundleAsset>,
    containers_by_id: &HashMap<String, BundleContainerDef>,
    tb: &mut BundleTrackBuilder,
    markers: &mut Vec<Marker>,
    inline_compounds: &mut Vec<Sequence>,
    next_id: &mut usize,
) {
    let Some(node) = graph.nodes.get(&pk) else {
        return;
    };
    let Some(pl) = &node.plist else {
        return;
    };

    let (mut clipped_start, mut clipped_dur) = pl
        .get("clippedRange")
        .and_then(PlistValue::as_str)
        .and_then(parse_fcp_range)
        .unwrap_or((FcpTime::ZERO, FcpTime::ZERO));
    if let Some(exp) = tb.pending_head_expand.take()
        && exp.as_seconds() > 1e-4
    {
        clipped_start = clipped_start - exp;
        clipped_dur = clipped_dur + exp;
    }

    match node.ztype.as_str() {
        "FFAnchoredGapGeneratorComponent" => {
            walk_bundle_anchored_items(
                graph,
                pk,
                timeline_offset,
                clipped_start,
                assets_by_id,
                containers_by_id,
                tb,
                markers,
                inline_compounds,
                next_id,
            );
        }
        "FFAnchoredCaption" => {
            let start_frame = (timeline_offset - tb.tc_start).to_frames(tb.seq_fps).max(0);
            let end_frame = (timeline_offset + clipped_dur - tb.tc_start)
                .to_frames(tb.seq_fps)
                .max(start_frame.saturating_add(1));
            let fallback_text = pl
                .get("displayName")
                .and_then(PlistValue::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            let role_key = pl
                .get("roleUID")
                .and_then(PlistValue::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or("default")
                .to_string();
            let (text, style) = extract_bundle_caption_text_and_style(graph, pk, &fallback_text);
            let cid = format!("fcpb-cap-{}", *next_id);
            *next_id += 1;
            let enabled = !pl
                .get("disabled")
                .and_then(PlistValue::as_bool)
                .unwrap_or(false);
            tb.add_subtitle_cue(
                &role_key,
                SubtitleCue {
                    id: cid,
                    start_frame,
                    end_frame,
                    text,
                    enabled,
                    style_override: None,
                },
                style,
            );
        }
        "FFAnchoredGeneratorComponent" => {
            let start_frame = (timeline_offset - tb.tc_start).to_frames(tb.seq_fps).max(0);
            let end_frame = (timeline_offset + clipped_dur - tb.tc_start)
                .to_frames(tb.seq_fps)
                .max(start_frame.saturating_add(1));
            let dur_frames = end_frame.saturating_sub(start_frame).max(1);
            let display_name = pl
                .get("displayName")
                .and_then(PlistValue::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or("Generator / Title")
                .to_string();
            let clip_enabled = !pl
                .get("disabled")
                .and_then(PlistValue::as_bool)
                .unwrap_or(false);

            let stacks = graph.named_child_items(pk, "effectStack");
            let mut is_adjustment_clip = false;
            let mut is_solid_color = false;
            let mut solid_motion_pk: Option<i64> = None;
            let mut title_motion_pk: Option<(i64, String)> = None;
            for &spk in &stacks {
                for cpk in graph.named_child_items(spk, "customEffect") {
                    let Some(cnode) = graph.nodes.get(&cpk) else {
                        continue;
                    };
                    let cpl = cnode.plist.as_ref();
                    let eff_id = cpl
                        .and_then(|p| p.get("effectID"))
                        .and_then(PlistValue::as_str)
                        .unwrap_or("");
                    let eff_type = cpl
                        .and_then(|p| p.get("effectType"))
                        .and_then(PlistValue::as_str)
                        .unwrap_or("");
                    if cnode.ztype == "FFAdjustmentEffect"
                        || eff_id == "FFAdjustmentEffect"
                        || eff_id.to_ascii_lowercase().contains("adjustment")
                    {
                        is_adjustment_clip = true;
                    } else if eff_id.contains("Solids.localized")
                        || eff_id.contains("Generators.localized/Solids")
                    {
                        is_solid_color = true;
                        if solid_motion_pk.is_none() {
                            solid_motion_pk = Some(cpk);
                        }
                    } else if cnode.ztype == "FFMotionEffect"
                        && (eff_type == "effect.video.title"
                            || eff_id.contains("Titles.localized"))
                    {
                        let tpl = cpl
                            .and_then(|p| p.get("displayName"))
                            .and_then(PlistValue::as_str)
                            .unwrap_or("Title")
                            .to_string();
                        title_motion_pk = Some((cpk, tpl));
                    }
                }
            }

            if is_adjustment_clip {
                let (motion, opacity, blend_mode, _vol, effects, lumetri_effects) =
                    extract_bundle_effects(
                        graph,
                        &stacks,
                        tb.seq_width,
                        tb.seq_height,
                        clipped_start.as_seconds(),
                        next_id,
                    );
                let (fade_in_frames, fade_out_frames) = extract_bundle_fades(pl, tb.seq_fps);
                let mut clip_markers = Vec::new();
                extract_bundle_markers(
                    graph,
                    pk,
                    clipped_start,
                    tb.tc_start,
                    tb.seq_fps,
                    MarkerScope::Clip,
                    &mut clip_markers,
                );
                let cid = format!("fcpb-adj-{}", *next_id);
                *next_id += 1;
                tb.place_video_clip(
                    lane.max(0) as usize,
                    Clip {
                        id: cid,
                        name: display_name,
                        media_id: String::new(),
                        media_path: String::new(),
                        media_kind: MediaKind::Video,
                        source_kind: ClipSourceKind::AdjustmentLayer,
                        start_frame,
                        end_frame,
                        source_in_frame: 0,
                        source_out_frame: dur_frames,
                        source_fps: tb.seq_fps,
                        source_width: tb.seq_width,
                        source_height: tb.seq_height,
                        speed_percent: 100.0,
                        enabled: clip_enabled,
                        motion,
                        opacity,
                        blend_mode,
                        fade_in_frames,
                        fade_out_frames,
                        lumetri_effects,
                        effects,
                        markers: clip_markers,
                        ..Default::default()
                    },
                );
            } else if let Some((motion_pk, tpl_name)) = title_motion_pk {
                let title_data = extract_bundle_title_data(
                    graph,
                    motion_pk,
                    &display_name,
                    &tpl_name,
                );
                let (motion, opacity, blend_mode, _vol, effects, lumetri_effects) =
                    extract_bundle_effects(
                        graph,
                        &stacks,
                        tb.seq_width,
                        tb.seq_height,
                        clipped_start.as_seconds(),
                        next_id,
                    );
                let (fade_in_frames, fade_out_frames) = extract_bundle_fades(pl, tb.seq_fps);
                let mut clip_markers = Vec::new();
                extract_bundle_markers(
                    graph,
                    pk,
                    clipped_start,
                    tb.tc_start,
                    tb.seq_fps,
                    MarkerScope::Clip,
                    &mut clip_markers,
                );
                let clip_name = title_data
                    .text
                    .lines()
                    .next()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&display_name)
                    .to_string();
                let cid = format!("fcpb-title-{}", *next_id);
                *next_id += 1;
                tb.place_video_clip(
                    lane.max(0) as usize,
                    Clip {
                        id: cid,
                        name: clip_name,
                        media_id: String::new(),
                        media_path: String::new(),
                        media_kind: MediaKind::Video,
                        source_kind: ClipSourceKind::Title,
                        title_data: Some(title_data),
                        start_frame,
                        end_frame,
                        source_in_frame: 0,
                        source_out_frame: dur_frames,
                        source_fps: tb.seq_fps,
                        source_width: tb.seq_width,
                        source_height: tb.seq_height,
                        speed_percent: 100.0,
                        enabled: clip_enabled,
                        motion,
                        opacity,
                        blend_mode,
                        fade_in_frames,
                        fade_out_frames,
                        lumetri_effects,
                        effects,
                        markers: clip_markers,
                        ..Default::default()
                    },
                );
            } else if is_solid_color {
                let (motion, opacity, blend_mode, _vol, effects, lumetri_effects) =
                    extract_bundle_effects(
                        graph,
                        &stacks,
                        tb.seq_width,
                        tb.seq_height,
                        clipped_start.as_seconds(),
                        next_id,
                    );
                let (fade_in_frames, fade_out_frames) = extract_bundle_fades(pl, tb.seq_fps);
                let mut clip_markers = Vec::new();
                extract_bundle_markers(
                    graph,
                    pk,
                    clipped_start,
                    tb.tc_start,
                    tb.seq_fps,
                    MarkerScope::Clip,
                    &mut clip_markers,
                );
                let solid_color = solid_motion_pk
                    .map(|mpk| extract_bundle_solid_color(graph, mpk))
                    .unwrap_or_default();
                let cid = format!("fcpb-solid-{}", *next_id);
                *next_id += 1;
                tb.place_video_clip(
                    lane.max(0) as usize,
                    Clip {
                        id: cid,
                        name: display_name,
                        media_id: String::new(),
                        media_path: String::new(),
                        media_kind: MediaKind::Video,
                        source_kind: ClipSourceKind::SolidColor,
                        solid_color: Some(solid_color),
                        start_frame,
                        end_frame,
                        source_in_frame: 0,
                        source_out_frame: dur_frames,
                        source_fps: tb.seq_fps,
                        source_width: tb.seq_width,
                        source_height: tb.seq_height,
                        speed_percent: 100.0,
                        enabled: clip_enabled,
                        motion,
                        opacity,
                        blend_mode,
                        fade_in_frames,
                        fade_out_frames,
                        lumetri_effects,
                        effects,
                        markers: clip_markers,
                        ..Default::default()
                    },
                );
            } else {
                markers.push(Marker {
                    frame: start_frame,
                    duration_frames: dur_frames,
                    name: format!("Generator: {display_name}"),
                    comment: format!("Final Cut Pro Generator: {display_name}"),
                    color: "Cyan".to_string(),
                    scope: MarkerScope::Sequence,
                    ..Default::default()
                });
            }
            walk_bundle_anchored_items(
                graph,
                pk,
                timeline_offset,
                clipped_start,
                assets_by_id,
                containers_by_id,
                tb,
                markers,
                inline_compounds,
                next_id,
            );
        }
        "FFAnchoredMulticamComponent" | "FFAnchoredAngle" => {
            emit_bundle_multicam_clip(
                graph,
                pk,
                pk,
                pl,
                timeline_offset,
                clipped_start,
                clipped_dur,
                lane,
                assets_by_id,
                containers_by_id,
                tb,
                markers,
                inline_compounds,
                next_id,
            );
        }
        "FFAnchoredCollection" | "FFAnchoredClip" => {
            let clip_name = pl
                .get("displayName")
                .and_then(PlistValue::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or("Clip")
                .to_string();

            let start_frame = (timeline_offset - tb.tc_start).to_frames(tb.seq_fps).max(0);
            let end_frame = (timeline_offset + clipped_dur - tb.tc_start)
                .to_frames(tb.seq_fps)
                .max(start_frame.saturating_add(1));

            let clip_vp = pl
                .get("videoProps")
                .and_then(parse_video_props)
                .map(|(w, h, f, _)| (w, h, f));
            let (mut vp_w, mut vp_h, mut vp_fps) =
                clip_vp.unwrap_or((tb.seq_width, tb.seq_height, tb.seq_fps));

            let contained = graph.named_child_items(pk, "containedItems");

            // Case A: Collection wrapping an FFAnchoredMulticamComponent
            if let Some(&mc_pk) = contained.iter().find(|&&cpk| {
                graph
                    .nodes
                    .get(&cpk)
                    .is_some_and(|n| n.ztype == "FFAnchoredMulticamComponent")
            }) {
                emit_bundle_multicam_clip(
                    graph,
                    pk,
                    mc_pk,
                    pl,
                    timeline_offset,
                    clipped_start,
                    clipped_dur,
                    lane,
                    assets_by_id,
                    containers_by_id,
                    tb,
                    markers,
                    inline_compounds,
                    next_id,
                );
                return;
            }

            // Find contained FFAnchoredMediaComponent(s) and their FFAssetRef(s), or direct
            // `media -> FFClipRef` / `FFAssetRef` on `FFAnchoredClip` (real FCP 11 compound clip ref).
            let mut primary_asset_id: Option<String> = None;
            let mut has_video_comp = false;
            let mut has_audio_comp = false;
            let mut extra_effect_stacks: Vec<i64> = Vec::new();
            let mut has_nested_timeline_items = false;

            for &ref_pk in &graph.named_child_items(pk, "media") {
                if let Some(ref_node) = graph.nodes.get(&ref_pk)
                    && let Some(mid) = ref_node
                        .plist
                        .as_ref()
                        .and_then(|p| p.get("mediaIdentifier").or_else(|| p.get("uid")))
                        .and_then(PlistValue::as_str)
                        .filter(|s| !s.is_empty())
                {
                    primary_asset_id = Some(mid.to_string());
                    break;
                }
            }

            for &comp_pk in &contained {
                let Some(comp) = graph.nodes.get(&comp_pk) else {
                    continue;
                };
                if matches!(
                    comp.ztype.as_str(),
                    "FFAnchoredCollection"
                        | "FFAnchoredAngle"
                        | "FFAnchoredClip"
                        | "FFAnchoredGapGeneratorComponent"
                        | "FFAnchoredTransition"
                        | "FFAnchoredGeneratorComponent"
                ) {
                    has_nested_timeline_items = true;
                    continue;
                }
                if comp.ztype != "FFAnchoredMediaComponent" {
                    continue;
                }
                let src_key = comp
                    .plist
                    .as_ref()
                    .and_then(|p| p.get("providerSourceKey"))
                    .and_then(PlistValue::as_str)
                    .unwrap_or("");
                if src_key.starts_with('v') {
                    has_video_comp = true;
                } else if src_key.starts_with('a') {
                    has_audio_comp = true;
                }
                for &ref_pk in &graph.named_child_items(comp_pk, "media") {
                    if let Some(ref_node) = graph.nodes.get(&ref_pk)
                        && let Some(mid) = ref_node
                            .plist
                            .as_ref()
                            .and_then(|p| p.get("mediaIdentifier").or_else(|| p.get("uid")))
                            .and_then(PlistValue::as_str)
                        && primary_asset_id.is_none()
                    {
                        primary_asset_id = Some(mid.to_string());
                    }
                }
                if primary_asset_id.is_none()
                    && let Some(mid) = comp
                        .plist
                        .as_ref()
                        .and_then(|p| p.get("mediaIdentifier"))
                        .and_then(PlistValue::as_str)
                {
                    primary_asset_id = Some(mid.to_string());
                }
                // Component-level effectStack (e.g., FFStabilizationEffect lives on v1 component!)
                extra_effect_stacks.extend(graph.named_child_items(comp_pk, "effectStack"));

                // Embedded audio components anchored inside v1
                for &anc_pk in &graph.named_child_items(comp_pk, "anchoredItems") {
                    if let Some(anc) = graph.nodes.get(&anc_pk)
                        && anc.ztype == "FFAnchoredMediaComponent"
                    {
                        let ak = anc
                            .plist
                            .as_ref()
                            .and_then(|p| p.get("providerSourceKey"))
                            .and_then(PlistValue::as_str)
                            .unwrap_or("");
                        if ak.starts_with('a') {
                            has_audio_comp = true;
                        }
                    }
                }
            }

            if primary_asset_id.is_none()
                && let Some(mid) = pl
                    .get("mediaIdentifier")
                    .or_else(|| pl.get("sequenceIdentifier"))
                    .and_then(PlistValue::as_str)
            {
                primary_asset_id = Some(mid.to_string());
            }

            // Case B: Inline Compound Clip or Connected Secondary Storyline
            // (FFAnchoredCollection containing child clips/gaps/transitions directly without an FFAnchoredMediaComponent)
            if !has_video_comp && !has_audio_comp && has_nested_timeline_items {
                let is_inline_compound = pl
                    .get("isCompoundClip")
                    .and_then(PlistValue::as_bool)
                    .unwrap_or(false);
                if is_inline_compound {
                    let comp_seq_id = if !node.zident.is_empty() {
                        node.zident.clone()
                    } else {
                        Uuid::new_v4().to_string()
                    };
                    let mut inner_tb = BundleTrackBuilder::new(
                        vp_w,
                        vp_h,
                        vp_fps,
                        FcpTime::ZERO,
                        tb.role_map.clone(),
                    );
                    let mut inner_markers = Vec::new();
                    walk_bundle_spine_items(
                        graph,
                        pk,
                        FcpTime::ZERO,
                        0,
                        assets_by_id,
                        containers_by_id,
                        &mut inner_tb,
                        &mut inner_markers,
                        inline_compounds,
                        next_id,
                    );
                    let (v_tracks, a_tracks, inner_subtitles, inner_buses) = inner_tb.finish();
                    let has_inner_audio = a_tracks.iter().any(|t| !t.clips.is_empty());

                    let mut stacks = graph.named_child_items(pk, "videoEffects");
                    stacks.extend(graph.named_child_items(pk, "audioEffects"));
                    let (motion, opacity, blend_mode, volume_db, effects, lumetri_effects) =
                        extract_bundle_effects(
                            graph,
                            &stacks,
                            tb.seq_width,
                            tb.seq_height,
                            clipped_start.as_seconds(),
                            next_id,
                        );
                    let (fade_in_frames, fade_out_frames) = extract_bundle_fades(pl, tb.seq_fps);
                    let clip_enabled = !pl
                        .get("disabled")
                        .and_then(PlistValue::as_bool)
                        .unwrap_or(false);
                    let retiming =
                        extract_bundle_retiming(graph, pk, pl, clipped_start, clipped_dur);

                    // FCP's "Add Freeze Frame" wraps a single media clip in an inline compound clip
                    // with `isFreezeFrame = true` and a 0%-speed FFRetimingVideoEffect holding at
                    // `freeze_hold_sec` into the inner clip. Unwrap single-clip freeze frames directly
                    // into a clean 0%-speed Media clip at the exact composed source frame.
                    let is_freeze_wrapper = pl
                        .get("isFreezeFrame")
                        .and_then(PlistValue::as_bool)
                        .unwrap_or(false);
                    let single_inner_video = if is_freeze_wrapper
                        && v_tracks.len() == 1
                        && v_tracks[0].clips.len() == 1
                        && v_tracks[0].clips[0].source_kind == ClipSourceKind::Media
                    {
                        Some(&v_tracks[0].clips[0])
                    } else {
                        None
                    };
                    if let (Some(inner_clip), Some(hold_in_inner_sec)) =
                        (single_inner_video, retiming.freeze_hold_sec)
                    {
                        let inner_src_fps = inner_clip.source_fps;
                        let inner_fps_f = inner_src_fps.as_f64().max(1.0);
                        let frozen_src_sec = if !inner_clip.speed_keyframes.is_empty() {
                            eval_speed_curve(&inner_clip.speed_keyframes, hold_in_inner_sec)
                        } else {
                            let spd = if inner_clip.speed_percent.is_finite() {
                                inner_clip.speed_percent.abs() / 100.0
                            } else {
                                1.0
                            };
                            if inner_clip.reversed {
                                let inner_out_sec = (inner_clip
                                    .source_out_frame
                                    .max(inner_clip.source_in_frame)
                                    .max(0) as f64)
                                    / inner_fps_f;
                                (inner_out_sec - hold_in_inner_sec * spd).max(0.0)
                            } else {
                                let inner_start_sec =
                                    (inner_clip.source_in_frame.max(0) as f64) / inner_fps_f;
                                (inner_start_sec + hold_in_inner_sec * spd).max(0.0)
                            }
                        };
                        let hold_frame = (frozen_src_sec * inner_fps_f).round().max(0.0) as i64;
                        let cid = format!("fcpb-clip-{}", *next_id);
                        *next_id += 1;
                        let mut merged_effects = inner_clip.effects.clone();
                        merged_effects.extend(effects);
                        let mut merged_lumetri = inner_clip.lumetri_effects.clone();
                        merged_lumetri.extend(lumetri_effects);
                        let mut freeze_motion = if motion.is_identity() {
                            let mut m = inner_clip.motion.clone();
                            if vp_w != tb.seq_width || vp_h != tb.seq_height {
                                apply_bundle_spatial_conform(
                                    &mut m,
                                    extract_bundle_spatial_conform_mode(pl),
                                    vp_w,
                                    vp_h,
                                    tb.seq_width,
                                    tb.seq_height,
                                );
                            }
                            m
                        } else {
                            let mut m = motion;
                            apply_bundle_spatial_conform(
                                &mut m,
                                extract_bundle_spatial_conform_mode(pl),
                                inner_clip.source_width,
                                inner_clip.source_height,
                                tb.seq_width,
                                tb.seq_height,
                            );
                            m
                        };
                        let _ = &mut freeze_motion;
                        tb.place_video_clip(
                            lane.max(0) as usize,
                            Clip {
                                id: cid,
                                name: clip_name,
                                media_id: inner_clip.media_id.clone(),
                                media_path: inner_clip.media_path.clone(),
                                media_kind: inner_clip.media_kind,
                                source_kind: ClipSourceKind::Media,
                                active_angle: None,
                                start_frame,
                                end_frame,
                                source_in_frame: hold_frame,
                                source_out_frame: hold_frame + 1,
                                start_ticks: None,
                                end_ticks: None,
                                source_in_ticks: None,
                                source_out_ticks: None,
                                source_fps: inner_src_fps,
                                source_width: inner_clip.source_width,
                                source_height: inner_clip.source_height,
                                speed_percent: 0.0,
                                reversed: false,
                                speed_keyframes: Vec::new(),
                                retime_interpolation: retiming.retime_interpolation,
                                maintain_audio_pitch: None,
                                enabled: clip_enabled,
                                audio_channel: 0,
                                audio_source_channels: Vec::new(),
                                link_group_id: None,
                                label_name: None,
                                label_preset_index: None,
                                motion: freeze_motion,
                                opacity,
                                blend_mode,
                                fade_in_frames,
                                fade_out_frames,
                                lumetri_effects: merged_lumetri,
                                effects: merged_effects,
                                markers: Vec::new(),
                                ..Default::default()
                            },
                        );
                        walk_bundle_anchored_items(
                            graph,
                            pk,
                            timeline_offset,
                            clipped_start,
                            assets_by_id,
                            containers_by_id,
                            tb,
                            markers,
                            inline_compounds,
                            next_id,
                        );
                        return;
                    }

                    let mut comp_seq = Sequence {
                        id: comp_seq_id.clone(),
                        name: clip_name.clone(),
                        kind: SequenceKind::CompoundClip,
                        width: vp_w,
                        height: vp_h,
                        frame_rate: vp_fps,
                        duration_frames: 0,
                        start_tc_frame: 0,
                        mark_in: None,
                        mark_out: None,
                        video_tracks: v_tracks,
                        audio_tracks: a_tracks,
                        subtitle_tracks: inner_subtitles,
                        audio_buses: inner_buses,
                        markers: inner_markers,
                        metadata: BTreeMap::new(),
                    };
                    comp_seq.duration_frames = comp_seq.computed_duration_frames();
                    inline_compounds.push(comp_seq);

                    let (src_in_frame, src_out_frame) = resolve_bundle_source_frames(
                        clipped_start,
                        clipped_dur,
                        FcpTime::ZERO,
                        vp_fps,
                        &retiming,
                    );
                    let link_group_id = if has_inner_audio {
                        let lg = format!("fcpb-link-{}", *next_id);
                        *next_id += 1;
                        Some(lg)
                    } else {
                        None
                    };
                    let cid = format!("fcpb-clip-{}", *next_id);
                    *next_id += 1;
                    tb.place_video_clip(
                        lane.max(0) as usize,
                        Clip {
                            id: cid,
                            name: clip_name.clone(),
                            media_id: comp_seq_id.clone(),
                            media_path: String::new(),
                            media_kind: MediaKind::Video,
                            source_kind: ClipSourceKind::CompoundClip,
                            active_angle: None,
                            start_frame,
                            end_frame,
                            source_in_frame: src_in_frame,
                            source_out_frame: src_out_frame,
                            start_ticks: None,
                            end_ticks: None,
                            source_in_ticks: None,
                            source_out_ticks: None,
                            source_fps: vp_fps,
                            source_width: vp_w,
                            source_height: vp_h,
                            speed_percent: retiming.speed_percent,
                            reversed: retiming.reversed,
                            speed_keyframes: retiming.speed_keyframes.clone(),
                            retime_interpolation: retiming.retime_interpolation,
                            maintain_audio_pitch: retiming.maintain_audio_pitch,
                            enabled: clip_enabled,
                            audio_channel: 0,
                            audio_source_channels: Vec::new(),
                            link_group_id: link_group_id.clone(),
                            label_name: None,
                            label_preset_index: None,
                            motion,
                            opacity,
                            blend_mode,
                            fade_in_frames,
                            fade_out_frames,
                            lumetri_effects,
                            effects,
                            markers: Vec::new(),
                            ..Default::default()
                        },
                    );
                    if has_inner_audio {
                        let acid = format!("fcpb-clip-{}", *next_id);
                        *next_id += 1;
                        let pref_a = if lane < 0 { ((-lane) - 1) as usize } else { 0 };
                        tb.place_audio_clip(
                            pref_a,
                            Clip {
                                id: acid,
                                name: clip_name,
                                media_id: comp_seq_id,
                                media_path: String::new(),
                                media_kind: MediaKind::Audio,
                                source_kind: ClipSourceKind::CompoundClip,
                                active_angle: None,
                                start_frame,
                                end_frame,
                                source_in_frame: src_in_frame,
                                source_out_frame: src_out_frame,
                                start_ticks: None,
                                end_ticks: None,
                                source_in_ticks: None,
                                source_out_ticks: None,
                                source_fps: vp_fps,
                                source_width: vp_w,
                                source_height: vp_h,
                                speed_percent: retiming.speed_percent,
                                reversed: retiming.reversed,
                                speed_keyframes: retiming.speed_keyframes,
                                retime_interpolation: retiming.retime_interpolation,
                                maintain_audio_pitch: retiming.maintain_audio_pitch,
                                enabled: clip_enabled,
                                audio_channel: 1,
                                audio_source_channels: Vec::new(),
                                link_group_id,
                                label_name: None,
                                label_preset_index: None,
                                motion: MotionTransform::default(),
                                opacity: 100.0,
                                blend_mode: BlendMode::Normal,
                                volume_db,
                                fade_in_frames,
                                fade_out_frames,
                                lumetri_effects: Vec::new(),
                                effects: Vec::new(),
                                markers: Vec::new(),
                                ..Default::default()
                            },
                            2,
                            None,
                        );
                    }
                    walk_bundle_anchored_items(
                        graph,
                        pk,
                        timeline_offset,
                        clipped_start,
                        assets_by_id,
                        containers_by_id,
                        tb,
                        markers,
                        inline_compounds,
                        next_id,
                    );
                    return;
                }

                // Secondary storyline: walk child spine items directly onto this lane!
                walk_bundle_spine_items(
                    graph,
                    pk,
                    timeline_offset,
                    lane,
                    assets_by_id,
                    containers_by_id,
                    tb,
                    markers,
                    inline_compounds,
                    next_id,
                );
                return;
            }

            // Collect clip-level videoEffects & audioEffects + component effectStacks
            let mut stacks = graph.named_child_items(pk, "videoEffects");
            stacks.extend(graph.named_child_items(pk, "audioEffects"));
            stacks.extend(extra_effect_stacks);

            let (mut motion, opacity, blend_mode, volume_db, effects, lumetri_effects) =
                extract_bundle_effects(
                    graph,
                    &stacks,
                    tb.seq_width,
                    tb.seq_height,
                    clipped_start.as_seconds(),
                    next_id,
                );
            let (fade_in_frames, fade_out_frames) = extract_bundle_fades(pl, tb.seq_fps);

            let clip_enabled = !pl
                .get("disabled")
                .and_then(PlistValue::as_bool)
                .unwrap_or(false);

            let retiming = extract_bundle_retiming(graph, pk, pl, clipped_start, clipped_dur);

            let mut clip_markers = Vec::new();
            extract_bundle_markers(
                graph,
                pk,
                clipped_start,
                FcpTime::ZERO,
                vp_fps,
                MarkerScope::Clip,
                &mut clip_markers,
            );

            // Case C: Reference to a registered Event-level CompoundClip or MulticamClip
            if let Some(container_def) = primary_asset_id
                .as_deref()
                .and_then(|id| containers_by_id.get(id))
            {
                let target_seq = container_def.sequence();
                let (source_kind, active_angle) = match container_def {
                    BundleContainerDef::Compound(_) => (ClipSourceKind::CompoundClip, None),
                    BundleContainerDef::Multicam { .. } => {
                        let raw_angle = extract_active_angle_hint(graph, pk, pl);
                        (
                            ClipSourceKind::MulticamClip,
                            container_def.resolve_angle_name(raw_angle.as_deref()),
                        )
                    }
                };
                let container_fps = target_seq.frame_rate;
                let tc_base = FcpTime::from_frames(target_seq.start_tc_frame, container_fps);
                let (src_in_frame, src_out_frame) = resolve_bundle_source_frames(
                    clipped_start,
                    clipped_dur,
                    tc_base,
                    container_fps,
                    &retiming,
                );
                let rel_speed_kfs =
                    offset_bundle_speed_keyframes(&retiming.speed_keyframes, tc_base);
                let conform_mode = extract_bundle_spatial_conform_mode(pl);
                apply_bundle_spatial_conform(
                    &mut motion,
                    conform_mode,
                    target_seq.width,
                    target_seq.height,
                    tb.seq_width,
                    tb.seq_height,
                );
                let emit_video = has_video_comp || !target_seq.video_tracks.is_empty();
                let emit_audio =
                    has_audio_comp || target_seq.audio_tracks.iter().any(|t| !t.clips.is_empty());
                let link_group_id = if emit_video && emit_audio {
                    let lg = format!("fcpb-link-{}", *next_id);
                    *next_id += 1;
                    Some(lg)
                } else {
                    None
                };
                if emit_video {
                    let cid = format!("fcpb-clip-{}", *next_id);
                    *next_id += 1;
                    tb.place_video_clip(
                        lane.max(0) as usize,
                        Clip {
                            id: cid,
                            name: clip_name.clone(),
                            media_id: target_seq.id.clone(),
                            media_path: String::new(),
                            media_kind: MediaKind::Video,
                            source_kind,
                            active_angle: active_angle.clone(),
                            start_frame,
                            end_frame,
                            source_in_frame: src_in_frame,
                            source_out_frame: src_out_frame,
                            start_ticks: None,
                            end_ticks: None,
                            source_in_ticks: None,
                            source_out_ticks: None,
                            source_fps: container_fps,
                            source_width: target_seq.width,
                            source_height: target_seq.height,
                            speed_percent: retiming.speed_percent,
                            reversed: retiming.reversed,
                            speed_keyframes: rel_speed_kfs.clone(),
                            retime_interpolation: retiming.retime_interpolation,
                            maintain_audio_pitch: retiming.maintain_audio_pitch,
                            enabled: clip_enabled,
                            audio_channel: 0,
                            audio_source_channels: Vec::new(),
                            link_group_id: link_group_id.clone(),
                            label_name: None,
                            label_preset_index: None,
                            motion,
                            opacity,
                            blend_mode,
                            fade_in_frames,
                            fade_out_frames,
                            lumetri_effects,
                            effects: effects.clone(),
                            markers: clip_markers.clone(),
                            ..Default::default()
                        },
                    );
                }
                if emit_audio {
                    let (a_vol_db, a_vol_kfs, a_fi, a_fo) = extract_bundle_clip_audio_level(
                        graph,
                        pk,
                        clipped_start.as_seconds(),
                        tb.seq_fps,
                        volume_db,
                        fade_in_frames,
                        fade_out_frames,
                    );
                    let cid = format!("fcpb-clip-{}", *next_id);
                    *next_id += 1;
                    let pref_a = if lane < 0 { ((-lane) - 1) as usize } else { 0 };
                    tb.place_audio_clip(
                        pref_a,
                        Clip {
                            id: cid,
                            name: clip_name,
                            media_id: target_seq.id.clone(),
                            media_path: String::new(),
                            media_kind: MediaKind::Audio,
                            source_kind,
                            active_angle,
                            start_frame,
                            end_frame,
                            source_in_frame: src_in_frame,
                            source_out_frame: src_out_frame,
                            start_ticks: None,
                            end_ticks: None,
                            source_in_ticks: None,
                            source_out_ticks: None,
                            source_fps: container_fps,
                            source_width: target_seq.width,
                            source_height: target_seq.height,
                            speed_percent: retiming.speed_percent,
                            reversed: retiming.reversed,
                            speed_keyframes: rel_speed_kfs,
                            retime_interpolation: retiming.retime_interpolation,
                            maintain_audio_pitch: retiming.maintain_audio_pitch,
                            enabled: clip_enabled,
                            audio_channel: 1,
                            audio_source_channels: Vec::new(),
                            link_group_id,
                            label_name: None,
                            label_preset_index: None,
                            motion: MotionTransform::default(),
                            opacity: 100.0,
                            blend_mode: BlendMode::Normal,
                            volume_db: a_vol_db,
                            volume_keyframes: a_vol_kfs,
                            fade_in_frames: a_fi,
                            fade_out_frames: a_fo,
                            fade_in_curve: None,
                            fade_out_curve: None,
                            lumetri_effects: Vec::new(),
                            effects: if emit_video { Vec::new() } else { effects },
                            markers: if emit_video { Vec::new() } else { clip_markers },
                            ..Default::default()
                        },
                        2,
                        None,
                    );
                }
                walk_bundle_anchored_items(
                    graph,
                    pk,
                    timeline_offset,
                    clipped_start,
                    assets_by_id,
                    containers_by_id,
                    tb,
                    markers,
                    inline_compounds,
                    next_id,
                );
                return;
            }

            let asset = primary_asset_id
                .as_deref()
                .and_then(|id| assets_by_id.get(id));

            let (media_id, media_path, media_kind, asset_start, audio_ch) = if let Some(a) = asset {
                if clip_vp.is_none() && a.width > 0 && a.height > 0 {
                    vp_w = a.width;
                    vp_h = a.height;
                    if a.fps.num > 0 && a.fps.den > 0 {
                        vp_fps = a.fps;
                    }
                } else if clip_vp.is_none() && a.fps.num > 0 && a.fps.den > 0 {
                    vp_fps = a.fps;
                }
                (
                    a.id.clone(),
                    a.path.clone(),
                    a.media_kind,
                    a.start,
                    a.audio_channels.max(1),
                )
            } else {
                (
                    primary_asset_id.unwrap_or_default(),
                    String::new(),
                    if has_video_comp {
                        MediaKind::Video
                    } else {
                        MediaKind::Audio
                    },
                    FcpTime::ZERO,
                    2,
                )
            };

            let has_rate_conform_audio =
                graph
                    .named_child_items(pk, "audioEffects")
                    .into_iter()
                    .any(|st_pk| {
                        graph
                            .named_child_items(st_pk, "intrinsicEffects")
                            .into_iter()
                            .any(|fx_pk| {
                                graph
                                    .nodes
                                    .get(&fx_pk)
                                    .is_some_and(|n| n.ztype == "FFRateConformAudioEffect")
                            })
                    });
            let conform_scale = if has_rate_conform_audio
                && vp_fps.as_f64() > 0.0
                && tb.seq_fps.as_f64() > 0.0
                && ((vp_fps.as_f64() / tb.seq_fps.as_f64()) - 1.0).abs() > 1e-4
            {
                vp_fps.as_f64() / tb.seq_fps.as_f64()
            } else {
                1.0
            };
            let unconf_clipped_start = if (conform_scale - 1.0).abs() > 1e-4 {
                FcpTime::new(
                    ((clipped_start.as_seconds() / conform_scale) * 720_000.0).round() as i128,
                    720_000,
                )
            } else {
                clipped_start
            };
            let unconf_clipped_dur = if (conform_scale - 1.0).abs() > 1e-4 {
                FcpTime::new(
                    ((clipped_dur.as_seconds() / conform_scale) * 720_000.0).round() as i128,
                    720_000,
                )
            } else {
                clipped_dur
            };
            let eff_speed_percent = if (conform_scale - 1.0).abs() > 1e-4
                && retiming.speed_keyframes.is_empty()
                && retiming.source_range_sec.is_none()
                && retiming.freeze_hold_sec.is_none()
            {
                retiming.speed_percent / conform_scale
            } else {
                retiming.speed_percent
            };

            let (src_in_frame, src_out_frame) = resolve_bundle_source_frames(
                unconf_clipped_start,
                unconf_clipped_dur,
                asset_start,
                vp_fps,
                &retiming,
            );
            let rel_speed_kfs =
                offset_bundle_speed_keyframes(&retiming.speed_keyframes, asset_start);
            let conform_mode = extract_bundle_spatial_conform_mode(pl);
            apply_bundle_spatial_conform(
                &mut motion,
                conform_mode,
                vp_w,
                vp_h,
                tb.seq_width,
                tb.seq_height,
            );

            let emit_video = has_video_comp || (!has_audio_comp && media_kind != MediaKind::Audio);
            let emit_audio = has_audio_comp || asset.map(|a| a.has_audio).unwrap_or(false);

            let link_group_id = if emit_video && emit_audio {
                let lg = format!("fcpb-link-{}", *next_id);
                *next_id += 1;
                Some(lg)
            } else {
                None
            };

            let (v_fx, a_fx) = if emit_video && emit_audio {
                let mut vf = Vec::new();
                let mut af = Vec::new();
                for fx in effects {
                    if fx.media_kind == TrackKind::Audio {
                        af.push(fx);
                    } else {
                        vf.push(fx);
                    }
                }
                (vf, af)
            } else if emit_video {
                (effects, Vec::new())
            } else {
                (Vec::new(), effects)
            };

            if emit_video {
                let cid = format!("fcpb-clip-{}", *next_id);
                *next_id += 1;
                tb.place_video_clip(
                    lane.max(0) as usize,
                    Clip {
                        id: cid,
                        name: clip_name.clone(),
                        media_id: media_id.clone(),
                        media_path: media_path.clone(),
                        media_kind,
                        source_kind: ClipSourceKind::Media,
                        active_angle: None,
                        start_frame,
                        end_frame,
                        source_in_frame: src_in_frame,
                        source_out_frame: src_out_frame,
                        start_ticks: None,
                        end_ticks: None,
                        source_in_ticks: None,
                        source_out_ticks: None,
                        source_fps: vp_fps,
                        source_width: vp_w,
                        source_height: vp_h,
                        speed_percent: eff_speed_percent,
                        reversed: retiming.reversed,
                        speed_keyframes: rel_speed_kfs.clone(),
                        retime_interpolation: retiming.retime_interpolation,
                        maintain_audio_pitch: retiming.maintain_audio_pitch,
                        enabled: clip_enabled,
                        audio_channel: 0,
                        audio_source_channels: Vec::new(),
                        link_group_id: link_group_id.clone(),
                        label_name: None,
                        label_preset_index: None,
                        motion,
                        opacity,
                        blend_mode,
                        fade_in_frames,
                        fade_out_frames,
                        lumetri_effects,
                        effects: v_fx,
                        markers: clip_markers.clone(),
                        ..Default::default()
                    },
                );
            }

            if emit_audio {
                let pref_a = if lane < 0 { ((-lane) - 1) as usize } else { 0 };
                let (env_start, env_dur) = pl
                    .get("clippedRangeAudio")
                    .and_then(PlistValue::as_str)
                    .and_then(parse_fcp_range)
                    .unwrap_or((clipped_start, clipped_dur));
                let (parent_vol_db, parent_vol_kfs, parent_fi, parent_fo) =
                    extract_bundle_clip_audio_level(
                        graph,
                        pk,
                        env_start.as_seconds(),
                        tb.seq_fps,
                        volume_db,
                        fade_in_frames,
                        fade_out_frames,
                    );
                let clip_base_role = pl
                    .get("mixdownRoleGroupUID")
                    .or_else(|| pl.get("roleUID"))
                    .and_then(PlistValue::as_str)
                    .and_then(|uid| tb.resolve_role(uid))
                    .unwrap_or_else(|| "dialogue".to_string());
                let stream_channels: &[u32] = asset
                    .map(|a| a.audio_stream_channels.as_slice())
                    .unwrap_or(&[]);

                let audio_components = extract_bundle_audio_components(
                    graph,
                    pk,
                    pl,
                    clipped_start,
                    clipped_dur,
                    tb.seq_fps,
                    tb.seq_width,
                    tb.seq_height,
                    next_id,
                );
                if !audio_components.is_empty() {
                    let comp_count = audio_components.len();
                    let mut clip_markers_opt = if emit_video { None } else { Some(clip_markers) };
                    for (idx, comp) in audio_components.into_iter().enumerate() {
                        let comp_dur = comp.end - comp.start;
                        let comp_tl_offset_sec = timeline_offset.as_seconds()
                            + (comp.start.as_seconds() - clipped_start.as_seconds());
                        let comp_tl_dur_sec = comp_dur.as_seconds().max(0.0);
                        let comp_start_frame = ((comp_tl_offset_sec - tb.tc_start.as_seconds())
                            * tb.seq_fps.as_f64())
                        .round()
                        .max(0.0) as i64;
                        let comp_end_frame = ((comp_tl_offset_sec + comp_tl_dur_sec
                            - tb.tc_start.as_seconds())
                            * tb.seq_fps.as_f64())
                        .round()
                        .max((comp_start_frame + 1) as f64)
                            as i64;
                        let comp_unconf_start = if (conform_scale - 1.0).abs() > 1e-4 {
                            FcpTime::new(
                                ((comp.start.as_seconds() / conform_scale) * 720_000.0).round()
                                    as i128,
                                720_000,
                            )
                        } else {
                            comp.start
                        };
                        let comp_unconf_dur = if (conform_scale - 1.0).abs() > 1e-4 {
                            FcpTime::new(
                                ((comp_dur.as_seconds() / conform_scale) * 720_000.0).round()
                                    as i128,
                                720_000,
                            )
                        } else {
                            comp_dur
                        };
                        let (comp_src_in, comp_src_out) = resolve_bundle_source_frames(
                            comp_unconf_start,
                            comp_unconf_dur,
                            asset_start,
                            vp_fps,
                            &retiming,
                        );
                        let (vol_db, vol_kfs, fi, fo) = compose_fcp_volume_curves(
                            parent_vol_db,
                            &parent_vol_kfs,
                            parent_fi,
                            parent_fo,
                            env_start.as_seconds(),
                            env_dur.as_seconds(),
                            comp.volume_db,
                            &comp.volume_keyframes,
                            comp.fade_in_frames,
                            comp.fade_out_frames,
                            comp.start.as_seconds(),
                            comp_tl_dur_sec,
                            tb.seq_fps,
                        );
                        let comp_role = comp
                            .role_uid
                            .as_deref()
                            .and_then(|uid| tb.resolve_role(uid))
                            .unwrap_or_else(|| {
                                if comp_count > 1 {
                                    format!("{clip_base_role}.{clip_base_role}-{}", idx + 1)
                                } else {
                                    clip_base_role.clone()
                                }
                            });
                        let src_ch_pairs = map_fcp_src_channels(
                            if comp.channel_indices.is_empty() {
                                std::slice::from_ref(&comp.first_channel)
                            } else {
                                &comp.channel_indices
                            },
                            stream_channels,
                        );
                        let cid = format!("fcpb-clip-{}", *next_id);
                        *next_id += 1;
                        let mut comp_effects = comp.effects;
                        if comp.enabled {
                            for pf in &a_fx {
                                if !comp_effects.iter().any(|e| e.match_name == pf.match_name) {
                                    comp_effects.push(pf.clone());
                                }
                            }
                        }
                        let comp_markers = clip_markers_opt.take().unwrap_or_default();
                        tb.place_audio_clip(
                            pref_a + idx,
                            Clip {
                                id: cid,
                                name: clip_name.clone(),
                                media_id: media_id.clone(),
                                media_path: media_path.clone(),
                                media_kind: if emit_video {
                                    media_kind
                                } else {
                                    MediaKind::Audio
                                },
                                source_kind: ClipSourceKind::Media,
                                active_angle: None,
                                start_frame: comp_start_frame,
                                end_frame: comp_end_frame,
                                source_in_frame: comp_src_in,
                                source_out_frame: comp_src_out,
                                start_ticks: None,
                                end_ticks: None,
                                source_in_ticks: None,
                                source_out_ticks: None,
                                source_fps: vp_fps,
                                source_width: vp_w,
                                source_height: vp_h,
                                speed_percent: eff_speed_percent,
                                reversed: retiming.reversed,
                                speed_keyframes: rel_speed_kfs.clone(),
                                retime_interpolation: retiming.retime_interpolation,
                                maintain_audio_pitch: retiming.maintain_audio_pitch,
                                enabled: clip_enabled && comp.enabled,
                                audio_channel: comp.first_channel,
                                audio_source_channels: src_ch_pairs,
                                link_group_id: link_group_id.clone(),
                                label_name: None,
                                label_preset_index: None,
                                motion: MotionTransform::default(),
                                opacity: 100.0,
                                blend_mode: BlendMode::Normal,
                                volume_db: vol_db,
                                volume_keyframes: vol_kfs,
                                fade_in_frames: fi,
                                fade_out_frames: fo,
                                fade_in_curve: None,
                                fade_out_curve: None,
                                lumetri_effects: Vec::new(),
                                effects: comp_effects,
                                markers: comp_markers,
                                ..Default::default()
                            },
                            comp.channel_width,
                            Some(comp_role.as_str()),
                        );
                    }
                } else {
                    let a_tl_offset_sec = timeline_offset.as_seconds()
                        + (env_start.as_seconds() - clipped_start.as_seconds());
                    let a_tl_dur_sec = env_dur.as_seconds().max(0.0);
                    let a_start_frame = ((a_tl_offset_sec - tb.tc_start.as_seconds())
                        * tb.seq_fps.as_f64())
                    .round()
                    .max(0.0) as i64;
                    let a_end_frame = ((a_tl_offset_sec + a_tl_dur_sec - tb.tc_start.as_seconds())
                        * tb.seq_fps.as_f64())
                    .round()
                    .max((a_start_frame + 1) as f64) as i64;
                    let a_unconf_start = if (conform_scale - 1.0).abs() > 1e-4 {
                        FcpTime::new(
                            ((env_start.as_seconds() / conform_scale) * 720_000.0).round() as i128,
                            720_000,
                        )
                    } else {
                        env_start
                    };
                    let a_unconf_dur = if (conform_scale - 1.0).abs() > 1e-4 {
                        FcpTime::new(
                            ((env_dur.as_seconds() / conform_scale) * 720_000.0).round() as i128,
                            720_000,
                        )
                    } else {
                        env_dur
                    };
                    let (a_src_in, a_src_out) = resolve_bundle_source_frames(
                        a_unconf_start,
                        a_unconf_dur,
                        asset_start,
                        vp_fps,
                        &retiming,
                    );
                    let (a_vol_db, a_vol_kfs) =
                        slice_db_curve(parent_vol_db, &parent_vol_kfs, a_tl_dur_sec);
                    let clamped_audio_ch = audio_ch.clamp(1, 64);
                    let src_ch_pairs = map_fcp_src_channels(
                        &(1..=clamped_audio_ch).collect::<Vec<_>>(),
                        stream_channels,
                    );
                    let cid = format!("fcpb-clip-{}", *next_id);
                    *next_id += 1;
                    tb.place_audio_clip(
                        pref_a,
                        Clip {
                            id: cid,
                            name: clip_name,
                            media_id,
                            media_path,
                            media_kind: if emit_video {
                                media_kind
                            } else {
                                MediaKind::Audio
                            },
                            source_kind: ClipSourceKind::Media,
                            active_angle: None,
                            start_frame: a_start_frame,
                            end_frame: a_end_frame,
                            source_in_frame: a_src_in,
                            source_out_frame: a_src_out,
                            start_ticks: None,
                            end_ticks: None,
                            source_in_ticks: None,
                            source_out_ticks: None,
                            source_fps: vp_fps,
                            source_width: vp_w,
                            source_height: vp_h,
                            speed_percent: eff_speed_percent,
                            reversed: retiming.reversed,
                            speed_keyframes: rel_speed_kfs,
                            retime_interpolation: retiming.retime_interpolation,
                            maintain_audio_pitch: retiming.maintain_audio_pitch,
                            enabled: clip_enabled,
                            audio_channel: 1,
                            audio_source_channels: src_ch_pairs,
                            link_group_id,
                            label_name: None,
                            label_preset_index: None,
                            motion: MotionTransform::default(),
                            opacity: 100.0,
                            blend_mode: BlendMode::Normal,
                            volume_db: a_vol_db,
                            volume_keyframes: a_vol_kfs,
                            fade_in_frames: parent_fi,
                            fade_out_frames: parent_fo,
                            fade_in_curve: None,
                            fade_out_curve: None,
                            lumetri_effects: Vec::new(),
                            effects: a_fx,
                            markers: if emit_video { Vec::new() } else { clip_markers },
                            ..Default::default()
                        },
                        clamped_audio_ch,
                        Some(clip_base_role.as_str()),
                    );
                }
            }

            // Walk connected clips/titles anchored to this clip
            walk_bundle_anchored_items(
                graph,
                pk,
                timeline_offset,
                clipped_start,
                assets_by_id,
                containers_by_id,
                tb,
                markers,
                inline_compounds,
                next_id,
            );
        }
        _ => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_bundle_multicam_clip(
    graph: &EventGraph,
    owner_pk: i64,
    mc_comp_pk: i64,
    owner_pl: &PlistValue,
    timeline_offset: FcpTime,
    clipped_start: FcpTime,
    clipped_dur: FcpTime,
    lane: i32,
    assets_by_id: &HashMap<String, BundleAsset>,
    containers_by_id: &HashMap<String, BundleContainerDef>,
    tb: &mut BundleTrackBuilder,
    markers: &mut Vec<Marker>,
    inline_compounds: &mut Vec<Sequence>,
    next_id: &mut usize,
) {
    let mc_pl = graph
        .nodes
        .get(&mc_comp_pk)
        .and_then(|n| n.plist.as_ref())
        .unwrap_or(owner_pl);

    let clip_name = owner_pl
        .get("displayName")
        .or_else(|| mc_pl.get("displayName"))
        .and_then(PlistValue::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("Multicam Clip")
        .to_string();

    let mut mc_ref_id: Option<String> = None;
    for &ref_pk in &graph.named_child_items(mc_comp_pk, "media") {
        if let Some(ref_node) = graph.nodes.get(&ref_pk)
            && let Some(mid) = ref_node
                .plist
                .as_ref()
                .and_then(|p| p.get("mediaIdentifier").or_else(|| p.get("uid")))
                .and_then(PlistValue::as_str)
        {
            mc_ref_id = Some(mid.to_string());
            break;
        }
    }
    if mc_ref_id.is_none() {
        mc_ref_id = mc_pl
            .get("multicamMediaID")
            .or_else(|| mc_pl.get("mediaIdentifier"))
            .or_else(|| owner_pl.get("multicamMediaID"))
            .or_else(|| owner_pl.get("mediaIdentifier"))
            .and_then(PlistValue::as_str)
            .map(|s| s.to_string());
    }

    let raw_angle = extract_active_angle_hint(graph, mc_comp_pk, mc_pl)
        .or_else(|| extract_active_angle_hint(graph, owner_pk, owner_pl));
    let raw_audio_angles = extract_active_audio_angles(mc_pl)
        .or_else(|| extract_active_audio_angles(owner_pl));
    let def = mc_ref_id.as_deref().and_then(|id| containers_by_id.get(id));
    let (target_seq_id, active_angle, resolved_audio_angles, mc_w, mc_h, mc_fps, mc_tc_base, has_audio) =
        if let Some(d) = def {
            let seq = d.sequence();
            let v_angle = d.resolve_angle_name(raw_angle.as_deref());
            let a_angles: Vec<Option<String>> = match &raw_audio_angles {
                Some(list) => list
                    .iter()
                    .map(|aid| d.resolve_angle_name(Some(aid.as_str())))
                    .collect(),
                None => vec![v_angle.clone()],
            };
            (
                seq.id.clone(),
                v_angle,
                a_angles,
                seq.width,
                seq.height,
                seq.frame_rate,
                FcpTime::from_frames(seq.start_tc_frame, seq.frame_rate),
                seq.audio_tracks.iter().any(|t| !t.clips.is_empty()),
            )
        } else {
            let v_angle = raw_angle.clone().or_else(|| Some("Camera 1".to_string()));
            let a_angles: Vec<Option<String>> = match &raw_audio_angles {
                Some(list) => list.iter().cloned().map(Some).collect(),
                None => vec![v_angle.clone()],
            };
            (
                mc_ref_id.unwrap_or_default(),
                v_angle,
                a_angles,
                tb.seq_width,
                tb.seq_height,
                tb.seq_fps,
                FcpTime::ZERO,
                true,
            )
        };

    let start_frame = (timeline_offset - tb.tc_start).to_frames(tb.seq_fps).max(0);
    let end_frame = (timeline_offset + clipped_dur - tb.tc_start)
        .to_frames(tb.seq_fps)
        .max(start_frame.saturating_add(1));

    let mut stacks = graph.named_child_items(owner_pk, "videoEffects");
    stacks.extend(collect_angle_video_effect_stacks(
        graph,
        owner_pk,
        raw_angle.as_deref(),
    ));
    if mc_comp_pk != owner_pk {
        stacks.extend(collect_angle_video_effect_stacks(
            graph,
            mc_comp_pk,
            raw_angle.as_deref(),
        ));
    }
    stacks.extend(graph.named_child_items(owner_pk, "audioEffects"));
    stacks.extend(graph.named_child_items(mc_comp_pk, "effectStack"));
    let (mut motion, opacity, blend_mode, volume_db, effects, lumetri_effects) =
        extract_bundle_effects(
            graph,
            &stacks,
            tb.seq_width,
            tb.seq_height,
            clipped_start.as_seconds(),
            next_id,
        );
    let (fade_in_frames, fade_out_frames) = extract_bundle_fades(owner_pl, tb.seq_fps);

    let clip_enabled = !owner_pl
        .get("disabled")
        .and_then(PlistValue::as_bool)
        .unwrap_or(false);
    let retiming = extract_bundle_retiming(graph, owner_pk, owner_pl, clipped_start, clipped_dur);
    let (src_in_frame, src_out_frame) =
        resolve_bundle_source_frames(clipped_start, clipped_dur, mc_tc_base, mc_fps, &retiming);
    let rel_speed_kfs = offset_bundle_speed_keyframes(&retiming.speed_keyframes, mc_tc_base);
    let conform_mode = extract_bundle_spatial_conform_mode(owner_pl);
    apply_bundle_spatial_conform(
        &mut motion,
        conform_mode,
        mc_w,
        mc_h,
        tb.seq_width,
        tb.seq_height,
    );
    let mut clip_markers = Vec::new();
    extract_bundle_markers(
        graph,
        owner_pk,
        clipped_start,
        FcpTime::ZERO,
        mc_fps,
        MarkerScope::Clip,
        &mut clip_markers,
    );

    let src_enable = mc_pl
        .get("srcEnable")
        .or_else(|| owner_pl.get("srcEnable"))
        .and_then(PlistValue::as_str)
        .unwrap_or("all");
    let emit_video = src_enable != "audio";
    let emit_audio = src_enable != "video" && has_audio && !resolved_audio_angles.is_empty();

    let link_group_id = if emit_video && emit_audio {
        let lg = format!("fcpb-link-{}", *next_id);
        *next_id += 1;
        Some(lg)
    } else {
        None
    };

    if emit_video {
        let cid = format!("fcpb-clip-{}", *next_id);
        *next_id += 1;
        tb.place_video_clip(
            lane.max(0) as usize,
            Clip {
                id: cid,
                name: clip_name.clone(),
                media_id: target_seq_id.clone(),
                media_path: String::new(),
                media_kind: MediaKind::Video,
                source_kind: ClipSourceKind::MulticamClip,
                active_angle: active_angle.clone(),
                start_frame,
                end_frame,
                source_in_frame: src_in_frame,
                source_out_frame: src_out_frame,
                start_ticks: None,
                end_ticks: None,
                source_in_ticks: None,
                source_out_ticks: None,
                source_fps: mc_fps,
                source_width: mc_w,
                source_height: mc_h,
                speed_percent: retiming.speed_percent,
                reversed: retiming.reversed,
                speed_keyframes: rel_speed_kfs.clone(),
                retime_interpolation: retiming.retime_interpolation,
                maintain_audio_pitch: retiming.maintain_audio_pitch,
                enabled: clip_enabled,
                audio_channel: 0,
                audio_source_channels: Vec::new(),
                link_group_id: link_group_id.clone(),
                label_name: None,
                label_preset_index: None,
                motion,
                opacity,
                blend_mode,
                fade_in_frames,
                fade_out_frames,
                lumetri_effects,
                effects: effects.clone(),
                markers: clip_markers.clone(),
                ..Default::default()
            },
        );
    }

    if emit_audio {
        let (a_vol_db, a_vol_kfs, a_fi, a_fo) = extract_bundle_clip_audio_level(
            graph,
            owner_pk,
            clipped_start.as_seconds(),
            tb.seq_fps,
            volume_db,
            fade_in_frames,
            fade_out_frames,
        );
        let pref_a = if lane < 0 { ((-lane) - 1) as usize } else { 0 };
        let mut a_fx_opt = if emit_video { None } else { Some(effects) };
        let mut a_markers_opt = if emit_video { None } else { Some(clip_markers) };
        for (a_idx, a_angle) in resolved_audio_angles.into_iter().enumerate() {
            let cid = format!("fcpb-clip-{}", *next_id);
            *next_id += 1;
            tb.place_audio_clip(
                pref_a + a_idx,
                Clip {
                    id: cid,
                    name: clip_name.clone(),
                    media_id: target_seq_id.clone(),
                    media_path: String::new(),
                    media_kind: MediaKind::Audio,
                    source_kind: ClipSourceKind::MulticamClip,
                    active_angle: a_angle,
                    start_frame,
                    end_frame,
                    source_in_frame: src_in_frame,
                    source_out_frame: src_out_frame,
                    start_ticks: None,
                    end_ticks: None,
                    source_in_ticks: None,
                    source_out_ticks: None,
                    source_fps: mc_fps,
                    source_width: mc_w,
                    source_height: mc_h,
                    speed_percent: retiming.speed_percent,
                    reversed: retiming.reversed,
                    speed_keyframes: rel_speed_kfs.clone(),
                    retime_interpolation: retiming.retime_interpolation,
                    maintain_audio_pitch: retiming.maintain_audio_pitch,
                    enabled: clip_enabled,
                    audio_channel: 1,
                    audio_source_channels: Vec::new(),
                    link_group_id: link_group_id.clone(),
                    label_name: None,
                    label_preset_index: None,
                    motion: MotionTransform::default(),
                    opacity: 100.0,
                    blend_mode: BlendMode::Normal,
                    volume_db: a_vol_db,
                    volume_keyframes: a_vol_kfs.clone(),
                    fade_in_frames: a_fi,
                    fade_out_frames: a_fo,
                    fade_in_curve: None,
                    fade_out_curve: None,
                    lumetri_effects: Vec::new(),
                    effects: a_fx_opt.take().unwrap_or_default(),
                    markers: a_markers_opt.take().unwrap_or_default(),
                    ..Default::default()
                },
                2,
                None,
            );
        }
    }

    walk_bundle_anchored_items(
        graph,
        owner_pk,
        timeline_offset,
        clipped_start,
        assets_by_id,
        containers_by_id,
        tb,
        markers,
        inline_compounds,
        next_id,
    );
}

/// Traverse real FCP 11 `FFAnchoredAngle`'s `videoEffectsDict -> FFObjectDict -> value ->
/// FFObjectDictKeyValue { key = angleID } -> value -> FFEffectStack` and return the
/// `FFEffectStack` PKs matching `active_video_angle_id` (falling back to all stacks if None).
fn collect_angle_video_effect_stacks(
    graph: &EventGraph,
    pk: i64,
    active_video_angle_id: Option<&str>,
) -> Vec<i64> {
    let mut matched = Vec::new();
    let mut fallback = Vec::new();
    for dict_pk in graph.named_child_items(pk, "videoEffectsDict") {
        for kv_pk in graph.named_child_items(dict_pk, "value") {
            let Some(kv_node) = graph.nodes.get(&kv_pk) else {
                continue;
            };
            let key = kv_node
                .plist
                .as_ref()
                .and_then(|p| p.get("key"))
                .and_then(PlistValue::as_str)
                .unwrap_or("");
            let stacks = graph.named_child_items(kv_pk, "value");
            if let Some(wanted) = active_video_angle_id {
                if key == wanted {
                    matched.extend(stacks);
                } else if fallback.is_empty() {
                    fallback.extend(stacks);
                }
            } else {
                matched.extend(stacks);
            }
        }
    }
    if !matched.is_empty() {
        matched
    } else {
        fallback
    }
}

fn extract_active_audio_angles(pl: &PlistValue) -> Option<Vec<String>> {
    let arr = pl.get("audioAngles")?.as_array()?;
    let angles: Vec<String> = arr
        .iter()
        .filter_map(PlistValue::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .collect();
    Some(angles)
}

fn extract_active_angle_hint(graph: &EventGraph, pk: i64, pl: &PlistValue) -> Option<String> {
    for key in [
        "videoAngle",
        "activeVideoAngle",
        "videoAngleID",
        "activeAngleID",
        "angleID",
        "activeAngleName",
        "activeAudioAngle",
    ] {
        if let Some(s) = pl
            .get(key)
            .and_then(PlistValue::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(s.to_string());
        }
        if let Some(i) = pl.get(key).and_then(PlistValue::as_i64) {
            return Some(i.to_string());
        }
    }
    for rel in ["angleSwitches", "activeVideoAngle", "mcSources"] {
        for cpk in graph.named_child_items(pk, rel) {
            if let Some(cpl) = graph.nodes.get(&cpk).and_then(|n| n.plist.as_ref()) {
                for key in ["angleID", "videoAngleID", "activeAngleID", "angleName"] {
                    if let Some(s) = cpl
                        .get(key)
                        .and_then(PlistValue::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        return Some(s.to_string());
                    }
                }
            }
        }
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn walk_bundle_anchored_items(
    graph: &EventGraph,
    parent_pk: i64,
    parent_timeline_offset: FcpTime,
    parent_clipped_start: FcpTime,
    assets_by_id: &HashMap<String, BundleAsset>,
    containers_by_id: &HashMap<String, BundleContainerDef>,
    tb: &mut BundleTrackBuilder,
    markers: &mut Vec<Marker>,
    inline_compounds: &mut Vec<Sequence>,
    next_id: &mut usize,
) {
    if tb.walk_steps >= 200_000 || tb.active_pks.len() >= 64 || !tb.active_pks.insert(parent_pk) {
        return;
    }
    tb.walk_steps += 1;
    let saved_last_video_slot = tb.last_video_slot;
    let anchored = graph.named_child_items(parent_pk, "anchoredItems");
    for child_pk in anchored {
        let Some(child) = graph.nodes.get(&child_pk) else {
            continue;
        };
        let Some(pl) = &child.plist else {
            continue;
        };
        let raw_lane = pl
            .get("anchoredLane")
            .and_then(PlistValue::as_i64)
            .unwrap_or(1);
        if raw_lane == 999999 {
            continue;
        }
        let lane = raw_lane.clamp(-256, 256) as i32;
        let child_clipped_start = pl
            .get("clippedRange")
            .and_then(PlistValue::as_str)
            .and_then(parse_fcp_range)
            .map(|(s, _)| s)
            .unwrap_or(FcpTime::ZERO);

        let child_tl_offset = if let Some((child_anchor, parent_anchor)) = pl
            .get("anchorPair")
            .and_then(PlistValue::as_str)
            .and_then(parse_fcp_range)
        {
            parent_timeline_offset + (parent_anchor - parent_clipped_start)
                - (child_anchor - child_clipped_start)
        } else {
            parent_timeline_offset
        };

        parse_bundle_item(
            graph,
            child_pk,
            child_tl_offset,
            lane,
            assets_by_id,
            containers_by_id,
            tb,
            markers,
            inline_compounds,
            next_id,
        );
    }
    tb.last_video_slot = saved_last_video_slot;
    tb.active_pks.remove(&parent_pk);
}

// ── Bundle Markers & Retiming Decoders ──────────────────────────────────

fn extract_bundle_markers(
    graph: &EventGraph,
    parent_pk: i64,
    origin: FcpTime,
    tc_offset: FcpTime,
    fps: Rational,
    scope: MarkerScope,
    out: &mut Vec<Marker>,
) {
    let mut marker_pks = graph.named_child_items(parent_pk, "markers");
    marker_pks.extend(graph.named_child_items(parent_pk, "metadata"));
    marker_pks.extend(graph.named_child_items(parent_pk, "anchoredItems"));

    for mpk in marker_pks {
        let Some(node) = graph.nodes.get(&mpk) else {
            continue;
        };
        if !matches!(
            node.ztype.as_str(),
            "FFMarker"
                | "FFChapterMarker"
                | "FFToDoMarker"
                | "FFAnchoredMarker"
                | "FFAnchoredTimeMarker"
        ) {
            continue;
        }
        let Some(pl) = &node.plist else {
            continue;
        };
        let (m_start, m_dur) = if node.ztype == "FFAnchoredTimeMarker" {
            let s = pl
                .get("anchorPair")
                .and_then(PlistValue::as_str)
                .and_then(parse_fcp_range)
                .map(|(_, parent_anchor)| parent_anchor)
                .or_else(|| {
                    pl.get("start")
                        .and_then(PlistValue::as_str)
                        .and_then(FcpTime::parse)
                })
                .unwrap_or(origin);
            let d = pl
                .get("duration")
                .and_then(PlistValue::as_str)
                .and_then(FcpTime::parse)
                .unwrap_or(FcpTime::ZERO);
            (s, d)
        } else {
            pl.get("range")
                .or_else(|| pl.get("clippedRange"))
                .and_then(PlistValue::as_str)
                .and_then(parse_fcp_range)
                .unwrap_or_else(|| {
                    let s = pl
                        .get("start")
                        .and_then(PlistValue::as_str)
                        .and_then(FcpTime::parse)
                        .unwrap_or(origin);
                    let d = pl
                        .get("duration")
                        .and_then(PlistValue::as_str)
                        .and_then(FcpTime::parse)
                        .unwrap_or(FcpTime::ZERO);
                    (s, d)
                })
        };

        let rel_time = if scope == MarkerScope::Sequence {
            m_start - tc_offset
        } else {
            m_start - origin
        };
        let frame = rel_time.to_frames(fps).max(0);
        let duration_frames = m_dur.to_frames(fps).max(1);
        let name = pl
            .get("name")
            .or_else(|| pl.get("displayName"))
            .or_else(|| pl.get("value"))
            .and_then(PlistValue::as_str)
            .unwrap_or("Marker")
            .to_string();
        let comment = pl
            .get("note")
            .or_else(|| pl.get("comment"))
            .or_else(|| pl.get("metadata").and_then(|m| m.get("notes")))
            .and_then(PlistValue::as_str)
            .unwrap_or("")
            .to_string();
        let is_chapter = node.ztype == "FFChapterMarker"
            || pl
                .get("isChapter")
                .and_then(PlistValue::as_bool)
                .unwrap_or(false);
        let is_todo = node.ztype == "FFToDoMarker"
            || pl
                .get("isTodo")
                .and_then(PlistValue::as_bool)
                .unwrap_or(false);
        let is_completed = pl
            .get("isCompleted")
            .or_else(|| pl.get("completed"))
            .and_then(PlistValue::as_bool)
            .unwrap_or(false);
        let color = if is_chapter {
            "Orange"
        } else if is_todo {
            if is_completed { "Green" } else { "Red" }
        } else {
            "Blue"
        }
        .to_string();

        out.push(Marker {
            frame,
            duration_frames,
            name,
            comment,
            color,
            scope,
            marker_type: if is_chapter {
                MarkerType::Chapter
            } else {
                MarkerType::Comment
            },
            ..Default::default()
        });
    }
}

struct BundleRetiming {
    speed_percent: f64,
    reversed: bool,
    speed_keyframes: Vec<SpeedKeyframe>,
    retime_interpolation: RetimeInterpolation,
    maintain_audio_pitch: Option<bool>,
    source_range_sec: Option<(f64, f64)>,
    freeze_hold_sec: Option<f64>,
}

impl Default for BundleRetiming {
    fn default() -> Self {
        Self {
            speed_percent: 100.0,
            reversed: false,
            speed_keyframes: Vec::new(),
            retime_interpolation: RetimeInterpolation::Default,
            maintain_audio_pitch: None,
            source_range_sec: None,
            freeze_hold_sec: None,
        }
    }
}

fn resolve_bundle_source_frames(
    clipped_start: FcpTime,
    clipped_dur: FcpTime,
    asset_start: FcpTime,
    fps: Rational,
    retiming: &BundleRetiming,
) -> (i64, i64) {
    let fps_f = fps.as_f64().max(1.0);
    let asset_start_sec = asset_start.as_seconds();
    if let Some(hold_sec) = retiming.freeze_hold_sec {
        let h = ((hold_sec - asset_start_sec).max(0.0) * fps_f).round() as i64;
        return (h, h.saturating_add(1));
    }
    if let Some((s_min, s_max)) = retiming.source_range_sec {
        let s_in = ((s_min - asset_start_sec).max(0.0) * fps_f).round() as i64;
        let s_out = (((s_max - asset_start_sec).max(0.0) * fps_f).round() as i64)
            .max(s_in.saturating_add(1));
        return (s_in, s_out);
    }
    let src_in = (clipped_start - asset_start).to_frames(fps).max(0);
    let src_out = ((clipped_start + clipped_dur) - asset_start)
        .to_frames(fps)
        .max(src_in.saturating_add(1));
    (src_in, src_out)
}

fn offset_bundle_speed_keyframes(kfs: &[SpeedKeyframe], base_start: FcpTime) -> Vec<SpeedKeyframe> {
    if kfs.is_empty() {
        return Vec::new();
    }
    let base_sec = base_start.as_seconds();
    kfs.iter()
        .map(|kf| SpeedKeyframe {
            timeline_sec: kf.timeline_sec,
            source_sec: (kf.source_sec - base_sec).max(0.0),
            ease_in_sec: kf.ease_in_sec,
            ease_out_sec: kf.ease_out_sec,
        })
        .collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BundleSpatialConform {
    Fit,
    Fill,
    None,
}

fn extract_bundle_spatial_conform_mode(pl: &PlistValue) -> BundleSpatialConform {
    if let Some(v) = pl.get("spatialConformType").and_then(PlistValue::as_i64) {
        return match v {
            1 => BundleSpatialConform::Fill,
            2 => BundleSpatialConform::None,
            _ => BundleSpatialConform::Fit,
        };
    }
    if let Some(s) = pl.get("spatialConformType").and_then(PlistValue::as_str) {
        return match s.trim().to_ascii_lowercase().as_str() {
            "fill" => BundleSpatialConform::Fill,
            "none" => BundleSpatialConform::None,
            _ => BundleSpatialConform::Fit,
        };
    }
    BundleSpatialConform::Fit
}

fn apply_bundle_spatial_conform(
    motion: &mut MotionTransform,
    mode: BundleSpatialConform,
    src_w: u32,
    src_h: u32,
    seq_w: u32,
    seq_h: u32,
) {
    if mode == BundleSpatialConform::None
        || src_w == 0
        || src_h == 0
        || seq_w == 0
        || seq_h == 0
        || (src_w == seq_w && src_h == seq_h)
    {
        return;
    }
    let rx = seq_w as f64 / src_w as f64;
    let ry = seq_h as f64 / src_h as f64;
    let factor = match mode {
        BundleSpatialConform::Fit => rx.min(ry),
        BundleSpatialConform::Fill => rx.max(ry),
        BundleSpatialConform::None => 1.0,
    };
    if !factor.is_finite() || factor <= 1e-6 || (factor - 1.0).abs() <= 1e-6 {
        return;
    }
    motion.scale *= factor;
    if let Some(sy) = motion.scale_y.as_mut() {
        *sy *= factor;
    }
    for kf in &mut motion.scale_keyframes {
        kf.value *= factor;
    }
    for kf in &mut motion.scale_y_keyframes {
        kf.value *= factor;
    }
}

/// Parse Final Cut Pro OZML `FFRetimingVideoEffect` (`FFRetime`) / `FFRetimingAudioEffect`
/// (`FFRetimeAudio`) `channelData` XML.
fn parse_ozml_retiming(
    xml_bytes: &[u8],
) -> Option<(Vec<SpeedKeyframe>, RetimeInterpolation, Option<bool>)> {
    let text = std::str::from_utf8(xml_bytes).ok()?;
    let cleaned = nle_core::strip_safe_xml_doctype(text).ok()?;
    let doc = Document::parse_with_options(&cleaned, crate::SAFE_XML_OPTIONS).ok()?;

    let mut raw_pts: Vec<(f64, f64, Option<f64>, Option<f64>)> = Vec::new();
    let mut interp = RetimeInterpolation::Default;
    let mut preserve_pitch: Option<bool> = None;

    for param in doc.descendants().filter(|n| n.has_tag_name("parameter")) {
        let name = param.attribute("name").unwrap_or("");
        let pid = param.attribute("id").unwrap_or("");
        if name == "Time Map" || pid == "1002" {
            if let Some(curve) = param.children().find(|n| n.has_tag_name("curve")) {
                for kp in curve.children().filter(|n| n.has_tag_name("keypoint")) {
                    let t = kp
                        .children()
                        .find(|n| n.has_tag_name("time"))
                        .and_then(|n| n.text())
                        .and_then(parse_ozml_rational_time_sec);
                    let v = kp
                        .children()
                        .find(|n| n.has_tag_name("value"))
                        .and_then(|n| n.text())
                        .and_then(|s| s.trim().parse::<f64>().ok());
                    let in_tan = kp
                        .children()
                        .find(|n| n.has_tag_name("inputTangentValue"))
                        .and_then(|n| n.text())
                        .and_then(|s| s.trim().parse::<f64>().ok())
                        .filter(|x| x.is_finite() && *x > 1e-6);
                    let out_tan = kp
                        .children()
                        .find(|n| n.has_tag_name("outputTangentValue"))
                        .and_then(|n| n.text())
                        .and_then(|s| s.trim().parse::<f64>().ok())
                        .filter(|x| x.is_finite() && *x > 1e-6);
                    if let (Some(t_sec), Some(src_sec)) = (t, v)
                        && t_sec.is_finite()
                        && src_sec.is_finite()
                    {
                        raw_pts.push((t_sec, src_sec, in_tan, out_tan));
                    }
                }
            }
        } else if name == "Frame Sampling" || pid == "1003" {
            if let Some(val) = param
                .children()
                .find(|n| n.has_tag_name("curve"))
                .and_then(|c| c.attribute("value"))
                .and_then(|s| s.trim().parse::<u32>().ok())
            {
                interp = match val {
                    0 => RetimeInterpolation::Default,
                    1 => RetimeInterpolation::FrameSampling,
                    2 => RetimeInterpolation::FrameBlending,
                    3..=6 => RetimeInterpolation::OpticalFlow,
                    _ => RetimeInterpolation::Default,
                };
            }
        } else if (name == "Preserve Pitch" || pid == "1016")
            && let Some(val) = param
                .children()
                .find(|n| n.has_tag_name("curve"))
                .and_then(|c| c.attribute("value"))
                .and_then(|s| s.trim().parse::<i32>().ok())
        {
            preserve_pitch = Some(val != 0);
        }
    }

    if raw_pts.len() < 2 {
        return None;
    }
    raw_pts.sort_by(|a, b| a.0.total_cmp(&b.0));

    // Convert FCP OZML tangent fractions (`inputTangentValue` / `outputTangentValue` > 0)
    // into ease-in / ease-out durations in seconds along incoming / outgoing segments.
    let n = raw_pts.len();
    let mut knots = Vec::with_capacity(n);
    for i in 0..n {
        let (t, v, in_frac, out_frac) = raw_pts[i];
        let ease_in = if i > 0 {
            in_frac
                .map(|f| f * (t - raw_pts[i - 1].0).max(0.0))
                .unwrap_or(0.0)
        } else {
            0.0
        };
        let ease_out = if i + 1 < n {
            out_frac
                .map(|f| f * (raw_pts[i + 1].0 - t).max(0.0))
                .unwrap_or(0.0)
        } else {
            0.0
        };
        knots.push(SpeedKeyframe::eased(t, v, ease_in, ease_out));
    }

    Some((knots, interp, preserve_pitch))
}

fn extract_bundle_retiming(
    graph: &EventGraph,
    clip_pk: i64,
    clip_pl: &PlistValue,
    clipped_start: FcpTime,
    clipped_dur: FcpTime,
) -> BundleRetiming {
    // 1. Primary: Inspect FCP 11 FFRetimingVideoEffect / FFRetimingAudioEffect inside the
    //    clip's own videoEffects / videoEffectsDict (for FFAnchoredAngle) / audioEffects stacks
    //    (ignoring child FFAnchoredMediaComponent stacks, which hold identity 100% retiming).
    let mut clip_stacks = graph.named_child_items(clip_pk, "videoEffects");
    let active_video_angle = clip_pl
        .get("videoAngle")
        .and_then(PlistValue::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    clip_stacks.extend(collect_angle_video_effect_stacks(
        graph,
        clip_pk,
        active_video_angle,
    ));
    clip_stacks.extend(graph.named_child_items(clip_pk, "audioEffects"));

    let mut video_knots: Option<Vec<SpeedKeyframe>> = None;
    let mut audio_knots: Option<Vec<SpeedKeyframe>> = None;
    let mut retime_interp = RetimeInterpolation::Default;
    let mut maintain_audio_pitch: Option<bool> = None;

    for spk in clip_stacks {
        let mut fx_pks = graph.named_child_items(spk, "intrinsicEffects");
        fx_pks.extend(graph.named_child_items(spk, "effects"));
        for fx_pk in fx_pks {
            let Some(fx_node) = graph.nodes.get(&fx_pk) else {
                continue;
            };
            let is_v_retime = fx_node.ztype == "FFRetimingVideoEffect";
            let is_a_retime = fx_node.ztype == "FFRetimingAudioEffect";
            if !is_v_retime && !is_a_retime {
                continue;
            }
            let Some(fx_pl) = &fx_node.plist else {
                continue;
            };
            let Some(xml_bytes) = fx_pl.get("channelData").and_then(PlistValue::as_bytes) else {
                continue;
            };
            if let Some((knots, interp, pitch)) = parse_ozml_retiming(xml_bytes) {
                if is_v_retime {
                    video_knots = Some(knots);
                    if interp != RetimeInterpolation::Default {
                        retime_interp = interp;
                    }
                } else {
                    audio_knots = Some(knots);
                    if pitch.is_some() {
                        maintain_audio_pitch = pitch;
                    }
                }
            }
        }
    }

    if let Some(knots) = video_knots.or(audio_knots) {
        let t_start = clipped_start.as_seconds();
        let dur_sec = clipped_dur.as_seconds();
        if let Some(sliced) = slice_speed_curve(&knots, t_start, dur_sec) {
            let is_identity = sliced.speed_keyframes.is_empty()
                && sliced.freeze_hold_sec.is_none()
                && !sliced.reversed
                && (sliced.speed_percent - 100.0).abs() < 0.05;
            return BundleRetiming {
                speed_percent: if is_identity {
                    100.0
                } else {
                    sliced.speed_percent
                },
                reversed: if is_identity { false } else { sliced.reversed },
                speed_keyframes: sliced.speed_keyframes,
                retime_interpolation: retime_interp,
                maintain_audio_pitch,
                source_range_sec: Some((sliced.source_min_sec, sliced.source_max_sec)),
                freeze_hold_sec: sliced.freeze_hold_sec,
            };
        }
    }

    // 2. Fallback: direct speed / reverse properties on the collection plist (legacy/synthetic)
    if let Some(rate) = clip_pl
        .get("rate")
        .or_else(|| clip_pl.get("speed"))
        .and_then(PlistValue::as_f64)
        && rate.is_finite()
        && (rate - 1.0).abs() > 1e-4
    {
        let pct = if rate.abs() <= 20.0 {
            rate * 100.0
        } else {
            rate
        };
        return BundleRetiming {
            speed_percent: pct.abs(),
            reversed: pct < 0.0,
            ..Default::default()
        };
    }

    // 3. Fallback: child timeMap / FFTimeMap nodes (legacy/synthetic)
    let mut tm_pks = graph.named_child_items(clip_pk, "timeMap");
    tm_pks.extend(graph.named_child_items(clip_pk, "timeRemap"));
    for comp_pk in graph.named_child_items(clip_pk, "containedItems") {
        tm_pks.extend(graph.named_child_items(comp_pk, "timeMap"));
    }

    for tpk in tm_pks {
        let Some(tnode) = graph.nodes.get(&tpk) else {
            continue;
        };
        let Some(tpl) = &tnode.plist else {
            continue;
        };
        if let Some(pts_arr) = tpl
            .get("timePoints")
            .or_else(|| tpl.get("points"))
            .and_then(PlistValue::as_array)
        {
            let mut pts: Vec<SpeedKeyframe> = Vec::new();
            for pt in pts_arr {
                let t = pt
                    .get("time")
                    .and_then(PlistValue::as_str)
                    .and_then(FcpTime::parse)
                    .map(|ft| ft.num as f64 / ft.den.max(1) as f64)
                    .or_else(|| pt.get("time").and_then(PlistValue::as_f64));
                let v = pt
                    .get("value")
                    .and_then(PlistValue::as_str)
                    .and_then(FcpTime::parse)
                    .map(|ft| ft.num as f64 / ft.den.max(1) as f64)
                    .or_else(|| pt.get("value").and_then(PlistValue::as_f64));
                if let (Some(timeline_sec), Some(source_sec)) = (t, v)
                    && timeline_sec.is_finite()
                    && source_sec.is_finite()
                {
                    pts.push(SpeedKeyframe::linear(timeline_sec, source_sec));
                }
            }
            if pts.len() >= 2 {
                let dt = pts.last().unwrap().timeline_sec - pts[0].timeline_sec;
                let dv = pts.last().unwrap().source_sec - pts[0].source_sec;
                if dt.abs() > 1e-6 {
                    let speed = (dv / dt) * 100.0;
                    let kfs = if pts.len() > 2 { pts } else { Vec::new() };
                    return BundleRetiming {
                        speed_percent: speed.abs(),
                        reversed: speed < 0.0,
                        speed_keyframes: kfs,
                        ..Default::default()
                    };
                }
            }
        }
        if let Some(rate) = tpl.get("rate").and_then(PlistValue::as_f64)
            && rate.is_finite()
            && (rate - 1.0).abs() > 1e-4
        {
            let pct = if rate.abs() <= 20.0 {
                rate * 100.0
            } else {
                rate
            };
            return BundleRetiming {
                speed_percent: pct.abs(),
                reversed: pct < 0.0,
                ..Default::default()
            };
        }
    }

    BundleRetiming::default()
}

// ── Effect & OZML Decoding ──────────────────────────────────────────────

fn extract_bundle_fades(clip_pl: &PlistValue, seq_fps: Rational) -> (i64, i64) {
    let parse_dur = |key: &str| -> i64 {
        clip_pl
            .get(key)
            .and_then(|v| {
                v.as_str()
                    .and_then(FcpTime::parse)
                    .map(|t| t.to_frames(seq_fps).max(0))
                    .or_else(|| {
                        v.as_f64()
                            .filter(|s| s.is_finite() && *s > 0.0)
                            .map(|sec| (sec * seq_fps.as_f64().max(1.0)).round() as i64)
                    })
            })
            .unwrap_or(0)
    };
    let fade_in = parse_dur("fadeInDuration").max(parse_dur("fadeInOffset"));
    let fade_out = parse_dur("fadeOutDuration").max(parse_dur("fadeOutOffset"));
    (fade_in, fade_out)
}

struct BundleTrackerTrack {
    input_w: f64,
    input_h: f64,
    radius_x: f64,
    radius_y: f64,
    keyframes: Vec<MaskKeyframe>,
}

fn parse_ozml_rational_time_sec(s: &str) -> Option<f64> {
    let mut parts = s.split_whitespace();
    let num: f64 = parts.next()?.parse().ok()?;
    let den: f64 = parts.next()?.parse().ok()?;
    if num.is_finite() && den.is_finite() && den.abs() > 1e-9 {
        let q = num / den;
        q.is_finite().then_some(q)
    } else {
        None
    }
}

fn parse_ozml_curve_value_and_kfs(
    param: roxmltree::Node<'_, '_>,
) -> (Option<f64>, Vec<(f64, f64)>) {
    let Some(curve) = param
        .children()
        .find(|n| n.is_element() && n.has_tag_name("curve"))
    else {
        return (None, Vec::new());
    };
    let static_val = curve
        .attribute("value")
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|v| v.is_finite());
    let mut kfs = Vec::new();
    for kp in curve
        .children()
        .filter(|n| n.is_element() && n.has_tag_name("keypoint"))
    {
        let t = kp
            .children()
            .find(|n| n.is_element() && n.has_tag_name("time"))
            .and_then(|n| n.text())
            .and_then(parse_ozml_rational_time_sec);
        let v = kp
            .children()
            .find(|n| n.is_element() && n.has_tag_name("value"))
            .and_then(|n| n.text())
            .and_then(|s| s.trim().parse::<f64>().ok())
            .filter(|v| v.is_finite());
        if let (Some(ts), Some(val)) = (t, v) {
            kfs.push((ts, val));
        }
    }
    kfs.sort_by(|a, b| a.0.total_cmp(&b.0));
    (static_val, kfs)
}

fn sample_ozml_curve(kfs: &[(f64, f64)], t: f64, default: f64) -> f64 {
    if kfs.is_empty() {
        return default;
    }
    if t <= kfs[0].0 {
        return kfs[0].1;
    }
    if t >= kfs[kfs.len() - 1].0 {
        return kfs[kfs.len() - 1].1;
    }
    for w in kfs.windows(2) {
        if t >= w[0].0 && t <= w[1].0 {
            let dt = w[1].0 - w[0].0;
            if dt <= 1e-9 {
                return w[0].1;
            }
            let a = (t - w[0].0) / dt;
            return w[0].1 + (w[1].1 - w[0].1) * a;
        }
    }
    kfs[0].1
}

/// Parse an FCP `FFImprovedEllipseMask` or `FFTrackerShapeMask` OZML `channelData` XML.
#[allow(clippy::type_complexity)]
fn parse_fcp_shape_mask_ozml(
    xml_bytes: &[u8],
    seq_width: u32,
    seq_height: u32,
    clip_start_sec: f64,
) -> (
    f64,
    f64,
    f64,
    f64,
    f64,
    f64,
    f64,
    f64,
    f64,
    f64,
    f64,
    bool,
    Vec<MaskKeyframe>,
) {
    let mut input_w = seq_width.max(1) as f64;
    let mut input_h = seq_height.max(1) as f64;
    let mut rad_x = input_h * 0.25;
    let mut rad_y = input_h * 0.25;
    let mut curvature = 1.0;
    let mut feather_px = 0.0;
    let mut invert = false;
    let mut pos_x = 0.0;
    let mut pos_y = 0.0;
    let mut rot_rad = 0.0;
    let mut scale_x = 1.0;
    let mut scale_y = 1.0;

    let mut pos_x_kfs = Vec::new();
    let mut pos_y_kfs = Vec::new();
    let mut rot_kfs = Vec::new();
    let mut scale_x_kfs = Vec::new();
    let mut scale_y_kfs = Vec::new();

    let xml = String::from_utf8_lossy(xml_bytes);
    if let Ok(cleaned) = nle_core::strip_safe_xml_doctype(&xml)
        && let Ok(doc) = Document::parse_with_options(&cleaned, crate::SAFE_XML_OPTIONS)
    {
        // Only walk direct children under the root mask parameter (skip nested "Tracking Data")
        for param in doc
            .descendants()
            .filter(|n| n.is_element() && n.has_tag_name("parameter"))
        {
            // Skip everything inside "Tracking Data"
            let in_tracking_data = param
                .ancestors()
                .any(|a| a.attribute("name") == Some("Tracking Data"));
            if in_tracking_data {
                continue;
            }
            let pname = param.attribute("name").unwrap_or("");
            let parent_name = param
                .parent()
                .and_then(|p| p.attribute("name"))
                .unwrap_or("");
            let grand_name = param
                .parent()
                .and_then(|p| p.parent())
                .and_then(|p| p.attribute("name"))
                .unwrap_or("");
            let (val, kfs) = parse_ozml_curve_value_and_kfs(param);
            match (grand_name, parent_name, pname) {
                (_, _, "Invert Mask") => {
                    if let Some(v) = val {
                        invert = v.abs() > 0.5;
                    }
                }
                (_, _, "Curvature") => {
                    if let Some(v) = val {
                        curvature = v;
                    }
                }
                (_, _, "Feather") => {
                    if let Some(v) = val {
                        feather_px = v.max(0.0);
                    }
                }
                (_, "Input Size", "X") => {
                    if let Some(v) = val.filter(|&v| v > 1.0) {
                        input_w = v;
                    }
                }
                (_, "Input Size", "Y") => {
                    if let Some(v) = val.filter(|&v| v > 1.0) {
                        input_h = v;
                    }
                }
                (_, "Radius", "X") => {
                    if let Some(v) = val {
                        rad_x = v.max(1.0);
                    }
                }
                (_, "Radius", "Y") => {
                    if let Some(v) = val {
                        rad_y = v.max(1.0);
                    }
                }
                ("Transforms", "Position", "X") => {
                    if let Some(v) = val {
                        pos_x = v;
                    }
                    if !kfs.is_empty() {
                        pos_x_kfs = kfs;
                    }
                }
                ("Transforms", "Position", "Y") => {
                    if let Some(v) = val {
                        pos_y = v;
                    }
                    if !kfs.is_empty() {
                        pos_y_kfs = kfs;
                    }
                }
                (_, "Transforms", "Rotation") => {
                    if let Some(v) = val {
                        rot_rad = v;
                    }
                    if !kfs.is_empty() {
                        rot_kfs = kfs;
                    }
                }
                ("Transforms", "Scale", "X") => {
                    if let Some(v) = val {
                        scale_x = v;
                    }
                    if !kfs.is_empty() {
                        scale_x_kfs = kfs;
                    }
                }
                ("Transforms", "Scale", "Y") => {
                    if let Some(v) = val {
                        scale_y = v;
                    }
                    if !kfs.is_empty() {
                        scale_y_kfs = kfs;
                    }
                }
                _ => {}
            }
        }
    }

    let mut times: Vec<f64> = Vec::new();
    for (t, _) in pos_x_kfs
        .iter()
        .chain(pos_y_kfs.iter())
        .chain(rot_kfs.iter())
        .chain(scale_x_kfs.iter())
        .chain(scale_y_kfs.iter())
    {
        times.push(*t);
    }
    times.sort_by(|a, b| a.total_cmp(b));
    times.dedup_by(|a, b| (*a - *b).abs() < 1e-4);

    let mut keyframes = Vec::new();
    if times.len() > 1 {
        let max_t = times.last().copied().unwrap_or(0.0);
        let is_clip_abs = clip_start_sec > 1e-3 && max_t >= clip_start_sec - 1e-3;
        let base_t = if is_clip_abs { clip_start_sec } else { 0.0 };
        let mut effective_times: Vec<f64> = Vec::with_capacity(times.len() + 1);
        if is_clip_abs {
            let has_before = times.iter().any(|&t| t < base_t - 1e-3);
            let has_at_base = times.iter().any(|&t| (t - base_t).abs() <= 1e-3);
            if has_before && !has_at_base {
                effective_times.push(base_t);
            }
            for t in times {
                if t >= base_t - 1e-3 {
                    effective_times.push(t);
                }
            }
        } else {
            effective_times = times;
        }
        for t in effective_times {
            let px = sample_ozml_curve(&pos_x_kfs, t, pos_x);
            let py = sample_ozml_curve(&pos_y_kfs, t, pos_y);
            let sx = sample_ozml_curve(&scale_x_kfs, t, scale_x);
            let sy = sample_ozml_curve(&scale_y_kfs, t, scale_y);
            let rr = sample_ozml_curve(&rot_kfs, t, rot_rad);
            keyframes.push(MaskKeyframe {
                time_sec: (t - base_t).max(0.0),
                center_x: 0.5 + px / input_w,
                center_y: 0.5 - py / input_h,
                radius_x: ((rad_x * sx).abs() / input_w).max(1e-4),
                radius_y: ((rad_y * sy).abs() / input_h).max(1e-4),
                rotation_deg: -rr.to_degrees(),
                feather: Some((feather_px / input_w).clamp(0.0, 0.5)),
                homography: None,
            });
        }
    }

    (
        input_w, input_h, rad_x, rad_y, curvature, feather_px, pos_x, pos_y, rot_rad, scale_x,
        scale_y, invert, keyframes,
    )
}

fn parse_ozml_motion_effect_values(graph: &EventGraph, fx_pk: i64) -> Vec<EffectParameter> {
    let mut params = Vec::new();
    for val_pk in graph.named_child_items(fx_pk, "effectValues") {
        let Some(vnode) = graph.nodes.get(&val_pk) else {
            continue;
        };
        if vnode.ztype != "FFMotionEffectValue" {
            continue;
        }
        let Some(vpl) = vnode.plist.as_ref() else {
            continue;
        };
        let Some(xml_bytes) = vpl.get("data").and_then(PlistValue::as_bytes) else {
            continue;
        };
        let xml = String::from_utf8_lossy(xml_bytes);
        let Ok(cleaned) = nle_core::strip_safe_xml_doctype(&xml) else {
            continue;
        };
        let Ok(doc) = Document::parse_with_options(&cleaned, crate::SAFE_XML_OPTIONS) else {
            continue;
        };
        for p in doc
            .descendants()
            .filter(|n| n.is_element() && n.has_tag_name("parameter"))
        {
            let pname = p.attribute("name").unwrap_or("").trim();
            if pname.is_empty() {
                continue;
            }
            let (val, kfs) = parse_ozml_curve_value_and_kfs(p);
            if let Some(v) = val {
                params.push(EffectParameter {
                    id: p.attribute("id").unwrap_or(pname).to_string(),
                    name: pname.to_string(),
                    value: format!("{v:.6}"),
                    is_animated: kfs.len() > 1,
                });
            }
        }
    }
    params
}

fn collect_bundle_trackers(
    graph: &EventGraph,
    stack_pks: &[i64],
    seq_width: u32,
    seq_height: u32,
    clip_start_sec: f64,
) -> HashMap<String, BundleTrackerTrack> {
    let mut trackers = HashMap::new();
    for &spk in stack_pks {
        let mut fx_pks = graph.named_child_items(spk, "intrinsicEffects");
        fx_pks.extend(graph.named_child_items(spk, "effects"));
        for fx_pk in fx_pks {
            let Some(node) = graph.nodes.get(&fx_pk) else {
                continue;
            };
            if node.ztype != "FFVideoTrackerEffect" {
                continue;
            }
            for mask_pk in graph.named_child_items(fx_pk, "masks") {
                let Some(mnode) = graph.nodes.get(&mask_pk) else {
                    continue;
                };
                if mnode.ztype != "FFTrackerShapeMask" {
                    continue;
                }
                let Some(mpl) = mnode.plist.as_ref() else {
                    continue;
                };
                let Some(uid) = mpl
                    .get("trackerUID")
                    .and_then(PlistValue::as_str)
                    .filter(|s| !s.is_empty())
                else {
                    continue;
                };
                let Some(xml_bytes) = mpl.get("channelData").and_then(PlistValue::as_bytes) else {
                    continue;
                };
                let (input_w, input_h, rad_x, rad_y, _, _, _, _, _, _, _, _, keyframes) =
                    parse_fcp_shape_mask_ozml(xml_bytes, seq_width, seq_height, clip_start_sec);
                trackers.insert(
                    uid.to_string(),
                    BundleTrackerTrack {
                        input_w,
                        input_h,
                        radius_x: rad_x,
                        radius_y: rad_y,
                        keyframes,
                    },
                );
            }
        }
    }
    trackers
}

fn parse_bundle_mask_node(
    graph: &EventGraph,
    mask_pk: i64,
    trackers: &HashMap<String, BundleTrackerTrack>,
    seq_width: u32,
    seq_height: u32,
    clip_start_sec: f64,
) -> Option<MaskLayer> {
    let node = graph.nodes.get(&mask_pk)?;
    let pl = node.plist.as_ref()?;
    let display_name = pl
        .get("displayName")
        .and_then(PlistValue::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("Mask")
        .to_string();
    let blend_mode = match pl
        .get("blendMode")
        .and_then(PlistValue::as_i64)
        .unwrap_or(0)
    {
        1 => MaskBlendMode::Subtract,
        2 => MaskBlendMode::Intersect,
        _ => MaskBlendMode::Add,
    };

    match node.ztype.as_str() {
        "FFImprovedEllipseMask" => {
            let xml_bytes = pl.get("channelData").and_then(PlistValue::as_bytes)?;
            let (
                mut input_w,
                mut input_h,
                mut rad_x,
                mut rad_y,
                curvature,
                feather_px,
                pos_x,
                pos_y,
                rot_rad,
                scale_x,
                scale_y,
                invert,
                mut keyframes,
            ) = parse_fcp_shape_mask_ozml(xml_bytes, seq_width, seq_height, clip_start_sec);

            if let Some(tuid) = pl
                .get("connectedTrackerUID")
                .and_then(PlistValue::as_str)
                .filter(|s| !s.is_empty())
                && let Some(tr) = trackers.get(tuid)
                && !tr.keyframes.is_empty()
            {
                input_w = tr.input_w;
                input_h = tr.input_h;
                rad_x = tr.radius_x;
                rad_y = tr.radius_y;
                keyframes = tr.keyframes.clone();
            }

            let feather = (feather_px / input_w.max(1.0)).clamp(0.0, 0.5);
            let (cx, cy, rx, ry, rot_deg) = if let Some(k0) = keyframes.first() {
                (
                    k0.center_x,
                    k0.center_y,
                    k0.radius_x,
                    k0.radius_y,
                    k0.rotation_deg,
                )
            } else {
                (
                    0.5 + pos_x / input_w,
                    0.5 - pos_y / input_h,
                    ((rad_x * scale_x).abs() / input_w).max(1e-4),
                    ((rad_y * scale_y).abs() / input_h).max(1e-4),
                    -rot_rad.to_degrees(),
                )
            };

            let geometry = if curvature >= 0.5 {
                MaskGeometry::Ellipse {
                    center_x: cx,
                    center_y: cy,
                    radius_x: rx,
                    radius_y: ry,
                    rotation_deg: rot_deg,
                }
            } else {
                // Convert rotated rectangle (cx, cy, rx, ry, rot_deg) -> 4 normalized corners [TL, TR, BR, BL]
                let rad = rot_deg.to_radians();
                let (sin_r, cos_r) = rad.sin_cos();
                let rot_corner = |dx_n: f64, dy_n: f64| -> (f64, f64) {
                    let px = dx_n * input_w;
                    let py = dy_n * input_h;
                    let rpx = px * cos_r - py * sin_r;
                    let rpy = px * sin_r + py * cos_r;
                    (cx + rpx / input_w, cy + rpy / input_h)
                };
                MaskGeometry::Quad {
                    corners: [
                        rot_corner(-rx, -ry),
                        rot_corner(rx, -ry),
                        rot_corner(rx, ry),
                        rot_corner(-rx, ry),
                    ],
                }
            };

            Some(MaskLayer {
                name: display_name,
                blend_mode,
                inverted: invert,
                enabled: true,
                opacity: 100.0,
                feather,
                expansion: 0.0,
                geometry,
                keyframes,
            })
        }
        "FFSegmentationMask" => Some(MaskLayer {
            name: display_name,
            blend_mode,
            inverted: false,
            enabled: true,
            opacity: 100.0,
            feather: 0.0,
            expansion: 0.0,
            geometry: MaskGeometry::AiMask {
                ai_kind: AiMaskKind::MagneticMask,
                prompts: Vec::new(),
                subject_hint: None,
            },
            keyframes: Vec::new(),
        }),
        "FFSemanticMask" => {
            let mut subject_hint = None;
            if let Some(xml_bytes) = pl.get("channelData").and_then(PlistValue::as_bytes) {
                let xml = String::from_utf8_lossy(xml_bytes);
                if let Ok(cleaned) = nle_core::strip_safe_xml_doctype(&xml)
                    && let Ok(doc) =
                        Document::parse_with_options(&cleaned, crate::SAFE_XML_OPTIONS)
                {
                    for p in doc
                        .descendants()
                        .filter(|n| n.is_element() && n.has_tag_name("parameter"))
                    {
                        if p.attribute("name") == Some("Type") {
                            let (val, _) = parse_ozml_curve_value_and_kfs(p);
                            if let Some(code) = val.map(|v| v.round() as i64) {
                                subject_hint = Some(match code {
                                    10 => "Person".to_string(),
                                    other => format!("Subject Type {other}"),
                                });
                            }
                        }
                    }
                }
            }
            Some(MaskLayer {
                name: display_name,
                blend_mode,
                inverted: false,
                enabled: true,
                opacity: 100.0,
                feather: 0.0,
                expansion: 0.0,
                geometry: MaskGeometry::AiMask {
                    ai_kind: AiMaskKind::AutoMask,
                    prompts: Vec::new(),
                    subject_hint,
                },
                keyframes: Vec::new(),
            })
        }
        _ => None,
    }
}

fn extract_bundle_effects(
    graph: &EventGraph,
    stack_pks: &[i64],
    seq_width: u32,
    seq_height: u32,
    clip_start_sec: f64,
    next_id: &mut usize,
) -> (
    MotionTransform,
    f64,
    BlendMode,
    f64,
    Vec<EffectInstance>,
    Vec<LumetriData>,
) {
    let mut motion = MotionTransform::default();
    let mut opacity = 100.0_f64;
    let mut blend_mode = BlendMode::Normal;
    let mut volume_db = 0.0_f64;
    let mut effects = Vec::new();
    let mut lumetri_effects = Vec::new();
    let mut visited = HashSet::new();
    let trackers = collect_bundle_trackers(graph, stack_pks, seq_width, seq_height, clip_start_sec);

    for &spk in stack_pks {
        let mut fx_pks = graph.named_child_items(spk, "intrinsicEffects");
        fx_pks.extend(graph.named_child_items(spk, "effects"));

        for fx_pk in fx_pks {
            if !visited.insert(fx_pk) {
                continue;
            }
            process_bundle_effect_node(
                graph,
                fx_pk,
                &trackers,
                seq_width,
                seq_height,
                clip_start_sec,
                &mut motion,
                &mut opacity,
                &mut blend_mode,
                &mut volume_db,
                &mut effects,
                &mut lumetri_effects,
                next_id,
                &mut visited,
                0,
            );
        }
    }

    for (idx, lum) in lumetri_effects.iter_mut().enumerate() {
        lum.order = idx;
    }

    (motion, opacity, blend_mode, volume_db, effects, lumetri_effects)
}

const MAX_BUNDLE_EFFECT_DEPTH: usize = 64;

#[allow(clippy::too_many_arguments)]
fn process_bundle_effect_node(
    graph: &EventGraph,
    fx_pk: i64,
    trackers: &HashMap<String, BundleTrackerTrack>,
    seq_width: u32,
    seq_height: u32,
    clip_start_sec: f64,
    motion: &mut MotionTransform,
    opacity: &mut f64,
    blend_mode: &mut BlendMode,
    volume_db: &mut f64,
    effects: &mut Vec<EffectInstance>,
    lumetri_effects: &mut Vec<LumetriData>,
    next_id: &mut usize,
    visited: &mut HashSet<i64>,
    depth: usize,
) {
    if depth >= MAX_BUNDLE_EFFECT_DEPTH {
        return;
    }
    let Some(node) = graph.nodes.get(&fx_pk) else {
        return;
    };
    let Some(pl) = &node.plist else {
        return;
    };

    match node.ztype.as_str() {
        "FFHeXForm3DEffect" => {
            if let Some(xml_bytes) = pl.get("channelData").and_then(PlistValue::as_bytes) {
                parse_ozml_transform(xml_bytes, seq_width, seq_height, motion);
            }
        }
        "FFHeCropEffect" | "FFCropEffect" => {
            if let Some(xml_bytes) = pl.get("channelData").and_then(PlistValue::as_bytes) {
                parse_ozml_crop(xml_bytes, seq_width, seq_height, motion);
            }
        }
        "FFHeBlendEffect" => {
            if let Some(xml_bytes) = pl.get("channelData").and_then(PlistValue::as_bytes) {
                parse_ozml_blend(xml_bytes, opacity, blend_mode, effects, next_id);
            }
        }
        "FFAudioGainEffect" | "FFHeAudioGainEffect" | "FFAudioGain" => {
            if let Some(db) = pl
                .get("amount")
                .or_else(|| pl.get("gain"))
                .or_else(|| pl.get("volume"))
                .and_then(PlistValue::as_f64)
                .filter(|v| v.is_finite())
            {
                *volume_db = db.clamp(nle_core::AUDIO_SILENCE_DB, 24.0);
            } else if let Some(xml_bytes) = pl.get("channelData").and_then(PlistValue::as_bytes) {
                parse_ozml_audio_gain(xml_bytes, volume_db);
            }
        }
        "FFStabilizationEffect" => {
            let id = format!("fcpb-fx-{}", *next_id);
            *next_id += 1;
            effects.push(EffectInstance {
                id,
                match_name: "fcp.stabilization".to_string(),
                display_name: "Stabilization".to_string(),
                category: EffectCategory::Stabilization,
                media_kind: TrackKind::Video,
                enabled: true,
                is_intrinsic: false,
                is_animated: false,
                parameters: vec![EffectParameter {
                    id: "type".to_string(),
                    name: "Method".to_string(),
                    value: "automatic".to_string(),
                    is_animated: false,
                }],
                masks: Vec::new(),
            });
        }
        "FFSingleMaskedEffect" => {
            let mut parsed_masks = Vec::new();
            for mask_pk in graph.named_child_items(fx_pk, "masks") {
                if let Some(m) = parse_bundle_mask_node(
                    graph,
                    mask_pk,
                    trackers,
                    seq_width,
                    seq_height,
                    clip_start_sec,
                ) {
                    parsed_masks.push(m);
                }
            }
            let start_idx = effects.len();
            let lum_start_idx = lumetri_effects.len();
            for wrapped_pk in graph.named_child_items(fx_pk, "wrappedEffect") {
                if visited.insert(wrapped_pk) {
                    process_bundle_effect_node(
                        graph,
                        wrapped_pk,
                        trackers,
                        seq_width,
                        seq_height,
                        clip_start_sec,
                        motion,
                        opacity,
                        blend_mode,
                        volume_db,
                        effects,
                        lumetri_effects,
                        next_id,
                        visited,
                        depth + 1,
                    );
                }
            }
            if !parsed_masks.is_empty() {
                for fx in &mut effects[start_idx..] {
                    if parsed_masks.iter().any(|m| m.is_tracked()) {
                        fx.is_animated = true;
                    }
                    fx.masks.extend(parsed_masks.iter().cloned());
                }
                for lum in &mut lumetri_effects[lum_start_idx..] {
                    if parsed_masks.iter().any(|m| m.is_tracked()) {
                        lum.is_animated = true;
                    }
                    lum.masks.extend(parsed_masks.iter().cloned());
                }
            }
        }
        "FFInnerOuterCorrectionBaseEffect" | "FFInnerOuterCorrectionEffect" => {
            let mut parsed_masks = Vec::new();
            for mask_pk in graph.named_child_items(fx_pk, "masks") {
                if let Some(m) = parse_bundle_mask_node(
                    graph,
                    mask_pk,
                    trackers,
                    seq_width,
                    seq_height,
                    clip_start_sec,
                ) {
                    parsed_masks.push(m);
                }
            }
            let inner_fx_start = effects.len();
            let inner_lum_start = lumetri_effects.len();
            for inner_pk in graph.named_child_items(fx_pk, "innerCorrection") {
                if visited.insert(inner_pk) {
                    process_bundle_effect_node(
                        graph,
                        inner_pk,
                        trackers,
                        seq_width,
                        seq_height,
                        clip_start_sec,
                        motion,
                        opacity,
                        blend_mode,
                        volume_db,
                        effects,
                        lumetri_effects,
                        next_id,
                        visited,
                        depth + 1,
                    );
                }
            }
            if !parsed_masks.is_empty() {
                for fx in &mut effects[inner_fx_start..] {
                    if parsed_masks.iter().any(|m| m.is_tracked()) {
                        fx.is_animated = true;
                    }
                    fx.masks.extend(parsed_masks.iter().cloned());
                }
                for lum in &mut lumetri_effects[inner_lum_start..] {
                    if parsed_masks.iter().any(|m| m.is_tracked()) {
                        lum.is_animated = true;
                    }
                    lum.masks.extend(parsed_masks.iter().cloned());
                }
            }
            let outer_fx_start = effects.len();
            let outer_lum_start = lumetri_effects.len();
            for outer_pk in graph.named_child_items(fx_pk, "outerCorrection") {
                if visited.insert(outer_pk) {
                    process_bundle_effect_node(
                        graph,
                        outer_pk,
                        trackers,
                        seq_width,
                        seq_height,
                        clip_start_sec,
                        motion,
                        opacity,
                        blend_mode,
                        volume_db,
                        effects,
                        lumetri_effects,
                        next_id,
                        visited,
                        depth + 1,
                    );
                }
            }
            if !parsed_masks.is_empty() {
                let outer_masks = invert_masks_for_outside_grade(&parsed_masks);
                for fx in &mut effects[outer_fx_start..] {
                    if outer_masks.iter().any(|m| m.is_tracked()) {
                        fx.is_animated = true;
                    }
                    fx.masks.extend(outer_masks.iter().cloned());
                }
                for lum in &mut lumetri_effects[outer_lum_start..] {
                    if outer_masks.iter().any(|m| m.is_tracked()) {
                        lum.is_animated = true;
                    }
                    lum.masks.extend(outer_masks.iter().cloned());
                }
            }
        }
        "FFColorCorrectionHDREffect" => {
            if let Some(xml_bytes) = pl.get("channelData").and_then(PlistValue::as_bytes) {
                let display_name = pl
                    .get("displayName")
                    .and_then(PlistValue::as_str)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("Color Correction");
                if let Some(lum) =
                    parse_ozml_color_effect(FCP_COLOR_CORRECTION_UID, display_name, xml_bytes, &[])
                {
                    lumetri_effects.push(lum);
                }
            }
        }
        "FFEffectBundleInternalBundle" => {
            let effect_id = pl
                .get("effectID")
                .and_then(PlistValue::as_str)
                .unwrap_or("");
            if effect_id.eq_ignore_ascii_case("EQ.audio.effectBundle")
                || pl
                    .get("displayName")
                    .and_then(PlistValue::as_str)
                    .is_some_and(|n| n.eq_ignore_ascii_case("EQ"))
            {
                let preset_name = graph
                    .named_child_items(fx_pk, "effectBundleParts")
                    .into_iter()
                    .find_map(|ppk| {
                        graph
                            .nodes
                            .get(&ppk)
                            .and_then(|n| n.plist.as_ref())
                            .and_then(|p| p.get("name"))
                            .and_then(PlistValue::as_str)
                            .filter(|s| !s.is_empty())
                            .map(|s| s.to_ascii_lowercase().replace(' ', "_"))
                    })
                    .unwrap_or_else(|| "flat".to_string());
                let id = format!("fcpb-fx-{}", *next_id);
                *next_id += 1;
                effects.push(EffectInstance {
                    id,
                    match_name: "fcp.eq".to_string(),
                    display_name: "EQ".to_string(),
                    category: EffectCategory::Audio,
                    media_kind: TrackKind::Audio,
                    enabled: true,
                    is_intrinsic: false,
                    is_animated: false,
                    parameters: vec![EffectParameter {
                        id: "mode".to_string(),
                        name: "Preset".to_string(),
                        value: preset_name,
                        is_animated: false,
                    }],
                    masks: Vec::new(),
                });
            }
        }
        "FFMotionEffect" | "FFFxPlugEffect" | "FFAudioUnitEffect" | "FFNoiseReduction" => {
            let raw_display_name = pl
                .get("displayName")
                .and_then(PlistValue::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or("Effect")
                .to_string();
            if node.ztype == "FFAudioUnitEffect"
                && raw_display_name.eq_ignore_ascii_case("AUSoundIsolation")
            {
                let wet_dry = pl
                    .get("channelData")
                    .and_then(PlistValue::as_bytes)
                    .and_then(|b| extract_ozml_curve_value(b, "Wet/Dry Mix"))
                    .map(|v| format!("{}", v.round() as i64))
                    .unwrap_or_else(|| "50".to_string());
                let id = format!("fcpb-fx-{}", *next_id);
                *next_id += 1;
                effects.push(EffectInstance {
                    id,
                    match_name: "fcp.voice_isolation".to_string(),
                    display_name: "Voice Isolation".to_string(),
                    category: EffectCategory::Audio,
                    media_kind: TrackKind::Audio,
                    enabled: true,
                    is_intrinsic: false,
                    is_animated: false,
                    parameters: vec![EffectParameter {
                        id: "amount".to_string(),
                        name: "Amount".to_string(),
                        value: wet_dry,
                        is_animated: false,
                    }],
                    masks: Vec::new(),
                });
                return;
            }
            let display_name = raw_display_name;
            let effect_id = pl
                .get("effectID")
                .and_then(PlistValue::as_str)
                .unwrap_or("");
            if node.ztype == "FFFxPlugEffect" && is_fcp_color_effect_uid(effect_id) {
                if let Some(xml_bytes) = pl.get("channelData").and_then(PlistValue::as_bytes)
                    && let Some(lum) =
                        parse_ozml_color_effect(effect_id, &display_name, xml_bytes, &[])
                {
                    lumetri_effects.push(lum);
                }
                return;
            }
            let is_audio = node.ztype == "FFAudioUnitEffect"
                || pl
                    .get("effectType")
                    .and_then(PlistValue::as_str)
                    .map(|t| t.contains("audio"))
                    .unwrap_or(false);
            let match_name = if effect_id.is_empty() {
                format!("fcp.{display_name}")
            } else {
                format!("fcp.{display_name}:{effect_id}")
            };
            let parameters = parse_ozml_motion_effect_values(graph, fx_pk);
            let is_animated = parameters.iter().any(|p| p.is_animated);
            let lower_dn = display_name.to_ascii_lowercase();
            let category = if is_audio {
                EffectCategory::Audio
            } else if lower_dn.contains("gaussian") || lower_dn.contains("blur") {
                EffectCategory::Blur
            } else if lower_dn.contains("pixellate") || lower_dn.contains("mosaic") {
                EffectCategory::Stylize
            } else {
                EffectCategory::Plugin
            };
            let id = format!("fcpb-fx-{}", *next_id);
            *next_id += 1;
            effects.push(EffectInstance {
                id,
                match_name,
                display_name,
                category,
                media_kind: if is_audio {
                    TrackKind::Audio
                } else {
                    TrackKind::Video
                },
                enabled: true,
                is_intrinsic: false,
                is_animated,
                parameters,
                masks: Vec::new(),
            });
        }
        _ => {}
    }
}

fn parse_ozml_transform(
    xml_bytes: &[u8],
    seq_width: u32,
    seq_height: u32,
    motion: &mut MotionTransform,
) {
    let xml = String::from_utf8_lossy(xml_bytes);
    let Ok(cleaned) = nle_core::strip_safe_xml_doctype(&xml) else {
        return;
    };
    let Ok(doc) = Document::parse_with_options(&cleaned, crate::SAFE_XML_OPTIONS) else {
        return;
    };
    let aspect = if seq_width > 0 && seq_height > 0 {
        seq_width as f64 / seq_height as f64
    } else {
        16.0 / 9.0
    };

    let mut scale_x: Option<f64> = None;
    let mut scale_y: Option<f64> = None;

    for param in doc
        .descendants()
        .filter(|n| n.is_element() && n.has_tag_name("parameter"))
    {
        let pname = param.attribute("name").unwrap_or("");
        let parent_name = param
            .parent()
            .and_then(|p| p.attribute("name"))
            .unwrap_or("");
        let curve = param
            .children()
            .find(|n| n.is_element() && n.has_tag_name("curve"));
        let Some(val) = curve
            .and_then(|c| c.attribute("value"))
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|v| v.is_finite())
        else {
            continue;
        };

        match (parent_name, pname) {
            ("Rotation", "Z") => {
                // OZML Rotation Z is stored in radians (CCW-positive) -> IR degrees (CW-positive)
                motion.rotation = -val.to_degrees();
            }
            ("Scale (All)", "Scale X") => scale_x = Some(val),
            ("Scale (All)", "Scale Y") => scale_y = Some(val),
            ("Position", "X") => motion.position_x = (val / 100.0) / aspect,
            ("Position", "Y") => motion.position_y = val / 100.0,
            _ => {}
        }
    }

    if scale_x.is_some() || scale_y.is_some() {
        let sx = scale_x.unwrap_or(1.0);
        let sy = scale_y.unwrap_or(sx);
        if sx < 0.0 {
            motion.flip_h = true;
        }
        if sy < 0.0 {
            motion.flip_v = true;
        }
        let abs_x = sx.abs();
        let abs_y = sy.abs();
        motion.scale = abs_x * 100.0;
        if (abs_x - abs_y).abs() > 1e-4 {
            motion.scale_y = Some(abs_y * 100.0);
        }
    }
}

fn parse_ozml_crop(
    xml_bytes: &[u8],
    seq_width: u32,
    seq_height: u32,
    motion: &mut MotionTransform,
) {
    let xml = String::from_utf8_lossy(xml_bytes);
    let Ok(cleaned) = nle_core::strip_safe_xml_doctype(&xml) else {
        return;
    };
    let Ok(doc) = Document::parse_with_options(&cleaned, crate::SAFE_XML_OPTIONS) else {
        return;
    };
    let aspect = if seq_width > 0 && seq_height > 0 {
        seq_width as f64 / seq_height as f64
    } else {
        16.0 / 9.0
    };

    for param in doc
        .descendants()
        .filter(|n| n.is_element() && n.has_tag_name("parameter"))
    {
        let pname = param.attribute("name").unwrap_or("");
        let curve = param
            .children()
            .find(|n| n.is_element() && n.has_tag_name("curve"));
        let Some(val) = curve
            .and_then(|c| c.attribute("value"))
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|v| v.is_finite())
        else {
            continue;
        };
        if !val.is_finite() || val.abs() < 1e-6 {
            continue;
        }
        match pname {
            "Left" => motion.crop_left = (val / aspect).clamp(0.0, 100.0),
            "Right" => motion.crop_right = (val / aspect).clamp(0.0, 100.0),
            "Top" => motion.crop_top = val.clamp(0.0, 100.0),
            "Bottom" => motion.crop_bottom = val.clamp(0.0, 100.0),
            _ => {}
        }
    }
}

fn parse_ozml_audio_gain(xml_bytes: &[u8], volume_db: &mut f64) {
    let xml = String::from_utf8_lossy(xml_bytes);
    let Ok(cleaned) = nle_core::strip_safe_xml_doctype(&xml) else {
        return;
    };
    let Ok(doc) = Document::parse_with_options(&cleaned, crate::SAFE_XML_OPTIONS) else {
        return;
    };
    for param in doc
        .descendants()
        .filter(|n| n.is_element() && n.has_tag_name("parameter"))
    {
        let pname = param.attribute("name").unwrap_or("").to_ascii_lowercase();
        if (pname == "volume" || pname == "gain" || pname == "amount" || pname == "level")
            && let Some(val) = param
                .children()
                .find(|n| n.is_element() && n.has_tag_name("curve"))
                .and_then(|c| c.attribute("value"))
                .and_then(|s| s.parse::<f64>().ok())
                .filter(|v| v.is_finite())
        {
            *volume_db = val.clamp(nle_core::AUDIO_SILENCE_DB, 24.0);
            return;
        }
    }
}

fn parse_ozml_blend(
    xml_bytes: &[u8],
    opacity: &mut f64,
    blend_mode: &mut BlendMode,
    effects: &mut Vec<EffectInstance>,
    next_id: &mut usize,
) {
    let xml = String::from_utf8_lossy(xml_bytes);
    let Ok(cleaned) = nle_core::strip_safe_xml_doctype(&xml) else {
        return;
    };
    let Ok(doc) = Document::parse_with_options(&cleaned, crate::SAFE_XML_OPTIONS) else {
        return;
    };

    for param in doc
        .descendants()
        .filter(|n| n.is_element() && n.has_tag_name("parameter"))
    {
        let pname = param.attribute("name").unwrap_or("");
        let curve = param
            .children()
            .find(|n| n.is_element() && n.has_tag_name("curve"));
        let Some(val) = curve
            .and_then(|c| c.attribute("value"))
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|v| v.is_finite())
        else {
            continue;
        };
        if pname == "Opacity" {
            let pct = if val <= 1.0 { val * 100.0 } else { val };
            *opacity = pct.clamp(0.0, 100.0);
        } else if pname == "Blend Mode" && val.round() as i64 != 0 {
            let code = val.round() as i64;
            if let Some(bm) = BlendMode::from_fcp_code(code) {
                *blend_mode = bm;
            } else {
                let mode_label = fcp_blend_mode_name(code);
                let id = format!("fcpb-fx-{}", *next_id);
                *next_id += 1;
                effects.push(EffectInstance {
                    id,
                    match_name: "fcp.compositing".to_string(),
                    display_name: format!("Blend Mode ({mode_label})"),
                    category: EffectCategory::Transform,
                    media_kind: TrackKind::Video,
                    enabled: true,
                    is_intrinsic: false,
                    is_animated: false,
                    parameters: vec![EffectParameter {
                        id: "mode".to_string(),
                        name: "Blend Mode".to_string(),
                        value: mode_label,
                        is_animated: false,
                    }],
                    masks: Vec::new(),
                });
            }
        }
    }
}

fn fcp_blend_mode_name(code: i64) -> String {
    match code {
        0 => "0 (Normal)".to_string(),
        2 => "2 (Subtract)".to_string(),
        3 => "3 (Multiply)".to_string(),
        4 => "4 (Screen)".to_string(),
        5 => "5 (Darken)".to_string(),
        6 => "6 (Lighten)".to_string(),
        7 => "7 (Add)".to_string(),
        14 => "14 (Overlay)".to_string(),
        15 => "15 (Soft Light)".to_string(),
        16 => "16 (Hard Light)".to_string(),
        17 => "17 (Color Dodge)".to_string(),
        18 => "18 (Color Burn)".to_string(),
        21 => "21 (Difference)".to_string(),
        22 => "22 (Exclusion)".to_string(),
        other => format!("{other}"),
    }
}

// ── String & VideoProps Parsers ─────────────────────────────────────────

/// Parse FCP range/pair string `"{(num1/den1),(num2/den2)}"` into `(FcpTime, FcpTime)`.
fn parse_fcp_range(s: &str) -> Option<(FcpTime, FcpTime)> {
    let inner = s.trim().strip_prefix('{')?.strip_suffix('}')?;
    let (left, right) = inner.split_once(',')?;
    let t1 = FcpTime::parse(left.trim().trim_matches(['(', ')']))?;
    let t2 = FcpTime::parse(right.trim().trim_matches(['(', ')']))?;
    Some((t1, t2))
}

/// Parse FCP audio component `scopeStartEndTimes` string `"{(start|indef),(end|indef)}"`.
fn parse_fcp_scope_range(s: &str) -> Option<(Option<FcpTime>, Option<FcpTime>)> {
    let inner = s.trim().strip_prefix('{')?.strip_suffix('}')?;
    let (left, right) = inner.split_once(',')?;
    let parse_bound = |tok: &str| -> Option<Option<FcpTime>> {
        let cleaned = tok.trim().trim_matches(['(', ')']);
        if cleaned.eq_ignore_ascii_case("indef") {
            Some(None)
        } else {
            FcpTime::parse(cleaned).map(Some)
        }
    };
    Some((parse_bound(left)?, parse_bound(right)?))
}

/// Parse OZML rational time text `"num den 1 0"` into seconds.
fn parse_ozml_time_seconds(text: &str) -> Option<f64> {
    let mut parts = text.split_whitespace();
    let num: i64 = parts.next()?.parse().ok()?;
    let den: i64 = parts.next()?.parse().ok()?;
    if den == 0 {
        return None;
    }
    Some(num as f64 / den as f64)
}

/// Parse OZML `audioLevelChannelData` (`<parameter name="Volume">`) into
/// `(volume_db, volume_keyframes, fade_in_frames, fade_out_frames)`.
/// Values in OZML `Volume` curves are linear amplitude (`1.0 = 0 dB`, `0.0 = silence`),
/// and keypoint `<time>` values are in source media seconds.
fn parse_ozml_audio_level_channel(
    xml_bytes: &[u8],
    component_start_sec: f64,
    seq_fps: Rational,
) -> Option<(f64, Vec<ScalarKeyframe>, i64, i64)> {
    let xml = String::from_utf8_lossy(xml_bytes);
    let cleaned = nle_core::strip_safe_xml_doctype(&xml).ok()?;
    let doc = Document::parse_with_options(&cleaned, crate::SAFE_XML_OPTIONS).ok()?;
    let fps_f = seq_fps.as_f64().max(1.0);

    for param in doc
        .descendants()
        .filter(|n| n.is_element() && n.has_tag_name("parameter"))
    {
        let pname = param.attribute("name").unwrap_or("").to_ascii_lowercase();
        if pname != "volume" && pname != "gain" && pname != "level" {
            continue;
        }
        let fade_in_frames = param
            .children()
            .find(|n| n.is_element() && n.has_tag_name("fadeInOffset"))
            .and_then(|n| n.text())
            .and_then(parse_ozml_time_seconds)
            .map(|sec| (sec * fps_f).round().max(0.0) as i64)
            .unwrap_or(0);
        let fade_out_frames = param
            .children()
            .find(|n| n.is_element() && n.has_tag_name("fadeOutOffset"))
            .and_then(|n| n.text())
            .and_then(parse_ozml_time_seconds)
            .map(|sec| (sec * fps_f).round().max(0.0) as i64)
            .unwrap_or(0);

        let curve = param
            .children()
            .find(|n| n.is_element() && n.has_tag_name("curve"));
        let curve_db = curve
            .and_then(|c| c.attribute("value"))
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|v| v.is_finite())
            .map(linear_to_db)
            .unwrap_or(0.0);

        let mut kfs: Vec<ScalarKeyframe> = Vec::new();
        if let Some(c) = curve {
            for kp in c
                .children()
                .filter(|n| n.is_element() && n.has_tag_name("keypoint"))
            {
                let Some(src_sec) = kp
                    .children()
                    .find(|n| n.is_element() && n.has_tag_name("time"))
                    .and_then(|n| n.text())
                    .and_then(parse_ozml_time_seconds)
                else {
                    continue;
                };
                let Some(amp) = kp
                    .children()
                    .find(|n| n.is_element() && n.has_tag_name("value"))
                    .and_then(|n| n.text())
                    .and_then(|s| s.trim().parse::<f64>().ok())
                    .filter(|v| v.is_finite())
                else {
                    continue;
                };
                kfs.push(ScalarKeyframe {
                    time_sec: src_sec - component_start_sec,
                    value: linear_to_db(amp),
                    interpolation: Default::default(),
                });
            }
        }
        kfs.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));

        let (volume_db, volume_keyframes) = if kfs.len() >= 2 {
            (kfs[0].value, kfs)
        } else if kfs.len() == 1 {
            (kfs[0].value, Vec::new())
        } else {
            (curve_db, Vec::new())
        };
        return Some((volume_db, volume_keyframes, fade_in_frames, fade_out_frames));
    }
    None
}

struct BundleAudioComponent {
    first_channel: u32,
    channel_indices: Vec<u32>,
    channel_width: u32,
    enabled: bool,
    role_uid: Option<String>,
    start: FcpTime,
    end: FcpTime,
    volume_db: f64,
    volume_keyframes: Vec<ScalarKeyframe>,
    fade_in_frames: i64,
    fade_out_frames: i64,
    effects: Vec<EffectInstance>,
}

fn extract_ozml_curve_value(xml_bytes: &[u8], param_name: &str) -> Option<f64> {
    let xml = String::from_utf8_lossy(xml_bytes);
    let cleaned = nle_core::strip_safe_xml_doctype(&xml).ok()?;
    let doc = Document::parse_with_options(&cleaned, crate::SAFE_XML_OPTIONS).ok()?;
    for p in doc
        .descendants()
        .filter(|n| n.is_element() && n.has_tag_name("parameter"))
    {
        if p.attribute("name")
            .is_some_and(|n| n.eq_ignore_ascii_case(param_name))
            && let Some(val) = p
                .children()
                .find(|c| c.is_element() && c.has_tag_name("curve"))
                .and_then(|c| c.attribute("value"))
                .and_then(|s| s.parse::<f64>().ok())
                .filter(|v| v.is_finite())
        {
            return Some(val);
        }
    }
    None
}

type BundleTransitionEffect = (String, String);

/// Extract `(video_fx, audio_fx)` as `Option<(display_name, effect_id)>` from an
/// `FFAnchoredTransition`'s `videoEffects` and `audioEffects` effect stacks.
fn extract_bundle_transition_effects(
    graph: &EventGraph,
    tr_pk: i64,
) -> (Option<BundleTransitionEffect>, Option<BundleTransitionEffect>) {
    let find_custom = |rel_name: &str| -> Option<(String, String)> {
        for stack_pk in graph.named_child_items(tr_pk, rel_name) {
            for fx_pk in graph.named_child_items(stack_pk, "customEffect") {
                if let Some(pl) = graph.nodes.get(&fx_pk).and_then(|n| n.plist.as_ref()) {
                    let dn = pl
                        .get("displayName")
                        .and_then(PlistValue::as_str)
                        .unwrap_or("")
                        .to_string();
                    let eid = pl
                        .get("effectID")
                        .and_then(PlistValue::as_str)
                        .unwrap_or("")
                        .to_string();
                    if !dn.is_empty() || !eid.is_empty() {
                        return Some((dn, eid));
                    }
                }
            }
        }
        None
    };
    (find_custom("videoEffects"), find_custom("audioEffects"))
}

fn extract_bundle_clip_audio_level(
    graph: &EventGraph,
    clip_pk: i64,
    audio_start_sec: f64,
    seq_fps: Rational,
    fallback_vol_db: f64,
    fallback_fade_in: i64,
    fallback_fade_out: i64,
) -> (f64, Vec<ScalarKeyframe>, i64, i64) {
    for stack_pk in graph.named_child_items(clip_pk, "audioEffects") {
        if let Some(bytes) = graph
            .nodes
            .get(&stack_pk)
            .and_then(|n| n.plist.as_ref())
            .and_then(|p| p.get("audioChannelsData"))
            .and_then(|acd| acd.get("audioLevelChannelData"))
            .and_then(PlistValue::as_bytes)
            && let Some((vdb, kfs, fi, fo)) =
                parse_ozml_audio_level_channel(bytes, audio_start_sec, seq_fps)
        {
            return (
                vdb,
                kfs,
                if fi > 0 { fi } else { fallback_fade_in },
                if fo > 0 { fo } else { fallback_fade_out },
            );
        }
    }
    (
        fallback_vol_db,
        Vec::new(),
        fallback_fade_in,
        fallback_fade_out,
    )
}

#[allow(clippy::too_many_arguments)]
fn extract_bundle_audio_components(
    graph: &EventGraph,
    clip_pk: i64,
    clip_pl: &PlistValue,
    clipped_start: FcpTime,
    clipped_dur: FcpTime,
    seq_fps: Rational,
    seq_width: u32,
    seq_height: u32,
    next_id: &mut usize,
) -> Vec<BundleAudioComponent> {
    let (env_start, env_dur) = clip_pl
        .get("clippedRangeAudio")
        .and_then(PlistValue::as_str)
        .and_then(parse_fcp_range)
        .unwrap_or((clipped_start, clipped_dur));
    let env_end = env_start + env_dur;

    let mut components = Vec::new();
    for map_pk in graph.named_child_items(clip_pk, "audioComponentsLayoutMap") {
        let map_enabled = graph
            .nodes
            .get(&map_pk)
            .and_then(|n| n.plist.as_ref())
            .and_then(|p| p.get("enabled"))
            .and_then(PlistValue::as_bool)
            .unwrap_or(true);
        for layout_pk in graph.named_child_items(map_pk, "primaryLayout") {
            for item_pk in graph.named_child_items(layout_pk, "layoutItems") {
                let Some(item_pl) = graph.nodes.get(&item_pk).and_then(|n| n.plist.as_ref()) else {
                    continue;
                };
                let ch_indices: Vec<u32> = item_pl
                    .get("channelMap")
                    .and_then(PlistValue::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(PlistValue::as_i64)
                            .filter(|&c| (0..=255).contains(&c))
                            .map(|c| (c as u32) + 1)
                            .collect()
                    })
                    .unwrap_or_default();
                let first_channel = ch_indices.first().copied().unwrap_or(1);
                let channel_width = (ch_indices.len() as u32).max(1);
                let item_enabled = map_enabled
                    && item_pl
                        .get("enabled")
                        .and_then(PlistValue::as_bool)
                        .unwrap_or(true);
                let role_uid = item_pl
                    .get("roleUID")
                    .and_then(PlistValue::as_str)
                    .filter(|s| !s.is_empty())
                    .map(|s| s.to_string());

                let (scope_start, scope_end) = item_pl
                    .get("scopeStartEndTimes")
                    .and_then(PlistValue::as_str)
                    .and_then(parse_fcp_scope_range)
                    .unwrap_or((None, None));
                let mut comp_start = scope_start.unwrap_or(env_start);
                let mut comp_end = scope_end.unwrap_or(env_end);
                if comp_end.as_seconds() <= comp_start.as_seconds() + 1e-6 {
                    comp_start = env_start;
                    comp_end = env_end;
                }

                let mut vol_db = 0.0;
                let mut vol_kfs = Vec::new();
                let mut fi = 0i64;
                let mut fo = 0i64;
                let stack_pks = graph.named_child_items(item_pk, "effectStack");
                for &stack_pk in &stack_pks {
                    if let Some(bytes) = graph
                        .nodes
                        .get(&stack_pk)
                        .and_then(|n| n.plist.as_ref())
                        .and_then(|p| p.get("audioChannelsData"))
                        .and_then(|acd| acd.get("audioLevelChannelData"))
                        .and_then(PlistValue::as_bytes)
                        && let Some((vdb, kfs, cfi, cfo)) =
                            parse_ozml_audio_level_channel(bytes, comp_start.as_seconds(), seq_fps)
                    {
                        vol_db = vdb;
                        vol_kfs = kfs;
                        fi = cfi;
                        fo = cfo;
                        break;
                    }
                }
                let (_, _, _, _, comp_effects, _) = if stack_pks.is_empty() {
                    (
                        MotionTransform::default(),
                        100.0,
                        BlendMode::Normal,
                        0.0,
                        Vec::new(),
                        Vec::new(),
                    )
                } else {
                    extract_bundle_effects(
                        graph,
                        &stack_pks,
                        seq_width,
                        seq_height,
                        comp_start.as_seconds(),
                        next_id,
                    )
                };

                components.push(BundleAudioComponent {
                    first_channel,
                    channel_indices: ch_indices,
                    channel_width,
                    enabled: item_enabled,
                    role_uid,
                    start: comp_start,
                    end: comp_end,
                    volume_db: vol_db,
                    volume_keyframes: vol_kfs,
                    fade_in_frames: fi,
                    fade_out_frames: fo,
                    effects: comp_effects,
                });
            }
        }
    }
    components.sort_by_key(|c| c.first_channel);
    components
}

fn parse_video_props(val: &PlistValue) -> Option<(u32, u32, Rational, Option<String>)> {
    let pb = val.get("PB").and_then(PlistValue::as_str)?;
    // Format: "{{0, 0}, {1920, 1080}}"
    let (width, height) = parse_nsrect_size(pb)?;

    let format_name = val.get("FFVideoFormat.name").and_then(PlistValue::as_str);
    let is_interlaced_format = format_name
        .and_then(|n| n.strip_prefix("FFVideoFormat"))
        .map(|b| {
            let core = b.split('_').next().unwrap_or(b);
            core.contains('i') && !core.contains('p')
        })
        .unwrap_or(false);

    let mut fps = val
        .get("FRD")
        .and_then(|frd| {
            let v = frd.get("value").and_then(PlistValue::as_i64)?;
            let ts = frd.get("timescale").and_then(PlistValue::as_i64)?;
            if v > 0 && ts > 0 {
                Some(Rational::new(ts, v))
            } else {
                None
            }
        })
        .unwrap_or(Rational::FPS_25);

    // Interlaced FCP video formats (e.g. FFVideoFormat1440x1080i50) report field duration
    // (1/50s = 50 fields/sec) in FRD; convert field rate to true frame rate (25 fps).
    if is_interlaced_format && fps.as_f64() > 45.0 {
        if let Some(den2) = fps.den.checked_mul(2) {
            fps = Rational::new(fps.num, den2);
        } else {
            fps = Rational::new((fps.num / 2).max(1), fps.den);
        }
    }

    let color_space = format_name
        .and_then(color_space_from_format_name)
        .or_else(|| {
            val.get("CSE")
                .and_then(PlistValue::as_i64)
                .and_then(color_space_from_cse)
        });

    Some((width, height, fps, color_space))
}

fn parse_nsrect_size(s: &str) -> Option<(u32, u32)> {
    // "{{0, 0}, {1920, 1080}}" -> extract last "{w, h}"
    let last_open = s.rfind('{')?;
    let rest = &s[last_open + 1..];
    let close = rest.find('}')?;
    let (w_s, h_s) = rest[..close].split_once(',')?;
    let w = w_s.trim().parse::<f64>().ok()?.round() as u32;
    let h = h_s.trim().parse::<f64>().ok()?.round() as u32;
    if w > 0 && h > 0 { Some((w, h)) } else { None }
}

fn parse_video_format_name(name: &str) -> Option<(u32, u32, Rational, Option<String>)> {
    if !name.starts_with("FFVideoFormat") {
        return None;
    }
    let body = name.strip_prefix("FFVideoFormat")?;
    let core = body.split('_').next().unwrap_or(body);
    let (res_part, fps_part, is_interlaced) = if let Some((r, f)) = core.split_once('p') {
        (r, f, false)
    } else if let Some((r, f)) = core.split_once('i') {
        (r, f, true)
    } else {
        return None;
    };

    let (w, h) = if let Some((ws, hs)) = res_part.split_once('x') {
        (ws.parse::<u32>().ok()?, hs.parse::<u32>().ok()?)
    } else {
        let h = res_part.parse::<u32>().ok()?;
        let w = match h {
            1080 => 1920,
            720 => 1280,
            2160 => 3840,
            _ => ((h as u64).saturating_mul(16) / 9).min(u32::MAX as u64) as u32,
        };
        (w, h)
    };

    let fps = match (fps_part, is_interlaced) {
        ("2398", _) => Rational::FPS_23_976,
        ("24", _) => Rational::FPS_24,
        ("25", _) => Rational::FPS_25,
        ("2997", _) => Rational::FPS_29_97,
        ("30", _) => Rational::FPS_30,
        // Interlaced formats in FCP encode field rate (i50 = 25fps, i5994 = 29.97fps, i60 = 30fps)
        ("50", true) => Rational::FPS_25,
        ("5994", true) => Rational::FPS_29_97,
        ("60", true) => Rational::FPS_30,
        ("50", false) => Rational::FPS_50,
        ("5994", false) => Rational::FPS_59_94,
        ("60", false) => Rational::FPS_60,
        (other, interlaced) => other
            .parse::<f64>()
            .ok()
            .map(|v| Rational::from_fps_approx(if interlaced && v > 45.0 { v / 2.0 } else { v }))
            .unwrap_or(Rational::FPS_25),
    };

    Some((w, h, fps, color_space_from_format_name(name)))
}

fn color_space_from_format_name(name: &str) -> Option<String> {
    if name.contains("Rec2020_PQ") {
        Some("9-16-9 (Rec. 2020 PQ)".to_string())
    } else if name.contains("Rec2020_HLG") {
        Some("9-18-9 (Rec. 2020 HLG)".to_string())
    } else if name.contains("Rec2020") {
        Some("9-1-9 (Rec. 2020)".to_string())
    } else {
        None
    }
}

fn color_space_from_cse(cse: i64) -> Option<String> {
    // 24-bit packed: (primaries << 16) | (transfer << 8) | matrix
    // 593929 = 0x091009 = 9-16-9 (Rec. 2020 PQ)
    // 594441 = 0x091209 = 9-18-9 (Rec. 2020 HLG)
    // 65793  = 0x010101 = 1-1-1  (Rec. 709)
    match cse {
        0x09_10_09 => Some("9-16-9 (Rec. 2020 PQ)".to_string()),
        0x09_12_09 => Some("9-18-9 (Rec. 2020 HLG)".to_string()),
        0x01_01_01 => Some("1-1-1 (Rec. 709)".to_string()),
        _ => None,
    }
}

// ── Bundle Caption & Title Decoders ─────────────────────────────────────

fn parse_nscolor_rgb(val: &PlistValue) -> Option<[u8; 3]> {
    let raw = val
        .get("NSRGB")
        .or_else(|| val.get("NSComponents"))
        .and_then(|v| {
            v.as_bytes()
                .map(|b| String::from_utf8_lossy(b).into_owned())
                .or_else(|| v.as_str().map(ToString::to_string))
        })?;
    let cleaned = raw.trim_end_matches('\0').trim();
    let mut parts = cleaned
        .split_whitespace()
        .filter_map(|t| t.parse::<f64>().ok());
    let r = parts.next()?;
    let g = parts.next()?;
    let b = parts.next()?;
    let to_u8 = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Some([to_u8(r), to_u8(g), to_u8(b)])
}

fn extract_bundle_caption_text_and_style(
    graph: &EventGraph,
    caption_pk: i64,
    fallback_text: &str,
) -> (String, Option<TextStyle>) {
    let mut lines: Vec<String> = Vec::new();
    let mut style: Option<TextStyle> = None;

    for blk_pk in graph.named_child_items(caption_pk, "captionTextBlocks") {
        let Some(blk_node) = graph.nodes.get(&blk_pk) else {
            continue;
        };
        let Some(blk_pl) = &blk_node.plist else {
            continue;
        };
        let justification = blk_pl.get("justification").and_then(PlistValue::as_i64);
        let Some(dict) = blk_pl.get("avCaptionsDictionary") else {
            continue;
        };
        let arr = dict
            .get("AVCaptionArray")
            .or_else(|| dict.get("FFEncodedAVCaptionArray"))
            .and_then(PlistValue::as_array);
        let Some(arr) = arr else {
            continue;
        };
        for item in arr {
            let Some(attr_str) = item.get("attributedString") else {
                continue;
            };
            if let Some(s) = attr_str
                .get("NSString")
                .and_then(PlistValue::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                lines.push(s.replace("\r\n", "\n").replace('\r', "\n"));
            }
            if style.is_none() {
                let mut st = TextStyle::default();
                if let Some(j) = justification {
                    st.alignment = match j {
                        1 => TextAlignment::Left,
                        2 => TextAlignment::Right,
                        _ => TextAlignment::Center,
                    };
                }
                if let Some(attrs) = attr_str.get("NSAttributes") {
                    if let Some(rgb) = attrs.get("NSColor").and_then(parse_nscolor_rgb) {
                        st.color_rgb = Some(rgb);
                    }
                    if let Some(bg) = attrs.get("NSBackgroundColor").and_then(parse_nscolor_rgb) {
                        st.background_enabled = true;
                        st.background_rgb = Some(bg);
                    }
                    if let Some(font) = attrs.get("NSFont") {
                        if let Some(fname) = font
                            .get("NSName")
                            .and_then(PlistValue::as_str)
                            .filter(|s| !s.is_empty() && !s.starts_with('.'))
                        {
                            st.font_family = Some(fname.to_string());
                        }
                        if let Some(sz) = font
                            .get("NSSize")
                            .and_then(PlistValue::as_f64)
                            .filter(|s| s.is_finite() && *s > 1.0)
                        {
                            // Apple SRT captions often store a nominal UI preview size (13pt);
                            // scale only non-default sizes directly, otherwise leave default.
                            if (sz - 13.0).abs() > 0.5 {
                                st.font_size = Some((sz * 10.0).round() / 10.0);
                            }
                        }
                    }
                }
                style = Some(st);
            }
        }
    }

    let text = if lines.is_empty() {
        fallback_text.to_string()
    } else {
        lines.join("\n")
    };
    (text, style)
}

fn extract_bundle_solid_color(graph: &EventGraph, motion_pk: i64) -> SolidColorData {
    if let Some(node) = graph.nodes.get(&motion_pk)
        && let Some(pl) = node.plist.as_ref()
        && let Some(bytes) = pl.get("channelData").and_then(PlistValue::as_bytes)
        && let Some(sc) = parse_ozml_solid_color(bytes)
    {
        return sc;
    }
    for vpk in graph.named_child_items(motion_pk, "effectValues") {
        let Some(vnode) = graph.nodes.get(&vpk) else {
            continue;
        };
        if vnode.ztype != "FFMotionEffectValue" {
            continue;
        }
        if let Some(bytes) = vnode
            .plist
            .as_ref()
            .and_then(|p| p.get("data"))
            .and_then(PlistValue::as_bytes)
            && let Some(sc) = parse_ozml_solid_color(bytes)
        {
            return sc;
        }
    }
    SolidColorData::default()
}

fn parse_ozml_solid_color(xml_bytes: &[u8]) -> Option<SolidColorData> {
    let xml = String::from_utf8_lossy(xml_bytes);
    let cleaned = nle_core::strip_safe_xml_doctype(&xml).ok()?;
    let doc = Document::parse_with_options(&cleaned, crate::SAFE_XML_OPTIONS).ok()?;

    fn channel_val(p: roxmltree::Node<'_, '_>) -> Option<f64> {
        let (static_v, kfs) = parse_ozml_curve_value_and_kfs(p);
        if let Some(v) = static_v {
            return Some(v);
        }
        if let Some(&(_, v)) = kfs.first() {
            return Some(v);
        }
        let curve = p
            .children()
            .find(|n| n.is_element() && n.has_tag_name("curve"))?;
        if let Some(kf_v) = curve
            .descendants()
            .find(|n| n.is_element() && n.has_tag_name("keyframe"))
            .and_then(|kf| {
                kf.children()
                    .find(|n| n.is_element() && n.has_tag_name("value"))
                    .and_then(|v| v.text())
                    .or_else(|| kf.attribute("value"))
            })
            .and_then(|s| s.trim().parse::<f64>().ok())
            .filter(|v| v.is_finite())
        {
            return Some(kf_v);
        }
        curve
            .attribute("default")
            .and_then(|s| s.trim().parse::<f64>().ok())
            .filter(|v| v.is_finite())
    }

    let to_u8 = |v: f64| -> u8 { (v.clamp(0.0, 1.0) * 255.0).round() as u8 };

    for param in doc
        .descendants()
        .filter(|n| n.is_element() && n.has_tag_name("parameter"))
    {
        let pname = param.attribute("name").unwrap_or("").trim();
        if !pname.eq_ignore_ascii_case("Color") {
            continue;
        }
        // 1. Standard Motion OZML Color parameter with Red / Green / Blue (/ Alpha) sub-parameters
        let mut r: Option<f64> = None;
        let mut g: Option<f64> = None;
        let mut b: Option<f64> = None;
        let mut a: Option<f64> = None;
        for sub in param
            .children()
            .filter(|n| n.is_element() && n.has_tag_name("parameter"))
        {
            let sname = sub.attribute("name").unwrap_or("").trim();
            if sname.eq_ignore_ascii_case("Red") {
                r = channel_val(sub);
            } else if sname.eq_ignore_ascii_case("Green") {
                g = channel_val(sub);
            } else if sname.eq_ignore_ascii_case("Blue") {
                b = channel_val(sub);
            } else if sname.eq_ignore_ascii_case("Alpha") {
                a = channel_val(sub);
            }
        }
        if let (Some(rv), Some(gv), Some(bv)) = (r, g, b) {
            return Some(SolidColorData {
                color_rgb: [to_u8(rv), to_u8(gv), to_u8(bv)],
                alpha: a.unwrap_or(1.0).clamp(0.0, 1.0),
            });
        }
        // 2. Direct whitespace-separated `"r g b [a]"` attribute on `<curve>` or `<parameter>`
        let raw_vec = param
            .children()
            .find(|n| n.is_element() && n.has_tag_name("curve"))
            .and_then(|c| c.attribute("value"))
            .or_else(|| param.attribute("value"));
        if let Some(raw) = raw_vec {
            let nums: Vec<f64> = raw
                .split_whitespace()
                .filter_map(|s| s.parse::<f64>().ok())
                .filter(|v| v.is_finite())
                .collect();
            if nums.len() >= 3 {
                return Some(SolidColorData {
                    color_rgb: [to_u8(nums[0]), to_u8(nums[1]), to_u8(nums[2])],
                    alpha: nums.get(3).copied().unwrap_or(1.0).clamp(0.0, 1.0),
                });
            }
        }
    }
    None
}

fn extract_bundle_title_data(
    graph: &EventGraph,
    motion_pk: i64,
    display_name: &str,
    template_name: &str,
) -> TitleData {
    let mut text: Option<String> = None;
    let mut style = TextStyle {
        template_name: Some(template_name.to_string()),
        ..Default::default()
    };

    for vpk in graph.named_child_items(motion_pk, "effectValues") {
        let Some(vnode) = graph.nodes.get(&vpk) else {
            continue;
        };
        if vnode.ztype != "FFMotionEffectValue" {
            continue;
        }
        let Some(vpl) = &vnode.plist else {
            continue;
        };
        let key = vpl.get("key").and_then(PlistValue::as_str).unwrap_or("");
        let Some(data) = vpl.get("data").and_then(PlistValue::as_bytes) else {
            continue;
        };
        if key == "XMLTitles" || data.starts_with(b"bplist00") {
            if let Some(nested) = parse_bplist_nskeyed(data)
                && let Some(dict) = nested.as_dict()
            {
                let mut indexed: Vec<(i64, String)> = dict
                    .iter()
                    .filter_map(|(k, v)| {
                        let s = v.as_str()?.trim();
                        if s.is_empty() {
                            return None;
                        }
                        let idx = k.parse::<i64>().unwrap_or(i64::MAX);
                        Some((idx, s.to_string()))
                    })
                    .collect();
                indexed.sort_by_key(|(idx, _)| *idx);
                if !indexed.is_empty() && text.is_none() {
                    text = Some(
                        indexed
                            .into_iter()
                            .map(|(_, s)| s)
                            .collect::<Vec<_>>()
                            .join("\n"),
                    );
                }
            }
        } else if let Ok(xml) = std::str::from_utf8(data)
            && (xml.contains("ozxmlscene") || xml.contains("<text>"))
        {
            parse_ozml_title_xml(xml, &mut text, &mut style);
        }
    }

    let final_text = text
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| display_name.to_string());

    TitleData {
        text: final_text.replace("\r\n", "\n").replace('\r', "\n"),
        kind: TitleKind::Basic,
        style,
    }
}

fn parse_ozml_title_xml(xml: &str, text_out: &mut Option<String>, style: &mut TextStyle) {
    let Ok(cleaned) = nle_core::strip_safe_xml_doctype(xml) else {
        return;
    };
    let Ok(doc) = Document::parse_with_options(&cleaned, crate::SAFE_XML_OPTIONS) else {
        return;
    };

    for node in doc.descendants() {
        if !node.is_element() {
            continue;
        }
        match node.tag_name().name() {
            "text" => {
                if text_out.is_none() {
                    let s = node.text().unwrap_or("").trim();
                    if !s.is_empty() {
                        *text_out = Some(s.to_string());
                    }
                }
            }
            "font" => {
                if style.font_family.is_none() {
                    let f = node.text().unwrap_or("").trim();
                    if !f.is_empty() {
                        style.font_family = Some(f.to_string());
                    }
                }
            }
            "parameter" => {
                let pname = node.attribute("name").unwrap_or("");
                match pname {
                    "Size" if style.font_size.is_none() => {
                        if let Some(sz) = node
                            .attribute("value")
                            .or_else(|| node.attribute("default"))
                            .and_then(|s| s.parse::<f64>().ok())
                            .filter(|s| s.is_finite() && *s > 1.0 && *s < 2000.0)
                        {
                            style.font_size = Some((sz * 10.0).round() / 10.0);
                        }
                    }
                    "Alignment" => {
                        if let Some(v) = node
                            .attribute("value")
                            .or_else(|| node.attribute("default"))
                            .and_then(|s| s.parse::<i32>().ok())
                        {
                            style.alignment = match v {
                                0 => TextAlignment::Left,
                                2 => TextAlignment::Right,
                                _ => TextAlignment::Center,
                            };
                        }
                    }
                    "Text Color" | "Color" if style.color_rgb.is_none() => {
                        let parent_name = node
                            .parent_element()
                            .and_then(|p| p.attribute("name"))
                            .unwrap_or("");
                        if pname == "Text Color" || parent_name == "Face" {
                            let mut r = None;
                            let mut g = None;
                            let mut b = None;
                            for ch in node.children().filter(|c| c.is_element()) {
                                let cname = ch.attribute("name").unwrap_or("");
                                let val = ch
                                    .attribute("value")
                                    .or_else(|| ch.attribute("default"))
                                    .and_then(|s| s.parse::<f64>().ok());
                                match cname {
                                    "Red" => r = val,
                                    "Green" => g = val,
                                    "Blue" => b = val,
                                    _ => {}
                                }
                            }
                            if r.is_some() || g.is_some() || b.is_some() {
                                let to_u8 = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
                                style.color_rgb = Some([
                                    to_u8(r.unwrap_or(1.0)),
                                    to_u8(g.unwrap_or(1.0)),
                                    to_u8(b.unwrap_or(1.0)),
                                ]);
                            }
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

// ── Track Builder ───────────────────────────────────────────────────────

struct BundleTrackBuilder {
    seq_width: u32,
    seq_height: u32,
    seq_fps: Rational,
    tc_start: FcpTime,
    video_tracks: Vec<Track>,
    audio_pool: FcpAudioTrackPool,
    subtitle_tracks: Vec<(String, SubtitleTrack)>,
    role_map: HashMap<String, String>,
    last_video_slot: Option<usize>,
    pending_head_expand: Option<FcpTime>,
    active_pks: HashSet<i64>,
    walk_steps: usize,
}

impl BundleTrackBuilder {
    fn new(
        seq_width: u32,
        seq_height: u32,
        seq_fps: Rational,
        tc_start: FcpTime,
        role_map: HashMap<String, String>,
    ) -> Self {
        Self {
            seq_width,
            seq_height,
            seq_fps,
            tc_start,
            video_tracks: Vec::new(),
            audio_pool: FcpAudioTrackPool::new(),
            subtitle_tracks: Vec::new(),
            role_map,
            last_video_slot: None,
            pending_head_expand: None,
            active_pks: HashSet::new(),
            walk_steps: 0,
        }
    }

    fn resolve_role(&self, role_uid: &str) -> Option<String> {
        self.role_map.get(role_uid).cloned()
    }

    fn audio_crossfade_applies(&self, tr: &Transition) -> bool {
        self.audio_pool.has_audio_crossfade_match(tr)
    }

    fn add_subtitle_cue(&mut self, role_key: &str, cue: SubtitleCue, style: Option<TextStyle>) {
        if let Some((_, track)) = self
            .subtitle_tracks
            .iter_mut()
            .find(|(k, _)| k == role_key)
        {
            if let Some(st) = style
                && track.style == TextStyle::default()
            {
                track.style = st;
            }
            track.cues.push(cue);
            return;
        }
        let idx = self.subtitle_tracks.len() + 1;
        self.subtitle_tracks.push((
            role_key.to_string(),
            SubtitleTrack {
                index: idx,
                name: format!("ST{idx}"),
                language: None,
                enabled: true,
                locked: false,
                style: style.unwrap_or_default(),
                cues: vec![cue],
            },
        ));
    }

    fn ensure_video_track(&mut self, idx: usize) -> usize {
        let clamped = idx.min(256);
        while self.video_tracks.len() <= clamped {
            let n = self.video_tracks.len() + 1;
            self.video_tracks.push(Track {
                index: n,
                kind: TrackKind::Video,
                name: format!("V{n}"),
                enabled: true,
                locked: false,
                muted: false,
                solo: false,
                audio_channels: 0,
                output_bus_id: None,
                extra_output_bus_ids: Vec::new(),
                send_bus_ids: Vec::new(),
                volume_db: 0.0,
                pan: 0.0,
                clips: Vec::new(),
                transitions: Vec::new(),
                markers: Vec::new(),
            });
        }
        clamped
    }

    fn add_video_transition(&mut self, track_idx: usize, tr: Transition) {
        let idx = self.ensure_video_track(track_idx);
        self.video_tracks[idx].transitions.push(tr);
    }

    fn add_audio_transition(&mut self, track_idx: usize, tr: Transition) {
        self.audio_pool.add_transition(track_idx, tr);
    }

    fn place_video_clip(&mut self, preferred_idx: usize, clip: Clip) -> usize {
        let mut idx = preferred_idx.min(256);
        loop {
            let slot = self.ensure_video_track(idx);
            let overlaps = self.video_tracks[slot]
                .clips
                .iter()
                .any(|c| c.start_frame < clip.end_frame && clip.start_frame < c.end_frame);
            if !overlaps || slot >= 256 {
                self.video_tracks[slot].clips.push(clip);
                self.last_video_slot = Some(slot);
                return slot;
            }
            idx = slot + 1;
        }
    }

    fn place_audio_clip(
        &mut self,
        preferred_idx: usize,
        clip: Clip,
        channels: u32,
        role: Option<&str>,
    ) {
        self.audio_pool
            .place_clip(preferred_idx, clip, channels, role);
    }

    fn finish(mut self) -> (Vec<Track>, Vec<Track>, Vec<SubtitleTrack>, Vec<AudioBus>) {
        if self.video_tracks.is_empty() {
            self.ensure_video_track(0);
        }
        for (i, t) in self.video_tracks.iter_mut().enumerate() {
            t.index = i + 1;
            t.name = format!("V{}", i + 1);
            t.clips.sort_by_key(|c| c.start_frame);
            t.transitions.sort_by_key(|tr| tr.start_frame);
        }
        let (audio_tracks, audio_buses) = self.audio_pool.finish();
        let mut subtitle_tracks: Vec<SubtitleTrack> = self
            .subtitle_tracks
            .into_iter()
            .enumerate()
            .map(|(i, (_, mut st))| {
                st.index = i + 1;
                st.cues.sort_by_key(|c| c.start_frame);
                st
            })
            .collect();
        subtitle_tracks.retain(|st| !st.cues.is_empty());
        (
            self.video_tracks,
            audio_tracks,
            subtitle_tracks,
            audio_buses,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nle_core::ConversionOptions;

    // ── Minimal Pure-Rust bplist00 & SQLite 3 Test Fixture Builder ────────

    fn encode_bplist(root: &PlistValue) -> Vec<u8> {
        let mut objs: Vec<Vec<u8>> = Vec::new();
        fn emit(val: &PlistValue, objs: &mut Vec<Vec<u8>>) -> u16 {
            let idx = objs.len() as u16;
            objs.push(Vec::new());
            let mut buf = Vec::new();
            match val {
                PlistValue::Null => buf.push(0x00),
                PlistValue::Bool(false) => buf.push(0x08),
                PlistValue::Bool(true) => buf.push(0x09),
                PlistValue::Int(v) => {
                    buf.push(0x13); // 8-byte big-endian signed int
                    buf.extend_from_slice(&v.to_be_bytes());
                }
                PlistValue::Float(f) => {
                    buf.push(0x23); // 8-byte IEEE f64
                    buf.extend_from_slice(&f.to_be_bytes());
                }
                PlistValue::Data(bytes) => {
                    push_len_marker(&mut buf, 0x40, bytes.len());
                    buf.extend_from_slice(bytes);
                }
                PlistValue::String(s) => {
                    let b = s.as_bytes();
                    push_len_marker(&mut buf, 0x50, b.len());
                    buf.extend_from_slice(b);
                }
                PlistValue::Array(items) => {
                    let refs: Vec<u16> = items.iter().map(|it| emit(it, objs)).collect();
                    push_len_marker(&mut buf, 0xA0, refs.len());
                    for r in refs {
                        buf.extend_from_slice(&r.to_be_bytes());
                    }
                }
                PlistValue::Dict(map) => {
                    let mut k_refs = Vec::with_capacity(map.len());
                    let mut v_refs = Vec::with_capacity(map.len());
                    for (k, v) in map {
                        k_refs.push(emit(&PlistValue::String(k.clone()), objs));
                        v_refs.push(emit(v, objs));
                    }
                    push_len_marker(&mut buf, 0xD0, map.len());
                    for r in k_refs {
                        buf.extend_from_slice(&r.to_be_bytes());
                    }
                    for r in v_refs {
                        buf.extend_from_slice(&r.to_be_bytes());
                    }
                }
                PlistValue::Uid(u) => {
                    buf.push(0x81);
                    buf.extend_from_slice(&(*u as u16).to_be_bytes());
                }
            }
            objs[idx as usize] = buf;
            idx
        }
        fn push_len_marker(buf: &mut Vec<u8>, kind: u8, len: usize) {
            if len < 15 {
                buf.push(kind | (len as u8));
            } else {
                buf.push(kind | 0x0f);
                buf.push(0x12); // 4-byte uint length
                buf.extend_from_slice(&(len as u32).to_be_bytes());
            }
        }

        let top = emit(root, &mut objs) as u64;
        let mut out = b"bplist00".to_vec();
        let mut offsets: Vec<u32> = Vec::with_capacity(objs.len());
        for obj in &objs {
            offsets.push(out.len() as u32);
            out.extend_from_slice(obj);
        }
        let offset_table_offset = out.len() as u64;
        for off in &offsets {
            out.extend_from_slice(&off.to_be_bytes());
        }
        // 32-byte trailer: 6 unused, offset_int_size=4, object_ref_size=2, num_objects, top, table_off
        out.extend_from_slice(&[0u8; 6]);
        out.push(4);
        out.push(2);
        out.extend_from_slice(&(objs.len() as u64).to_be_bytes());
        out.extend_from_slice(&top.to_be_bytes());
        out.extend_from_slice(&offset_table_offset.to_be_bytes());
        out
    }

    fn write_varint(v: u64, out: &mut Vec<u8>) {
        let mut tmp = [0u8; 9];
        let mut val = v;
        let mut len = 0usize;
        tmp[0] = (val & 0x7f) as u8;
        val >>= 7;
        len += 1;
        while val > 0 && len < 9 {
            tmp[len] = ((val & 0x7f) as u8) | 0x80;
            val >>= 7;
            len += 1;
        }
        for i in (0..len).rev() {
            out.push(tmp[i]);
        }
    }

    fn encode_sql_record(cols: &[SqlValue]) -> Vec<u8> {
        let mut st_buf = Vec::new();
        let mut data_buf = Vec::new();
        for c in cols {
            match c {
                SqlValue::Null => write_varint(0, &mut st_buf),
                SqlValue::Int(v) => {
                    write_varint(6, &mut st_buf);
                    data_buf.extend_from_slice(&v.to_be_bytes());
                }
                SqlValue::Float(f) => {
                    write_varint(7, &mut st_buf);
                    data_buf.extend_from_slice(&f.to_be_bytes());
                }
                SqlValue::Text(s) => {
                    let b = s.as_bytes();
                    write_varint((b.len() as u64) * 2 + 13, &mut st_buf);
                    data_buf.extend_from_slice(b);
                }
                SqlValue::Blob(b) => {
                    write_varint((b.len() as u64) * 2 + 12, &mut st_buf);
                    data_buf.extend_from_slice(b);
                }
            }
        }
        // header length includes its own varint size
        let mut hdr_len = st_buf.len() + 1;
        let mut hl_buf = Vec::new();
        write_varint(hdr_len as u64, &mut hl_buf);
        if hl_buf.len() != 1 {
            hdr_len = st_buf.len() + hl_buf.len();
            hl_buf.clear();
            write_varint(hdr_len as u64, &mut hl_buf);
        }
        let mut rec = hl_buf;
        rec.extend_from_slice(&st_buf);
        rec.extend_from_slice(&data_buf);
        rec
    }

    fn build_leaf_page(page_no: u32, rows: &[(i64, Vec<SqlValue>)]) -> Vec<u8> {
        const PAGE_SIZE: usize = 65536;
        let mut page = vec![0u8; PAGE_SIZE];
        let hdr_off = if page_no == 1 {
            page[0..16].copy_from_slice(b"SQLite format 3\0");
            page[16..18].copy_from_slice(&1u16.to_be_bytes()); // 1 => 65536 bytes
            page[18] = 1;
            page[19] = 1;
            page[21] = 64;
            page[22] = 32;
            page[23] = 32;
            100
        } else {
            0
        };
        page[hdr_off] = 0x0d; // leaf table B-tree
        page[hdr_off + 3..hdr_off + 5].copy_from_slice(&(rows.len() as u16).to_be_bytes());

        let mut write_pos = PAGE_SIZE;
        let mut ptrs = Vec::with_capacity(rows.len());
        for (rowid, cols) in rows {
            let payload = encode_sql_record(cols);
            let mut cell = Vec::new();
            write_varint(payload.len() as u64, &mut cell);
            write_varint(*rowid as u64, &mut cell);
            cell.extend_from_slice(&payload);
            write_pos -= cell.len();
            page[write_pos..write_pos + cell.len()].copy_from_slice(&cell);
            ptrs.push(write_pos as u16);
        }
        for (i, ptr) in ptrs.iter().enumerate() {
            let off = hdr_off + 8 + i * 2;
            page[off..off + 2].copy_from_slice(&ptr.to_be_bytes());
        }
        page
    }

    struct MockFcpEventDb {
        next_pk: i64,
        collections: Vec<(i64, Vec<SqlValue>)>,
        metadata: Vec<(i64, Vec<SqlValue>)>,
        edges: Vec<(i64, Vec<SqlValue>)>,
    }

    impl MockFcpEventDb {
        fn new() -> Self {
            Self {
                next_pk: 1,
                collections: Vec::new(),
                metadata: Vec::new(),
                edges: Vec::new(),
            }
        }

        fn add_node(
            &mut self,
            ztype: &str,
            zname: &str,
            zident: &str,
            plist: Option<PlistValue>,
        ) -> i64 {
            let pk = self.next_pk;
            self.next_pk += 1;
            let md_pk = if let Some(pl) = plist {
                let mpk = self.next_pk;
                self.next_pk += 1;
                let blob = encode_bplist(&pl);
                self.metadata.push((
                    mpk,
                    vec![
                        SqlValue::Int(mpk),
                        SqlValue::Int(1),
                        SqlValue::Int(1),
                        SqlValue::Int(pk),
                        SqlValue::Text(zident.to_string()),
                        SqlValue::Blob(blob),
                    ],
                ));
                SqlValue::Int(mpk)
            } else {
                SqlValue::Null
            };
            self.collections.push((
                pk,
                vec![
                    SqlValue::Int(pk),
                    SqlValue::Int(3),
                    SqlValue::Int(1),
                    SqlValue::Int(0),
                    SqlValue::Null,
                    md_pk,
                    SqlValue::Text(zident.to_string()),
                    SqlValue::Text(zname.to_string()),
                    SqlValue::Text(ztype.to_string()),
                ],
            ));
            pk
        }

        fn add_relation(
            &mut self,
            parent_pk: i64,
            rel_name: &str,
            child_pks: &[i64],
            order_idents: Option<&[&str]>,
        ) {
            let pl = order_idents.map(|ids| {
                let mut m = BTreeMap::new();
                m.insert(
                    "$order".into(),
                    PlistValue::Array(
                        ids.iter()
                            .map(|s| PlistValue::String((*s).to_string()))
                            .collect(),
                    ),
                );
                PlistValue::Dict(m)
            });
            let rel_pk = self.add_node("NSArray", rel_name, "", pl);
            self.add_edge(parent_pk, rel_pk);
            for &cpk in child_pks {
                self.add_edge(rel_pk, cpk);
            }
        }

        fn add_edge(&mut self, parent_pk: i64, child_pk: i64) {
            let rowid = (self.edges.len() + 1) as i64;
            self.edges.push((
                rowid,
                vec![SqlValue::Int(parent_pk), SqlValue::Int(child_pk)],
            ));
        }

        fn write_to(&self, path: &Path) {
            let master_rows = vec![
                (
                    1,
                    vec![
                        SqlValue::Text("table".into()),
                        SqlValue::Text("ZCOLLECTION".into()),
                        SqlValue::Text("ZCOLLECTION".into()),
                        SqlValue::Int(2),
                        SqlValue::Text("CREATE TABLE ZCOLLECTION (Z_PK INTEGER)".into()),
                    ],
                ),
                (
                    2,
                    vec![
                        SqlValue::Text("table".into()),
                        SqlValue::Text("ZCOLLECTIONMD".into()),
                        SqlValue::Text("ZCOLLECTIONMD".into()),
                        SqlValue::Int(3),
                        SqlValue::Text("CREATE TABLE ZCOLLECTIONMD (Z_PK INTEGER)".into()),
                    ],
                ),
                (
                    3,
                    vec![
                        SqlValue::Text("table".into()),
                        SqlValue::Text("Z_3CHILDCOLLECTIONS".into()),
                        SqlValue::Text("Z_3CHILDCOLLECTIONS".into()),
                        SqlValue::Int(4),
                        SqlValue::Text(
                            "CREATE TABLE Z_3CHILDCOLLECTIONS (P INTEGER, C INTEGER)".into(),
                        ),
                    ],
                ),
            ];
            let mut bytes = Vec::with_capacity(65536 * 4);
            bytes.extend_from_slice(&build_leaf_page(1, &master_rows));
            bytes.extend_from_slice(&build_leaf_page(2, &self.collections));
            bytes.extend_from_slice(&build_leaf_page(3, &self.metadata));
            bytes.extend_from_slice(&build_leaf_page(4, &self.edges));
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            fs::write(path, bytes).unwrap();
        }
    }

    fn pdict(entries: Vec<(&str, PlistValue)>) -> PlistValue {
        let mut m = BTreeMap::new();
        for (k, v) in entries {
            m.insert(k.to_string(), v);
        }
        PlistValue::Dict(m)
    }

    fn video_props_1080p25() -> PlistValue {
        pdict(vec![
            ("PB", PlistValue::String("{{0, 0}, {1920, 1080}}".into())),
            (
                "FRD",
                pdict(vec![
                    ("value", PlistValue::Int(100)),
                    ("timescale", PlistValue::Int(2500)),
                ]),
            ),
            ("CSE", PlistValue::Int(0x01_01_01)),
        ])
    }

    #[test]
    fn reads_fcpbundle_with_compound_clips_multicam_secondary_storyline_and_ozml_fx() {
        let dir = std::env::temp_dir().join("aagedal_nle_fcpbundle_compound_mc_test");
        let _ = fs::remove_dir_all(&dir);
        let bundle = dir.join("StudioEdit.fcpbundle");
        let event_dir = bundle.join("Shoot_Day_1");
        let proj_dir = event_dir.join("Main_Cut");
        fs::create_dir_all(&proj_dir).unwrap();

        // 1. Build Event CurrentVersion.fcpevent with 2 assets, 1 Compound Clip, and 1 2-angle Multicam Clip
        let mut ev = MockFcpEventDb::new();

        // Assets + MediaReps
        ev.add_node(
            "FFMediaRep",
            "",
            "rep-a",
            Some(pdict(vec![
                ("md5Seed", PlistValue::String("asset-a".into())),
                ("repType", PlistValue::String("originalMediaRep".into())),
                (
                    "projectRelativePath",
                    PlistValue::String("Original Media/CamA.mov".into()),
                ),
            ])),
        );
        ev.add_node(
            "FFMediaRep",
            "",
            "rep-b",
            Some(pdict(vec![
                ("md5Seed", PlistValue::String("asset-b".into())),
                ("repType", PlistValue::String("originalMediaRep".into())),
                (
                    "projectRelativePath",
                    PlistValue::String("Original Media/CamB.mov".into()),
                ),
            ])),
        );
        ev.add_node(
            "FFAsset",
            "CamA.mov",
            "asset-a",
            Some(pdict(vec![
                ("mediaIdentifier", PlistValue::String("asset-a".into())),
                ("displayName", PlistValue::String("CamA.mov".into())),
                ("mediaRange", PlistValue::String("{(0/1),(250/25)}".into())),
                ("hasAudio", PlistValue::Bool(true)),
                ("audioSampleRate", PlistValue::Float(48000.0)),
                (
                    "videoFormatName",
                    PlistValue::String("FFVideoFormat1080p25".into()),
                ),
                ("reel", PlistValue::String("A001".into())),
                ("scene", PlistValue::String("12".into())),
            ])),
        );
        ev.add_node(
            "FFAsset",
            "CamB.mov",
            "asset-b",
            Some(pdict(vec![
                ("mediaIdentifier", PlistValue::String("asset-b".into())),
                ("displayName", PlistValue::String("CamB.mov".into())),
                ("mediaRange", PlistValue::String("{(0/1),(250/25)}".into())),
                ("hasAudio", PlistValue::Bool(true)),
                ("audioSampleRate", PlistValue::Float(48000.0)),
                (
                    "videoFormatName",
                    PlistValue::String("FFVideoFormat1080p25".into()),
                ),
            ])),
        );

        // Compound clip definition in Event DB
        let cc_ref_a = ev.add_node(
            "FFAssetRef",
            "",
            "cc-ref-a",
            Some(pdict(vec![(
                "mediaIdentifier",
                PlistValue::String("asset-a".into()),
            )])),
        );
        let cc_comp_v = ev.add_node(
            "FFAnchoredMediaComponent",
            "",
            "cc-v1",
            Some(pdict(vec![(
                "providerSourceKey",
                PlistValue::String("v1".into()),
            )])),
        );
        ev.add_relation(cc_comp_v, "media", &[cc_ref_a], None);
        let cc_inner_clip = ev.add_node(
            "FFAnchoredCollection",
            "CamA_Inside_CC",
            "cc-inner-1",
            Some(pdict(vec![
                ("displayName", PlistValue::String("CamA_Inside_CC".into())),
                ("clippedRange", PlistValue::String("{(0/1),(50/25)}".into())),
            ])),
        );
        ev.add_relation(cc_inner_clip, "containedItems", &[cc_comp_v], None);
        let cc_root = ev.add_node(
            "FFAnchoredCollection",
            "Intro_Compound",
            "compound-uid-1",
            Some(pdict(vec![
                ("displayName", PlistValue::String("Intro_Compound".into())),
                (
                    "mediaIdentifier",
                    PlistValue::String("compound-uid-1".into()),
                ),
                ("isCompoundClip", PlistValue::Bool(true)),
                ("videoProps", video_props_1080p25()),
            ])),
        );
        ev.add_relation(cc_root, "containedItems", &[cc_inner_clip], None);

        // Multicam clip definition (2 angles: Camera A = CamA.mov, Camera B = CamB.mov)
        let mc_ref_a = ev.add_node(
            "FFAssetRef",
            "",
            "mc-ref-a",
            Some(pdict(vec![(
                "mediaIdentifier",
                PlistValue::String("asset-a".into()),
            )])),
        );
        let mc_cv_a = ev.add_node(
            "FFAnchoredMediaComponent",
            "",
            "mc-va",
            Some(pdict(vec![(
                "providerSourceKey",
                PlistValue::String("v1".into()),
            )])),
        );
        ev.add_relation(mc_cv_a, "media", &[mc_ref_a], None);
        let mc_clip_a = ev.add_node(
            "FFAnchoredCollection",
            "CamA",
            "mc-ca",
            Some(pdict(vec![
                ("displayName", PlistValue::String("CamA.mov".into())),
                (
                    "clippedRange",
                    PlistValue::String("{(0/1),(200/25)}".into()),
                ),
            ])),
        );
        ev.add_relation(mc_clip_a, "containedItems", &[mc_cv_a], None);
        let angle_a = ev.add_node(
            "FFAnchoredAngle",
            "Camera A",
            "ang-a",
            Some(pdict(vec![
                ("displayName", PlistValue::String("Camera A".into())),
                ("angleID", PlistValue::String("ang-a".into())),
            ])),
        );
        ev.add_relation(angle_a, "containedItems", &[mc_clip_a], None);

        let mc_ref_b = ev.add_node(
            "FFAssetRef",
            "",
            "mc-ref-b",
            Some(pdict(vec![(
                "mediaIdentifier",
                PlistValue::String("asset-b".into()),
            )])),
        );
        let mc_cv_b = ev.add_node(
            "FFAnchoredMediaComponent",
            "",
            "mc-vb",
            Some(pdict(vec![(
                "providerSourceKey",
                PlistValue::String("v1".into()),
            )])),
        );
        ev.add_relation(mc_cv_b, "media", &[mc_ref_b], None);
        let mc_clip_b = ev.add_node(
            "FFAnchoredCollection",
            "CamB",
            "mc-cb",
            Some(pdict(vec![
                ("displayName", PlistValue::String("CamB.mov".into())),
                (
                    "clippedRange",
                    PlistValue::String("{(0/1),(200/25)}".into()),
                ),
            ])),
        );
        ev.add_relation(mc_clip_b, "containedItems", &[mc_cv_b], None);
        let angle_b = ev.add_node(
            "FFAnchoredAngle",
            "Camera B",
            "ang-b",
            Some(pdict(vec![
                ("displayName", PlistValue::String("Camera B".into())),
                ("angleID", PlistValue::String("ang-b".into())),
            ])),
        );
        ev.add_relation(angle_b, "containedItems", &[mc_clip_b], None);

        let mc_root = ev.add_node(
            "FFMulticamMedia",
            "Interview_MC",
            "mc-uid-1",
            Some(pdict(vec![
                ("displayName", PlistValue::String("Interview_MC".into())),
                ("mediaIdentifier", PlistValue::String("mc-uid-1".into())),
                ("videoProps", video_props_1080p25()),
            ])),
        );
        ev.add_relation(
            mc_root,
            "angles",
            &[angle_a, angle_b],
            Some(&["ang-a", "ang-b"]),
        );

        ev.write_to(&event_dir.join("CurrentVersion.fcpevent"));

        // 2. Build Project CurrentVersion.fcpevent referencing:
        //    - Compound clip (0..50f) with OZML Crop + Transform + Blend Mode
        //    - Transition (Cross Dissolve, 20f)
        //    - Multicam clip cut 1 (50..100f, Camera A)
        //    - Multicam clip cut 2 (100..150f, Camera B) with anchored Secondary Storyline on lane 1
        let mut pr = MockFcpEventDb::new();

        // Spine item 1: Reference to Event Compound Clip + OZML Crop & Transform
        let sp1_ref = pr.add_node(
            "FFSequenceRef",
            "",
            "sp1-ref",
            Some(pdict(vec![(
                "mediaIdentifier",
                PlistValue::String("compound-uid-1".into()),
            )])),
        );
        let sp1_mc = pr.add_node(
            "FFAnchoredMediaComponent",
            "",
            "sp1-v1",
            Some(pdict(vec![(
                "providerSourceKey",
                PlistValue::String("v1".into()),
            )])),
        );
        pr.add_relation(sp1_mc, "media", &[sp1_ref], None);
        let ozml_crop = br#"<ozml><parameter name="Left"><curve value="17.7778"/></parameter><parameter name="Top"><curve value="5.0"/></parameter></ozml>"#.to_vec();
        let crop_fx = pr.add_node(
            "FFHeCropEffect",
            "",
            "fx-crop",
            Some(pdict(vec![("channelData", PlistValue::Data(ozml_crop))])),
        );
        let vfx_stack = pr.add_node("FFEffectStack", "", "fx-stack-1", None);
        pr.add_relation(vfx_stack, "intrinsicEffects", &[crop_fx], None);
        let sp1 = pr.add_node(
            "FFAnchoredCollection",
            "Intro_Compound",
            "sp-item-1",
            Some(pdict(vec![
                ("displayName", PlistValue::String("Intro_Compound".into())),
                ("clippedRange", PlistValue::String("{(0/1),(50/25)}".into())),
            ])),
        );
        pr.add_relation(sp1, "containedItems", &[sp1_mc], None);
        pr.add_relation(sp1, "videoEffects", &[vfx_stack], None);

        // Transition between item 1 and item 2
        let tr1 = pr.add_node(
            "FFAnchoredTransition",
            "Cross Dissolve",
            "sp-tr-1",
            Some(pdict(vec![
                ("displayName", PlistValue::String("Cross Dissolve".into())),
                ("clippedRange", PlistValue::String("{(0/1),(20/25)}".into())),
            ])),
        );

        // Spine item 2: Multicam cut 1 (Camera A)
        let mc1_ref = pr.add_node(
            "FFAssetRef",
            "",
            "mc1-ref",
            Some(pdict(vec![(
                "mediaIdentifier",
                PlistValue::String("mc-uid-1".into()),
            )])),
        );
        let mc1_comp = pr.add_node(
            "FFAnchoredMulticamComponent",
            "",
            "mc1-comp",
            Some(pdict(vec![(
                "activeVideoAngle",
                PlistValue::String("ang-a".into()),
            )])),
        );
        pr.add_relation(mc1_comp, "media", &[mc1_ref], None);
        let sp2 = pr.add_node(
            "FFAnchoredCollection",
            "Interview_MC",
            "sp-item-2",
            Some(pdict(vec![
                ("displayName", PlistValue::String("Interview_MC".into())),
                ("clippedRange", PlistValue::String("{(0/1),(50/25)}".into())),
            ])),
        );
        pr.add_relation(sp2, "containedItems", &[mc1_comp], None);

        // Spine item 3: Multicam cut 2 (Camera B) + anchored Secondary Storyline on lane 1
        let mc2_ref = pr.add_node(
            "FFAssetRef",
            "",
            "mc2-ref",
            Some(pdict(vec![(
                "mediaIdentifier",
                PlistValue::String("mc-uid-1".into()),
            )])),
        );
        let mc2_comp = pr.add_node(
            "FFAnchoredMulticamComponent",
            "",
            "mc2-comp",
            Some(pdict(vec![(
                "activeVideoAngle",
                PlistValue::String("ang-b".into()),
            )])),
        );
        pr.add_relation(mc2_comp, "media", &[mc2_ref], None);

        // Connected secondary storyline (lane 1) containing B-roll clip
        let sec_ref = pr.add_node(
            "FFAssetRef",
            "",
            "sec-ref",
            Some(pdict(vec![(
                "mediaIdentifier",
                PlistValue::String("asset-b".into()),
            )])),
        );
        let sec_mc = pr.add_node(
            "FFAnchoredMediaComponent",
            "",
            "sec-v1",
            Some(pdict(vec![(
                "providerSourceKey",
                PlistValue::String("v1".into()),
            )])),
        );
        pr.add_relation(sec_mc, "media", &[sec_ref], None);
        let sec_clip = pr.add_node(
            "FFAnchoredCollection",
            "Broll_In_Storyline",
            "sec-clip-1",
            Some(pdict(vec![
                (
                    "displayName",
                    PlistValue::String("Broll_In_Storyline".into()),
                ),
                ("clippedRange", PlistValue::String("{(0/1),(25/25)}".into())),
            ])),
        );
        pr.add_relation(sec_clip, "containedItems", &[sec_mc], None);
        let storyline = pr.add_node(
            "FFAnchoredCollection",
            "Secondary_Storyline",
            "sec-storyline",
            Some(pdict(vec![
                ("anchoredLane", PlistValue::Int(1)),
                ("clippedRange", PlistValue::String("{(0/1),(25/25)}".into())),
                ("anchorPair", PlistValue::String("{(0/1),(60/25)}".into())),
            ])),
        );
        pr.add_relation(storyline, "containedItems", &[sec_clip], None);

        let sp3 = pr.add_node(
            "FFAnchoredCollection",
            "Interview_MC",
            "sp-item-3",
            Some(pdict(vec![
                ("displayName", PlistValue::String("Interview_MC".into())),
                (
                    "clippedRange",
                    PlistValue::String("{(50/25),(50/25)}".into()),
                ),
            ])),
        );
        pr.add_relation(sp3, "containedItems", &[mc2_comp], None);
        pr.add_relation(sp3, "anchoredItems", &[storyline], None);

        // Root project collection
        pr.add_node(
            "FFAnchoredSequence",
            "Main_Cut",
            "main-seq-uid",
            Some(pdict(vec![(
                "displayName",
                PlistValue::String("Main_Cut".into()),
            )])),
        );
        let root_col = pr.add_node(
            "FFAnchoredCollection",
            "Main_Cut",
            "root-col-uid",
            Some(pdict(vec![
                ("isProject", PlistValue::Bool(true)),
                ("displayName", PlistValue::String("Main_Cut".into())),
                ("videoProps", video_props_1080p25()),
            ])),
        );
        pr.add_relation(
            root_col,
            "containedItems",
            &[sp1, tr1, sp2, sp3],
            Some(&["sp-item-1", "sp-tr-1", "sp-item-2", "sp-item-3"]),
        );

        pr.write_to(&proj_dir.join("CurrentVersion.fcpevent"));

        // 3. Parse the .fcpbundle!
        let project = read_fcpbundle_file(&bundle).expect("read synthetic .fcpbundle");
        assert_eq!(project.name, "StudioEdit");
        assert_eq!(project.media_assets.len(), 2);
        assert_eq!(
            project.media_assets[0]
                .metadata
                .get("Tape Name")
                .map(String::as_str),
            Some("A001")
        );
        assert_eq!(
            project.media_assets[0]
                .metadata
                .get("Scene")
                .map(String::as_str),
            Some("12")
        );

        // Should have Main_Cut (Timeline) + Intro_Compound (CompoundClip) + Interview_MC (MulticamClip)
        assert_eq!(project.sequences.len(), 3);
        let main = project
            .sequences
            .iter()
            .find(|s| s.kind == SequenceKind::Timeline)
            .expect("main timeline");
        let comp = project
            .sequences
            .iter()
            .find(|s| s.kind == SequenceKind::CompoundClip)
            .expect("compound sequence");
        let mc = project
            .sequences
            .iter()
            .find(|s| s.kind == SequenceKind::MulticamClip)
            .expect("multicam sequence");

        assert_eq!(comp.name, "Intro_Compound");
        assert_eq!(comp.video_tracks[0].clips.len(), 1);
        assert_eq!(mc.name, "Interview_MC");
        assert_eq!(mc.video_tracks.len(), 2);
        assert_eq!(mc.video_tracks[0].name, "Camera A");
        assert_eq!(mc.video_tracks[1].name, "Camera B");

        // Verify primary spine clips on Main_Cut
        assert_eq!(main.video_tracks[0].clips.len(), 3);
        assert_eq!(main.video_tracks[0].transitions.len(), 1);

        let c0 = &main.video_tracks[0].clips[0];
        assert_eq!(c0.source_kind, ClipSourceKind::CompoundClip);
        assert_eq!(c0.media_id, comp.id);
        assert!((c0.motion.crop_left - 10.0).abs() < 0.05);
        assert!((c0.motion.crop_top - 5.0).abs() < 0.05);

        let c1 = &main.video_tracks[0].clips[1];
        assert_eq!(c1.source_kind, ClipSourceKind::MulticamClip);
        assert_eq!(c1.media_id, mc.id);
        assert_eq!(c1.active_angle.as_deref(), Some("Camera A"));

        let c2 = &main.video_tracks[0].clips[2];
        assert_eq!(c2.source_kind, ClipSourceKind::MulticamClip);
        assert_eq!(c2.media_id, mc.id);
        assert_eq!(c2.active_angle.as_deref(), Some("Camera B"));

        // Verify connected Secondary Storyline clip landed on V2 at frame 110..135
        assert_eq!(main.video_tracks.len(), 2);
        assert_eq!(main.video_tracks[1].clips.len(), 1);
        let broll = &main.video_tracks[1].clips[0];
        assert_eq!(broll.name, "Broll_In_Storyline");
        assert_eq!(broll.start_frame, 110);
        assert_eq!(broll.end_frame, 135);

        // Verify full export to FCPXML & OTIO (auto-flattening compound + multicam!)
        let fcpxml_out = dir.join("from_bundle.fcpxml");
        let fcp_rep =
            crate::fcpxml::write_fcpxml_file(&project, &fcpxml_out, &ConversionOptions::default())
                .expect("export .fcpbundle -> .fcpxml");
        assert_eq!(fcp_rep.sequences_converted, 1);
        let fcp_text = fs::read_to_string(&fcpxml_out).unwrap();
        assert!(fcp_text.contains("<ref-clip"));
        assert!(fcp_text.contains("<mc-clip"));

        let otio_out = dir.join("from_bundle.otio");
        crate::otio::write_otio_file(&project, &otio_out, &ConversionOptions::default())
            .expect("export .fcpbundle -> .otio");
        let otio_text = fs::read_to_string(&otio_out).unwrap();
        assert!(otio_text.contains("CamA.mov") && otio_text.contains("CamB.mov"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_ozml_ffretiming_speed_ramp_tangents_interpolation_and_preserve_pitch() {
        let ozml_video = br#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE ozxmlscene>
<ozml version="5.15">
<parameter name="Retiming" id="1">
  <parameter name="Time Map" id="1002">
    <curve type="1" default="0" value="0">
      <numberOfKeypoints>4</numberOfKeypoints>
      <keypoint interpolation="18" flags="128">
        <time>0 600 1 0</time>
        <value>0</value>
        <inputTangentTime>0</inputTangentTime><inputTangentValue>-1</inputTangentValue>
        <outputTangentTime>0</outputTangentTime><outputTangentValue>-1</outputTangentValue>
      </keypoint>
      <keypoint interpolation="18" flags="128">
        <time>6000 600 1 0</time>
        <value>10</value>
        <inputTangentTime>0</inputTangentTime><inputTangentValue>0.1</inputTangentValue>
        <outputTangentTime>0</outputTangentTime><outputTangentValue>0.2</outputTangentValue>
      </keypoint>
      <keypoint interpolation="18" flags="128">
        <time>9000 600 1 0</time>
        <value>11.5</value>
        <inputTangentTime>0</inputTangentTime><inputTangentValue>0.2</inputTangentValue>
        <outputTangentTime>0</outputTangentTime><outputTangentValue>-1</outputTangentValue>
      </keypoint>
      <keypoint interpolation="18" flags="128">
        <time>12000 600 1 0</time>
        <value>11.5</value>
        <inputTangentTime>0</inputTangentTime><inputTangentValue>-1</inputTangentValue>
        <outputTangentTime>0</outputTangentTime><outputTangentValue>-1</outputTangentValue>
      </keypoint>
    </curve>
  </parameter>
  <parameter name="Advanced" id="1009">
    <parameter name="Frame Sampling" id="1003">
      <curve type="0" default="0" value="6"/>
    </parameter>
  </parameter>
</parameter>
</ozml>"#;

        let (knots, interp, pitch) =
            parse_ozml_retiming(ozml_video).expect("parse FFRetimingVideoEffect OZML");
        assert_eq!(interp, RetimeInterpolation::OpticalFlow);
        assert_eq!(pitch, None);
        assert_eq!(knots.len(), 4);
        // kp[1]: t=10s, dt_in=10s * 0.1 = 1.0s ease_in; dt_out=5s * 0.2 = 1.0s ease_out
        assert!((knots[1].timeline_sec - 10.0).abs() < 1e-6);
        assert!((knots[1].ease_in_sec - 1.0).abs() < 1e-6);
        assert!((knots[1].ease_out_sec - 1.0).abs() < 1e-6);
        // kp[2]: t=15s, dt_in=5s * 0.2 = 1.0s ease_in; out=-1 -> 0.0s sharp into 0% hold
        assert!((knots[2].ease_in_sec - 1.0).abs() < 1e-6);
        assert!(knots[2].ease_out_sec.abs() < 1e-6);

        // Slice to [5s, 20s] (15s clip spanning 100% -> 50% -> 0% hold)
        let sliced = slice_speed_curve(&knots, 5.0, 15.0).expect("slice");
        assert_eq!(sliced.speed_keyframes.len(), 4);
        assert!((sliced.speed_keyframes[0].source_sec - 5.0).abs() < 1e-6);
        assert!((sliced.speed_keyframes[1].timeline_sec - 5.0).abs() < 1e-6);
        assert!((sliced.speed_keyframes[2].timeline_sec - 10.0).abs() < 1e-6);
        assert!((sliced.speed_keyframes[3].source_sec - 11.5).abs() < 1e-6);

        let ozml_audio = br#"<?xml version="1.0" encoding="UTF-8"?>
<ozml version="5.15">
<parameter name="Retiming" id="1">
  <parameter name="Time Map" id="1002">
    <curve type="1" default="0" value="0">
      <keypoint><time>0 600 1 0</time><value>0</value></keypoint>
      <keypoint><time>12000 600 1 0</time><value>10</value></keypoint>
    </curve>
  </parameter>
  <parameter name="Preserve Pitch" id="1016">
    <curve type="0" default="1" value="1"/>
  </parameter>
</parameter>
</ozml>"#;
        let (_, _, audio_pitch) =
            parse_ozml_retiming(ozml_audio).expect("parse FFRetimingAudioEffect OZML");
        assert_eq!(audio_pitch, Some(true));
    }

    #[test]
    fn reads_real_fcp11_is_multi_angle_anchored_angle_clip_video_effects_dict_and_retimed_audio() {
        let dir = std::env::temp_dir().join("aagedal_nle_fcp11_multicam_real_schema_test");
        let _ = fs::remove_dir_all(&dir);
        let bundle = dir.join("RealMC.fcpbundle");
        let ev_dir = bundle.join("MultiCam");
        let proj_dir = ev_dir.join("MultiCam Timeline");
        fs::create_dir_all(&proj_dir).unwrap();

        let vp_1080 = || {
            pdict(vec![
                ("PB", PlistValue::String("{{0, 0}, {1920, 1080}}".into())),
                (
                    "FRD",
                    pdict(vec![
                        ("value", PlistValue::Int(100)),
                        ("timescale", PlistValue::Int(2500)),
                    ]),
                ),
            ])
        };

        // 1. Event DB: 2 assets + real FCP 11 isMultiAngle multicam + real compound with retimed clip
        let mut ev = MockFcpEventDb::new();
        for (id, name, rel_path, ch) in [
            ("asset-1", "Cam1.mp4", "Original Media/Cam1.mp4", 2),
            ("asset-2", "Cam2.mxf", "Original Media/Cam2.mxf", 8),
        ] {
            ev.add_node(
                "FFMediaRep",
                "",
                &format!("rep-{id}"),
                Some(pdict(vec![
                    ("md5Seed", PlistValue::String(id.into())),
                    ("repType", PlistValue::String("originalMediaRep".into())),
                    ("projectRelativePath", PlistValue::String(rel_path.into())),
                ])),
            );
            ev.add_node(
                "FFAsset",
                name,
                id,
                Some(pdict(vec![
                    ("mediaIdentifier", PlistValue::String(id.into())),
                    ("displayName", PlistValue::String(name.into())),
                    ("mediaRange", PlistValue::String("{(0/1),(2500/25)}".into())),
                    ("hasAudio", PlistValue::Bool(true)),
                    ("audioChannelCount", PlistValue::Int(ch)),
                    ("audioSampleRate", PlistValue::Float(48000.0)),
                    (
                        "videoFormatName",
                        PlistValue::String("FFVideoFormat1080p25".into()),
                    ),
                ])),
            );
        }

        // Multicam Angle 1 spine (anchoredLane=1, leading 4s Gap + Cam1)
        let a1_ref = ev.add_node(
            "FFAssetRef",
            "",
            "mc-a1-ref",
            Some(pdict(vec![(
                "mediaIdentifier",
                PlistValue::String("asset-1".into()),
            )])),
        );
        let a1_v = ev.add_node(
            "FFAnchoredMediaComponent",
            "",
            "mc-a1-v1",
            Some(pdict(vec![
                ("providerSourceKey", PlistValue::String("v1".into())),
                ("clippedRange", PlistValue::String("{(0/1),(500/25)}".into())),
            ])),
        );
        ev.add_relation(a1_v, "media", &[a1_ref], None);
        let a1_clip = ev.add_node(
            "FFAnchoredCollection",
            "",
            "mc-a1-clip",
            Some(pdict(vec![
                ("displayName", PlistValue::String("Cam1".into())),
                ("clippedRange", PlistValue::String("{(0/1),(500/25)}".into())),
                ("videoProps", vp_1080()),
            ])),
        );
        ev.add_relation(a1_clip, "containedItems", &[a1_v], Some(&["mc-a1-v1"]));
        let a1_gap = ev.add_node(
            "FFAnchoredGapGeneratorComponent",
            "",
            "mc-a1-gap",
            Some(pdict(vec![
                ("displayName", PlistValue::String("Gap".into())),
                (
                    "clippedRange",
                    PlistValue::String("{(3600/1),(100/25)}".into()),
                ),
            ])),
        );
        let a1_spine = ev.add_node(
            "FFAnchoredCollection",
            "",
            "mc-angle-1-spine",
            Some(pdict(vec![
                ("displayName", PlistValue::String("Cam1_Angle".into())),
                ("anchoredLane", PlistValue::Int(1)),
                ("isSpine", PlistValue::Bool(true)),
                ("angleID", PlistValue::String("aid-cam1".into())),
                ("anchorPair", PlistValue::String("{(0/1),(3600/1)}".into())),
                ("videoProps", vp_1080()),
            ])),
        );
        ev.add_relation(
            a1_spine,
            "containedItems",
            &[a1_gap, a1_clip],
            Some(&["mc-a1-gap", "mc-a1-clip"]),
        );

        // Multicam Angle 2 spine (anchoredLane=2, Cam2 starting at 0)
        let a2_ref = ev.add_node(
            "FFAssetRef",
            "",
            "mc-a2-ref",
            Some(pdict(vec![(
                "mediaIdentifier",
                PlistValue::String("asset-2".into()),
            )])),
        );
        let a2_v = ev.add_node(
            "FFAnchoredMediaComponent",
            "",
            "mc-a2-v1",
            Some(pdict(vec![
                ("providerSourceKey", PlistValue::String("v1".into())),
                ("clippedRange", PlistValue::String("{(0/1),(600/25)}".into())),
            ])),
        );
        ev.add_relation(a2_v, "media", &[a2_ref], None);
        let a2_clip = ev.add_node(
            "FFAnchoredCollection",
            "",
            "mc-a2-clip",
            Some(pdict(vec![
                ("displayName", PlistValue::String("Cam2".into())),
                ("clippedRange", PlistValue::String("{(0/1),(600/25)}".into())),
                ("videoProps", vp_1080()),
            ])),
        );
        ev.add_relation(a2_clip, "containedItems", &[a2_v], Some(&["mc-a2-v1"]));
        let a2_spine = ev.add_node(
            "FFAnchoredCollection",
            "",
            "mc-angle-2-spine",
            Some(pdict(vec![
                ("displayName", PlistValue::String("Cam2_Angle".into())),
                ("anchoredLane", PlistValue::Int(2)),
                ("isSpine", PlistValue::Bool(true)),
                ("angleID", PlistValue::String("aid-cam2".into())),
                ("anchorPair", PlistValue::String("{(0/1),(3600/1)}".into())),
                ("videoProps", vp_1080()),
            ])),
        );
        ev.add_relation(a2_spine, "containedItems", &[a2_clip], Some(&["mc-a2-clip"]));

        // Gap holding both angle spines, inside FFAnchoredCollection(isMultiAngle=true), wrapped by FFAnchoredSequence(primaryObject)
        let mc_gap = ev.add_node(
            "FFAnchoredGapGeneratorComponent",
            "",
            "mc-root-gap",
            Some(pdict(vec![
                ("displayName", PlistValue::String("Gap".into())),
                (
                    "clippedRange",
                    PlistValue::String("{(3600/1),(600/25)}".into()),
                ),
            ])),
        );
        ev.add_relation(mc_gap, "anchoredItems", &[a2_spine, a1_spine], None);
        let mc_coll = ev.add_node(
            "FFAnchoredCollection",
            "",
            "mc-coll",
            Some(pdict(vec![
                ("displayName", PlistValue::String("Studio Multicam".into())),
                ("isCompoundClip", PlistValue::Bool(true)),
                ("isMultiAngle", PlistValue::Bool(true)),
                ("unclippedStart", PlistValue::String("0/1".into())),
                ("videoProps", vp_1080()),
            ])),
        );
        ev.add_relation(mc_coll, "containedItems", &[mc_gap], Some(&["mc-root-gap"]));
        let mc_seq = ev.add_node(
            "FFAnchoredSequence",
            "",
            "mc-seq-node",
            Some(pdict(vec![
                ("displayName", PlistValue::String("Studio Multicam".into())),
                ("mediaIdentifier", PlistValue::String("mc-media-id".into())),
            ])),
        );
        ev.add_relation(mc_seq, "primaryObject", &[mc_coll], None);

        // Compound clip definition with a 200%-speed retimed clip (10s timeline = 20s source)
        let cc_ref = ev.add_node(
            "FFAssetRef",
            "",
            "cc-ref",
            Some(pdict(vec![(
                "mediaIdentifier",
                PlistValue::String("asset-1".into()),
            )])),
        );
        let cc_v = ev.add_node(
            "FFAnchoredMediaComponent",
            "",
            "cc-v1",
            Some(pdict(vec![
                ("providerSourceKey", PlistValue::String("v1".into())),
                ("clippedRange", PlistValue::String("{(0/1),(500/25)}".into())),
            ])),
        );
        ev.add_relation(cc_v, "media", &[cc_ref], None);
        let cc_retime_ozml = br#"<ozml version="5.15"><parameter name="Retiming" id="1"><parameter name="Time Map" id="1002"><curve type="1"><keypoint><time>0 600 1 0</time><value>0</value></keypoint><keypoint><time>6000 600 1 0</time><value>20</value></keypoint></curve></parameter></parameter></ozml>"#;
        let cc_retime = ev.add_node(
            "FFRetimingVideoEffect",
            "",
            "cc-retime",
            Some(pdict(vec![(
                "channelData",
                PlistValue::Data(cc_retime_ozml.to_vec()),
            )])),
        );
        let cc_vfx = ev.add_node("FFEffectStack", "", "cc-vfx", None);
        ev.add_relation(cc_vfx, "intrinsicEffects", &[cc_retime], Some(&["cc-retime"]));
        let cc_inner = ev.add_node(
            "FFAnchoredCollection",
            "",
            "cc-inner",
            Some(pdict(vec![
                ("displayName", PlistValue::String("Cam1".into())),
                ("clippedRange", PlistValue::String("{(0/1),(250/25)}".into())),
                ("videoProps", vp_1080()),
            ])),
        );
        ev.add_relation(cc_inner, "containedItems", &[cc_v], Some(&["cc-v1"]));
        ev.add_relation(cc_inner, "videoEffects", &[cc_vfx], None);
        let cc_coll = ev.add_node(
            "FFAnchoredCollection",
            "",
            "cc-coll",
            Some(pdict(vec![
                ("displayName", PlistValue::String("Speed Compound".into())),
                ("isCompoundClip", PlistValue::Bool(true)),
                ("unclippedStart", PlistValue::String("0/1".into())),
                ("videoProps", vp_1080()),
            ])),
        );
        ev.add_relation(cc_coll, "containedItems", &[cc_inner], Some(&["cc-inner"]));
        let cc_seq = ev.add_node(
            "FFAnchoredSequence",
            "",
            "cc-seq-node",
            Some(pdict(vec![
                ("displayName", PlistValue::String("Speed Compound".into())),
                ("mediaIdentifier", PlistValue::String("cc-media-id".into())),
            ])),
        );
        ev.add_relation(cc_seq, "primaryObject", &[cc_coll], None);
        ev.write_to(&ev_dir.join("CurrentVersion.fcpevent"));

        // 2. Project DB: MultiCam Timeline with 2 FFAnchoredAngle cuts (cut 2 retimed via videoEffectsDict
        //    with split audioAngle!) + 1 FFAnchoredClip referencing Speed Compound with FFNoiseReduction
        let mut pr = MockFcpEventDb::new();
        let mc_clip_ref1 = pr.add_node(
            "FFClipRef",
            "",
            "pr-mc-ref1",
            Some(pdict(vec![(
                "mediaIdentifier",
                PlistValue::String("mc-media-id".into()),
            )])),
        );
        let cut1 = pr.add_node(
            "FFAnchoredAngle",
            "",
            "pr-cut1",
            Some(pdict(vec![
                ("displayName", PlistValue::String("Studio Multicam".into())),
                (
                    "clippedRange",
                    PlistValue::String("{(125/25),(100/25)}".into()),
                ),
                ("videoAngle", PlistValue::String("aid-cam1".into())),
                (
                    "audioAngles",
                    PlistValue::Array(vec![PlistValue::String("aid-cam1".into())]),
                ),
            ])),
        );
        pr.add_relation(cut1, "media", &[mc_clip_ref1], None);

        let mc_clip_ref2 = pr.add_node(
            "FFClipRef",
            "",
            "pr-mc-ref2",
            Some(pdict(vec![(
                "mediaIdentifier",
                PlistValue::String("mc-media-id".into()),
            )])),
        );
        // Cut 2: videoAngle = Cam2, audioAngles = [Cam1] (split A/V!), 50% speed in videoEffectsDict
        let cut2_retime_ozml = br#"<ozml version="5.15"><parameter name="Retiming" id="1"><parameter name="Time Map" id="1002"><curve type="1"><keypoint><time>0 600 1 0</time><value>0</value></keypoint><keypoint><time>24000 600 1 0</time><value>20</value></keypoint></curve></parameter></parameter></ozml>"#;
        let cut2_retime = pr.add_node(
            "FFRetimingVideoEffect",
            "",
            "pr-cut2-retime",
            Some(pdict(vec![(
                "channelData",
                PlistValue::Data(cut2_retime_ozml.to_vec()),
            )])),
        );
        let cut2_stack = pr.add_node("FFEffectStack", "", "pr-cut2-stack", None);
        pr.add_relation(
            cut2_stack,
            "intrinsicEffects",
            &[cut2_retime],
            Some(&["pr-cut2-retime"]),
        );
        let cut2_kv = pr.add_node(
            "FFObjectDictKeyValue",
            "",
            "pr-cut2-kv",
            Some(pdict(vec![("key", PlistValue::String("aid-cam2".into()))])),
        );
        pr.add_relation(cut2_kv, "value", &[cut2_stack], None);
        let cut2_dict = pr.add_node("FFObjectDict", "", "pr-cut2-dict", None);
        pr.add_relation(cut2_dict, "value", &[cut2_kv], None);
        let cut2 = pr.add_node(
            "FFAnchoredAngle",
            "",
            "pr-cut2",
            Some(pdict(vec![
                ("displayName", PlistValue::String("Studio Multicam".into())),
                (
                    "clippedRange",
                    PlistValue::String("{(250/25),(200/25)}".into()),
                ),
                ("videoAngle", PlistValue::String("aid-cam2".into())),
                (
                    "audioAngles",
                    PlistValue::Array(vec![PlistValue::String("aid-cam1".into())]),
                ),
            ])),
        );
        pr.add_relation(cut2, "media", &[mc_clip_ref2], None);
        pr.add_relation(cut2, "videoEffectsDict", &[cut2_dict], None);

        // Compound clip instance with FFNoiseReduction
        let cc_clip_ref = pr.add_node(
            "FFClipRef",
            "",
            "pr-cc-ref",
            Some(pdict(vec![(
                "mediaIdentifier",
                PlistValue::String("cc-media-id".into()),
            )])),
        );
        let nr_fx = pr.add_node(
            "FFNoiseReduction",
            "",
            "pr-nr",
            Some(pdict(vec![
                ("displayName", PlistValue::String("Noise Reduction".into())),
                ("effectID", PlistValue::String("HENoiseReduction".into())),
                ("effectType", PlistValue::String("effect.video.filter".into())),
            ])),
        );
        let cc_vfx_stack = pr.add_node("FFEffectStack", "", "pr-cc-vfx", None);
        pr.add_relation(cc_vfx_stack, "effects", &[nr_fx], Some(&["pr-nr"]));
        let cc_inst = pr.add_node(
            "FFAnchoredClip",
            "",
            "pr-cc-inst",
            Some(pdict(vec![
                ("displayName", PlistValue::String("Speed Compound".into())),
                ("clippedRange", PlistValue::String("{(0/1),(250/25)}".into())),
            ])),
        );
        pr.add_relation(cc_inst, "media", &[cc_clip_ref], None);
        pr.add_relation(cc_inst, "videoEffects", &[cc_vfx_stack], None);

        let root_coll = pr.add_node(
            "FFAnchoredCollection",
            "",
            "pr-root",
            Some(pdict(vec![
                ("displayName", PlistValue::String("MultiCam Timeline".into())),
                ("isProject", PlistValue::Bool(true)),
                ("isCompoundClip", PlistValue::Bool(true)),
                ("unclippedStart", PlistValue::String("0/1".into())),
                ("videoProps", vp_1080()),
            ])),
        );
        pr.add_relation(
            root_coll,
            "containedItems",
            &[cut1, cut2, cc_inst],
            Some(&["pr-cut1", "pr-cut2", "pr-cc-inst"]),
        );
        let root_seq = pr.add_node(
            "FFAnchoredSequence",
            "",
            "pr-seq",
            Some(pdict(vec![(
                "displayName",
                PlistValue::String("MultiCam Timeline".into()),
            )])),
        );
        pr.add_relation(root_seq, "primaryObject", &[root_coll], None);
        pr.write_to(&proj_dir.join("CurrentVersion.fcpevent"));

        // 3. Parse and verify!
        let project = read_fcpbundle_file(&bundle).expect("read FCP 11 multicam bundle");
        // Must have exactly 3 sequences (Timeline + Multicam + Compound) — NO bogus angle-spine compounds!
        assert_eq!(project.sequences.len(), 3);
        let main = project
            .sequences
            .iter()
            .find(|s| s.kind == SequenceKind::Timeline)
            .expect("timeline");
        let mc = project
            .sequences
            .iter()
            .find(|s| s.kind == SequenceKind::MulticamClip)
            .expect("multicam");
        let cc = project
            .sequences
            .iter()
            .find(|s| s.kind == SequenceKind::CompoundClip)
            .expect("compound");

        // Multicam angles sorted by anchoredLane (1 then 2), Angle 1 starts after 100f gap
        assert_eq!(mc.video_tracks.len(), 2);
        assert_eq!(mc.video_tracks[0].name, "Cam1_Angle");
        assert_eq!(mc.video_tracks[0].clips[0].start_frame, 100);
        assert_eq!(mc.video_tracks[1].name, "Cam2_Angle");
        assert_eq!(mc.video_tracks[1].clips[0].start_frame, 0);
        assert_eq!(mc.audio_tracks[0].name, "Cam1_Angle");
        assert_eq!(mc.audio_tracks[1].name, "Cam2_Angle");

        // Compound retimed audio duration matches video (250f, NOT 125f double-retimed!)
        assert_eq!(cc.video_tracks[0].clips[0].duration_frames(), 250);
        assert_eq!(cc.audio_tracks[0].clips[0].duration_frames(), 250);
        assert!((cc.video_tracks[0].clips[0].speed_percent - 200.0).abs() < 0.5);

        // Timeline cuts: 2 FFAnchoredAngle + 1 FFAnchoredClip
        assert_eq!(main.video_tracks[0].clips.len(), 3);
        let v0 = &main.video_tracks[0].clips[0];
        let v1 = &main.video_tracks[0].clips[1];
        let v2 = &main.video_tracks[0].clips[2];
        assert_eq!(v0.source_kind, ClipSourceKind::MulticamClip);
        assert_eq!(v0.active_angle.as_deref(), Some("Cam1_Angle"));
        assert_eq!(v1.source_kind, ClipSourceKind::MulticamClip);
        assert_eq!(v1.active_angle.as_deref(), Some("Cam2_Angle"));
        assert!((v1.speed_percent - 50.0).abs() < 0.5);
        // Split audio angle on cut 2!
        assert_eq!(
            main.audio_tracks[0].clips[1].active_angle.as_deref(),
            Some("Cam1_Angle")
        );
        // Compound clip instance with FFNoiseReduction!
        assert_eq!(v2.source_kind, ClipSourceKind::CompoundClip);
        assert_eq!(v2.media_id, cc.id);
        assert!(v2
            .effects
            .iter()
            .any(|fx| fx.match_name == "fcp.Noise Reduction:HENoiseReduction"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn reads_fcpbundle_proxy_media_rep_with_distinct_md5_seed() {
        let dir = std::env::temp_dir().join("aagedal_nle_fcpbundle_proxy_rep_test");
        let _ = fs::remove_dir_all(&dir);
        let bundle = dir.join("ProxyLib.fcpbundle");
        let event_dir = bundle.join("2026-11-27");
        fs::create_dir_all(&event_dir).unwrap();

        let mut ev = MockFcpEventDb::new();
        let orig_rep_pk = ev.add_node(
            "FFMediaRep",
            "",
            "orig-rep-1",
            Some(pdict(vec![
                ("md5Seed", PlistValue::String("ORIG_MD5_1".into())),
                ("repType", PlistValue::String("originalMediaRep".into())),
                (
                    "projectRelativePath",
                    PlistValue::String("Original Media/C2PA_20251212_TRA_MOV_0224.mp4".into()),
                ),
            ])),
        );
        // Real FCP 11.x proxyMediaRep carries the proxy file's OWN md5Seed, linked via FFAsset -> NSSet("proxyMediaRep") -> FFMediaRep
        let proxy_rep_pk = ev.add_node(
            "FFMediaRep",
            "",
            "proxy-rep-1",
            Some(pdict(vec![
                ("md5Seed", PlistValue::String("PROXY_MD5_DIFFERENT".into())),
                ("repType", PlistValue::String("proxyMediaRep".into())),
                (
                    "projectRelativePath",
                    PlistValue::String(
                        "Transcoded Media/Proxy Media/C2PA_20251212_TRA_MOV_0224.mov".into(),
                    ),
                ),
            ])),
        );
        let orig_set_pk = ev.add_node("NSSet", "originalMediaRep", "set-orig", None);
        let proxy_set_pk = ev.add_node("NSSet", "proxyMediaRep", "set-proxy", None);
        let asset_pk = ev.add_node(
            "FFAsset",
            "",
            "asset-guid-1",
            Some(pdict(vec![
                ("mediaIdentifier", PlistValue::String("ORIG_MD5_1".into())),
                (
                    "displayName",
                    PlistValue::String("C2PA_20251212_TRA_MOV_0224".into()),
                ),
                ("mediaRange", PlistValue::String("{(0/50000),(240000/50000)}".into())),
                ("hasAudio", PlistValue::Bool(true)),
                ("audioChannelCount", PlistValue::Int(2)),
                ("audioSampleRate", PlistValue::Float(48000.0)),
                (
                    "videoFormatName",
                    PlistValue::String("FFVideoFormat3840x2160p50".into()),
                ),
            ])),
        );
        ev.add_edge(asset_pk, orig_set_pk);
        ev.add_edge(orig_set_pk, orig_rep_pk);
        ev.add_edge(asset_pk, proxy_set_pk);
        ev.add_edge(proxy_set_pk, proxy_rep_pk);
        ev.write_to(&event_dir.join("CurrentVersion.fcpevent"));

        let project = read_fcpbundle_file(&bundle).expect("read fcpbundle with proxyMediaRep");
        assert_eq!(project.media_assets.len(), 1);
        let a = &project.media_assets[0];
        assert!(
            a.path
                .replace('\\', "/")
                .ends_with("2026-11-27/Original Media/C2PA_20251212_TRA_MOV_0224.mp4"),
            "unexpected original path: {}",
            a.path
        );
        assert!(
            a.proxy_path.as_deref().is_some_and(|p| {
                p.replace('\\', "/").ends_with(
                    "2026-11-27/Transcoded Media/Proxy Media/C2PA_20251212_TRA_MOV_0224.mov",
                )
            }),
            "expected proxy_path to resolve via proxyMediaRep graph edge, got {:?}",
            a.proxy_path
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn fcpbundle_clamps_pathological_audio_channel_counts() {
        let dir = std::env::temp_dir().join(format!(
            "nle_fcpbundle_audio_clamp_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        let bundle = dir.join("Clamp.fcpbundle");
        let event_dir = bundle.join("Event1");
        fs::create_dir_all(&event_dir).unwrap();

        let mut ev = MockFcpEventDb::new();
        ev.add_node(
            "FFAsset",
            "",
            "asset-huge-ch",
            Some(pdict(vec![
                ("mediaIdentifier", PlistValue::String("HUGE_CH".into())),
                ("displayName", PlistValue::String("HugeAudio".into())),
                ("mediaRange", PlistValue::String("{(0/25),(100/25)}".into())),
                ("hasAudio", PlistValue::Bool(true)),
                ("audioSourceCount", PlistValue::Int(1_i64 << 32)),
                ("audioChannelCount", PlistValue::Int(i64::MAX)),
                ("audioSampleRate", PlistValue::Float(48000.0)),
                ("videoFormatName", PlistValue::String("FFVideoFormat1080p25".into())),
            ])),
        );
        ev.write_to(&event_dir.join("CurrentVersion.fcpevent"));

        let project = read_fcpbundle_file(&bundle).expect("read fcpbundle with huge channel counts");
        assert_eq!(project.media_assets.len(), 1);
        let a = &project.media_assets[0];
        assert!(a.audio_channels <= 64, "audio_channels must be clamped <= 64, got {}", a.audio_channels);
        assert!(
            a.audio_stream_channels.len() <= 64,
            "audio_stream_channels len must be clamped <= 64, got {}",
            a.audio_stream_channels.len()
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn parse_ozml_solid_color_reads_rgb_channels_and_vector_fallback() {
        let ozml_rgb = br#"<?xml version="1.0" encoding="UTF-8"?>
<ozml version="5.15">
  <parameter name="Color" id="1">
    <parameter name="Red" id="1"><curve type="1" default="0" value="1"/></parameter>
    <parameter name="Green" id="2"><curve type="1" default="0" value="0.5"/></parameter>
    <parameter name="Blue" id="3"><curve type="1" default="0" value="0.25"/></parameter>
    <parameter name="Alpha" id="4"><curve type="1" default="1" value="0.75"/></parameter>
  </parameter>
</ozml>"#;
        let sc = parse_ozml_solid_color(ozml_rgb).expect("parse RGB OZML solid color");
        assert_eq!(sc.color_rgb, [255, 128, 64]);
        assert!((sc.alpha - 0.75).abs() < 1e-6);

        let ozml_vec = br#"<?xml version="1.0" encoding="UTF-8"?>
<ozml version="5.15">
  <parameter name="Color" id="1"><curve type="1" value="0 1 0.5 0.5"/></parameter>
</ozml>"#;
        let sc2 = parse_ozml_solid_color(ozml_vec).expect("parse vector OZML solid color");
        assert_eq!(sc2.color_rgb, [0, 255, 128]);
        assert!((sc2.alpha - 0.5).abs() < 1e-6);
    }

    #[test]
    fn fcpbundle_enforces_sandbox_and_normalizes_4k_fit_scale_and_speed_kf_offset() {
        let dir = std::env::temp_dir().join(format!(
            "nle_fcpbundle_sandbox_fit_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        let allowed = dir.join("allowed");
        let outside = dir.join("outside");
        fs::create_dir_all(&allowed).unwrap();
        fs::create_dir_all(&outside).unwrap();

        let outside_bundle = outside.join("Secret.fcpbundle");
        let outside_ev = outside_bundle.join("Event1");
        fs::create_dir_all(&outside_ev).unwrap();
        MockFcpEventDb::new().write_to(&outside_ev.join("CurrentVersion.fcpevent"));

        // 1. Sandbox allowlist blocks reading .fcpbundle outside allowed roots
        let err = nle_core::with_local_media_probe_roots(vec![allowed.clone()], || {
            read_fcpbundle_file(&outside_bundle)
        });
        assert!(err.is_err(), "sandbox must block .fcpbundle outside allowed roots");

        // 2. Spatial conform scales 4K clip into 1080p at 50% and speed_keyframes subtract asset start TC
        let mut m = MotionTransform::default();
        apply_bundle_spatial_conform(&mut m, BundleSpatialConform::Fit, 3840, 2160, 1920, 1080);
        assert!((m.scale - 50.0).abs() < 1e-4);

        let kfs = vec![SpeedKeyframe {
            timeline_sec: 0.0,
            source_sec: 3605.0,
            ease_in_sec: 0.0,
            ease_out_sec: 0.0,
        }];
        let rel = offset_bundle_speed_keyframes(&kfs, FcpTime::new(3600, 1));
        assert!((rel[0].source_sec - 5.0).abs() < 1e-4);

        let _ = fs::remove_dir_all(&dir);
    }
}

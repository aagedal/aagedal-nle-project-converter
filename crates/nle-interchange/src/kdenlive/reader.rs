use super::color_masks::{
    curves_mut, parse_alphaspot_mask, parse_avfilter_curve_points, parse_frei0r_bezier_curve,
    parse_rotoscoping_mask, rgb_deltas_to_color_wheel, strip_mlt_keyframe_modifier,
};
use nle_core::{
    AlphaMode, BlendMode, Clip, ClipSourceKind, ColorConfig, DataLevels, EffectCategory,
    EffectInstance, EffectParameter, LumetriData, Marker, MarkerScope, MaskLayer, MediaAsset,
    MediaKind, NleError, NleFormat, NleResult, PointKeyframe, Project, ProjectBin, ProjectReader,
    Rational, RetimeInterpolation, ScalarKeyframe, Sequence, SequenceKind, SolidColorData,
    SpeedKeyframe,
    SubtitleCue, SubtitleTrack, TextAlignment, TextStyle, TitleData, TitleKind, Track, TrackKind,
    Transition, frames_to_timecode, slice_speed_curve, timecode_to_frames,
};
use roxmltree::{Document, Node};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

pub struct KdenliveReader;

impl ProjectReader for KdenliveReader {
    fn format(&self) -> NleFormat {
        NleFormat::Kdenlive
    }

    fn read_file(&self, path: &Path) -> NleResult<Project> {
        read_kdenlive_file(path)
    }
}

/// Read a Kdenlive (`.kdenlive` MLT XML) project file from disk into the canonical `Project` IR.
/// Also resolves companion `.ass` / `.srt` subtitle sidecar files when referenced.
pub fn read_kdenlive_file(path: &Path) -> NleResult<Project> {
    let xml = crate::read_file_string_bounded(path, ".kdenlive file")?;
    let default_name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("Kdenlive Project");
    let mut project = parse_kdenlive_str_with_base(&xml, default_name, Some(path))?;
    project.source_path = Some(path.to_string_lossy().into_owned());
    Ok(project)
}

/// Parse a Kdenlive MLT XML document string into the canonical `Project` IR.
pub fn parse_kdenlive_str(xml: &str, default_name: &str) -> NleResult<Project> {
    parse_kdenlive_str_with_base(xml, default_name, None)
}

pub(crate) fn parse_kdenlive_str_with_base(
    xml: &str,
    default_name: &str,
    project_file_path: Option<&Path>,
) -> NleResult<Project> {
    let cleaned = nle_core::strip_safe_xml_doctype(xml)?;
    let doc = Document::parse_with_options(&cleaned, crate::SAFE_XML_OPTIONS)
        .map_err(|e| NleError::Xml(format!("Invalid Kdenlive MLT XML document: {e}")))?;

    let root = doc.root_element();
    if root.tag_name().name() != "mlt" {
        return Err(NleError::InvalidFormat(format!(
            "Expected root <mlt> element for Kdenlive project, found <{}>",
            root.tag_name().name()
        )));
    }

    let mlt_root_dir = root
        .attribute("root")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    let mlt_version = root.attribute("version").unwrap_or("").to_string();

    // ── 1. Parse <profile> ───────────────────────────────────────────────────
    let profile = parse_profile(root);

    // ── 2. Index top-level <producer>, <chain>, <playlist>, <tractor> ────────
    let mut producers: HashMap<String, ProducerInfo> = HashMap::new();
    let mut playlists: HashMap<String, Node<'_, '_>> = HashMap::new();
    let mut tractors: HashMap<String, Node<'_, '_>> = HashMap::new();
    let mut tractor_order: Vec<String> = Vec::new();

    for child in root.children().filter(|n| n.is_element()) {
        match child.tag_name().name() {
            "producer" | "chain" => {
                if let Some(id) = child.attribute("id") {
                    let info = parse_producer_node(
                        child,
                        profile.frame_rate,
                        mlt_root_dir.as_deref(),
                        project_file_path.and_then(Path::parent),
                    );
                    producers.insert(id.to_string(), info);
                }
            }
            "playlist" => {
                if let Some(id) = child.attribute("id") {
                    playlists.insert(id.to_string(), child);
                }
            }
            "tractor" => {
                if let Some(id) = child.attribute("id") {
                    tractors.insert(id.to_string(), child);
                    tractor_order.push(id.to_string());
                }
            }
            _ => {}
        }
    }

    // ── 3. Parse main_bin properties, folders, guide categories, bin entries ─
    let main_bin = playlists.get("main_bin").copied().or_else(|| {
        root.attribute("producer")
            .and_then(|p| playlists.get(p).copied())
    });

    let mut project_metadata: BTreeMap<String, String> = BTreeMap::new();
    if !mlt_version.is_empty() {
        project_metadata.insert("mlt_version".into(), mlt_version);
    }
    if !profile.description.is_empty() {
        project_metadata.insert("kdenlive_profile".into(), profile.description.clone());
    }

    let mut guide_colors: HashMap<i64, String> = default_guide_colors();
    let mut bins_map: BTreeMap<String, ProjectBin> = BTreeMap::new();
    let mut sequence_folder_id: Option<String> = None;
    let mut active_timeline_uuid: Option<String> = None;
    let mut open_sequence_uuids: Vec<String> = Vec::new();
    let mut main_bin_entry_ids: Vec<String> = Vec::new();
    let mut doc_guides_json: Option<String> = None;
    let mut doc_audio_channels: u32 = 2;

    if let Some(bin_node) = main_bin {
        for prop in bin_node
            .children()
            .filter(|n| n.is_element() && n.has_tag_name("property"))
        {
            let Some(name) = prop.attribute("name") else {
                continue;
            };
            let val = prop.text().unwrap_or("").trim();
            if name == "kdenlive:docproperties.kdenliveversion" && !val.is_empty() {
                project_metadata.insert("kdenlive_version".into(), val.to_string());
            } else if name == "kdenlive:docproperties.version" && !val.is_empty() {
                project_metadata.insert("kdenlive_doc_version".into(), val.to_string());
            } else if name == "kdenlive:docproperties.patchversion" && !val.is_empty() {
                project_metadata.insert("kdenlive_doc_patchversion".into(), val.to_string());
            } else if name == "kdenlive:docproperties.audioChannels" {
                if let Ok(ch) = val.parse::<u32>()
                    && ch > 0
                {
                    doc_audio_channels = ch;
                }
            } else if name == "kdenlive:sequenceFolder" && !val.is_empty() {
                sequence_folder_id = Some(val.to_string());
            } else if name == "kdenlive:docproperties.activetimeline" && !val.is_empty() {
                active_timeline_uuid = Some(val.to_string());
            } else if name == "kdenlive:docproperties.opensequences" && !val.is_empty() {
                open_sequence_uuids = val
                    .split(';')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect();
            } else if name == "kdenlive:docproperties.guides" && !val.is_empty() {
                doc_guides_json = Some(val.to_string());
            } else if name == "kdenlive:docproperties.guidesCategories" && !val.is_empty() {
                parse_guide_categories(val, &mut guide_colors);
            } else if let Some(rest) = name.strip_prefix("kdenlive:folder.")
                && let Some((parent_raw, folder_id)) = rest.split_once('.')
            {
                let parent_id = if parent_raw == "-1" || parent_raw.is_empty() {
                    None
                } else {
                    Some(parent_raw.to_string())
                };
                bins_map.insert(
                    folder_id.to_string(),
                    ProjectBin {
                        id: folder_id.to_string(),
                        name: if val.is_empty() {
                            format!("Folder {folder_id}")
                        } else {
                            val.to_string()
                        },
                        parent_id,
                        media_paths: Vec::new(),
                        sequence_ids: Vec::new(),
                        label_name: None,
                        label_preset_index: None,
                        metadata: BTreeMap::new(),
                        custom_metadata: BTreeMap::new(),
                    },
                );
            }
        }

        for entry in bin_node
            .children()
            .filter(|n| n.is_element() && n.has_tag_name("entry"))
        {
            if let Some(pid) = entry.attribute("producer") {
                main_bin_entry_ids.push(pid.to_string());
            }
        }
    }

    // ── 4. Identify Sequence Tractors (modern multi-seq & legacy single-seq) ─
    let seq_tractor_ids = identify_sequence_tractors(
        &tractors,
        &tractor_order,
        &producers,
        &main_bin_entry_ids,
        active_timeline_uuid.as_deref(),
    );
    let seq_tractor_id_set: HashSet<String> = seq_tractor_ids.iter().cloned().collect();

    // Map tractor id -> canonical sequence id (kdenlive:uuid or tractor id)
    let mut seq_id_by_tractor: HashMap<String, String> = HashMap::new();
    let mut seq_name_by_tractor: HashMap<String, String> = HashMap::new();
    for (idx, tid) in seq_tractor_ids.iter().enumerate() {
        let tnode = tractors[tid];
        let sid = get_prop(tnode, "kdenlive:uuid")
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| tid.clone());
        let sname = get_prop(tnode, "kdenlive:clipname")
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                if seq_tractor_ids.len() == 1 {
                    default_name.to_string()
                } else {
                    format!("Sequence {}", idx + 1)
                }
            });
        seq_id_by_tractor.insert(tid.clone(), sid);
        seq_name_by_tractor.insert(tid.clone(), sname);
    }

    // ── 5. Build deduplicated MediaAssets from main_bin first, then timeline ─
    let mut media_assets: Vec<MediaAsset> = Vec::new();
    let mut asset_id_by_kdenlive_id: HashMap<String, String> = HashMap::new();
    let mut asset_id_by_path: HashMap<String, String> = HashMap::new();
    let mut bin_markers_by_kdenlive_id: HashMap<String, Vec<Marker>> = HashMap::new();
    let mut bin_tags_by_kdenlive_id: HashMap<String, String> = HashMap::new();
    let mut bin_folder_by_kdenlive_id: HashMap<String, String> = HashMap::new();

    for pid in &main_bin_entry_ids {
        let Some(pinfo) = producers.get(pid) else {
            continue;
        };
        if !pinfo.bin_markers_raw.is_empty()
            && let Some(kid) = &pinfo.kdenlive_id
        {
            let parsed_markers =
                parse_markers_json(&pinfo.bin_markers_raw, &guide_colors, MarkerScope::Clip);
            bin_markers_by_kdenlive_id
                .entry(kid.clone())
                .or_default()
                .extend(parsed_markers);
        }
        if let (Some(kid), Some(tag_color)) = (&pinfo.kdenlive_id, &pinfo.tag_color) {
            bin_tags_by_kdenlive_id.insert(kid.clone(), tag_color.clone());
        }
        if let (Some(kid), Some(fid)) = (&pinfo.kdenlive_id, &pinfo.folder_id)
            && fid != "-1"
        {
            bin_folder_by_kdenlive_id.insert(kid.clone(), fid.clone());
        }
        if !pinfo.is_real_media() {
            continue;
        }
        let asset_id = register_media_asset(
            pinfo,
            profile.frame_rate,
            &mut media_assets,
            &mut asset_id_by_kdenlive_id,
            &mut asset_id_by_path,
        );
        let _ = asset_id;
        if let Some(fid) = &pinfo.folder_id
            && let Some(bin) = bins_map.get_mut(fid)
            && !pinfo.resolved_path.is_empty()
            && !bin.media_paths.contains(&pinfo.resolved_path)
        {
            bin.media_paths.push(pinfo.resolved_path.clone());
        }
    }

    // Also harvest clip markers and tag colors from any non-main_bin producer that has them
    for pinfo in producers.values() {
        if !pinfo.bin_markers_raw.is_empty()
            && let Some(kid) = &pinfo.kdenlive_id
            && !bin_markers_by_kdenlive_id.contains_key(kid)
        {
            let parsed_markers =
                parse_markers_json(&pinfo.bin_markers_raw, &guide_colors, MarkerScope::Clip);
            if !parsed_markers.is_empty() {
                bin_markers_by_kdenlive_id.insert(kid.clone(), parsed_markers);
            }
        }
        if let (Some(kid), Some(tag_color)) = (&pinfo.kdenlive_id, &pinfo.tag_color)
            && !bin_tags_by_kdenlive_id.contains_key(kid)
        {
            bin_tags_by_kdenlive_id.insert(kid.clone(), tag_color.clone());
        }
    }

    // ── 6. Parse each Sequence Tractor ───────────────────────────────────────
    let mut sequences: Vec<Sequence> = Vec::new();
    let mut next_clip_uid = 1usize;

    for tid in &seq_tractor_ids {
        let tnode = tractors[tid];
        let seq_id = seq_id_by_tractor[tid].clone();
        let seq_name = seq_name_by_tractor[tid].clone();

        if let Some(fid) = get_prop(tnode, "kdenlive:folderid")
            && let Some(bin) = bins_map.get_mut(&fid)
            && !bin.sequence_ids.contains(&seq_id)
        {
            bin.sequence_ids.push(seq_id.clone());
        }

        let seq = parse_sequence_tractor(
            tnode,
            &seq_id,
            &seq_name,
            &profile,
            doc_audio_channels,
            &producers,
            &playlists,
            &tractors,
            &seq_tractor_id_set,
            &seq_id_by_tractor,
            &seq_name_by_tractor,
            &guide_colors,
            doc_guides_json.as_deref(),
            &bin_markers_by_kdenlive_id,
            &bin_tags_by_kdenlive_id,
            &mut media_assets,
            &mut asset_id_by_kdenlive_id,
            &mut asset_id_by_path,
            mlt_root_dir.as_deref(),
            project_file_path,
            &mut next_clip_uid,
        );
        sequences.push(seq);
    }

    // Drop the default auto-generated empty "Sequences" bin if it contains no media and no user sub-bins
    let bins: Vec<ProjectBin> = bins_map
        .into_values()
        .filter(|b| {
            let is_auto_seq_folder = sequence_folder_id.as_deref() == Some(b.id.as_str());
            !(is_auto_seq_folder && b.media_paths.is_empty() && sequences.len() <= 1)
        })
        .collect();

    let color_config = ColorConfig {
        working_space: profile.color_space.clone(),
        output_space: profile.color_space.clone(),
    };

    let mut project = Project {
        name: default_name.to_string(),
        source_format: NleFormat::Kdenlive,
        source_path: None,
        color_config,
        scale_to_frame_size: true,
        bins,
        media_assets,
        sequences,
        metadata: project_metadata,
        custom_metadata_schema: BTreeMap::new(),
        custom_metadata_types: BTreeMap::new(),
    };
    if !open_sequence_uuids.is_empty() {
        project.set_open_sequence_ids(&open_sequence_uuids);
    }
    if let Some(active) = active_timeline_uuid.as_deref() {
        project.set_active_sequence_id(Some(active));
    }
    Ok(project)
}

// ── Profile & Time Parsing ───────────────────────────────────────────────────

#[derive(Debug, Clone)]
struct MltProfile {
    width: u32,
    height: u32,
    frame_rate: Rational,
    interlaced: bool,
    pixel_aspect_ratio: Option<f64>,
    color_space: Option<String>,
    description: String,
}

fn parse_profile(root: Node<'_, '_>) -> MltProfile {
    let mut profile = MltProfile {
        width: 1920,
        height: 1080,
        frame_rate: Rational::FPS_25,
        interlaced: false,
        pixel_aspect_ratio: None,
        color_space: None,
        description: String::new(),
    };

    if let Some(pnode) = root
        .children()
        .find(|n| n.is_element() && n.has_tag_name("profile"))
    {
        if let Some(w) = pnode.attribute("width").and_then(|s| s.parse::<u32>().ok())
            && w > 0
        {
            profile.width = w;
        }
        if let Some(h) = pnode
            .attribute("height")
            .and_then(|s| s.parse::<u32>().ok())
            && h > 0
        {
            profile.height = h;
        }
        if let (Some(num), Some(den)) = (
            pnode
                .attribute("frame_rate_num")
                .and_then(|s| s.parse::<i64>().ok()),
            pnode
                .attribute("frame_rate_den")
                .and_then(|s| s.parse::<i64>().ok()),
        ) && num > 0
            && den > 0
        {
            profile.frame_rate = Rational::new(num, den);
        }
        if let (Some(sn), Some(sd)) = (
            pnode
                .attribute("sample_aspect_num")
                .and_then(|s| s.parse::<f64>().ok()),
            pnode
                .attribute("sample_aspect_den")
                .and_then(|s| s.parse::<f64>().ok()),
        ) && sn > 0.0
            && sd > 0.0
        {
            let par = sn / sd;
            if (par - 1.0).abs() > 1e-4 {
                profile.pixel_aspect_ratio = Some(par);
            }
        }
        if let Some(cs) = pnode.attribute("colorspace") {
            profile.color_space = map_mlt_colorspace(cs);
        }
        if let Some(prog) = pnode.attribute("progressive")
            && prog.trim() == "0"
        {
            profile.interlaced = true;
        }
        if let Some(desc) = pnode.attribute("description") {
            profile.description = desc.to_string();
        }
    }

    profile
}

fn map_mlt_colorspace(raw: &str) -> Option<String> {
    match raw.trim() {
        "709" => Some("Rec. 709".to_string()),
        "601" => Some("Rec. 601".to_string()),
        "2020" => Some("Rec. 2020".to_string()),
        "" => None,
        other => Some(other.to_string()),
    }
}

fn parse_f64_locale(s: &str) -> Option<f64> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(v) = trimmed.parse::<f64>() {
        return v.is_finite().then_some(v);
    }
    let normalized = trimmed.replace(',', ".");
    normalized.parse::<f64>().ok().filter(|v| v.is_finite())
}

/// Parse an MLT time specification (`HH:MM:SS.mmm`, `HH:MM:SS,mmm`, `HH:MM:SS:FF`, integer frames,
/// or decimal seconds) into seconds.
pub(crate) fn parse_mlt_time_to_secs(raw: &str, fps: Rational) -> Option<f64> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    let fps_f = fps.as_f64().max(1.0);

    // Pure integer -> frame count in MLT
    if let Ok(frames) = s.parse::<i64>() {
        return Some(frames as f64 / fps_f);
    }

    // 4-part SMPTE timecode (HH:MM:SS:FF or HH;MM;SS;FF)
    let colon_count = s.chars().filter(|&c| c == ':' || c == ';').count();
    if colon_count == 3 {
        let f = timecode_to_frames(s, fps)?;
        return Some(f as f64 / fps_f);
    }

    // 3-part clock time HH:MM:SS.mmm (or HH:MM:SS,mmm)
    if colon_count == 2 {
        let mut parts = s.split(':');
        let h = parts.next()?.trim().parse::<f64>().ok().filter(|v| v.is_finite())?;
        let m = parts.next()?.trim().parse::<f64>().ok().filter(|v| v.is_finite())?;
        let sec = parse_f64_locale(parts.next()?)?;
        let total = h * 3600.0 + m * 60.0 + sec;
        return total.is_finite().then_some(total);
    }

    // 2-part clock time MM:SS.mmm
    if colon_count == 1 {
        let mut parts = s.split(':');
        let m = parts.next()?.trim().parse::<f64>().ok().filter(|v| v.is_finite())?;
        let sec = parse_f64_locale(parts.next()?)?;
        let total = m * 60.0 + sec;
        return total.is_finite().then_some(total);
    }

    // Plain float -> seconds
    parse_f64_locale(s)
}

/// Parse an MLT time specification into an integer frame index at `fps`.
pub(crate) fn parse_mlt_time_to_frames(raw: &str, fps: Rational) -> Option<i64> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if let Ok(frames) = s.parse::<i64>() {
        return Some(frames);
    }
    let colon_count = s.chars().filter(|&c| c == ':' || c == ';').count();
    if colon_count == 3 {
        return timecode_to_frames(s, fps);
    }
    let secs = parse_mlt_time_to_secs(s, fps)?;
    Some((secs * fps.as_f64()).round() as i64)
}

// ── Producer / Chain Metadata Parsing ────────────────────────────────────────

#[derive(Debug, Clone)]
struct TimeremapLink {
    time_map_raw: String,
    pitch: Option<bool>,
    image_mode: RetimeInterpolation,
}

#[derive(Debug, Clone)]
struct ProducerInfo {
    id: String,
    mlt_service: String,
    resolved_path: String,
    /// Optional linked proxy media path (`kdenlive:proxy` when not `"-"`).
    proxy_path: Option<String>,
    kdenlive_id: Option<String>,
    clip_name: Option<String>,
    folder_id: Option<String>,
    is_black_track: bool,
    /// Native Kdenlive disabled-clip flags (`meltBuilder.cpp:755-763`).
    set_test_image: bool,
    set_test_audio: bool,
    video_index: Option<i32>,
    audio_index: Option<i32>,
    length_frames: i64,
    out_frames: Option<i64>,
    width: u32,
    height: u32,
    frame_rate: Rational,
    pixel_aspect_ratio: Option<f64>,
    rotation_deg: Option<u16>,
    source_tc_frame: i64,
    source_tc_string: String,
    has_video_stream: bool,
    has_audio_stream: bool,
    total_audio_channels: u32,
    audio_stream_channels: Vec<u32>,
    audio_sample_rate: u32,
    video_codec: Option<String>,
    audio_codec: Option<String>,
    color_space: Option<String>,
    data_levels: DataLevels,
    /// Selected 1-based audio channel (derived from `astream` / `audio_index` / `kdenlive:audio_index`).
    selected_audio_channel: u32,
    /// Channel count of the specifically selected audio stream (e.g. 1 for mono stream, 2 for stereo).
    selected_stream_channels: u32,
    /// `timewarp` speed multiplier (e.g. 1.27768, -1.0, 0.5).
    warp_speed: Option<f64>,
    warp_pitch: Option<bool>,
    /// `<link>` `timeremap` speed ramp data if attached to this `<chain>`.
    timeremap: Option<TimeremapLink>,
    /// Parsed `kdenlivetitle` payload when `mlt_service == "kdenlivetitle"`.
    title_data: Option<TitleData>,
    /// Parsed color payload when `mlt_service == "color"` (and not `black_track`).
    solid_color: Option<SolidColorData>,
    /// Raw JSON string of bin-level clip markers (`kdenlive:markers`), parsed with project guide colors.
    bin_markers_raw: String,
    /// Optional clip label color name mapped from `kdenlive:tags`.
    tag_color: Option<String>,
    /// Standard clip metadata (`kdenlive:description`, `meta.attr.*`).
    metadata: BTreeMap<String, String>,
    /// Clip-level non-internal filters attached directly to the producer/chain.
    filters: Vec<RawMltFilter>,
}

impl ProducerInfo {
    fn is_title(&self) -> bool {
        self.mlt_service.eq_ignore_ascii_case("kdenlivetitle")
            || self.mlt_service.eq_ignore_ascii_case("qtext")
    }

    fn is_color_clip(&self) -> bool {
        self.mlt_service.eq_ignore_ascii_case("color")
            || self.mlt_service.eq_ignore_ascii_case("colour")
    }

    fn is_real_media(&self) -> bool {
        if self.is_black_track || self.is_title() || self.is_color_clip() {
            return false;
        }
        if self.resolved_path.is_empty() {
            return false;
        }
        // Skip internal placeholder strings like "black", "0x000000ff", "<tractor>"
        if self.resolved_path.eq_ignore_ascii_case("black")
            || self.resolved_path.starts_with("0x")
            || self.resolved_path.starts_with('#')
        {
            return false;
        }
        true
    }

    fn media_kind(&self) -> MediaKind {
        let lower_svc = self.mlt_service.to_ascii_lowercase();
        if lower_svc == "qimage" || lower_svc == "pixbuf" || lower_svc == "kdenlive:image" {
            return MediaKind::Image;
        }
        if self.has_video_stream {
            return MediaKind::Video;
        }
        if self.has_audio_stream {
            return MediaKind::Audio;
        }
        infer_media_kind_from_path(&self.resolved_path)
    }

    fn display_name(&self) -> String {
        if let Some(name) = &self.clip_name
            && !name.is_empty()
        {
            return name.clone();
        }
        if self.is_title() {
            if let Some(td) = &self.title_data
                && let Some(line) = td.text.lines().next().map(str::trim).filter(|s| !s.is_empty())
            {
                return line.to_string();
            }
            return "Title Clip".to_string();
        }
        if self.is_color_clip() {
            return "Color Clip".to_string();
        }
        if !self.resolved_path.is_empty()
            && let Some(fname) = Path::new(&self.resolved_path)
                .file_name()
                .and_then(|s| s.to_str())
            && !fname.is_empty()
        {
            return fname.to_string();
        }
        self.id.clone()
    }
}

#[derive(Debug, Clone)]
struct RawMltFilter {
    id: String,
    mlt_service: String,
    kdenlive_id: String,
    in_raw: Option<String>,
    out_raw: Option<String>,
    disabled: bool,
    internal_added: bool,
    props: BTreeMap<String, String>,
}

fn parse_producer_node(
    node: Node<'_, '_>,
    profile_fps: Rational,
    mlt_root_dir: Option<&Path>,
    project_dir: Option<&Path>,
) -> ProducerInfo {
    let id = node.attribute("id").unwrap_or("").to_string();
    let props = collect_props(node);

    let mlt_service = props.get("mlt_service").cloned().unwrap_or_default();
    let resource_raw = props.get("resource").cloned().unwrap_or_default();
    let is_black_track = props
        .get("kdenlive:playlistid")
        .is_some_and(|v| v == "black_track")
        || (mlt_service == "color" && resource_raw == "black");

    // Timewarp speed & underlying resource
    let mut warp_speed: Option<f64> = None;
    let mut warp_pitch: Option<bool> = None;
    let effective_resource = if mlt_service.eq_ignore_ascii_case("timewarp") {
        // Prefer full-precision prefix from `resource` ("1.27767695099819:/path/...") over rounded `warp_speed`
        let mut from_res_path: Option<String> = None;
        if let Some((spd_str, path_part)) = split_timewarp_resource(&resource_raw) {
            if let Some(s) = parse_f64_locale(spd_str) {
                warp_speed = Some(s);
            }
            from_res_path = Some(path_part.to_string());
        }
        if warp_speed.is_none()
            && let Some(ws) = props.get("warp_speed").and_then(|s| parse_f64_locale(s))
        {
            warp_speed = Some(ws);
        }
        if let Some(wp) = props.get("warp_pitch") {
            warp_pitch = Some(wp.trim() != "0" && !wp.trim().eq_ignore_ascii_case("false"));
        }
        props
            .get("warp_resource")
            .cloned()
            .filter(|s| !s.is_empty())
            .or(from_res_path)
            .unwrap_or_default()
    } else {
        resource_raw.clone()
    };

    let is_synthetic_service = is_black_track
        || mlt_service.eq_ignore_ascii_case("kdenlivetitle")
        || mlt_service.eq_ignore_ascii_case("qtext")
        || mlt_service.eq_ignore_ascii_case("color")
        || mlt_service.eq_ignore_ascii_case("colour");

    // Proxy handling (`projectclip.cpp:176-178`):
    // When a proxy is active, `kdenlive:originalurl` holds the real source media path and
    // `kdenlive:proxy` (or `resource`) holds the proxy path (`"-"` means no proxy).
    let raw_proxy = props
        .get("kdenlive:proxy")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty() && *s != "-");
    let raw_original = props
        .get("kdenlive:originalurl")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty());

    let (resolved_path, proxy_path) = if is_synthetic_service {
        (String::new(), None)
    } else if let Some(orig) = raw_original {
        let orig_resolved = resolve_resource_path(orig, mlt_root_dir, project_dir);
        let pxy_resolved = raw_proxy
            .map(|p| resolve_resource_path(p, mlt_root_dir, project_dir))
            .filter(|p| !p.is_empty() && p != &orig_resolved);
        (orig_resolved, pxy_resolved)
    } else {
        let main_resolved = resolve_resource_path(&effective_resource, mlt_root_dir, project_dir);
        let pxy_resolved = raw_proxy
            .map(|p| resolve_resource_path(p, mlt_root_dir, project_dir))
            .filter(|p| !p.is_empty() && p != &main_resolved);
        (main_resolved, pxy_resolved)
    };

    // Native Kdenlive disabled-clip flags (`meltBuilder.cpp:755-763`)
    let set_test_image = props
        .get("set.test_image")
        .and_then(|s| s.trim().parse::<i32>().ok())
        .is_some_and(|v| v != 0);
    let set_test_audio = props
        .get("set.test_audio")
        .and_then(|s| s.trim().parse::<i32>().ok())
        .is_some_and(|v| v != 0);
    let video_index = props
        .get("video_index")
        .and_then(|s| s.trim().parse::<i32>().ok());
    let audio_index = props
        .get("audio_index")
        .and_then(|s| s.trim().parse::<i32>().ok());

    // Display rotation (`rotate` / `meta.media.0.stream.rotate`)
    let rotation_deg = props
        .get("rotate")
        .or_else(|| props.get("meta.media.0.stream.rotate"))
        .and_then(|s| s.trim().parse::<i32>().ok())
        .map(|deg| deg.rem_euclid(360))
        .filter(|&deg| matches!(deg, 90 | 180 | 270))
        .map(|deg| deg as u16);

    // Frame rate
    let mut frame_rate = profile_fps;
    if let (Some(fn_str), Some(fd_str)) = (
        props.get("meta.media.frame_rate_num"),
        props.get("meta.media.frame_rate_den"),
    ) && let (Ok(n), Ok(d)) = (fn_str.parse::<i64>(), fd_str.parse::<i64>())
        && n > 0
        && d > 0
    {
        frame_rate = Rational::new(n, d);
    } else if let Some(fr) = props
        .get("meta.media.0.stream.frame_rate")
        .and_then(|s| parse_f64_locale(s))
        && fr > 0.0
    {
        frame_rate = Rational::from_fps_approx(fr);
    }

    // Dimensions
    let width = props
        .get("meta.media.width")
        .or_else(|| props.get("meta.media.0.codec.width"))
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(0);
    let height = props
        .get("meta.media.height")
        .or_else(|| props.get("meta.media.0.codec.height"))
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(0);

    // Pixel Aspect Ratio
    let mut pixel_aspect_ratio = None;
    if let (Some(sn), Some(sd)) = (
        props
            .get("meta.media.sample_aspect_num")
            .and_then(|s| parse_f64_locale(s)),
        props
            .get("meta.media.sample_aspect_den")
            .and_then(|s| parse_f64_locale(s)),
    ) && sn > 0.0
        && sd > 0.0
    {
        let par = sn / sd;
        if (par - 1.0).abs() > 1e-4 {
            pixel_aspect_ratio = Some(par);
        }
    } else if let Some(ar) = props
        .get("meta.media.aspect_ratio")
        .or_else(|| props.get("aspect_ratio"))
        .and_then(|s| parse_f64_locale(s))
        && ar > 0.0
        && (ar - 1.0).abs() > 1e-4
    {
        pixel_aspect_ratio = Some(ar);
    }

    // Length & out
    let out_frames = node
        .attribute("out")
        .and_then(|s| parse_mlt_time_to_frames(s, profile_fps));
    let length_frames = props
        .get("length")
        .and_then(|s| parse_mlt_time_to_frames(s, profile_fps))
        .filter(|&l| l > 0 && l < 1_000_000_000)
        .or_else(|| out_frames.map(|o| o.saturating_add(1).max(0)))
        .unwrap_or(0);

    // Stream inspection (video/audio codecs, total audio channels, sample rate).
    // Cap `nb_streams` to prevent a crafted `<property name="meta.media.nb_streams">u64::MAX` CPU hang.
    let nb_streams = props
        .get("meta.media.nb_streams")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(0)
        .min(props.len())
        .min(256);

    let mut has_video_stream = false;
    let mut has_audio_stream = false;
    let mut total_audio_channels = 0u32;
    let mut audio_sample_rate = 0u32;
    let mut video_codec: Option<String> = None;
    let mut audio_codec: Option<String> = None;
    let mut audio_stream_indices: Vec<(usize, u32)> = Vec::new();

    for i in 0..nb_streams {
        let stype = props
            .get(&format!("meta.media.{i}.stream.type"))
            .map(String::as_str)
            .unwrap_or("");
        if stype == "video" {
            has_video_stream = true;
            if video_codec.is_none()
                && let Some(cname) = props.get(&format!("meta.media.{i}.codec.name"))
            {
                video_codec = Some(normalize_video_codec(cname));
            }
        } else if stype == "audio" {
            has_audio_stream = true;
            let ch = props
                .get(&format!("meta.media.{i}.codec.channels"))
                .and_then(|s| s.parse::<u32>().ok())
                .unwrap_or(1)
                .clamp(1, 64);
            total_audio_channels = total_audio_channels.saturating_add(ch);
            audio_stream_indices.push((i, ch));
            if audio_sample_rate == 0
                && let Some(sr) = props
                    .get(&format!("meta.media.{i}.codec.sample_rate"))
                    .and_then(|s| s.parse::<u32>().ok())
            {
                audio_sample_rate = sr;
            }
            if audio_codec.is_none()
                && let Some(cname) = props.get(&format!("meta.media.{i}.codec.name"))
            {
                audio_codec = Some(normalize_audio_codec(cname));
            }
        }
    }

    // Selected audio channel (1-based) from `astream`, `audio_index`, or `kdenlive:audio_index` (when disabled)
    let mut selected_audio_channel = 1u32;
    let mut selected_stream_channels = 0u32;
    if let Some(astr) = props.get("astream").and_then(|s| s.parse::<usize>().ok()) {
        // Compute 1-based channel offset across preceding audio streams
        if astr < audio_stream_indices.len() {
            let offset: u32 = audio_stream_indices[..astr]
                .iter()
                .fold(0u32, |acc, (_, c)| acc.saturating_add(*c));
            selected_audio_channel = offset.saturating_add(1);
            selected_stream_channels = audio_stream_indices[astr].1;
        } else {
            selected_audio_channel = u32::try_from(astr).unwrap_or(u32::MAX - 1).saturating_add(1);
        }
    } else if let Some(aidx) = props
        .get("audio_index")
        .and_then(|s| s.parse::<isize>().ok())
        .filter(|&v| v >= 0)
        .or_else(|| {
            props
                .get("kdenlive:audio_index")
                .and_then(|s| s.parse::<isize>().ok())
                .filter(|&v| v >= 0)
        })
    {
        let aidx_u = aidx as usize;
        let mut offset = 0u32;
        for &(sidx, ch) in &audio_stream_indices {
            if sidx == aidx_u {
                selected_audio_channel = offset.saturating_add(1);
                selected_stream_channels = ch;
                break;
            }
            offset = offset.saturating_add(ch);
        }
    }
    if selected_stream_channels == 0 && !audio_stream_indices.is_empty() {
        selected_stream_channels = audio_stream_indices[0].1;
    }
    let audio_stream_channels: Vec<u32> = audio_stream_indices.iter().map(|(_, ch)| *ch).collect();

    // Source Timecode
    let tc_raw = props
        .get("meta.attr.timecode.markup")
        .or_else(|| props.get("meta.attr.0.stream.timecode.markup"))
        .cloned()
        .unwrap_or_default();
    let (source_tc_frame, source_tc_string) = if !tc_raw.is_empty()
        && let Some(f) = timecode_to_frames(&tc_raw, frame_rate)
    {
        (f, tc_raw)
    } else {
        (0, frames_to_timecode(0, frame_rate))
    };

    // Color space & Data levels
    let color_space = props
        .get("meta.media.colorspace")
        .or_else(|| props.get("meta.media.0.codec.colorspace"))
        .and_then(|s| map_mlt_colorspace(s));

    let data_levels = match props
        .get("meta.media.color_range")
        .map(|s| s.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("mpeg" | "tv" | "limited") => DataLevels::Video,
        Some("jpeg" | "pc" | "full") => DataLevels::Full,
        _ => DataLevels::Auto,
    };

    // <link> children (timeremap)
    let mut timeremap: Option<TimeremapLink> = None;
    for link in node
        .children()
        .filter(|n| n.is_element() && n.has_tag_name("link"))
    {
        let lprops = collect_props(link);
        if lprops
            .get("mlt_service")
            .is_some_and(|s| s.eq_ignore_ascii_case("timeremap"))
            && let Some(tm) = lprops.get("time_map").filter(|s| !s.trim().is_empty())
        {
            let pitch = lprops
                .get("pitch")
                .map(|v| v.trim() != "0" && !v.trim().eq_ignore_ascii_case("false"));
            let image_mode = match lprops
                .get("image_mode")
                .map(|s| s.trim().to_ascii_lowercase())
                .as_deref()
            {
                Some("nearest") => RetimeInterpolation::FrameSampling,
                Some("blend") => RetimeInterpolation::FrameBlending,
                _ => RetimeInterpolation::Default,
            };
            timeremap = Some(TimeremapLink {
                time_map_raw: tm.clone(),
                pitch,
                image_mode,
            });
        }
    }

    // Title data (`kdenlivetitle` / `qtext`)
    let title_data = if mlt_service.eq_ignore_ascii_case("kdenlivetitle") {
        props
            .get("xmldata")
            .and_then(|xml_str| parse_kdenlive_title_xml(xml_str))
            .or_else(|| {
                Some(TitleData {
                    text: props
                        .get("kdenlive:clipname")
                        .cloned()
                        .unwrap_or_else(|| "Title Clip".to_string()),
                    kind: TitleKind::Basic,
                    style: TextStyle::default(),
                })
            })
    } else if mlt_service.eq_ignore_ascii_case("qtext") {
        Some(TitleData {
            text: props.get("text").cloned().unwrap_or_default(),
            kind: TitleKind::Basic,
            style: TextStyle::default(),
        })
    } else {
        None
    };

    let solid_color = if !is_black_track
        && (mlt_service.eq_ignore_ascii_case("color") || mlt_service.eq_ignore_ascii_case("colour"))
    {
        Some(parse_mlt_color_resource(&resource_raw))
    } else {
        None
    };

    // Bin-level markers (`kdenlive:markers`), parsed later using project guideCategories colors
    let bin_markers_raw = props.get("kdenlive:markers").cloned().unwrap_or_default();

    // Clip color tag (`kdenlive:tags`, e.g. "#e74c3c;#2ecc71")
    let tag_color = props.get("kdenlive:tags").and_then(|raw| {
        raw.split(';')
            .map(str::trim)
            .find(|s| s.starts_with('#') && s.len() >= 7)
            .map(hex_to_marker_color_name)
    });

    // Standard clip metadata (`kdenlive:description`, `meta.attr.*.markup`)
    let mut metadata = BTreeMap::new();
    if let Some(desc) = props
        .get("kdenlive:description")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        metadata.insert("Description".to_string(), desc.to_string());
    }
    if let Some(comment) = props
        .get("meta.attr.comment.markup")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        metadata.insert("Comments".to_string(), comment.to_string());
    }
    if let Some(artist) = props
        .get("meta.attr.artist.markup")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        metadata.insert("Director".to_string(), artist.to_string());
    }
    if let Some(reel) = props
        .get("meta.attr.reel_name.markup")
        .or_else(|| props.get("meta.attr.com.apple.proapps.reel.markup"))
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        metadata.insert("Tape Name".to_string(), reel.to_string());
    }

    let filters = parse_filters_on_node(node);

    ProducerInfo {
        id,
        mlt_service,
        resolved_path,
        proxy_path,
        kdenlive_id: props.get("kdenlive:id").cloned(),
        clip_name: props.get("kdenlive:clipname").cloned(),
        folder_id: props.get("kdenlive:folderid").cloned(),
        is_black_track,
        set_test_image,
        set_test_audio,
        video_index,
        audio_index,
        length_frames,
        out_frames,
        width,
        height,
        frame_rate,
        pixel_aspect_ratio,
        rotation_deg,
        source_tc_frame,
        source_tc_string,
        has_video_stream,
        has_audio_stream,
        total_audio_channels,
        audio_stream_channels,
        audio_sample_rate,
        video_codec,
        audio_codec,
        color_space,
        data_levels,
        selected_audio_channel,
        selected_stream_channels,
        warp_speed,
        warp_pitch,
        timeremap,
        title_data,
        solid_color,
        bin_markers_raw,
        tag_color,
        metadata,
        filters,
    }
}

fn split_timewarp_resource(res: &str) -> Option<(&str, &str)> {
    // MLT timewarp resource syntax: "<speed>:<path>" (e.g. "1.27768:/Users/..." or "-1:C:\Media\a.mov")
    let colon = res.find(':')?;
    let speed_part = res[..colon].trim();
    let path_part = &res[colon + 1..];
    // Validate speed_part looks numeric (so Windows drive letters like "C:\..." are not mis-split)
    if parse_f64_locale(speed_part).is_some() && !path_part.is_empty() {
        Some((speed_part, path_part))
    } else {
        None
    }
}

fn resolve_resource_path(
    raw: &str,
    mlt_root: Option<&Path>,
    project_dir: Option<&Path>,
) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let p = Path::new(trimmed);
    // Keep absolute POSIX paths and Windows drive/UNC paths verbatim
    let is_windows_abs = trimmed.len() >= 3
        && trimmed.as_bytes()[0].is_ascii_alphabetic()
        && trimmed.as_bytes()[1] == b':'
        && (trimmed.as_bytes()[2] == b'\\' || trimmed.as_bytes()[2] == b'/');
    if p.is_absolute()
        || is_windows_abs
        || trimmed.starts_with('/')
        || trimmed.starts_with("\\\\")
    {
        return trimmed.to_string();
    }
    if let Some(base) = project_dir {
        let cand = base.join(trimmed);
        if nle_core::local_media_probe_allowed(&cand) && cand.exists() {
            return cand.to_string_lossy().into_owned();
        }
    }
    if let Some(root) = mlt_root {
        let cand = root.join(trimmed);
        return cand.to_string_lossy().into_owned();
    }
    if let Some(base) = project_dir {
        return base.join(trimmed).to_string_lossy().into_owned();
    }
    trimmed.to_string()
}

fn normalize_video_codec(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "h264" | "avc" => "avc1".to_string(),
        "hevc" | "h265" => "hvc1".to_string(),
        "prores" => "apcn".to_string(),
        other => other.to_string(),
    }
}

fn normalize_audio_codec(raw: &str) -> String {
    let lower = raw.trim().to_ascii_lowercase();
    if lower.starts_with("pcm_") || lower == "pcm" {
        "Linear PCM".to_string()
    } else if lower == "aac" {
        "AAC".to_string()
    } else if lower == "mp3" {
        "MP3".to_string()
    } else if lower == "flac" {
        "FLAC".to_string()
    } else {
        raw.trim().to_string()
    }
}

fn infer_media_kind_from_path(path: &str) -> MediaKind {
    let ext = Path::new(path)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "wav" | "aif" | "aiff" | "mp3" | "flac" | "ogg" | "opus" | "m4a" | "aac" | "wma" => {
            MediaKind::Audio
        }
        "png" | "jpg" | "jpeg" | "tif" | "tiff" | "bmp" | "webp" | "gif" | "svg" | "psd"
        | "exr" | "dpx" => MediaKind::Image,
        "" => MediaKind::Unknown,
        _ => MediaKind::Video,
    }
}

fn register_media_asset(
    pinfo: &ProducerInfo,
    profile_fps: Rational,
    media_assets: &mut Vec<MediaAsset>,
    asset_id_by_kdenlive_id: &mut HashMap<String, String>,
    asset_id_by_path: &mut HashMap<String, String>,
) -> String {
    if let Some(kid) = &pinfo.kdenlive_id
        && let Some(existing_id) = asset_id_by_kdenlive_id.get(kid)
    {
        return existing_id.clone();
    }
    let path_key = pinfo.resolved_path.to_ascii_lowercase();
    if !path_key.is_empty()
        && let Some(existing_id) = asset_id_by_path.get(&path_key)
    {
        if let Some(kid) = &pinfo.kdenlive_id {
            asset_id_by_kdenlive_id.insert(kid.clone(), existing_id.clone());
        }
        return existing_id.clone();
    }

    let id = pinfo
        .kdenlive_id
        .as_ref()
        .map(|k| format!("kdenlive-asset-{k}"))
        .unwrap_or_else(|| format!("kdenlive-asset-{}", media_assets.len() + 1));

    let raw_native_dur = if pinfo.length_frames > 0 {
        let base = nle_core::convert_frames(pinfo.length_frames, profile_fps, pinfo.frame_rate);
        if let Some(spd) = pinfo.warp_speed
            && spd.is_finite()
            && spd.abs() > 1e-6
        {
            ((base as f64) * spd.abs()).round().max(1.0) as i64
        } else {
            base
        }
    } else {
        0
    };

    let asset = MediaAsset {
        id: id.clone(),
        name: pinfo.display_name(),
        path: pinfo.resolved_path.clone(),
        proxy_path: pinfo.proxy_path.clone(),
        audio_stream_channels: pinfo.audio_stream_channels.clone(),
        audio_track_mappings: Vec::new(),
        media_kind: pinfo.media_kind(),
        width: pinfo.width,
        height: pinfo.height,
        frame_rate: pinfo.frame_rate,
        duration_frames: raw_native_dur,
        source_tc_frame: pinfo.source_tc_frame,
        source_tc_string: pinfo.source_tc_string.clone(),
        audio_channels: pinfo.total_audio_channels,
        audio_sample_rate: if pinfo.audio_sample_rate > 0 {
            pinfo.audio_sample_rate
        } else if pinfo.has_audio_stream {
            48_000
        } else {
            0
        },
        color_space: pinfo.color_space.clone(),
        video_codec: pinfo.video_codec.clone(),
        audio_codec: pinfo.audio_codec.clone(),
        alpha_mode: AlphaMode::Default,
        data_levels: pinfo.data_levels,
        pixel_aspect_ratio: pinfo.pixel_aspect_ratio,
        rotation_deg: pinfo.rotation_deg,
        label_name: None,
        label_preset_index: None,
        mark_in: None,
        mark_out: None,
        markers: Vec::new(),
        metadata: pinfo.metadata.clone(),
        custom_metadata: BTreeMap::new(),
    };
    media_assets.push(asset);
    if let Some(kid) = &pinfo.kdenlive_id {
        asset_id_by_kdenlive_id.insert(kid.clone(), id.clone());
    }
    if !path_key.is_empty() {
        asset_id_by_path.insert(path_key, id.clone());
    }
    id
}

// ── Sequence Identification & Parsing ────────────────────────────────────────

fn identify_sequence_tractors(
    tractors: &HashMap<String, Node<'_, '_>>,
    tractor_order: &[String],
    producers: &HashMap<String, ProducerInfo>,
    main_bin_entry_ids: &[String],
    active_timeline_uuid: Option<&str>,
) -> Vec<String> {
    let mut seq_ids: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    let is_project_tractor = |node: Node<'_, '_>| {
        get_prop(node, "kdenlive:projectTractor")
            .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
    };

    let is_modern_sequence_tractor = |node: Node<'_, '_>| {
        if is_project_tractor(node) {
            return false;
        }
        get_prop(node, "kdenlive:producer_type").as_deref() == Some("17")
            || get_prop(node, "kdenlive:uuid").is_some()
            || has_prop_prefix(node, "kdenlive:sequenceproperties.")
    };

    // 1. Sequence tractors listed in main_bin (preserves user sequence ordering)
    for entry_id in main_bin_entry_ids {
        if let Some(&tnode) = tractors.get(entry_id)
            && is_modern_sequence_tractor(tnode)
            && seen.insert(entry_id.clone())
        {
            seq_ids.push(entry_id.clone());
        }
    }

    // 2. Any other modern sequence tractors not listed in main_bin
    for tid in tractor_order {
        let tnode = tractors[tid];
        if is_modern_sequence_tractor(tnode) && seen.insert(tid.clone()) {
            seq_ids.push(tid.clone());
        }
    }

    // 3. Move active timeline to front if present
    if let Some(active) = active_timeline_uuid
        && let Some(pos) = seq_ids.iter().position(|id| {
            id == active || get_prop(tractors[id], "kdenlive:uuid").as_deref() == Some(active)
        })
        && pos > 0
    {
        let item = seq_ids.remove(pos);
        seq_ids.insert(0, item);
    }

    // 4. Legacy Kdenlive (< 23.04) fallback: find `maintractor` or a tractor whose <track>s
    // reference `black_track` or other track tractors.
    if seq_ids.is_empty() {
        if tractors.contains_key("maintractor") {
            seq_ids.push("maintractor".to_string());
        } else {
            for tid in tractor_order {
                let tnode = tractors[tid];
                if is_project_tractor(tnode) {
                    continue;
                }
                let track_producers: Vec<&str> = tnode
                    .children()
                    .filter(|n| n.is_element() && n.has_tag_name("track"))
                    .filter_map(|n| n.attribute("producer"))
                    .collect();
                let refs_black = track_producers
                    .iter()
                    .any(|p| producers.get(*p).is_some_and(|pi| pi.is_black_track));
                let refs_tractor = track_producers.iter().any(|p| tractors.contains_key(*p));
                if refs_black || refs_tractor {
                    seq_ids.push(tid.clone());
                    break;
                }
            }
        }
    }

    seq_ids
}

#[allow(clippy::too_many_arguments)]
fn parse_sequence_tractor(
    seq_node: Node<'_, '_>,
    seq_id: &str,
    seq_name: &str,
    profile: &MltProfile,
    doc_audio_channels: u32,
    producers: &HashMap<String, ProducerInfo>,
    playlists: &HashMap<String, Node<'_, '_>>,
    tractors: &HashMap<String, Node<'_, '_>>,
    seq_tractor_id_set: &HashSet<String>,
    seq_id_by_tractor: &HashMap<String, String>,
    seq_name_by_tractor: &HashMap<String, String>,
    guide_colors: &HashMap<i64, String>,
    doc_guides_json: Option<&str>,
    bin_markers_by_kdenlive_id: &HashMap<String, Vec<Marker>>,
    bin_tags_by_kdenlive_id: &HashMap<String, String>,
    media_assets: &mut Vec<MediaAsset>,
    asset_id_by_kdenlive_id: &mut HashMap<String, String>,
    asset_id_by_path: &mut HashMap<String, String>,
    mlt_root_dir: Option<&Path>,
    project_file_path: Option<&Path>,
    next_clip_uid: &mut usize,
) -> Sequence {
    let seq_fps = profile.frame_rate;

    // Sequence zone (mark in/out)
    let zone_in = get_prop(seq_node, "kdenlive:sequenceproperties.zonein")
        .and_then(|s| s.parse::<i64>().ok());
    let zone_out = get_prop(seq_node, "kdenlive:sequenceproperties.zoneout")
        .and_then(|s| s.parse::<i64>().ok());
    let (mark_in, mark_out) = match (zone_in, zone_out) {
        (Some(zi), Some(zo)) if zo > zi && zi >= 0 => (Some(zi), Some(zo)),
        _ => (None, None),
    };

    // Sequence duration hint
    let duration_frames = get_prop(seq_node, "kdenlive:maxduration")
        .and_then(|s| s.parse::<i64>().ok())
        .filter(|&d| d > 0)
        .or_else(|| {
            seq_node
                .attribute("out")
                .and_then(|s| parse_mlt_time_to_frames(s, seq_fps))
                .map(|o| o.saturating_add(1).max(0))
        })
        .unwrap_or(0);

    // Collect tracks on the sequence tractor.
    // Sequence <track> children start at index 0 (typically `producer0` / black_track).
    // Kdenlive group indices exclude black_track (0-based across actual audio+video tracks).
    struct ParsedSeqTrack {
        seq_track_idx: usize,
        group_track_idx: usize,
        kind: TrackKind,
        track: Track,
    }

    let mut raw_tracks: Vec<ParsedSeqTrack> = Vec::new();
    let mut group_idx_counter = 0usize;
    let mut clip_pre_trim_start: HashMap<String, i64> = HashMap::new();

    for (seq_track_idx, tr_el) in seq_node
        .children()
        .filter(|n| n.is_element() && n.has_tag_name("track"))
        .enumerate()
    {
        let Some(prod_id) = tr_el.attribute("producer") else {
            continue;
        };
        if producers.get(prod_id).is_some_and(|p| p.is_black_track) {
            continue;
        }
        let seq_hide = tr_el.attribute("hide").unwrap_or("");

        // Track can be either a track <tractor> (standard Kdenlive) or a direct <playlist> (older MLT)
        let (kind, track) = if let Some(&track_tractor) = tractors.get(prod_id) {
            let is_audio = is_audio_track_tractor(track_tractor);
            let kind = if is_audio {
                TrackKind::Audio
            } else {
                TrackKind::Video
            };
            let track = parse_track_tractor(
                track_tractor,
                kind,
                seq_hide,
                profile,
                doc_audio_channels,
                producers,
                playlists,
                seq_tractor_id_set,
                seq_id_by_tractor,
                seq_name_by_tractor,
                bin_markers_by_kdenlive_id,
                bin_tags_by_kdenlive_id,
                media_assets,
                asset_id_by_kdenlive_id,
                asset_id_by_path,
                &mut clip_pre_trim_start,
                next_clip_uid,
            );
            (kind, track)
        } else if let Some(&pl_node) = playlists.get(prod_id) {
            let is_audio = get_prop(pl_node, "kdenlive:audio_track").as_deref() == Some("1")
                || seq_hide == "video";
            let kind = if is_audio {
                TrackKind::Audio
            } else {
                TrackKind::Video
            };
            let clips = parse_playlist_clips(
                pl_node,
                kind,
                profile,
                producers,
                seq_tractor_id_set,
                seq_id_by_tractor,
                seq_name_by_tractor,
                bin_markers_by_kdenlive_id,
                bin_tags_by_kdenlive_id,
                media_assets,
                asset_id_by_kdenlive_id,
                asset_id_by_path,
                next_clip_uid,
            );
            let audio_channels = if kind == TrackKind::Audio {
                infer_track_audio_channels(&clips, producers, doc_audio_channels)
            } else {
                0
            };
            let track = Track {
                index: 0,
                kind,
                name: String::new(),
                enabled: kind == TrackKind::Audio || !(seq_hide == "video" || seq_hide == "both"),
                locked: false,
                muted: kind == TrackKind::Audio && (seq_hide == "audio" || seq_hide == "both"),
                solo: false,
                audio_channels,
                output_bus_id: None,
                extra_output_bus_ids: Vec::new(),
                send_bus_ids: Vec::new(),
                volume_db: 0.0,
                pan: 0.0,
                clips,
                transitions: Vec::new(),
                markers: Vec::new(),
            };
            (kind, track)
        } else {
            continue;
        };

        raw_tracks.push(ParsedSeqTrack {
            seq_track_idx,
            group_track_idx: group_idx_counter,
            kind,
            track,
        });
        group_idx_counter += 1;
    }

    // Separate video and audio tracks.
    // Video tracks in Kdenlive are bottom-to-top (V1 first, V2 second...).
    // Audio tracks in Kdenlive are bottom-to-top in XML (A_N first, ..., A1 closest to V1),
    // so we REVERSE audio tracks so audio_tracks[0] == A1!
    let mut video_items: Vec<ParsedSeqTrack> = Vec::new();
    let mut audio_items: Vec<ParsedSeqTrack> = Vec::new();
    for item in raw_tracks {
        match item.kind {
            TrackKind::Video => video_items.push(item),
            TrackKind::Audio => audio_items.push(item),
        }
    }
    audio_items.reverse();

    let mut seq_track_to_loc: HashMap<usize, (TrackKind, usize)> = HashMap::new();
    let mut group_track_to_loc: HashMap<usize, (TrackKind, usize)> = HashMap::new();

    let mut video_tracks: Vec<Track> = Vec::with_capacity(video_items.len());
    for (idx, mut item) in video_items.into_iter().enumerate() {
        item.track.index = idx + 1;
        if item.track.name.is_empty() {
            item.track.name = format!("V{}", idx + 1);
        }
        seq_track_to_loc.insert(item.seq_track_idx, (TrackKind::Video, idx));
        group_track_to_loc.insert(item.group_track_idx, (TrackKind::Video, idx));
        video_tracks.push(item.track);
    }

    let mut audio_tracks: Vec<Track> = Vec::with_capacity(audio_items.len());
    for (idx, mut item) in audio_items.into_iter().enumerate() {
        item.track.index = idx + 1;
        if item.track.name.is_empty() {
            item.track.name = format!("A{}", idx + 1);
        }
        seq_track_to_loc.insert(item.seq_track_idx, (TrackKind::Audio, idx));
        group_track_to_loc.insert(item.group_track_idx, (TrackKind::Audio, idx));
        audio_tracks.push(item.track);
    }

    // ── Sequence-level transitions (skip internal_added="237" compositing/mix) ─
    for tr_node in seq_node
        .children()
        .filter(|n| n.is_element() && n.has_tag_name("transition"))
    {
        let tprops = collect_props(tr_node);
        if tprops.contains_key("internal_added") {
            continue;
        }
        let Some(in_f) = tr_node
            .attribute("in")
            .and_then(|s| parse_mlt_time_to_frames(s, seq_fps))
        else {
            continue;
        };
        let Some(out_f) = tr_node
            .attribute("out")
            .and_then(|s| parse_mlt_time_to_frames(s, seq_fps))
        else {
            continue;
        };
        let start_frame = in_f.max(0);
        let end_frame = out_f.saturating_add(1).max(start_frame);
        if end_frame <= start_frame {
            continue;
        }

        let b_track = tprops
            .get("b_track")
            .and_then(|s| s.parse::<usize>().ok());
        let a_track = tprops
            .get("a_track")
            .and_then(|s| s.parse::<usize>().ok());
        let target_loc = b_track
            .and_then(|idx| seq_track_to_loc.get(&idx).copied())
            .or_else(|| a_track.and_then(|idx| seq_track_to_loc.get(&idx).copied()));

        let Some((tkind, tvec_idx)) = target_loc else {
            continue;
        };

        let mlt_svc = tprops.get("mlt_service").map(String::as_str).unwrap_or("");
        let kdenlive_id = tprops.get("kdenlive_id").map(String::as_str).unwrap_or("");
        let resource = tprops.get("resource").map(String::as_str).unwrap_or("");
        let transition = map_mlt_transition(
            mlt_svc,
            kdenlive_id,
            resource,
            tkind,
            start_frame,
            end_frame,
        );
        match tkind {
            TrackKind::Video => {
                if let Some(tr) = video_tracks.get_mut(tvec_idx) {
                    tr.transitions.push(transition);
                }
            }
            TrackKind::Audio => {
                if let Some(tr) = audio_tracks.get_mut(tvec_idx) {
                    tr.transitions.push(transition);
                }
            }
        }
    }

    // ── Linked Clip Groups (`kdenlive:sequenceproperties.groups`) ────────────
    if let Some(groups_raw) = get_prop(seq_node, "kdenlive:sequenceproperties.groups") {
        apply_kdenlive_groups(
            &groups_raw,
            &group_track_to_loc,
            &clip_pre_trim_start,
            &mut video_tracks,
            &mut audio_tracks,
        );
    }

    // ── Sequence Guides / Markers ────────────────────────────────────────────
    let mut markers = Vec::new();
    let guides_raw = get_prop(seq_node, "kdenlive:sequenceproperties.guides")
        .or_else(|| doc_guides_json.map(str::to_string));
    if let Some(raw) = guides_raw {
        markers.extend(parse_markers_json(&raw, guide_colors, MarkerScope::Sequence));
    }

    // ── Subtitle Tracks (.ass / .srt sidecar) ────────────────────────────────
    let subtitle_tracks = load_sequence_subtitles(
        seq_node,
        seq_fps,
        mlt_root_dir,
        project_file_path,
    );

    let mut seq = Sequence {
        id: seq_id.to_string(),
        name: seq_name.to_string(),
        kind: SequenceKind::Timeline,
        width: profile.width,
        height: profile.height,
        frame_rate: seq_fps,
        duration_frames,
        start_tc_frame: 0,
        mark_in,
        mark_out,
        video_tracks,
        audio_tracks,
        subtitle_tracks,
        audio_buses: Vec::new(),
        markers,
        metadata: BTreeMap::new(),
    };
    if let Some(par) = profile.pixel_aspect_ratio {
        seq.metadata
            .insert("pixel_aspect_ratio".into(), format!("{par:.6}"));
    }
    if profile.interlaced {
        seq.metadata.insert("interlaced".into(), "true".into());
    }
    if seq.duration_frames == 0 {
        seq.duration_frames = seq.computed_duration_frames();
    }
    seq
}

fn is_audio_track_tractor(track_tractor: Node<'_, '_>) -> bool {
    if get_prop(track_tractor, "kdenlive:audio_track").as_deref() == Some("1") {
        return true;
    }
    let mut has_hide_video = false;
    let mut has_hide_audio = false;
    for tr in track_tractor
        .children()
        .filter(|n| n.is_element() && n.has_tag_name("track"))
    {
        match tr.attribute("hide") {
            Some("video") => has_hide_video = true,
            Some("audio") => has_hide_audio = true,
            _ => {}
        }
    }
    has_hide_video && !has_hide_audio
}

#[allow(clippy::too_many_arguments)]
fn parse_track_tractor(
    track_tractor: Node<'_, '_>,
    kind: TrackKind,
    seq_hide: &str,
    profile: &MltProfile,
    doc_audio_channels: u32,
    producers: &HashMap<String, ProducerInfo>,
    playlists: &HashMap<String, Node<'_, '_>>,
    seq_tractor_id_set: &HashSet<String>,
    seq_id_by_tractor: &HashMap<String, String>,
    seq_name_by_tractor: &HashMap<String, String>,
    bin_markers_by_kdenlive_id: &HashMap<String, Vec<Marker>>,
    bin_tags_by_kdenlive_id: &HashMap<String, String>,
    media_assets: &mut Vec<MediaAsset>,
    asset_id_by_kdenlive_id: &mut HashMap<String, String>,
    asset_id_by_path: &mut HashMap<String, String>,
    clip_pre_trim_start: &mut HashMap<String, i64>,
    next_clip_uid: &mut usize,
) -> Track {
    let seq_fps = profile.frame_rate;
    let name = get_prop(track_tractor, "kdenlive:track_name").unwrap_or_default();
    let locked = get_prop(track_tractor, "kdenlive:locked_track").as_deref() == Some("1");
    let enabled = kind == TrackKind::Audio || !(seq_hide == "video" || seq_hide == "both");
    let muted = kind == TrackKind::Audio && (seq_hide == "audio" || seq_hide == "both");

    // Read all playlists referenced by this track tractor (usually 2: playlist A & B for same-track mixes)
    let mut playlist_clip_lists: Vec<Vec<Clip>> = Vec::new();
    for tr_el in track_tractor
        .children()
        .filter(|n| n.is_element() && n.has_tag_name("track"))
    {
        let Some(pl_id) = tr_el.attribute("producer") else {
            continue;
        };
        if let Some(&pl_node) = playlists.get(pl_id) {
            let clips = parse_playlist_clips(
                pl_node,
                kind,
                profile,
                producers,
                seq_tractor_id_set,
                seq_id_by_tractor,
                seq_name_by_tractor,
                bin_markers_by_kdenlive_id,
                bin_tags_by_kdenlive_id,
                media_assets,
                asset_id_by_kdenlive_id,
                asset_id_by_path,
                next_clip_uid,
            );
            playlist_clip_lists.push(clips);
        }
    }

    // Flatten playlists first so we can check actual overlap spans when normalizing mix boundaries
    // (Kdenlive `TrackModel::loadMix` uses `t->set_in_and_out(clipIn, clipOut)` where `out_f` is
    // the exclusive end of clip 1, so `mixDuration = out_f - in_f`).
    let mut clips: Vec<Clip> = playlist_clip_lists.into_iter().flatten().collect();
    clips.sort_by_key(|c| (c.start_frame, c.end_frame));

    // Same-track mix transitions inside the track tractor (between playlist 0 and playlist 1)
    let mut transitions: Vec<Transition> = Vec::new();
    let mut mix_cuts: Vec<(i64, i64, i64)> = Vec::new(); // (start, end, cut_frame)
    for tr_node in track_tractor
        .children()
        .filter(|n| n.is_element() && n.has_tag_name("transition"))
    {
        let tprops = collect_props(tr_node);
        if tprops.contains_key("internal_added") {
            continue;
        }
        let Some(in_f) = tr_node
            .attribute("in")
            .and_then(|s| parse_mlt_time_to_frames(s, seq_fps))
        else {
            continue;
        };
        let Some(out_f) = tr_node
            .attribute("out")
            .and_then(|s| parse_mlt_time_to_frames(s, seq_fps))
        else {
            continue;
        };
        let start_frame = in_f.max(0);
        // Align with Kdenlive `TrackModel::loadMix`: if an overlapping clip ends right at `out_f`,
        // `out_f` is already exclusive; otherwise use standard MLT inclusive `out_f + 1`.
        let has_exact_exclusive_clip_end = clips
            .iter()
            .any(|c| c.start_frame <= start_frame && c.end_frame == out_f);
        let end_frame = if has_exact_exclusive_clip_end && out_f > start_frame {
            out_f
        } else {
            out_f.saturating_add(1).max(start_frame)
        };
        if end_frame <= start_frame {
            continue;
        }
        let cut_offset = tprops
            .get("kdenlive:mixcut")
            .and_then(|s| s.parse::<i64>().ok())
            .unwrap_or(end_frame.saturating_sub(start_frame) / 2);
        let cut_frame = start_frame
            .saturating_add(cut_offset)
            .clamp(start_frame, end_frame);
        mix_cuts.push((start_frame, end_frame, cut_frame));

        let mlt_svc = tprops.get("mlt_service").map(String::as_str).unwrap_or("");
        let kdenlive_id = tprops.get("kdenlive_id").map(String::as_str).unwrap_or("");
        let resource = tprops.get("resource").map(String::as_str).unwrap_or("");
        transitions.push(map_mlt_transition(
            mlt_svc,
            kdenlive_id,
            resource,
            kind,
            start_frame,
            end_frame,
        ));
    }

    // Record each clip's pre-trim playlist entry start frame so A/V link groups referencing
    // mix-extended playlist entries still match after logical cut trimming.
    for clip in &clips {
        clip_pre_trim_start.insert(clip.id.clone(), clip.start_frame);
    }

    // Merge playlist A and playlist B clips cleanly without overlap at mix boundaries
    let seq_fps_f = seq_fps.as_f64().max(1.0);
    if clips.len() > 1 {
        for i in 0..(clips.len() - 1) {
            if clips[i].end_frame > clips[i + 1].start_frame {
                let overlap_start = clips[i + 1].start_frame;
                let overlap_end = clips[i].end_frame;
                let cut = mix_cuts
                    .iter()
                    .find(|&&(ms, me, _)| ms <= overlap_end && me >= overlap_start)
                    .map(|&(_, _, c)| c)
                    .unwrap_or((overlap_start + overlap_end) / 2);

                let trim_left = clips[i].end_frame.saturating_sub(cut).max(0);
                if trim_left > 0 && cut > clips[i].start_frame {
                    let is_freeze = clips[i].speed_percent.is_finite()
                        && clips[i].speed_percent.abs() < 1e-3;
                    clips[i].end_frame = cut;
                    if !is_freeze {
                        let src_fps_f = clips[i].source_fps.as_f64().max(1.0);
                        let spd = if clips[i].speed_percent.is_finite() {
                            clips[i].speed_percent.abs() / 100.0
                        } else {
                            1.0
                        };
                        let trim_left_src =
                            ((trim_left as f64) * (src_fps_f / seq_fps_f) * spd).round() as i64;
                        if clips[i].reversed {
                            clips[i].source_in_frame = clips[i]
                                .source_in_frame
                                .saturating_add(trim_left_src)
                                .min(clips[i].source_out_frame.saturating_sub(1));
                        } else {
                            clips[i].source_out_frame = clips[i]
                                .source_out_frame
                                .saturating_sub(trim_left_src)
                                .max(clips[i].source_in_frame.saturating_add(1));
                        }
                    }
                }
                let trim_right = cut.saturating_sub(clips[i + 1].start_frame).max(0);
                if trim_right > 0 && cut < clips[i + 1].end_frame {
                    let is_freeze = clips[i + 1].speed_percent.is_finite()
                        && clips[i + 1].speed_percent.abs() < 1e-3;
                    clips[i + 1].start_frame = cut;
                    let marker_trim_src = if is_freeze {
                        0
                    } else {
                        let src_fps_f = clips[i + 1].source_fps.as_f64().max(1.0);
                        let spd = if clips[i + 1].speed_percent.is_finite() {
                            clips[i + 1].speed_percent.abs() / 100.0
                        } else {
                            1.0
                        };
                        let trim_right_src =
                            ((trim_right as f64) * (src_fps_f / seq_fps_f) * spd).round() as i64;
                        if clips[i + 1].reversed {
                            clips[i + 1].source_out_frame = clips[i + 1]
                                .source_out_frame
                                .saturating_sub(trim_right_src)
                                .max(clips[i + 1].source_in_frame.saturating_add(1));
                            0
                        } else {
                            let max_in = clips[i + 1]
                                .source_out_frame
                                .saturating_sub(1)
                                .max(clips[i + 1].source_in_frame);
                            clips[i + 1].source_in_frame = clips[i + 1]
                                .source_in_frame
                                .saturating_add(trim_right_src)
                                .min(max_in);
                            trim_right_src
                        }
                    };
                    shift_clip_keyframes_left(
                        &mut clips[i + 1],
                        trim_right as f64 / seq_fps_f,
                        marker_trim_src,
                    );
                }
            }
        }
    }

    let audio_channels = if kind == TrackKind::Audio {
        infer_track_audio_channels(&clips, producers, doc_audio_channels)
    } else {
        0
    };

    let mut volume_db = 0.0_f64;
    let mut pan = 0.0_f64;
    if kind == TrackKind::Audio {
        for flt in parse_filters_on_node(track_tractor) {
            if flt.disabled {
                continue;
            }
            let svc = flt.mlt_service.to_ascii_lowercase();
            if svc == "volume"
                && let Some(level_raw) = flt.props.get("level")
            {
                let kfs = parse_mlt_scalar_keyframes(level_raw, 0.0, seq_fps);
                if let Some(first) = kfs.first()
                    && first.value.is_finite()
                {
                    volume_db = first.value.clamp(nle_core::AUDIO_SILENCE_DB, 24.0);
                }
            } else if (svc == "panner" || svc == "stereo_panner")
                && let Some(start_raw) = flt.props.get("start")
            {
                let kfs = parse_mlt_scalar_keyframes(start_raw, 0.0, seq_fps);
                if let Some(first) = kfs.first()
                    && first.value.is_finite()
                {
                    pan = ((first.value - 0.5) * 200.0).clamp(-100.0, 100.0);
                }
            }
        }
    }

    Track {
        index: 0,
        kind,
        name,
        enabled,
        locked,
        muted,
        solo: false,
        audio_channels,
        output_bus_id: None,
        extra_output_bus_ids: Vec::new(),
        send_bus_ids: Vec::new(),
        volume_db,
        pan,
        clips,
        transitions,
        markers: Vec::new(),
    }
}

fn infer_track_audio_channels(
    clips: &[Clip],
    producers: &HashMap<String, ProducerInfo>,
    doc_audio_channels: u32,
) -> u32 {
    let mut mono_seen = false;
    let mut max_ch = 0u32;
    for clip in clips {
        if let Some(pinfo) = producers.values().find(|p| {
            !clip.media_path.is_empty()
                && p.resolved_path == clip.media_path
                && p.selected_audio_channel == clip.audio_channel
        }) && pinfo.selected_stream_channels > 0
        {
            if pinfo.selected_stream_channels == 1 {
                mono_seen = true;
            }
            max_ch = max_ch.max(pinfo.selected_stream_channels);
        }
    }
    if max_ch > 0 {
        max_ch
    } else if mono_seen {
        1
    } else {
        doc_audio_channels.max(1)
    }
}

#[allow(clippy::too_many_arguments)]
fn parse_playlist_clips(
    pl_node: Node<'_, '_>,
    kind: TrackKind,
    profile: &MltProfile,
    producers: &HashMap<String, ProducerInfo>,
    seq_tractor_id_set: &HashSet<String>,
    seq_id_by_tractor: &HashMap<String, String>,
    seq_name_by_tractor: &HashMap<String, String>,
    bin_markers_by_kdenlive_id: &HashMap<String, Vec<Marker>>,
    bin_tags_by_kdenlive_id: &HashMap<String, String>,
    media_assets: &mut Vec<MediaAsset>,
    asset_id_by_kdenlive_id: &mut HashMap<String, String>,
    asset_id_by_path: &mut HashMap<String, String>,
    next_clip_uid: &mut usize,
) -> Vec<Clip> {
    let seq_fps = profile.frame_rate;
    let seq_fps_f = seq_fps.as_f64().max(1.0);
    let mut clips = Vec::new();
    let mut cursor_frame = 0i64;

    for child in pl_node.children().filter(|n| n.is_element()) {
        match child.tag_name().name() {
            "blank" => {
                if let Some(len_str) = child.attribute("length")
                    && let Some(len_f) = parse_mlt_time_to_frames(len_str, seq_fps)
                {
                    cursor_frame = cursor_frame.saturating_add(len_f.max(0));
                }
            }
            "entry" => {
                let Some(prod_id) = child.attribute("producer") else {
                    continue;
                };
                let pinfo_opt = producers.get(prod_id);

                let in_f = child
                    .attribute("in")
                    .and_then(|s| parse_mlt_time_to_frames(s, seq_fps))
                    .unwrap_or(0)
                    .max(0);
                let out_f = child
                    .attribute("out")
                    .and_then(|s| parse_mlt_time_to_frames(s, seq_fps))
                    .or_else(|| pinfo_opt.and_then(|p| p.out_frames))
                    .unwrap_or(in_f);
                let dur_f = out_f.saturating_sub(in_f).saturating_add(1).max(0);
                if dur_f == 0 {
                    continue;
                }

                let start_frame = cursor_frame;
                let end_frame = start_frame.saturating_add(dur_f);
                cursor_frame = end_frame;

                let entry_props = collect_props(child);
                let mut enabled = entry_props
                    .get("kdenlive:disabled")
                    .map(|v| v != "1" && !v.eq_ignore_ascii_case("true"))
                    .unwrap_or(true);
                if enabled
                    && let Some(pinfo) = pinfo_opt
                {
                    // Kdenlive native disabled clip detection (`meltBuilder.cpp:755-763`):
                    // video clip disabled when `set.test_image=1` or `video_index=-1`;
                    // audio clip disabled when `set.test_audio=1` or `audio_index=-1`.
                    let is_avformat = pinfo.mlt_service.to_ascii_lowercase().contains("avformat");
                    match kind {
                        TrackKind::Video => {
                            if pinfo.set_test_image
                                || (is_avformat && pinfo.video_index == Some(-1))
                            {
                                enabled = false;
                            }
                        }
                        TrackKind::Audio => {
                            if pinfo.set_test_audio
                                || (is_avformat && pinfo.audio_index == Some(-1))
                            {
                                enabled = false;
                            }
                        }
                    }
                }

                let clip_id = format!("kdenlive-clip-{}", *next_clip_uid);
                *next_clip_uid += 1;

                // Check nested sequence tractor reference
                if seq_tractor_id_set.contains(prod_id) {
                    let target_seq_id = seq_id_by_tractor
                        .get(prod_id)
                        .cloned()
                        .unwrap_or_else(|| prod_id.to_string());
                    let target_seq_name = seq_name_by_tractor
                        .get(prod_id)
                        .cloned()
                        .unwrap_or_else(|| prod_id.to_string());
                    let mut clip = Clip {
                        id: clip_id,
                        name: target_seq_name,
                        media_id: target_seq_id,
                        media_path: String::new(),
                        media_kind: if kind == TrackKind::Audio {
                            MediaKind::Audio
                        } else {
                            MediaKind::Video
                        },
                        source_kind: ClipSourceKind::NestedSequence,
                        start_frame,
                        end_frame,
                        source_in_frame: in_f,
                        source_out_frame: out_f.saturating_add(1),
                        source_fps: seq_fps,
                        source_width: profile.width,
                        source_height: profile.height,
                        enabled,
                        audio_channel: if kind == TrackKind::Audio { 1 } else { 0 },
                        ..Default::default()
                    };
                    let entry_filters = parse_filters_on_node(child);
                    apply_clip_filters(
                        &mut clip,
                        &entry_filters,
                        in_f,
                        dur_f,
                        seq_fps,
                        profile.width,
                        profile.height,
                        kind,
                    );
                    clips.push(clip);
                    continue;
                }

                let Some(pinfo) = pinfo_opt else {
                    continue;
                };
                if pinfo.is_black_track {
                    continue;
                }

                // Determine source_kind, media_id, media_path, title_data, solid_color
                let (source_kind, media_id, media_path, title_data, solid_color) =
                    if pinfo.is_title() {
                        (
                            ClipSourceKind::Title,
                            String::new(),
                            String::new(),
                            pinfo.title_data.clone(),
                            None,
                        )
                    } else if pinfo.is_color_clip() {
                        (
                            ClipSourceKind::SolidColor,
                            String::new(),
                            String::new(),
                            None,
                            Some(pinfo.solid_color.unwrap_or_default()),
                        )
                    } else if pinfo.is_real_media() {
                        let aid = register_media_asset(
                            pinfo,
                            profile.frame_rate,
                            media_assets,
                            asset_id_by_kdenlive_id,
                            asset_id_by_path,
                        );
                        (
                            ClipSourceKind::Media,
                            aid,
                            pinfo.resolved_path.clone(),
                            None,
                            None,
                        )
                    } else {
                        continue;
                    };

                let source_fps = pinfo.frame_rate;
                let src_fps_f = source_fps.as_f64().max(1.0);
                let fps_ratio = src_fps_f / seq_fps_f;

                let mut source_in_frame = ((in_f as f64) * fps_ratio).round() as i64;
                let mut source_out_frame =
                    ((out_f.saturating_add(1) as f64) * fps_ratio).round() as i64;
                let mut speed_percent = 100.0_f64;
                let mut reversed = false;
                let mut speed_keyframes: Vec<SpeedKeyframe> = Vec::new();
                let mut retime_interpolation = RetimeInterpolation::Default;
                let mut maintain_audio_pitch = pinfo.warp_pitch;

                // Constant speed (`timewarp`)
                if let Some(spd) = pinfo.warp_speed {
                    speed_percent = spd.abs() * 100.0;
                    reversed = spd < 0.0;
                    let abs_spd = spd.abs();
                    if abs_spd > 1e-6 {
                        if spd > 0.0 {
                            source_in_frame = ((in_f as f64) * abs_spd * fps_ratio).round() as i64;
                            source_out_frame = ((out_f.saturating_add(1) as f64)
                                * abs_spd
                                * fps_ratio)
                                .round() as i64;
                        } else {
                            // Reverse timewarp: map from end of source media if length known
                            let total_src = ((pinfo.length_frames as f64) * abs_spd * fps_ratio)
                                .round() as i64;
                            let span = ((dur_f as f64) * abs_spd * fps_ratio).round() as i64;
                            let offset_from_end =
                                ((in_f as f64) * abs_spd * fps_ratio).round() as i64;
                            source_out_frame = total_src.saturating_sub(offset_from_end).max(span);
                            source_in_frame = source_out_frame.saturating_sub(span).max(0);
                        }
                    } else {
                        // Freeze frame (speed == 0)
                        source_out_frame = source_in_frame;
                    }
                }

                // Variable speed ramp (`<link>` `timeremap`)
                if let Some(tr_link) = &pinfo.timeremap {
                    let knots = parse_mlt_time_map(&tr_link.time_map_raw, seq_fps);
                    let in_sec = in_f as f64 / seq_fps_f;
                    let dur_sec = dur_f as f64 / seq_fps_f;
                    if let Some(sliced) = slice_speed_curve(&knots, in_sec, dur_sec) {
                        speed_percent = sliced.speed_percent;
                        reversed = sliced.reversed;
                        speed_keyframes = sliced.speed_keyframes;
                        source_in_frame = (sliced.source_min_sec * src_fps_f).round() as i64;
                        source_out_frame = (sliced.source_max_sec * src_fps_f).round() as i64;
                    }
                    retime_interpolation = tr_link.image_mode;
                    if tr_link.pitch.is_some() {
                        maintain_audio_pitch = tr_link.pitch;
                    }
                }

                // Attach bin clip markers that fall inside this clip's source range
                let mut clip_markers = Vec::new();
                if let Some(kid) = entry_props
                    .get("kdenlive:id")
                    .or(pinfo.kdenlive_id.as_ref())
                    && let Some(bms) = bin_markers_by_kdenlive_id.get(kid)
                {
                    let src_lo = source_in_frame.min(source_out_frame);
                    let src_hi = source_in_frame.max(source_out_frame);
                    for bm in bms {
                        if bm.frame >= src_lo && bm.frame <= src_hi {
                            let mut m = bm.clone();
                            m.frame = bm.frame.saturating_sub(src_lo);
                            clip_markers.push(m);
                        }
                    }
                }

                let media_kind = if kind == TrackKind::Audio {
                    MediaKind::Audio
                } else {
                    pinfo.media_kind()
                };

                let label_name = pinfo.tag_color.clone().or_else(|| {
                    entry_props
                        .get("kdenlive:id")
                        .or(pinfo.kdenlive_id.as_ref())
                        .and_then(|kid| bin_tags_by_kdenlive_id.get(kid).cloned())
                });

                let mut clip = Clip {
                    id: clip_id,
                    name: pinfo.display_name(),
                    media_id,
                    media_path,
                    media_kind,
                    source_kind,
                    start_frame,
                    end_frame,
                    source_in_frame,
                    source_out_frame,
                    source_fps,
                    source_width: if pinfo.width > 0 {
                        pinfo.width
                    } else {
                        profile.width
                    },
                    source_height: if pinfo.height > 0 {
                        pinfo.height
                    } else {
                        profile.height
                    },
                    speed_percent,
                    reversed,
                    speed_keyframes,
                    retime_interpolation,
                    maintain_audio_pitch,
                    enabled,
                    audio_channel: if kind == TrackKind::Audio {
                        pinfo.selected_audio_channel.max(1)
                    } else {
                        0
                    },
                    audio_source_channels: Vec::new(),
                    label_name,
                    markers: clip_markers,
                    title_data,
                    solid_color,
                    ..Default::default()
                };

                // Apply producer-level and entry-level filters
                let mut all_filters = pinfo.filters.clone();
                all_filters.extend(parse_filters_on_node(child));
                apply_clip_filters(
                    &mut clip,
                    &all_filters,
                    in_f,
                    dur_f,
                    seq_fps,
                    profile.width,
                    profile.height,
                    kind,
                );

                clips.push(clip);
            }
            _ => {}
        }
    }

    clips
}

// ── Filters, Keyframes, Motion, Volume, Fades ────────────────────────────────

fn parse_filters_on_node(node: Node<'_, '_>) -> Vec<RawMltFilter> {
    let mut out = Vec::new();
    for fnode in node
        .children()
        .filter(|n| n.is_element() && n.has_tag_name("filter"))
    {
        let props = collect_props(fnode);
        let internal_added = props.contains_key("internal_added");
        let disabled = props
            .get("disable")
            .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
        let mlt_service = props.get("mlt_service").cloned().unwrap_or_default();
        let kdenlive_id = props
            .get("kdenlive_id")
            .cloned()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| mlt_service.clone());
        out.push(RawMltFilter {
            id: fnode.attribute("id").unwrap_or("").to_string(),
            mlt_service,
            kdenlive_id,
            in_raw: fnode.attribute("in").map(str::to_string),
            out_raw: fnode.attribute("out").map(str::to_string),
            disabled,
            internal_added,
            props,
        });
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn apply_clip_filters(
    clip: &mut Clip,
    filters: &[RawMltFilter],
    entry_in_frame: i64,
    clip_dur_frames: i64,
    seq_fps: Rational,
    seq_width: u32,
    seq_height: u32,
    track_kind: TrackKind,
) {
    let fps_f = seq_fps.as_f64().max(1.0);
    let entry_in_sec = entry_in_frame as f64 / fps_f;
    let seq_w = seq_width.max(1) as f64;
    let seq_h = seq_height.max(1) as f64;

    struct ActiveMaskBlock {
        masks: Vec<MaskLayer>,
        first_effect_idx: usize,
        masked_grade: Option<LumetriData>,
    }

    let mut active_mask_block: Option<ActiveMaskBlock> = None;
    let mut unmasked_grade: Option<LumetriData> = None;

    let flush_mask_block = |block: ActiveMaskBlock, clip: &mut Clip| {
        if !block.masks.is_empty() {
            let mut attached = false;
            if clip.effects.len() > block.first_effect_idx {
                for eff in &mut clip.effects[block.first_effect_idx..] {
                    eff.masks.extend(block.masks.iter().cloned());
                }
                attached = true;
            }
            if let Some(mut mg) = block.masked_grade
                && (mg.has_primary_adjustments() || !mg.unmapped_controls.is_empty())
            {
                mg.masks.extend(block.masks.iter().cloned());
                mg.order = clip.lumetri_effects.len();
                clip.lumetri_effects.push(mg);
                attached = true;
            }
            if !attached {
                // Mask block with no inner effect — preserve masks on a rotoscoping EffectInstance
                clip.effects.push(EffectInstance {
                    id: format!("mask-block-{}", clip.effects.len() + 1),
                    match_name: "rotoscoping".to_string(),
                    display_name: "Rotoscoping Mask".to_string(),
                    category: EffectCategory::Keying,
                    media_kind: track_kind,
                    enabled: true,
                    is_intrinsic: false,
                    is_animated: block.masks.iter().any(MaskLayer::is_tracked),
                    parameters: Vec::new(),
                    masks: block.masks,
                });
            }
        } else if let Some(mut mg) = block.masked_grade
            && (mg.has_primary_adjustments() || !mg.unmapped_controls.is_empty())
        {
            mg.order = clip.lumetri_effects.len();
            clip.lumetri_effects.push(mg);
        }
    };

    for f in filters {
        if f.internal_added {
            continue;
        }
        let kid = f.kdenlive_id.to_ascii_lowercase();
        let svc = f.mlt_service.to_ascii_lowercase();

        // ── Mask Start / Mask Apply / Rotoscoping / Alphaspot ────────────────
        if (svc == "mask_start" || kid.starts_with("mask_start")) && track_kind == TrackKind::Video {
            if let Some(mut ug) = unmasked_grade.take()
                && (ug.has_primary_adjustments() || !ug.unmapped_controls.is_empty())
            {
                ug.order = clip.lumetri_effects.len();
                clip.lumetri_effects.push(ug);
            }
            if let Some(prev) = active_mask_block.take() {
                flush_mask_block(prev, clip);
            }
            let inner_filter = f
                .props
                .get("filter")
                .map(|s| s.to_ascii_lowercase())
                .unwrap_or_default();
            let parsed_mask = if inner_filter == "rotoscoping" || kid.contains("rotoscoping") {
                parse_rotoscoping_mask(
                    &f.props,
                    "filter.",
                    entry_in_frame,
                    seq_fps,
                    seq_w,
                    seq_h,
                    f.disabled,
                    "Rotoscoping Mask",
                )
            } else if inner_filter == "frei0r.alphaspot" || kid.contains("alphaspot") {
                parse_alphaspot_mask(
                    &f.props,
                    "filter.",
                    entry_in_sec,
                    seq_fps,
                    seq_w,
                    seq_h,
                    f.disabled,
                    "Alpha Shape Mask",
                    parse_mlt_scalar_keyframes,
                )
            } else {
                None
            };
            let mut masks = Vec::new();
            if let Some(m) = parsed_mask {
                masks.push(m);
            }
            active_mask_block = Some(ActiveMaskBlock {
                masks,
                first_effect_idx: clip.effects.len(),
                masked_grade: None,
            });
            continue;
        }

        if (svc == "mask_apply" || kid == "mask_apply") && track_kind == TrackKind::Video {
            if let Some(block) = active_mask_block.take() {
                flush_mask_block(block, clip);
            }
            continue;
        }

        if (svc == "rotoscoping" || kid == "rotoscoping")
            && track_kind == TrackKind::Video
            && let Some(mask) = parse_rotoscoping_mask(
                &f.props,
                "",
                entry_in_frame,
                seq_fps,
                seq_w,
                seq_h,
                f.disabled,
                "Rotoscoping",
            )
        {
            if let Some(block) = active_mask_block.as_mut() {
                block.masks.push(mask);
                continue;
            }
            clip.effects.push(EffectInstance {
                id: f.id.clone(),
                match_name: "rotoscoping".to_string(),
                display_name: "Rotoscoping".to_string(),
                category: EffectCategory::Keying,
                media_kind: track_kind,
                enabled: !f.disabled,
                is_intrinsic: false,
                is_animated: mask.is_tracked(),
                parameters: Vec::new(),
                masks: vec![mask],
            });
            continue;
        }

        if (svc == "frei0r.alphaspot" || kid == "frei0r.alphaspot")
            && track_kind == TrackKind::Video
            && let Some(mask) = parse_alphaspot_mask(
                &f.props,
                "",
                entry_in_sec,
                seq_fps,
                seq_w,
                seq_h,
                f.disabled,
                "Alpha Shape",
                parse_mlt_scalar_keyframes,
            )
        {
            if let Some(block) = active_mask_block.as_mut() {
                block.masks.push(mask);
                continue;
            }
            clip.effects.push(EffectInstance {
                id: f.id.clone(),
                match_name: "frei0r.alphaspot".to_string(),
                display_name: "Alpha Shapes".to_string(),
                category: EffectCategory::Keying,
                media_kind: track_kind,
                enabled: !f.disabled,
                is_intrinsic: false,
                is_animated: mask.is_tracked(),
                parameters: Vec::new(),
                masks: vec![mask],
            });
            continue;
        }

        // Fade In / Fade Out handles (audio & video)
        if kid == "fadein" || kid == "fade_from_black" {
            if !f.disabled
                && let (Some(fin), Some(fout)) = (
                    f.in_raw
                        .as_deref()
                        .and_then(|s| parse_mlt_time_to_frames(s, seq_fps)),
                    f.out_raw
                        .as_deref()
                        .and_then(|s| parse_mlt_time_to_frames(s, seq_fps)),
                )
            {
                let dur = fout.saturating_sub(fin).saturating_add(1).clamp(0, clip_dur_frames);
                if dur > 0 {
                    clip.fade_in_frames = dur;
                }
            }
            continue;
        }
        if kid == "fadeout" || kid == "fade_to_black" {
            if !f.disabled
                && let (Some(fin), Some(fout)) = (
                    f.in_raw
                        .as_deref()
                        .and_then(|s| parse_mlt_time_to_frames(s, seq_fps)),
                    f.out_raw
                        .as_deref()
                        .and_then(|s| parse_mlt_time_to_frames(s, seq_fps)),
                )
            {
                let dur = fout.saturating_sub(fin).saturating_add(1).clamp(0, clip_dur_frames);
                if dur > 0 {
                    clip.fade_out_frames = dur;
                }
            }
            continue;
        }

        // Audio Volume (`volume` filter with `level` in dB)
        if (kid == "volume" || svc == "volume") && track_kind == TrackKind::Audio {
            if !f.disabled
                && let Some(level_raw) = f.props.get("level")
            {
                let kfs = parse_mlt_scalar_keyframes(level_raw, entry_in_sec, seq_fps);
                if kfs.len() == 1 {
                    clip.volume_db = kfs[0].value;
                } else if kfs.len() > 1 {
                    clip.volume_db = kfs[0].value;
                    clip.volume_keyframes = kfs;
                }
            }
            continue;
        }

        // Audio Pan (`panner` / `stereo_panner` / `audiobalance`)
        if (kid == "panner"
            || svc == "panner"
            || kid == "stereo_panner"
            || kid == "audiobalance"
            || svc == "audiobalance")
            && track_kind == TrackKind::Audio
        {
            if !f.disabled
                && let Some(start_raw) = f.props.get("start")
            {
                let kfs = parse_mlt_scalar_keyframes(start_raw, entry_in_sec, seq_fps);
                let mapped: Vec<ScalarKeyframe> = kfs
                    .into_iter()
                    .map(|k| ScalarKeyframe {
                        time_sec: k.time_sec,
                        value: ((k.value - 0.5) * 200.0).clamp(-100.0, 100.0),
                        interpolation: Default::default(),
                    })
                    .collect();
                if mapped.len() == 1 {
                    clip.pan = mapped[0].value;
                } else if mapped.len() > 1 {
                    clip.pan = mapped[0].value;
                    clip.pan_keyframes = mapped;
                }
            }
            continue;
        }

        // Audio Pitch Shift (`rbpitch` / `rboctaveshift` — `rbpitchscale.xml` & `rboctaveshift.xml`)
        if (svc == "rbpitch" || kid == "rbpitch" || kid == "rboctaveshift")
            && track_kind == TrackKind::Audio
        {
            if !f.disabled {
                if let Some(ps) = f
                    .props
                    .get("pitchscale")
                    .and_then(|s| parse_first_mlt_scalar(s, entry_in_sec, seq_fps))
                    && ps > 0.0
                {
                    clip.pitch_semitones = (12.0 * ps.log2()).clamp(-24.0, 24.0);
                } else if let Some(oct) = f
                    .props
                    .get("octaveshift")
                    .and_then(|s| parse_first_mlt_scalar(s, entry_in_sec, seq_fps))
                {
                    clip.pitch_semitones = (12.0 * oct).clamp(-24.0, 24.0);
                }
            }
            continue;
        }

        // Video Transform (`qtblend` / `affine`)
        if (kid == "qtblend" || svc == "qtblend" || kid == "affine" || svc == "affine")
            && track_kind == TrackKind::Video
        {
            if !f.disabled {
                apply_qtblend_transform(clip, f, entry_in_sec, seq_fps, seq_w, seq_h);
            }
            continue;
        }

        // Video Flip H / Flip V
        if (kid == "avfilter.hflip" || svc == "avfilter.hflip") && track_kind == TrackKind::Video {
            if !f.disabled {
                clip.motion.flip_h = !clip.motion.flip_h;
            }
            continue;
        }
        if (kid == "avfilter.vflip" || svc == "avfilter.vflip") && track_kind == TrackKind::Video {
            if !f.disabled {
                clip.motion.flip_v = !clip.motion.flip_v;
            }
            continue;
        }
        if (kid == "mirror" || svc == "mirror") && track_kind == TrackKind::Video {
            if !f.disabled {
                match f
                    .props
                    .get("mirror")
                    .map(|s| s.trim().to_ascii_lowercase())
                    .as_deref()
                {
                    Some("horizontal" | "flip") => clip.motion.flip_h = !clip.motion.flip_h,
                    Some("vertical" | "flop") => clip.motion.flip_v = !clip.motion.flip_v,
                    _ => {}
                }
            }
            continue;
        }

        // Video Crop (`crop` / `qtcrop`)
        if (kid == "crop" || svc == "crop") && track_kind == TrackKind::Video {
            if !f.disabled {
                let sw = clip.source_width.max(seq_width).max(1) as f64;
                let sh = clip.source_height.max(seq_height).max(1) as f64;
                if let Some(v) = f.props.get("left").and_then(|s| parse_f64_locale(s)) {
                    clip.motion.crop_left = (v / sw * 100.0).clamp(0.0, 100.0);
                }
                if let Some(v) = f.props.get("right").and_then(|s| parse_f64_locale(s)) {
                    clip.motion.crop_right = (v / sw * 100.0).clamp(0.0, 100.0);
                }
                if let Some(v) = f.props.get("top").and_then(|s| parse_f64_locale(s)) {
                    clip.motion.crop_top = (v / sh * 100.0).clamp(0.0, 100.0);
                }
                if let Some(v) = f.props.get("bottom").and_then(|s| parse_f64_locale(s)) {
                    clip.motion.crop_bottom = (v / sh * 100.0).clamp(0.0, 100.0);
                }
            }
            continue;
        }
        if (kid == "qtcrop" || svc == "qtcrop") && track_kind == TrackKind::Video {
            if !f.disabled
                && let Some(rect_raw) = f.props.get("rect")
            {
                apply_qtcrop_rect(clip, rect_raw, entry_in_sec, seq_fps, seq_w, seq_h);
            }
            continue;
        }

        // ── Structured Color Grading Filters -> LumetriData ──────────────────
        if track_kind == TrackKind::Video
            && is_kdenlive_structured_color_filter(&svc, &kid, &f.props)
        {
            if !f.disabled {
                let target_grade = if let Some(block) = active_mask_block.as_mut() {
                    block.masked_grade.get_or_insert_with(|| LumetriData {
                        order: 0,
                        display_name: "Kdenlive Color Grade".to_string(),
                        ..Default::default()
                    })
                } else {
                    unmasked_grade.get_or_insert_with(|| LumetriData {
                        order: 0,
                        display_name: "Kdenlive Color Grade".to_string(),
                        ..Default::default()
                    })
                };
                apply_kdenlive_color_filter(target_grade, f, &svc, &kid, entry_in_sec, seq_fps);
            }
            continue;
        }

        // General / App Effect -> EffectInstance
        let mut parameters = Vec::new();
        let mut is_animated = false;
        for (k, v) in &f.props {
            if matches!(
                k.as_str(),
                "mlt_service"
                    | "kdenlive_id"
                    | "kdenlive:collapsed"
                    | "kdenlive:kfrhidden"
                    | "kdenlive:bin-disabled"
                    | "disable"
                    | "internal_added"
            ) {
                continue;
            }
            let anim = v.contains(';') && v.contains('=');
            is_animated |= anim;
            parameters.push(EffectParameter {
                id: k.clone(),
                name: k.clone(),
                value: v.clone(),
                is_animated: anim,
            });
        }

        let match_name = if !f.kdenlive_id.is_empty() {
            f.kdenlive_id.clone()
        } else {
            f.mlt_service.clone()
        };
        let (display_name, category) = classify_kdenlive_effect(&match_name, track_kind);

        clip.effects.push(EffectInstance {
            id: f.id.clone(),
            match_name,
            display_name,
            category,
            media_kind: track_kind,
            enabled: !f.disabled,
            is_intrinsic: false,
            is_animated,
            parameters,
            masks: Vec::new(),
        });
    }

    if let Some(block) = active_mask_block.take() {
        flush_mask_block(block, clip);
    }
    if let Some(mut grade) = unmasked_grade
        && (grade.has_primary_adjustments() || !grade.unmapped_controls.is_empty())
    {
        grade.order = clip.lumetri_effects.len();
        clip.lumetri_effects.push(grade);
    }
}

fn parse_first_mlt_scalar(raw: &str, entry_in_sec: f64, seq_fps: Rational) -> Option<f64> {
    parse_mlt_scalar_keyframes(raw, entry_in_sec, seq_fps)
        .first()
        .map(|k| k.value)
}

fn is_kdenlive_structured_color_filter(
    svc: &str,
    kid: &str,
    props: &BTreeMap<String, String>,
) -> bool {
    match (svc, kid) {
        ("lift_gamma_gain", _)
        | (_, "lift_gamma_gain")
        | ("avfilter.exposure", _)
        | (_, "avfilter.exposure")
        | ("avfilter.eq", _)
        | (_, "avfilter.eq")
        | ("frei0r.saturat0r", _)
        | (_, "frei0r.saturat0r")
        | ("avfilter.colortemperature", _)
        | (_, "avfilter.colortemperature")
        | ("frei0r.colgate", _)
        | (_, "frei0r.colgate")
        | ("avfilter.vibrance", _)
        | (_, "avfilter.vibrance")
        | ("avfilter.unsharp", _)
        | (_, "avfilter.unsharp")
        | ("avfilter.colorbalance", _)
        | (_, "avfilter.colorbalance")
        | ("avfilter.curves", _)
        | (_, "avfilter.curves")
        | ("avfilter.lut3d", _)
        | (_, "avfilter.lut3d") => true,
        ("frei0r.curves", "frei0r.bezier_curves") | (_, "frei0r.bezier_curves") => {
            // Channel 0.3 is Alpha (not luma/RGB color); leave it as a raw EffectInstance.
            let ch = props
                .get("0")
                .and_then(|s| parse_f64_locale(s))
                .unwrap_or(0.5);
            (ch - 0.3).abs() >= 0.05
        }
        ("avfilter.huesaturation", _) | (_, "avfilter.huesaturation") => match props.get("av.colors")
        {
            None => true,
            Some(s) => {
                let trimmed = s.trim();
                trimmed.is_empty()
                    || trimmed
                        .split(['+', '|', ',', ' '])
                        .any(|tok| tok.trim().eq_ignore_ascii_case("a"))
            }
        },
        _ => false,
    }
}

fn apply_kdenlive_color_filter(
    grade: &mut LumetriData,
    f: &RawMltFilter,
    svc: &str,
    kid: &str,
    entry_in_sec: f64,
    seq_fps: Rational,
) {
    let mut animated = false;
    let mut get_val = |k: &str| -> Option<f64> {
        let raw = f.props.get(k)?;
        let kfs = parse_mlt_scalar_keyframes(raw, entry_in_sec, seq_fps);
        if kfs.len() > 1 {
            animated = true;
        }
        kfs.first().map(|kf| kf.value)
    };

    if svc == "lift_gamma_gain" || kid == "lift_gamma_gain" {
        let lr = get_val("lift_r").unwrap_or(0.0);
        let lg = get_val("lift_g").unwrap_or(0.0);
        let lb = get_val("lift_b").unwrap_or(0.0);
        if let Some(w) = rgb_deltas_to_color_wheel([lr, lg, lb]) {
            grade.shadows_wheel = Some(w);
        }
        let gr = get_val("gamma_r").unwrap_or(1.0) - 1.0;
        let gg = get_val("gamma_g").unwrap_or(1.0) - 1.0;
        let gb = get_val("gamma_b").unwrap_or(1.0) - 1.0;
        if let Some(w) = rgb_deltas_to_color_wheel([gr, gg, gb]) {
            grade.midtones_wheel = Some(w);
        }
        let hr = get_val("gain_r").unwrap_or(1.0) - 1.0;
        let hg = get_val("gain_g").unwrap_or(1.0) - 1.0;
        let hb = get_val("gain_b").unwrap_or(1.0) - 1.0;
        if let Some(w) = rgb_deltas_to_color_wheel([hr, hg, hb]) {
            grade.highlights_wheel = Some(w);
        }
    } else if svc == "avfilter.exposure" || kid == "avfilter.exposure" {
        if let Some(exp) = get_val("av.exposure")
            && exp.abs() > 1e-5
        {
            grade.exposure = Some(exp);
        }
        if let Some(blk) = get_val("av.black")
            && blk.abs() > 1e-5
        {
            grade.blacks = Some((blk * 100.0).clamp(-100.0, 100.0));
        }
    } else if svc == "avfilter.eq" || kid == "avfilter.eq" {
        if let Some(c) = get_val("av.contrast")
            && (c - 1.0).abs() > 1e-4
        {
            grade.contrast = Some(((c - 1.0) * 100.0).clamp(-100.0, 200.0));
        }
        if let Some(b) = get_val("av.brightness")
            && b.abs() > 1e-4
            && grade.exposure.is_none()
        {
            grade.exposure = Some((b * 3.0).clamp(-4.0, 4.0));
        }
        if let Some(s) = get_val("av.saturation")
            && (s - 1.0).abs() > 1e-4
        {
            grade.saturation = Some((s * 100.0).clamp(0.0, 500.0));
        }
        if let Some(g) = get_val("av.gamma")
            && (g - 1.0).abs() > 1e-4
            && grade.midtones_wheel.is_none()
        {
            let d = g - 1.0;
            grade.midtones_wheel = rgb_deltas_to_color_wheel([d, d, d]);
        }
    } else if svc == "frei0r.saturat0r" || kid == "frei0r.saturat0r" {
        if let Some(s) = get_val("Saturation") {
            let pct = (s / 0.125 * 100.0).clamp(0.0, 500.0);
            if (pct - 100.0).abs() > 0.1 {
                grade.saturation = Some(pct);
            }
        }
    } else if svc == "avfilter.colortemperature" || kid == "avfilter.colortemperature" {
        if let Some(temp_k) = get_val("av.temperature")
            && (temp_k - 6500.0).abs() > 1.0
        {
            grade.temperature = Some(((6500.0 - temp_k) / 35.0).clamp(-100.0, 100.0));
        }
    } else if svc == "frei0r.colgate" || kid == "frei0r.colgate" {
        if let Some(norm) = get_val("Color Temperature") {
            let temp_k = norm * 15_000.0;
            if (temp_k - 6500.0).abs() > 1.0 {
                grade.temperature = Some(((temp_k - 6500.0) / 35.0).clamp(-100.0, 100.0));
            }
        }
    } else if svc == "avfilter.vibrance" || kid == "avfilter.vibrance" {
        if let Some(v) = get_val("av.intensity")
            && v.abs() > 1e-4
        {
            grade.vibrance = Some((v * 50.0).clamp(-100.0, 100.0));
        }
    } else if svc == "avfilter.unsharp" || kid == "avfilter.unsharp" {
        if let Some(la) = get_val("av.la").or_else(|| get_val("av.luma_amount"))
            && la.abs() > 1e-4
        {
            grade.sharpen = Some((la / 1.5 * 100.0).clamp(-100.0, 100.0));
        }
    } else if svc == "avfilter.huesaturation" || kid == "avfilter.huesaturation" {
        if let Some(h) = get_val("av.hue")
            && h.abs() > 1e-4
        {
            grade.hue = Some(h.clamp(-180.0, 180.0));
        }
        if let Some(s) = get_val("av.saturation").or_else(|| get_val("av.sat"))
            && s.abs() > 1e-4
            && grade.saturation.is_none()
        {
            grade.saturation = Some(((1.0 + s) * 100.0).clamp(0.0, 200.0));
        }
    } else if svc == "avfilter.colorbalance" || kid == "avfilter.colorbalance" {
        let s = [
            get_val("av.rs").unwrap_or(0.0),
            get_val("av.gs").unwrap_or(0.0),
            get_val("av.bs").unwrap_or(0.0),
        ];
        if let Some(w) = rgb_deltas_to_color_wheel(s)
            && grade.shadows_wheel.is_none()
        {
            grade.shadows_wheel = Some(w);
        }
        let m = [
            get_val("av.rm").unwrap_or(0.0),
            get_val("av.gm").unwrap_or(0.0),
            get_val("av.bm").unwrap_or(0.0),
        ];
        if let Some(w) = rgb_deltas_to_color_wheel(m)
            && grade.midtones_wheel.is_none()
        {
            grade.midtones_wheel = Some(w);
        }
        let h = [
            get_val("av.rh").unwrap_or(0.0),
            get_val("av.gh").unwrap_or(0.0),
            get_val("av.bh").unwrap_or(0.0),
        ];
        if let Some(w) = rgb_deltas_to_color_wheel(h)
            && grade.highlights_wheel.is_none()
        {
            grade.highlights_wheel = Some(w);
        }
    } else if svc == "avfilter.curves" || kid == "avfilter.curves" {
        for (prop_k, ch_slot) in [
            ("av.master", 0u8),
            ("av.m", 0u8),
            ("av.all", 0u8),
            ("av.r", 1u8),
            ("av.red", 1u8),
            ("av.g", 2u8),
            ("av.green", 2u8),
            ("av.b", 3u8),
            ("av.blue", 3u8),
        ] {
            if let Some(raw) = f.props.get(prop_k) {
                let pts = parse_avfilter_curve_points(raw);
                if pts.len() >= 2 {
                    let c = curves_mut(grade);
                    match ch_slot {
                        0 => c.luma = pts,
                        1 => c.red = pts,
                        2 => c.green = pts,
                        _ => c.blue = pts,
                    }
                }
            }
        }
    } else if kid == "frei0r.bezier_curves" || svc == "frei0r.curves" {
        if let Some(raw) = f.props.get("5") {
            let ch = f
                .props
                .get("0")
                .and_then(|s| parse_f64_locale(s))
                .unwrap_or(0.5);
            // Skip channel 0.3 (Alpha) so it never overwrites luma curves.
            if (ch - 0.3).abs() >= 0.05 {
                let pts = parse_frei0r_bezier_curve(raw);
                if pts.len() >= 2 {
                    let c = curves_mut(grade);
                    if (ch - 0.0).abs() < 0.05 {
                        c.red = pts;
                    } else if (ch - 0.1).abs() < 0.05 {
                        c.green = pts;
                    } else if (ch - 0.2).abs() < 0.05 {
                        c.blue = pts;
                    } else {
                        c.luma = pts;
                    }
                }
            }
        }
    } else if svc == "avfilter.lut3d" || kid == "avfilter.lut3d" {
        let lut_name = f
            .props
            .get("av.file")
            .and_then(|p| Path::new(p).file_name().and_then(|s| s.to_str()))
            .filter(|s| !s.is_empty())
            .unwrap_or("3D LUT");
        grade.unmapped_controls.push(format!("LUT: {lut_name}"));
    }
    if animated {
        grade.is_animated = true;
    }
}

fn apply_qtcrop_rect(
    clip: &mut Clip,
    rect_raw: &str,
    entry_in_sec: f64,
    seq_fps: Rational,
    seq_w: f64,
    seq_h: f64,
) {
    let mut cl_kfs = Vec::new();
    let mut cr_kfs = Vec::new();
    let mut ct_kfs = Vec::new();
    let mut cb_kfs = Vec::new();
    for (time_sec, val_part) in parse_mlt_keyframe_segments(rect_raw, entry_in_sec, seq_fps) {
        let nums: Vec<&str> = val_part.split_whitespace().collect();
        if nums.len() >= 4 {
            let parse_dim = |tok: &str, axis: f64| -> Option<f64> {
                if let Some(pct) = tok.strip_suffix('%') {
                    parse_f64_locale(pct).map(|p| p / 100.0 * axis)
                } else {
                    parse_f64_locale(tok)
                }
            };
            if let (Some(x), Some(y), Some(w), Some(h)) = (
                parse_dim(nums[0], seq_w),
                parse_dim(nums[1], seq_h),
                parse_dim(nums[2], seq_w),
                parse_dim(nums[3], seq_h),
            ) {
                let left = (x / seq_w * 100.0).clamp(0.0, 100.0);
                let right = ((seq_w - (x + w)) / seq_w * 100.0).clamp(0.0, 100.0);
                let top = (y / seq_h * 100.0).clamp(0.0, 100.0);
                let bottom = ((seq_h - (y + h)) / seq_h * 100.0).clamp(0.0, 100.0);
                cl_kfs.push(ScalarKeyframe { time_sec, value: left, interpolation: Default::default() });
                cr_kfs.push(ScalarKeyframe { time_sec, value: right, interpolation: Default::default() });
                ct_kfs.push(ScalarKeyframe { time_sec, value: top, interpolation: Default::default() });
                cb_kfs.push(ScalarKeyframe { time_sec, value: bottom, interpolation: Default::default() });
            }
        }
    }
    if let Some(first) = cl_kfs.first() {
        clip.motion.crop_left = first.value;
    }
    if let Some(first) = cr_kfs.first() {
        clip.motion.crop_right = first.value;
    }
    if let Some(first) = ct_kfs.first() {
        clip.motion.crop_top = first.value;
    }
    if let Some(first) = cb_kfs.first() {
        clip.motion.crop_bottom = first.value;
    }
    if cl_kfs.len() > 1 && cl_kfs.windows(2).any(|w| (w[0].value - w[1].value).abs() > 1e-4) {
        clip.motion.crop_left_keyframes = cl_kfs;
        clip.motion.has_keyframes = true;
    }
    if cr_kfs.len() > 1 && cr_kfs.windows(2).any(|w| (w[0].value - w[1].value).abs() > 1e-4) {
        clip.motion.crop_right_keyframes = cr_kfs;
        clip.motion.has_keyframes = true;
    }
    if ct_kfs.len() > 1 && ct_kfs.windows(2).any(|w| (w[0].value - w[1].value).abs() > 1e-4) {
        clip.motion.crop_top_keyframes = ct_kfs;
        clip.motion.has_keyframes = true;
    }
    if cb_kfs.len() > 1 && cb_kfs.windows(2).any(|w| (w[0].value - w[1].value).abs() > 1e-4) {
        clip.motion.crop_bottom_keyframes = cb_kfs;
        clip.motion.has_keyframes = true;
    }
}

fn apply_qtblend_transform(
    clip: &mut Clip,
    f: &RawMltFilter,
    entry_in_sec: f64,
    seq_fps: Rational,
    seq_w: f64,
    seq_h: f64,
) {
    let rect_raw = f
        .props
        .get("rect")
        .or_else(|| f.props.get("transition.rect"));

    if let Some(raw) = rect_raw {
        let mut pos_kfs: Vec<PointKeyframe> = Vec::new();
        let mut sx_kfs: Vec<ScalarKeyframe> = Vec::new();
        let mut sy_kfs: Vec<ScalarKeyframe> = Vec::new();
        let mut op_kfs: Vec<ScalarKeyframe> = Vec::new();

        for (time_sec, val_part) in parse_mlt_keyframe_segments(raw, entry_in_sec, seq_fps) {
            let nums: Vec<&str> = val_part.split_whitespace().collect();
            if nums.len() >= 4 {
                let parse_dim = |tok: &str, axis: f64| -> Option<f64> {
                    if let Some(pct) = tok.strip_suffix('%') {
                        parse_f64_locale(pct).map(|p| p / 100.0 * axis)
                    } else {
                        parse_f64_locale(tok)
                    }
                };
                if let (Some(x), Some(y), Some(w), Some(h)) = (
                    parse_dim(nums[0], seq_w),
                    parse_dim(nums[1], seq_h),
                    parse_dim(nums[2], seq_w),
                    parse_dim(nums[3], seq_h),
                ) {
                    let cx = x + w * 0.5;
                    let cy = y + h * 0.5;
                    let px = cx / seq_w - 0.5;
                    let py = -(cy / seq_h - 0.5);
                    let sx = (w / seq_w) * 100.0;
                    let sy = (h / seq_h) * 100.0;

                    pos_kfs.push(PointKeyframe {
                        time_sec,
                        x: px,
                        y: py,
                        interpolation: Default::default(),
                    });
                    sx_kfs.push(ScalarKeyframe {
                        time_sec,
                        value: sx,
                        interpolation: Default::default(),
                    });
                    sy_kfs.push(ScalarKeyframe {
                        time_sec,
                        value: sy,
                        interpolation: Default::default(),
                    });

                    if let Some(op_tok) = nums.get(4)
                        && let Some(op_val) = parse_dim(op_tok, 100.0)
                    {
                        let op_pct = if op_val <= 1.0 + 1e-6 && !op_tok.ends_with('%') {
                            (op_val * 100.0).clamp(0.0, 100.0)
                        } else {
                            op_val.clamp(0.0, 100.0)
                        };
                        op_kfs.push(ScalarKeyframe {
                            time_sec,
                            value: op_pct,
                            interpolation: Default::default(),
                        });
                    }
                }
            }
        }

        if let Some(first) = pos_kfs.first() {
            clip.motion.position_x = first.x;
            clip.motion.position_y = first.y;
        }
        if pos_kfs.len() > 1 && pos_kfs.windows(2).any(|w| (w[0].x - w[1].x).abs() > 1e-5 || (w[0].y - w[1].y).abs() > 1e-5) {
            clip.motion.position_keyframes = pos_kfs;
            clip.motion.has_keyframes = true;
        }

        let any_non_uniform = sx_kfs
            .iter()
            .zip(sy_kfs.iter())
            .any(|(x, y)| (x.value - y.value).abs() > 0.05);
        if let (Some(fx), Some(fy)) = (sx_kfs.first(), sy_kfs.first()) {
            clip.motion.scale = fx.value;
            if any_non_uniform {
                clip.motion.scale_y = Some(fy.value);
            }
        }
        let sx_varies =
            sx_kfs.len() > 1 && sx_kfs.windows(2).any(|w| (w[0].value - w[1].value).abs() > 1e-4);
        let sy_varies =
            sy_kfs.len() > 1 && sy_kfs.windows(2).any(|w| (w[0].value - w[1].value).abs() > 1e-4);
        if sx_varies {
            clip.motion.scale_keyframes = sx_kfs;
            clip.motion.has_keyframes = true;
        }
        if sy_varies || (any_non_uniform && sx_varies && sy_kfs.len() > 1) {
            clip.motion.scale_y_keyframes = sy_kfs;
            clip.motion.has_keyframes = true;
        }

        if let Some(fo) = op_kfs.first() {
            clip.opacity = fo.value;
        }
        if op_kfs.len() > 1 && op_kfs.windows(2).any(|w| (w[0].value - w[1].value).abs() > 1e-4) {
            clip.opacity_keyframes = op_kfs;
        }
    }

    if let Some(rot_raw) = f
        .props
        .get("rotation")
        .or_else(|| f.props.get("transition.fix_rotate_x"))
    {
        let rot_kfs = parse_mlt_scalar_keyframes(rot_raw, entry_in_sec, seq_fps);
        if let Some(first) = rot_kfs.first() {
            clip.motion.rotation = first.value;
        }
        if rot_kfs.len() > 1 && rot_kfs.windows(2).any(|w| (w[0].value - w[1].value).abs() > 1e-4) {
            clip.motion.rotation_keyframes = rot_kfs;
            clip.motion.has_keyframes = true;
        }
    }

    // Rotation / transform anchor point (`rotate_anchor`, Kdenlive 1.1 patchversion 1 / qtblend v2+):
    // Normalized [0..1] (or `0%..100%`) top-to-bottom (+Y down) where (0.5, 0.5) is center;
    // mapped to canonical centered anchor coords (+X right, +Y down).
    if let Some(anchor_raw) = f.props.get("rotate_anchor") {
        let parse_norm = |tok: &str| -> Option<f64> {
            if let Some(pct) = tok.strip_suffix('%') {
                parse_f64_locale(pct).map(|p| p / 100.0)
            } else {
                parse_f64_locale(tok)
            }
        };
        let mut anchor_kfs: Vec<PointKeyframe> = Vec::new();
        for (time_sec, val_part) in parse_mlt_keyframe_segments(anchor_raw, entry_in_sec, seq_fps) {
            let nums: Vec<&str> = val_part.split_whitespace().collect();
            if nums.len() >= 2
                && let (Some(ax), Some(ay)) = (parse_norm(nums[0]), parse_norm(nums[1]))
            {
                anchor_kfs.push(PointKeyframe {
                    time_sec,
                    x: ax - 0.5,
                    y: ay - 0.5,
                    interpolation: Default::default(),
                });
            }
        }
        if let Some(first) = anchor_kfs.first() {
            clip.motion.anchor_x = first.x;
            clip.motion.anchor_y = first.y;
        }
        if anchor_kfs.len() > 1
            && anchor_kfs
                .windows(2)
                .any(|w| (w[0].x - w[1].x).abs() > 1e-5 || (w[0].y - w[1].y).abs() > 1e-5)
        {
            clip.motion.anchor_keyframes = anchor_kfs;
            clip.motion.has_keyframes = true;
        }
    }

    // Blend mode on qtblend (`compositing` integer enum in Qt QPainter::CompositionMode)
    if let Some(comp) = f.props.get("compositing").and_then(|s| s.parse::<i64>().ok())
        && let Some(bm) = map_qtblend_compositing(comp)
        && !bm.is_normal()
    {
        clip.blend_mode = bm;
    }
}

fn map_qtblend_compositing(code: i64) -> Option<BlendMode> {
    // MLT qtblend `compositing` maps directly to Qt QPainter::CompositionMode
    match code {
        0 => Some(BlendMode::Normal),
        12 => Some(BlendMode::LinearDodgeAdd), // Plus
        13 => Some(BlendMode::Multiply),
        14 => Some(BlendMode::Screen),
        15 => Some(BlendMode::Overlay),
        16 => Some(BlendMode::Darken),
        17 => Some(BlendMode::Lighten),
        18 => Some(BlendMode::ColorDodge),
        19 => Some(BlendMode::ColorBurn),
        20 => Some(BlendMode::HardLight),
        21 => Some(BlendMode::SoftLight),
        22 => Some(BlendMode::Difference),
        23 => Some(BlendMode::Exclusion),
        _ => None,
    }
}

fn parse_mlt_keyframe_segments<'a>(
    raw: &'a str,
    entry_in_sec: f64,
    fps: Rational,
) -> Vec<(f64, &'a str)> {
    let mut parsed: Vec<(Option<f64>, &'a str)> = Vec::new();
    for seg in raw.split(';').map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(eq_idx) = seg.find('=') {
            let (t_raw, _modifier) = strip_mlt_keyframe_modifier(&seg[..eq_idx]);
            let v_raw = seg[eq_idx + 1..].trim();
            let abs_t = parse_mlt_time_to_secs(t_raw, fps).unwrap_or(0.0);
            parsed.push((Some(abs_t), v_raw));
        } else {
            parsed.push((None, seg));
        }
    }
    if parsed.is_empty() {
        return Vec::new();
    }
    // Decide clip-absolute vs clip-relative origin ONCE across the entire property so pre-in
    // keyframes never teleport into the middle of the clip or collide with in-range keyframes.
    let max_timed = parsed
        .iter()
        .filter_map(|(t, _)| *t)
        .fold(f64::NEG_INFINITY, f64::max);
    let is_clip_absolute = entry_in_sec > 1e-3 && max_timed.is_finite() && max_timed >= entry_in_sec - 1e-3;
    let origin = if is_clip_absolute { entry_in_sec } else { 0.0 };

    let mut timed: Vec<(f64, &'a str)> = parsed
        .into_iter()
        .map(|(t, v)| (t.unwrap_or(origin), v))
        .collect();
    timed.sort_by(|a, b| a.0.total_cmp(&b.0));

    if !is_clip_absolute {
        return timed
            .into_iter()
            .map(|(t, v)| (t.max(0.0), v))
            .collect();
    }

    let mut out: Vec<(f64, &'a str)> = Vec::with_capacity(timed.len());
    let mut latest_pre: Option<&'a str> = None;
    let mut has_at_origin = false;
    for (abs_t, v) in timed {
        if abs_t < origin - 1e-3 {
            latest_pre = Some(v);
        } else {
            let local_t = (abs_t - origin).max(0.0);
            if local_t <= 1e-3 {
                has_at_origin = true;
            }
            out.push((local_t, v));
        }
    }
    if !has_at_origin
        && let Some(pre_v) = latest_pre
    {
        out.insert(0, (0.0, pre_v));
    }
    out
}

fn parse_mlt_scalar_keyframes(
    raw: &str,
    entry_in_sec: f64,
    fps: Rational,
) -> Vec<ScalarKeyframe> {
    let mut out = Vec::new();
    for (time_sec, val_part) in parse_mlt_keyframe_segments(raw, entry_in_sec, fps) {
        if let Some(val) = parse_f64_locale(val_part) {
            out.push(ScalarKeyframe { time_sec, value: val, interpolation: Default::default() });
        }
    }
    out.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
    out
}

fn parse_mlt_time_map(raw: &str, fps: Rational) -> Vec<SpeedKeyframe> {
    let mut knots = Vec::new();
    for seg in raw.split(';').map(str::trim).filter(|s| !s.is_empty()) {
        let Some(eq_idx) = seg.find('=') else {
            continue;
        };
        let (t_clean, _modifier) = strip_mlt_keyframe_modifier(&seg[..eq_idx]);
        let v_raw = seg[eq_idx + 1..].trim();
        if let (Some(tl_sec), Some(src_sec)) =
            (parse_mlt_time_to_secs(t_clean, fps), parse_f64_locale(v_raw))
        {
            knots.push(SpeedKeyframe::linear(tl_sec, src_sec));
        }
    }
    knots.sort_by(|a, b| a.timeline_sec.total_cmp(&b.timeline_sec));
    knots
}

fn classify_kdenlive_effect(match_name: &str, track_kind: TrackKind) -> (String, EffectCategory) {
    let lower = match_name.to_ascii_lowercase();
    let (friendly, cat) = match lower.as_str() {
        "avfilter.gblur" | "frei0r.iirblur" | "frei0r.squareblur" | "box_blur" => {
            ("Gaussian Blur", EffectCategory::Blur)
        }
        "frei0r.pixeliz0r" => ("Pixelize (Mosaic)", EffectCategory::Stylize),
        "frei0r.coloradj_rgb" => ("RGB Adjustment", EffectCategory::Color),
        "lift_gamma_gain" => ("Lift/Gamma/Gain", EffectCategory::Color),
        "frei0r.levels" | "avfilter.eq" | "brightness" | "gamma" | "saturation"
        | "frei0r.saturat0r" | "frei0r.colorbalance" | "avfilter.lut3d" | "frei0r.curves" => {
            (match_name, EffectCategory::Color)
        }
        "frei0r.select0r" | "chroma" | "chroma_hold" | "frei0r.bluescreen0r" => {
            ("Chroma Key", EffectCategory::Keying)
        }
        "vidstab" => ("Vidstab Stabilize", EffectCategory::Stabilization),
        "frei0r.sharpness" | "avfilter.unsharp" => ("Sharpen", EffectCategory::Stylize),
        "frei0r.vignette" | "vignette" => ("Vignette", EffectCategory::Stylize),
        "frei0r.defish0r" | "avfilter.lenscorrection" => ("Lens Correction", EffectCategory::Distort),
        _ => {
            let c = if track_kind == TrackKind::Audio {
                EffectCategory::Audio
            } else if lower.contains("blur") {
                EffectCategory::Blur
            } else if lower.contains("color")
                || lower.contains("lut")
                || lower.contains("grade")
                || lower.contains("whitebalance")
                || lower.contains("hue")
            {
                EffectCategory::Color
            } else if lower.contains("key") || lower.contains("chroma") || lower.contains("alpha") {
                EffectCategory::Keying
            } else if lower.contains("stab") {
                EffectCategory::Stabilization
            } else if lower.contains("distort") || lower.contains("wave") || lower.contains("lens") {
                EffectCategory::Distort
            } else if lower.contains("eq")
                || lower.contains("comp")
                || lower.contains("reverb")
                || lower.contains("noise")
                || lower.contains("gain")
                || lower.starts_with("ladspa.")
            {
                EffectCategory::Audio
            } else {
                EffectCategory::Other
            };
            (match_name, c)
        }
    };
    (friendly.to_string(), cat)
}

fn map_mlt_transition(
    mlt_service: &str,
    kdenlive_id: &str,
    resource: &str,
    kind: TrackKind,
    start_frame: i64,
    end_frame: i64,
) -> Transition {
    let id_lower = kdenlive_id.to_ascii_lowercase();
    let svc_lower = mlt_service.to_ascii_lowercase();
    let (name, effect_id) = if kind == TrackKind::Audio || id_lower == "mix" || svc_lower == "mix" {
        (
            "Constant Power".to_string(),
            "AE.ADBE Constant Power".to_string(),
        )
    } else if id_lower == "dissolve" || (svc_lower == "luma" && resource.trim().is_empty()) {
        (
            "Cross Dissolve".to_string(),
            "AE.ADBE Cross Dissolve".to_string(),
        )
    } else if id_lower == "wipe" || (svc_lower == "luma" && !resource.trim().is_empty()) {
        ("Wipe".to_string(), format!("kdenlive.wipe:{resource}"))
    } else if id_lower == "slide" {
        ("Slide".to_string(), "kdenlive.slide".to_string())
    } else {
        let label = if !kdenlive_id.is_empty() {
            kdenlive_id
        } else if !mlt_service.is_empty() {
            mlt_service
        } else {
            "Cross Dissolve"
        };
        (label.to_string(), format!("kdenlive.{label}"))
    };
    Transition {
        name,
        effect_id,
        start_frame,
        end_frame,
        alignment: "center".to_string(),
        ..Default::default()
    }
}

/// Parse an MLT `color` producer `resource` string (e.g. `0xRRGGBBAA`, `#RRGGBB`, `#AARRGGBB`,
/// or a named CSS color) into `SolidColorData`.
fn parse_mlt_color_resource(raw: &str) -> SolidColorData {
    let s = raw.trim();
    if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        if hex.is_ascii()
            && hex.len() == 8
            && let (Ok(r), Ok(g), Ok(b), Ok(a)) = (
                u8::from_str_radix(&hex[0..2], 16),
                u8::from_str_radix(&hex[2..4], 16),
                u8::from_str_radix(&hex[4..6], 16),
                u8::from_str_radix(&hex[6..8], 16),
            )
        {
            return SolidColorData {
                color_rgb: [r, g, b],
                alpha: a as f64 / 255.0,
            };
        } else if hex.is_ascii()
            && hex.len() == 6
            && let (Ok(r), Ok(g), Ok(b)) = (
                u8::from_str_radix(&hex[0..2], 16),
                u8::from_str_radix(&hex[2..4], 16),
                u8::from_str_radix(&hex[4..6], 16),
            )
        {
            return SolidColorData {
                color_rgb: [r, g, b],
                alpha: 1.0,
            };
        }
    } else if let Some(hex) = s.strip_prefix('#') {
        if hex.is_ascii()
            && hex.len() == 8
            && let (Ok(a), Ok(r), Ok(g), Ok(b)) = (
                u8::from_str_radix(&hex[0..2], 16),
                u8::from_str_radix(&hex[2..4], 16),
                u8::from_str_radix(&hex[4..6], 16),
                u8::from_str_radix(&hex[6..8], 16),
            )
        {
            return SolidColorData {
                color_rgb: [r, g, b],
                alpha: a as f64 / 255.0,
            };
        } else if hex.is_ascii()
            && hex.len() == 6
            && let (Ok(r), Ok(g), Ok(b)) = (
                u8::from_str_radix(&hex[0..2], 16),
                u8::from_str_radix(&hex[2..4], 16),
                u8::from_str_radix(&hex[4..6], 16),
            )
        {
            return SolidColorData {
                color_rgb: [r, g, b],
                alpha: 1.0,
            };
        }
    }
    let rgb = match s.to_ascii_lowercase().as_str() {
        "white" => [255, 255, 255],
        "red" => [255, 0, 0],
        "green" => [0, 128, 0],
        "blue" => [0, 0, 255],
        "yellow" => [255, 255, 0],
        "cyan" => [0, 255, 255],
        "magenta" => [255, 0, 255],
        "gray" | "grey" => [128, 128, 128],
        _ => [0, 0, 0],
    };
    SolidColorData {
        color_rgb: rgb,
        alpha: 1.0,
    }
}

// ── Linked Clip Groups ───────────────────────────────────────────────────────

fn shift_scalar_keyframes_left(kfs: &mut Vec<ScalarKeyframe>, delta_sec: f64) {
    if kfs.is_empty() {
        return;
    }
    kfs.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
    let mut before: Option<ScalarKeyframe> = None;
    let mut after: Option<ScalarKeyframe> = None;
    for kf in kfs.iter() {
        if kf.time_sec < delta_sec - 1e-6 {
            before = Some(*kf);
        } else {
            after = Some(*kf);
            break;
        }
    }
    let boundary_kf = match (before, after) {
        (Some(b), Some(a)) if (a.time_sec - delta_sec).abs() >= 1e-6 => {
            let span = (a.time_sec - b.time_sec).max(1e-9);
            let frac = ((delta_sec - b.time_sec) / span).clamp(0.0, 1.0);
            Some(ScalarKeyframe {
                time_sec: 0.0,
                value: b.value + (a.value - b.value) * frac,
                interpolation: Default::default(),
            })
        }
        (Some(b), None) => Some(ScalarKeyframe {
            time_sec: 0.0,
            value: b.value,
            interpolation: Default::default(),
        }),
        _ => None,
    };
    let mut out = Vec::with_capacity(kfs.len() + 1);
    if let Some(bkf) = boundary_kf {
        out.push(bkf);
    }
    for mut kf in kfs.drain(..) {
        if kf.time_sec >= delta_sec - 1e-6 {
            kf.time_sec = (kf.time_sec - delta_sec).max(0.0);
            out.push(kf);
        }
    }
    *kfs = out;
}

fn shift_point_keyframes_left(kfs: &mut Vec<PointKeyframe>, delta_sec: f64) {
    if kfs.is_empty() {
        return;
    }
    kfs.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
    let mut before: Option<PointKeyframe> = None;
    let mut after: Option<PointKeyframe> = None;
    for kf in kfs.iter() {
        if kf.time_sec < delta_sec - 1e-6 {
            before = Some(*kf);
        } else {
            after = Some(*kf);
            break;
        }
    }
    let boundary_kf = match (before, after) {
        (Some(b), Some(a)) if (a.time_sec - delta_sec).abs() >= 1e-6 => {
            let span = (a.time_sec - b.time_sec).max(1e-9);
            let frac = ((delta_sec - b.time_sec) / span).clamp(0.0, 1.0);
            Some(PointKeyframe {
                time_sec: 0.0,
                x: b.x + (a.x - b.x) * frac,
                y: b.y + (a.y - b.y) * frac,
                interpolation: Default::default(),
            })
        }
        (Some(b), None) => Some(PointKeyframe {
            time_sec: 0.0,
            x: b.x,
            y: b.y,
            interpolation: Default::default(),
        }),
        _ => None,
    };
    let mut out = Vec::with_capacity(kfs.len() + 1);
    if let Some(bkf) = boundary_kf {
        out.push(bkf);
    }
    for mut kf in kfs.drain(..) {
        if kf.time_sec >= delta_sec - 1e-6 {
            kf.time_sec = (kf.time_sec - delta_sec).max(0.0);
            out.push(kf);
        }
    }
    *kfs = out;
}

fn shift_speed_keyframes_left(kfs: &mut Vec<SpeedKeyframe>, delta_sec: f64) {
    if kfs.is_empty() {
        return;
    }
    kfs.sort_by(|a, b| a.timeline_sec.total_cmp(&b.timeline_sec));
    let mut before: Option<SpeedKeyframe> = None;
    let mut after: Option<SpeedKeyframe> = None;
    for kf in kfs.iter() {
        if kf.timeline_sec < delta_sec - 1e-6 {
            before = Some(*kf);
        } else {
            after = Some(*kf);
            break;
        }
    }
    let boundary_kf = match (before, after) {
        (Some(b), Some(a)) if (a.timeline_sec - delta_sec).abs() >= 1e-6 => {
            let span = (a.timeline_sec - b.timeline_sec).max(1e-9);
            let frac = ((delta_sec - b.timeline_sec) / span).clamp(0.0, 1.0);
            Some(SpeedKeyframe {
                timeline_sec: 0.0,
                source_sec: b.source_sec + (a.source_sec - b.source_sec) * frac,
                ease_in_sec: 0.0,
                ease_out_sec: 0.0,
            })
        }
        (Some(b), None) => Some(SpeedKeyframe {
            timeline_sec: 0.0,
            source_sec: b.source_sec,
            ease_in_sec: 0.0,
            ease_out_sec: 0.0,
        }),
        _ => None,
    };
    let mut out = Vec::with_capacity(kfs.len() + 1);
    if let Some(bkf) = boundary_kf {
        out.push(bkf);
    }
    for mut kf in kfs.drain(..) {
        if kf.timeline_sec >= delta_sec - 1e-6 {
            kf.timeline_sec = (kf.timeline_sec - delta_sec).max(0.0);
            out.push(kf);
        }
    }
    *kfs = out;
}

fn shift_mask_keyframes_left(kfs: &mut Vec<nle_core::MaskKeyframe>, delta_sec: f64) {
    if kfs.is_empty() {
        return;
    }
    kfs.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
    let mut before: Option<nle_core::MaskKeyframe> = None;
    let mut after: Option<nle_core::MaskKeyframe> = None;
    for kf in kfs.iter() {
        if kf.time_sec < delta_sec - 1e-6 {
            before = Some(kf.clone());
        } else {
            after = Some(kf.clone());
            break;
        }
    }
    let boundary_kf = match (before, after) {
        (Some(b), Some(a)) if (a.time_sec - delta_sec).abs() >= 1e-6 => {
            let span = (a.time_sec - b.time_sec).max(1e-9);
            let frac = ((delta_sec - b.time_sec) / span).clamp(0.0, 1.0);
            let feather = match (b.feather, a.feather) {
                (Some(fb), Some(fa)) => Some(fb + (fa - fb) * frac),
                (Some(fb), None) => Some(fb),
                (None, Some(fa)) => Some(fa),
                (None, None) => None,
            };
            Some(nle_core::MaskKeyframe {
                time_sec: 0.0,
                center_x: b.center_x + (a.center_x - b.center_x) * frac,
                center_y: b.center_y + (a.center_y - b.center_y) * frac,
                radius_x: b.radius_x + (a.radius_x - b.radius_x) * frac,
                radius_y: b.radius_y + (a.radius_y - b.radius_y) * frac,
                rotation_deg: b.rotation_deg + (a.rotation_deg - b.rotation_deg) * frac,
                feather,
                homography: None,
            })
        }
        (Some(mut b), None) => {
            b.time_sec = 0.0;
            Some(b)
        }
        _ => None,
    };
    let mut out = Vec::with_capacity(kfs.len() + 1);
    if let Some(bkf) = boundary_kf {
        out.push(bkf);
    }
    for mut kf in kfs.drain(..) {
        if kf.time_sec >= delta_sec - 1e-6 {
            kf.time_sec = (kf.time_sec - delta_sec).max(0.0);
            out.push(kf);
        }
    }
    *kfs = out;
}

fn shift_clip_keyframes_left(clip: &mut Clip, delta_sec: f64, delta_src_frames: i64) {
    if delta_src_frames > 0 {
        clip.markers.retain_mut(|m| {
            if m.frame < delta_src_frames {
                false
            } else {
                m.frame -= delta_src_frames;
                true
            }
        });
    }
    if !delta_sec.is_finite() || delta_sec <= 0.0 {
        return;
    }
    shift_speed_keyframes_left(&mut clip.speed_keyframes, delta_sec);
    shift_scalar_keyframes_left(&mut clip.volume_keyframes, delta_sec);
    if let Some(first) = clip.volume_keyframes.first() {
        clip.volume_db = first.value;
    }
    shift_scalar_keyframes_left(&mut clip.pan_keyframes, delta_sec);
    if let Some(first) = clip.pan_keyframes.first() {
        clip.pan = first.value;
    }
    shift_scalar_keyframes_left(&mut clip.opacity_keyframes, delta_sec);
    if let Some(first) = clip.opacity_keyframes.first() {
        clip.opacity = first.value;
    }
    shift_point_keyframes_left(&mut clip.motion.position_keyframes, delta_sec);
    if let Some(first) = clip.motion.position_keyframes.first() {
        clip.motion.position_x = first.x;
        clip.motion.position_y = first.y;
    }
    shift_scalar_keyframes_left(&mut clip.motion.scale_keyframes, delta_sec);
    if let Some(first) = clip.motion.scale_keyframes.first() {
        clip.motion.scale = first.value;
    }
    shift_scalar_keyframes_left(&mut clip.motion.scale_y_keyframes, delta_sec);
    if let Some(first) = clip.motion.scale_y_keyframes.first() {
        clip.motion.scale_y = Some(first.value);
    }
    shift_scalar_keyframes_left(&mut clip.motion.rotation_keyframes, delta_sec);
    if let Some(first) = clip.motion.rotation_keyframes.first() {
        clip.motion.rotation = first.value;
    }
    shift_point_keyframes_left(&mut clip.motion.anchor_keyframes, delta_sec);
    if let Some(first) = clip.motion.anchor_keyframes.first() {
        clip.motion.anchor_x = first.x;
        clip.motion.anchor_y = first.y;
    }
    shift_scalar_keyframes_left(&mut clip.motion.crop_left_keyframes, delta_sec);
    if let Some(first) = clip.motion.crop_left_keyframes.first() {
        clip.motion.crop_left = first.value;
    }
    shift_scalar_keyframes_left(&mut clip.motion.crop_right_keyframes, delta_sec);
    if let Some(first) = clip.motion.crop_right_keyframes.first() {
        clip.motion.crop_right = first.value;
    }
    shift_scalar_keyframes_left(&mut clip.motion.crop_top_keyframes, delta_sec);
    if let Some(first) = clip.motion.crop_top_keyframes.first() {
        clip.motion.crop_top = first.value;
    }
    shift_scalar_keyframes_left(&mut clip.motion.crop_bottom_keyframes, delta_sec);
    if let Some(first) = clip.motion.crop_bottom_keyframes.first() {
        clip.motion.crop_bottom = first.value;
    }
    for grade in &mut clip.lumetri_effects {
        for mask in &mut grade.masks {
            shift_mask_keyframes_left(&mut mask.keyframes, delta_sec);
        }
    }
    for eff in &mut clip.effects {
        for mask in &mut eff.masks {
            shift_mask_keyframes_left(&mut mask.keyframes, delta_sec);
        }
    }
}

fn apply_kdenlive_groups(
    raw_json: &str,
    group_track_to_loc: &HashMap<usize, (TrackKind, usize)>,
    clip_pre_trim_start: &HashMap<String, i64>,
    video_tracks: &mut [Track],
    audio_tracks: &mut [Track],
) {
    let Ok(val) = serde_json::from_str::<Value>(raw_json) else {
        return;
    };
    let Some(arr) = val.as_array() else {
        return;
    };
    for (g_idx, grp) in arr.iter().enumerate() {
        let mut leaves: Vec<(usize, i64)> = Vec::new();
        collect_group_leaves(grp, &mut leaves);
        if leaves.len() < 2 {
            continue;
        }
        let group_id = format!("kdenlive-grp-{g_idx}");
        for (trk_idx, start_f) in leaves {
            let Some(&(kind, vec_idx)) = group_track_to_loc.get(&trk_idx) else {
                continue;
            };
            let tracks = match kind {
                TrackKind::Video => &mut *video_tracks,
                TrackKind::Audio => &mut *audio_tracks,
            };
            if let Some(track) = tracks.get_mut(vec_idx) {
                let matched_idx = track
                    .clips
                    .iter()
                    .position(|c| {
                        c.start_frame == start_f
                            || clip_pre_trim_start.get(&c.id).copied() == Some(start_f)
                    })
                    .or_else(|| {
                        track.clips.iter().position(|c| {
                            c.start_frame.abs_diff(start_f) <= 1
                                || clip_pre_trim_start
                                    .get(&c.id)
                                    .is_some_and(|&orig| orig.abs_diff(start_f) <= 1)
                        })
                    });
                if let Some(idx) = matched_idx {
                    track.clips[idx].link_group_id = Some(group_id.clone());
                }
            }
        }
    }
}

fn collect_group_leaves(val: &Value, out: &mut Vec<(usize, i64)>) {
    if let Some(children) = val.get("children").and_then(|c| c.as_array()) {
        for ch in children {
            collect_group_leaves(ch, out);
        }
    }
    if val.get("leaf").and_then(|l| l.as_str()) == Some("clip")
        && let Some(data) = val.get("data").and_then(|d| d.as_str())
    {
        // Format: "<track_idx>:<start_frame>:<sub_idx>"
        let mut parts = data.split(':');
        if let (Some(t_str), Some(f_str)) = (parts.next(), parts.next())
            && let (Ok(t_idx), Ok(start_f)) = (t_str.parse::<usize>(), f_str.parse::<i64>())
        {
            out.push((t_idx, start_f));
        }
    }
}

// ── Markers & Guide Categories ───────────────────────────────────────────────

fn default_guide_colors() -> HashMap<i64, String> {
    let mut m = HashMap::new();
    m.insert(0, "Purple".to_string());
    m.insert(1, "Blue".to_string());
    m.insert(2, "Cyan".to_string());
    m.insert(3, "Green".to_string());
    m.insert(4, "Yellow".to_string());
    m.insert(5, "Orange".to_string());
    m.insert(6, "Orange".to_string());
    m.insert(7, "Red".to_string());
    m.insert(8, "Red".to_string());
    m
}

fn parse_guide_categories(raw_json: &str, colors: &mut HashMap<i64, String>) {
    let Ok(Value::Array(arr)) = serde_json::from_str::<Value>(raw_json) else {
        return;
    };
    for item in arr {
        if let (Some(idx), Some(hex)) = (
            item.get("index").and_then(|v| v.as_i64()),
            item.get("color").and_then(|v| v.as_str()),
        ) {
            colors.insert(idx, hex_to_marker_color_name(hex));
        }
    }
}

fn hex_to_marker_color_name(hex: &str) -> String {
    let h = hex.trim().trim_start_matches('#');
    if h.len() == 6
        && h.is_ascii()
        && let (Ok(r), Ok(g), Ok(b)) = (
            u8::from_str_radix(&h[0..2], 16),
            u8::from_str_radix(&h[2..4], 16),
            u8::from_str_radix(&h[4..6], 16),
        )
    {
        return rgb_to_marker_color_name(r, g, b).to_string();
    }
    "Blue".to_string()
}

fn rgb_to_marker_color_name(r: u8, g: u8, b: u8) -> &'static str {
    let (rf, gf, bf) = (r as f64, g as f64, b as f64);
    let palette: &[(&str, f64, f64, f64)] = &[
        ("Purple", 155.0, 89.0, 182.0),
        ("Blue", 61.0, 174.0, 233.0),
        ("Cyan", 26.0, 188.0, 156.0),
        ("Green", 28.0, 220.0, 154.0),
        ("Yellow", 201.0, 206.0, 59.0),
        ("Orange", 243.0, 156.0, 31.0),
        ("Red", 218.0, 68.0, 83.0),
        ("Pink", 244.0, 119.0, 180.0),
    ];
    palette
        .iter()
        .min_by(|a, b| {
            let da = (rf - a.1).powi(2) + (gf - a.2).powi(2) + (bf - a.3).powi(2);
            let db = (rf - b.1).powi(2) + (gf - b.2).powi(2) + (bf - b.3).powi(2);
            da.total_cmp(&db)
        })
        .map(|p| p.0)
        .unwrap_or("Blue")
}

fn parse_markers_json(
    raw_json: &str,
    guide_colors: &HashMap<i64, String>,
    scope: MarkerScope,
) -> Vec<Marker> {
    let Ok(Value::Array(arr)) = serde_json::from_str::<Value>(raw_json) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in arr {
        let Some(pos) = item.get("pos").and_then(|v| v.as_i64()) else {
            continue;
        };
        let duration = item
            .get("duration")
            .and_then(|v| v.as_i64())
            .unwrap_or(1)
            .max(1);
        let comment = item
            .get("comment")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let cat_type = item.get("type").and_then(|v| v.as_i64()).unwrap_or(0);
        let color = guide_colors
            .get(&cat_type)
            .cloned()
            .unwrap_or_else(|| "Blue".to_string());
        let name = if comment.is_empty() {
            format!("Marker {pos}")
        } else {
            comment.clone()
        };
        out.push(Marker {
            frame: pos.max(0),
            duration_frames: duration,
            name,
            comment,
            color,
            scope,
            ..Default::default()
        });
    }
    out
}

// ── Kdenlive Title XML (`<kdenlivetitle>`) ───────────────────────────────────

fn parse_kdenlive_title_xml(xmldata: &str) -> Option<TitleData> {
    let cleaned = nle_core::strip_safe_xml_doctype(xmldata.trim()).ok()?;
    let doc = Document::parse_with_options(&cleaned, crate::SAFE_XML_OPTIONS).ok()?;
    let root = doc.root_element();
    if root.tag_name().name() != "kdenlivetitle" {
        return None;
    }

    let title_w = root
        .attribute("width")
        .and_then(parse_f64_locale)
        .filter(|&v| v > 0.0)
        .unwrap_or(1920.0);
    let title_h = root
        .attribute("height")
        .and_then(parse_f64_locale)
        .filter(|&v| v > 0.0)
        .unwrap_or(1080.0);

    let mut texts: Vec<String> = Vec::new();
    let mut style = TextStyle::default();
    let mut styled_from_first = false;

    for item in root
        .children()
        .filter(|n| n.is_element() && n.has_tag_name("item"))
    {
        if item.attribute("type") != Some("QGraphicsTextItem") {
            continue;
        }
        let Some(content) = item
            .children()
            .find(|n| n.is_element() && n.has_tag_name("content"))
        else {
            continue;
        };
        let text = content.text().unwrap_or("").to_string();
        texts.push(text);

        if !styled_from_first {
            styled_from_first = true;
            if let Some(font) = content
                .attribute("font")
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let clean_font = if font == ".AppleSystemUIFont" {
                    "Helvetica Neue".to_string()
                } else {
                    font.to_string()
                };
                style.font_family = Some(clean_font);
            }
            if let Some(px) = content
                .attribute("font-pixel-size")
                .and_then(parse_f64_locale)
                .filter(|&v| v > 0.0)
            {
                // Normalize to 1080p reference height
                style.font_size = Some(px * (1080.0 / title_h));
            }
            if let Some(rgba) = content.attribute("font-color")
                && let Some(rgb) = parse_rgba_csv(rgba)
            {
                style.color_rgb = Some([rgb[0], rgb[1], rgb[2]]);
            }
            let weight = content
                .attribute("font-weight")
                .and_then(|s| s.parse::<i32>().ok())
                .unwrap_or(400);
            let italic = content.attribute("font-italic") == Some("1");
            style.font_style = match (weight >= 600, italic) {
                (true, true) => Some("Bold Italic".to_string()),
                (true, false) => Some("Bold".to_string()),
                (false, true) => Some("Italic".to_string()),
                (false, false) => None,
            };
            if let Some(align) = content
                .attribute("alignment")
                .and_then(|s| s.parse::<u32>().ok())
            {
                // Qt::Alignment flags: AlignLeft=1, AlignRight=2, AlignHCenter=4
                style.alignment = if (align & 4) != 0 {
                    TextAlignment::Center
                } else if (align & 2) != 0 {
                    TextAlignment::Right
                } else if (align & 1) != 0 {
                    TextAlignment::Left
                } else {
                    TextAlignment::Center
                };
            }
            if let Some(shadow) = content.attribute("shadow") {
                style.shadow_enabled = shadow.starts_with("1;");
            }

            if let Some(pos) = item
                .children()
                .find(|n| n.is_element() && n.has_tag_name("position"))
                && let (Some(x), Some(y)) = (
                    pos.attribute("x").and_then(parse_f64_locale),
                    pos.attribute("y").and_then(parse_f64_locale),
                )
            {
                let bw = content
                    .attribute("box-width")
                    .and_then(parse_f64_locale)
                    .unwrap_or(0.0);
                let bh = content
                    .attribute("box-height")
                    .and_then(parse_f64_locale)
                    .unwrap_or(0.0);
                style.position_x = Some(((x + bw * 0.5) / title_w).clamp(0.0, 1.0));
                style.position_y = Some(((y + bh * 0.5) / title_h).clamp(0.0, 1.0));
            }
        }
    }

    if let Some(bg) = root
        .children()
        .find(|n| n.is_element() && n.has_tag_name("background"))
        && let Some(color_str) = bg.attribute("color")
        && let Some(rgba) = parse_rgba_csv(color_str)
        && rgba[3] > 0
    {
        style.background_enabled = true;
        style.background_rgb = Some([rgba[0], rgba[1], rgba[2]]);
    }

    Some(TitleData {
        text: texts.join("\n"),
        kind: TitleKind::Basic,
        style,
    })
}

fn parse_rgba_csv(s: &str) -> Option<[u8; 4]> {
    let parts: Vec<u8> = s
        .split(',')
        .filter_map(|p| p.trim().parse::<u8>().ok())
        .collect();
    match parts.len() {
        3 => Some([parts[0], parts[1], parts[2], 255]),
        4 => Some([parts[0], parts[1], parts[2], parts[3]]),
        _ => None,
    }
}

// ── Subtitle Loading (.ass / .srt) ───────────────────────────────────────────

fn load_sequence_subtitles(
    seq_node: Node<'_, '_>,
    seq_fps: Rational,
    mlt_root_dir: Option<&Path>,
    project_file_path: Option<&Path>,
) -> Vec<SubtitleTrack> {
    let mut tracks: Vec<SubtitleTrack> = Vec::new();
    let project_dir = project_file_path.and_then(Path::parent);
    let hidden = get_prop(seq_node, "kdenlive:sequenceproperties.hidesubtitle").as_deref() == Some("1");

    // Gather subtitle filter filenames on the sequence tractor (e.g. `avfilter.subtitles` -> `av.filename`)
    let mut filter_filenames: Vec<String> = Vec::new();
    for fnode in seq_node
        .children()
        .filter(|n| n.is_element() && n.has_tag_name("filter"))
    {
        let fprops = collect_props(fnode);
        if fprops
            .get("mlt_service")
            .is_some_and(|s| s.eq_ignore_ascii_case("avfilter.subtitles"))
            && let Some(fname) = fprops.get("av.filename").filter(|s| !s.trim().is_empty())
        {
            filter_filenames.push(fname.clone());
        }
    }

    // Parse `kdenlive:sequenceproperties.subtitlesList` JSON
    let mut declared_tracks: Vec<(String, String)> = Vec::new(); // (name, file)
    if let Some(sub_list_raw) = get_prop(seq_node, "kdenlive:sequenceproperties.subtitlesList")
        && let Ok(Value::Array(arr)) = serde_json::from_str::<Value>(&sub_list_raw)
    {
        for (i, item) in arr.iter().enumerate() {
            let name = item
                .get("name")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .unwrap_or("Subtitles")
                .to_string();
            let file = item
                .get("file")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            // Prefer the live filter filename if present for this index
            let preferred_file = filter_filenames
                .get(i)
                .cloned()
                .filter(|s| !s.is_empty())
                .unwrap_or(file);
            declared_tracks.push((name, preferred_file));
        }
    }

    // Fallback: if no subtitlesList JSON, use filter_filenames directly
    if declared_tracks.is_empty() {
        for (i, fname) in filter_filenames.iter().enumerate() {
            declared_tracks.push((
                if i == 0 {
                    "Subtitles".to_string()
                } else {
                    format!("Subtitles {}", i + 1)
                },
                fname.clone(),
            ));
        }
    }

    let mut loaded_paths: HashSet<PathBuf> = HashSet::new();
    for (name, raw_file) in declared_tracks {
        let resolved = resolve_subtitle_sidecar(&raw_file, project_file_path, project_dir, mlt_root_dir);
        let Some(sub_path) = resolved else {
            continue;
        };
        if !loaded_paths.insert(sub_path.clone()) {
            continue;
        }
        const MAX_SUBTITLE_SIDECAR_BYTES: usize = 16 * 1024 * 1024;
        let Ok(mut sub_file) = fs::File::open(&sub_path) else {
            continue;
        };
        let Ok(content) = nle_core::read_to_string_bounded(
            &mut sub_file,
            MAX_SUBTITLE_SIDECAR_BYTES,
            "Kdenlive subtitle sidecar",
        ) else {
            continue;
        };
        let ext = sub_path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if ext == "srt" {
            if let Some((style, cues)) = parse_srt_subtitles(&content, seq_fps)
                && !cues.is_empty()
            {
                tracks.push(SubtitleTrack {
                    index: tracks.len() + 1,
                    name,
                    language: None,
                    enabled: !hidden,
                    locked: false,
                    style,
                    cues,
                });
            }
        } else {
            let layers = parse_ass_subtitle_layers(&content, seq_fps);
            let multi_layer = layers.len() > 1;
            for (layer_num, style, cues) in layers {
                if cues.is_empty() {
                    continue;
                }
                let track_name = if multi_layer && layer_num > 0 {
                    format!("{name} (Layer {})", layer_num + 1)
                } else {
                    name.clone()
                };
                tracks.push(SubtitleTrack {
                    index: tracks.len() + 1,
                    name: track_name,
                    language: None,
                    enabled: !hidden,
                    locked: false,
                    style,
                    cues,
                });
            }
        }
    }

    tracks
}

fn resolve_subtitle_sidecar(
    raw_file: &str,
    project_file_path: Option<&Path>,
    project_dir: Option<&Path>,
    mlt_root_dir: Option<&Path>,
) -> Option<PathBuf> {
    let canon_project_dir = project_dir
        .map(|d| if d.as_os_str().is_empty() { Path::new(".") } else { d })
        .and_then(|d| fs::canonicalize(d).ok())?;
    let mut candidates: Vec<PathBuf> = Vec::new();
    let trimmed = raw_file.trim();
    if !trimmed.is_empty() {
        let p = PathBuf::from(trimmed);
        if p.is_absolute() {
            // Only look up absolute sidecar references by filename within project_dir
            // (or directly if already inside project_dir) to prevent arbitrary local file reads.
            if let Ok(canon) = fs::canonicalize(&p)
                && canon.starts_with(&canon_project_dir)
            {
                candidates.push(canon);
            }
            if let Some(fname) = p.file_name() {
                candidates.push(canon_project_dir.join(fname));
            }
        } else if !p
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            candidates.push(canon_project_dir.join(&p));
            if let Some(root) = mlt_root_dir
                && let Ok(canon_root) = fs::canonicalize(root)
                && canon_root.starts_with(&canon_project_dir)
            {
                candidates.push(canon_root.join(&p));
            }
        }
    }
    // Companion `<project>.kdenlive.ass` / `.srt` fallback only when no explicit subtitle path was configured.
    if trimmed.is_empty()
        && let Some(proj_path) = project_file_path
    {
        let base = proj_path.to_string_lossy();
        candidates.push(PathBuf::from(format!("{base}.ass")));
        candidates.push(PathBuf::from(format!("{base}.srt")));
    }

    for c in candidates {
        let Ok(meta) = fs::metadata(&c) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let Ok(canon) = fs::canonicalize(&c) else {
            continue;
        };
        if !canon.starts_with(&canon_project_dir) {
            continue;
        }
        let ext = canon
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if matches!(ext.as_str(), "ass" | "ssa" | "srt") {
            return Some(canon);
        }
    }
    None
}

/// Parse an ASS/SSA v4+ subtitle file into a default `TextStyle` and timed `SubtitleCue`s.
#[allow(dead_code)]
pub(crate) fn parse_ass_subtitles(
    content: &str,
    fps: Rational,
) -> Option<(TextStyle, Vec<SubtitleCue>)> {
    let layers = parse_ass_subtitle_layers(content, fps);
    if layers.is_empty() {
        return None;
    }
    let default_style = layers[0].1.clone();
    let mut cues: Vec<SubtitleCue> = layers.into_iter().flat_map(|(_, _, c)| c).collect();
    cues.sort_by_key(|c| (c.start_frame, c.end_frame));
    Some((default_style, cues))
}

/// Parse an ASS/SSA v4+ subtitle file preserving Kdenlive 24.08+ multi-layer `Dialogue` tracks
/// (`Layer` column -> distinct `(layer_index, default_style, cues)` entries).
pub(crate) fn parse_ass_subtitle_layers(
    content: &str,
    fps: Rational,
) -> Vec<(i64, TextStyle, Vec<SubtitleCue>)> {
    let fps_f = fps.as_f64().max(1.0);
    let mut play_res_y = 1080.0_f64;
    let mut section = String::new();
    let mut style_fields: Vec<String> = Vec::new();
    let mut event_fields: Vec<String> = Vec::new();
    let mut styles: HashMap<String, TextStyle> = HashMap::new();
    let mut default_style = TextStyle::default();
    let mut cues_by_layer: BTreeMap<i64, Vec<SubtitleCue>> = BTreeMap::new();

    for raw_line in content.trim_start_matches('\u{feff}').lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            section = line[1..line.len() - 1].trim().to_ascii_lowercase();
            continue;
        }

        match section.as_str() {
            "script info" => {
                if let Some((k, v)) = line.split_once(':')
                    && k.trim().eq_ignore_ascii_case("PlayResY")
                    && let Some(y) = parse_f64_locale(v)
                    && y > 0.0
                {
                    play_res_y = y;
                }
            }
            "v4+ styles" | "v4 styles" => {
                if let Some(rest) = line.strip_prefix("Format:") {
                    style_fields = rest
                        .split(',')
                        .map(|s| s.trim().to_ascii_lowercase())
                        .collect();
                } else if let Some(rest) = line.strip_prefix("Style:") {
                    let vals: Vec<&str> = rest.split(',').map(str::trim).collect();
                    let get_f = |fname: &str| -> Option<&str> {
                        style_fields
                            .iter()
                            .position(|f| f == fname)
                            .and_then(|i| vals.get(i).copied())
                    };
                    let sname = get_f("name").unwrap_or("Default").to_string();
                    let mut ts = TextStyle::default();
                    if let Some(fnm) = get_f("fontname").filter(|s| !s.is_empty()) {
                        ts.font_family = Some(fnm.to_string());
                    }
                    if let Some(fsz) = get_f("fontsize").and_then(parse_f64_locale) {
                        ts.font_size = Some(fsz * (1080.0 / play_res_y));
                    }
                    if let Some(pc) = get_f("primarycolour").and_then(parse_ass_color) {
                        ts.color_rgb = Some(pc);
                    }
                    let bold = get_f("bold").is_some_and(|v| v != "0");
                    let italic = get_f("italic").is_some_and(|v| v != "0");
                    ts.font_style = match (bold, italic) {
                        (true, true) => Some("Bold Italic".to_string()),
                        (true, false) => Some("Bold".to_string()),
                        (false, true) => Some("Italic".to_string()),
                        (false, false) => None,
                    };
                    if let Some(al) = get_f("alignment").and_then(|s| s.parse::<u8>().ok()) {
                        // Numpad alignment 1..9: 1,4,7=Left; 2,5,8=Center; 3,6,9=Right
                        ts.alignment = match al {
                            1 | 4 | 7 => TextAlignment::Left,
                            3 | 6 | 9 => TextAlignment::Right,
                            _ => TextAlignment::Center,
                        };
                        ts.position_y = Some(match al {
                            7..=9 => 0.12,
                            4..=6 => 0.50,
                            _ => 0.89,
                        });
                    }
                    if let Some(sh) = get_f("shadow").and_then(parse_f64_locale) {
                        ts.shadow_enabled = sh > 0.0;
                    }
                    if let Some(bs) = get_f("borderstyle").and_then(|s| s.parse::<u8>().ok())
                        && bs == 3
                    {
                        ts.background_enabled = true;
                        ts.background_rgb = get_f("backcolour").and_then(parse_ass_color);
                    }
                    if sname.eq_ignore_ascii_case("Default") || default_style.is_empty() {
                        default_style = ts.clone();
                    }
                    styles.insert(sname, ts);
                }
            }
            "events" => {
                if let Some(rest) = line.strip_prefix("Format:") {
                    event_fields = rest
                        .split(',')
                        .map(|s| s.trim().to_ascii_lowercase())
                        .collect();
                } else if let Some(rest) = line.strip_prefix("Dialogue:") {
                    let field_count = if event_fields.is_empty() {
                        10
                    } else {
                        event_fields.len()
                    };
                    let vals: Vec<&str> = rest.splitn(field_count, ',').collect();
                    let layer_idx = event_fields
                        .iter()
                        .position(|f| f == "layer")
                        .unwrap_or(0);
                    let start_idx = event_fields
                        .iter()
                        .position(|f| f == "start")
                        .unwrap_or(1);
                    let end_idx = event_fields.iter().position(|f| f == "end").unwrap_or(2);
                    let style_idx = event_fields
                        .iter()
                        .position(|f| f == "style")
                        .unwrap_or(3);
                    let text_idx = event_fields
                        .iter()
                        .position(|f| f == "text")
                        .unwrap_or(field_count.saturating_sub(1));

                    let (Some(st_str), Some(en_str), Some(raw_text)) = (
                        vals.get(start_idx),
                        vals.get(end_idx),
                        vals.get(text_idx),
                    ) else {
                        continue;
                    };
                    let (Some(start_sec), Some(end_sec)) = (
                        parse_ass_timestamp(st_str),
                        parse_ass_timestamp(en_str),
                    ) else {
                        continue;
                    };
                    let start_frame = (start_sec * fps_f).round() as i64;
                    let end_frame = (end_sec * fps_f).round() as i64;
                    if end_frame <= start_frame {
                        continue;
                    }
                    let layer_num = vals
                        .get(layer_idx)
                        .and_then(|s| s.trim().parse::<i64>().ok())
                        .unwrap_or(0)
                        .max(0);
                    let clean_text = clean_ass_text(raw_text);
                    let style_override = vals
                        .get(style_idx)
                        .map(|s| s.trim())
                        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("Default"))
                        .and_then(|s| styles.get(s).cloned());

                    let layer_cues = cues_by_layer.entry(layer_num).or_default();
                    layer_cues.push(SubtitleCue {
                        id: format!("sub-{}", layer_cues.len() + 1),
                        start_frame,
                        end_frame,
                        text: clean_text,
                        enabled: true,
                        style_override,
                    });
                }
            }
            _ => {}
        }
    }

    cues_by_layer
        .into_iter()
        .map(|(layer, cues)| (layer, default_style.clone(), cues))
        .collect()
}

fn parse_ass_timestamp(raw: &str) -> Option<f64> {
    let s = raw.trim();
    let mut parts = s.split(':');
    let h = parts.next()?.trim().parse::<f64>().ok().filter(|v| v.is_finite() && *v >= 0.0)?;
    let m = parts.next()?.trim().parse::<f64>().ok().filter(|v| v.is_finite() && *v >= 0.0)?;
    let sec = parse_f64_locale(parts.next()?).filter(|v| *v >= 0.0)?;
    let total = h * 3600.0 + m * 60.0 + sec;
    total.is_finite().then_some(total)
}

fn parse_ass_color(raw: &str) -> Option<[u8; 3]> {
    // ASS color format: `&HAABBGGRR` or `&HBBGGRR`
    let hex = raw
        .trim()
        .trim_start_matches("&H")
        .trim_start_matches("&h")
        .trim_end_matches('&');
    let v = u32::from_str_radix(hex, 16).ok()?;
    let r = (v & 0xFF) as u8;
    let g = ((v >> 8) & 0xFF) as u8;
    let b = ((v >> 16) & 0xFF) as u8;
    Some([r, g, b])
}

fn clean_ass_text(raw: &str) -> String {
    // Strip ASS override blocks `{...}` and convert `\N` / `\n` to newline, `\h` to space.
    let mut stripped = String::with_capacity(raw.len());
    let mut in_braces = false;
    for ch in raw.chars() {
        match ch {
            '{' => in_braces = true,
            '}' => in_braces = false,
            _ if !in_braces => stripped.push(ch),
            _ => {}
        }
    }
    stripped
        .replace("\\N", "\n")
        .replace("\\n", "\n")
        .replace("\\h", " ")
        .trim()
        .to_string()
}

pub(crate) fn parse_srt_subtitles(
    content: &str,
    fps: Rational,
) -> Option<(TextStyle, Vec<SubtitleCue>)> {
    let fps_f = fps.as_f64().max(1.0);
    let mut cues = Vec::new();
    let norm = content.replace("\r\n", "\n");
    let mut blocks: Vec<Vec<&str>> = Vec::new();
    let mut cur_block: Vec<&str> = Vec::new();
    for line in norm.lines() {
        let t = line.trim();
        if t.is_empty() {
            if !cur_block.is_empty() {
                blocks.push(std::mem::take(&mut cur_block));
            }
        } else {
            cur_block.push(t);
        }
    }
    if !cur_block.is_empty() {
        blocks.push(cur_block);
    }
    for lines in blocks {
        if lines.len() < 2 {
            continue;
        }
        let Some(arrow_idx) = lines.iter().position(|l| l.contains("-->")) else {
            continue;
        };
        let Some((st, en)) = lines[arrow_idx].split_once("-->") else {
            continue;
        };
        let (Some(start_sec), Some(end_sec)) = (
            parse_ass_timestamp(st.trim()),
            parse_ass_timestamp(en.split_whitespace().next().unwrap_or("").trim()),
        ) else {
            continue;
        };
        let start_frame = (start_sec * fps_f).round() as i64;
        let end_frame = (end_sec * fps_f).round() as i64;
        if end_frame <= start_frame {
            continue;
        }
        let text = lines[arrow_idx + 1..].join("\n");
        cues.push(SubtitleCue {
            id: format!("sub-{}", cues.len() + 1),
            start_frame,
            end_frame,
            text,
            enabled: true,
            style_override: None,
        });
    }
    Some((TextStyle::default(), cues))
}

// ── XML Property Helpers ─────────────────────────────────────────────────────

fn collect_props(node: Node<'_, '_>) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for child in node
        .children()
        .filter(|n| n.is_element() && n.has_tag_name("property"))
    {
        if let Some(name) = child.attribute("name") {
            map.insert(name.to_string(), child.text().unwrap_or("").to_string());
        }
    }
    map
}

fn get_prop(node: Node<'_, '_>, prop_name: &str) -> Option<String> {
    node.children()
        .find(|n| {
            n.is_element()
                && n.has_tag_name("property")
                && n.attribute("name") == Some(prop_name)
        })
        .map(|n| n.text().unwrap_or("").to_string())
}

fn has_prop_prefix(node: Node<'_, '_>, prefix: &str) -> bool {
    node.children().any(|n| {
        n.is_element()
            && n.has_tag_name("property")
            && n.attribute("name").is_some_and(|a| a.starts_with(prefix))
    })
}

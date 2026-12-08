use super::audio::{
    FcpAudioTrackPool, compose_fcp_volume_curves, map_fcp_src_channels, slice_db_curve,
};
use super::time::{FcpTime, file_url_to_path, parse_frame_duration_to_fps};
use nle_core::{
    AlphaMode, AudioBus, BlendMode, Clip, ClipSourceKind, ColorConfig, CornerPin, DataLevels, EffectCategory,
    EffectInstance, EffectParameter, LumetriData, Marker, MarkerScope, MarkerType, MaskBlendMode,
    MaskGeometry,
    MaskKeyframe, MaskLayer, MediaAsset, MediaKind, MotionTransform, NleError, NleFormat,
    NleResult, PointKeyframe, Project, ProjectBin, ProjectReader, Rational, RetimeInterpolation,
    ScalarKeyframe, Sequence, SequenceKind, SolidColorData, SpeedKeyframe, SubtitleCue,
    SubtitleTrack, TextAlignment, TextStyle, TitleData, TitleKind, Track, TrackKind, Transition,
    frames_to_timecode,
};
use roxmltree::{Document, Node};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use uuid::Uuid;

pub struct FcpXmlReader;

impl ProjectReader for FcpXmlReader {
    fn format(&self) -> NleFormat {
        NleFormat::FinalCutPro
    }

    fn read_file(&self, path: &Path) -> NleResult<Project> {
        read_fcpxml_file(path)
    }
}

/// Read a Final Cut Pro `.fcpxml` file or `.fcpxmld` bundle directory into the canonical `Project` IR.
pub fn read_fcpxml_file(path: &Path) -> NleResult<Project> {
    let (xml_path, default_name) = resolve_fcpxml_input(path)?;
    let xml = crate::read_file_string_bounded(&xml_path, ".fcpxml file")?;
    let mut project = parse_fcpxml_str(&xml, &default_name)?;
    project.source_path = Some(path.to_string_lossy().into_owned());
    Ok(project)
}

fn resolve_fcpxml_input(path: &Path) -> NleResult<(PathBuf, String)> {
    if path.is_dir() {
        let default_name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("Final Cut Pro Project")
            .to_string();

        let info = path.join("Info.fcpxml");
        if info.is_file() {
            return Ok((info, default_name));
        }
        // Fallback: first *.fcpxml inside the bundle directory
        if let Ok(entries) = fs::read_dir(path) {
            let mut candidates: Vec<PathBuf> = entries
                .filter_map(|e| e.ok().map(|de| de.path()))
                .filter(|p| {
                    p.is_file()
                        && p.extension()
                            .and_then(|e| e.to_str())
                            .map(|e| e.eq_ignore_ascii_case("fcpxml"))
                            .unwrap_or(false)
                })
                .collect();
            candidates.sort();
            if let Some(first) = candidates.into_iter().next() {
                return Ok((first, default_name));
            }
        }
        return Err(NleError::InvalidFormat(format!(
            "No Info.fcpxml found inside bundle '{}'",
            path.display()
        )));
    }

    // If pointing directly at `SomeBundle.fcpxmld/Info.fcpxml`, name after the bundle.
    let default_name = if path
        .file_name()
        .and_then(|s| s.to_str())
        .map(|n| n.eq_ignore_ascii_case("Info.fcpxml"))
        .unwrap_or(false)
    {
        path.parent()
            .and_then(|p| p.file_stem())
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("Final Cut Pro Project")
            .to_string()
    } else {
        path.file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("Final Cut Pro Project")
            .to_string()
    };

    Ok((path.to_path_buf(), default_name))
}

/// Parse an FCPXML (1.8–1.13+) document string into the canonical `Project` IR.
pub fn parse_fcpxml_str(xml: &str, default_name: &str) -> NleResult<Project> {
    let cleaned = nle_core::strip_safe_xml_doctype(xml)?;
    let doc = Document::parse_with_options(&cleaned, crate::SAFE_XML_OPTIONS)
        .map_err(|e| NleError::Xml(format!("Invalid FCPXML document: {e}")))?;

    let root = doc.root_element();
    if root.tag_name().name() != "fcpxml" {
        return Err(NleError::InvalidFormat(format!(
            "Expected root <fcpxml> element, found <{}>",
            root.tag_name().name()
        )));
    }

    let version = root.attribute("version").unwrap_or("1.11").to_string();

    let mut ctx = ParseContext::new();

    // 1. Parse <resources> (formats, assets, effects, and compound/multicam <media> definitions)
    if let Some(res_node) = root
        .children()
        .find(|n| n.is_element() && n.has_tag_name("resources"))
    {
        ctx.parse_resources(res_node);
    }

    // 2. Parse <library>, <event>, and/or standalone <project>
    let mut project_name = default_name.to_string();
    let mut bins: Vec<ProjectBin> = Vec::new();
    let mut sequences: Vec<Sequence> = Vec::new();

    if let Some(lib) = root
        .children()
        .find(|n| n.is_element() && n.has_tag_name("library"))
    {
        if let Some(loc) = lib.attribute("location") {
            let p = file_url_to_path(loc);
            if let Some(stem) = Path::new(&p)
                .file_stem()
                .and_then(|s| s.to_str())
                .filter(|s| !s.is_empty())
                && (project_name.is_empty() || project_name == "Info")
            {
                project_name = stem.to_string();
            }
        }
        for ev in lib
            .children()
            .filter(|n| n.is_element() && n.has_tag_name("event"))
        {
            ctx.parse_event(ev, &mut bins, &mut sequences);
        }
    }

    // Standalone <event> elements at root
    for ev in root
        .children()
        .filter(|n| n.is_element() && n.has_tag_name("event"))
    {
        ctx.parse_event(ev, &mut bins, &mut sequences);
    }

    // Standalone <project> elements at root
    for proj in root
        .children()
        .filter(|n| n.is_element() && n.has_tag_name("project"))
    {
        if let Some(seq) = ctx.parse_project_node(proj) {
            if project_name.is_empty() || project_name == "Final Cut Pro Project" {
                project_name = seq.name.clone();
            }
            sequences.push(seq);
        }
    }

    // Append compound & multicam sequences from <resources><media> so Resolve/Premiere writers
    // can resolve every CompoundClip / MulticamClip reference.
    let mut existing_seq_ids: HashSet<String> = sequences.iter().map(|s| s.id.clone()).collect();
    for mdef in ctx.media_defs.values() {
        let seq = match mdef {
            MediaDef::Compound(s) => s,
            MediaDef::Multicam { seq, .. } => seq,
        };
        if existing_seq_ids.insert(seq.id.clone()) {
            sequences.push(seq.clone());
        }
    }

    // Build Project.media_assets from parsed <asset> resources (preserving insertion order via sorted key or order vec)
    let mut media_assets: Vec<MediaAsset> = Vec::new();
    for aid in &ctx.asset_order {
        if let Some(a) = ctx.assets.get(aid) {
            media_assets.push(a.to_media_asset(&ctx.formats));
        }
    }

    // Derive ColorConfig from the primary sequence's format (deterministic), falling back to format order
    let mut color_config = ColorConfig::default();
    if let Some(cs) = ctx.primary_color_space.clone() {
        color_config.working_space = Some(cs.clone());
        color_config.output_space = Some(cs);
    } else {
        for fid in &ctx.format_order {
            if let Some(cs) = ctx.formats.get(fid).and_then(|f| f.color_space.clone()) {
                color_config.working_space = Some(cs.clone());
                color_config.output_space = Some(cs);
                break;
            }
        }
    }

    // Backfill source dimensions for nested/compound/multicam clips from their target sequence.
    let seq_dims: HashMap<String, (u32, u32)> = sequences
        .iter()
        .map(|s| (s.id.clone(), (s.width, s.height)))
        .collect();
    for seq in &mut sequences {
        for track in &mut seq.video_tracks {
            for clip in &mut track.clips {
                if clip.source_kind.is_nested_container()
                    && let Some(&(sw, sh)) = seq_dims.get(&clip.media_id)
                    && sw > 0
                    && sh > 0
                {
                    clip.source_width = sw;
                    clip.source_height = sh;
                }
            }
        }
    }

    let mut metadata = BTreeMap::new();
    metadata.insert("fcpxml_version".to_string(), version);

    Ok(Project {
        name: project_name,
        source_format: NleFormat::FinalCutPro,
        source_path: None,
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

// ── Internal Resource & Context Structures ──────────────────────────────

#[derive(Debug, Clone)]
struct FormatInfo {
    width: u32,
    height: u32,
    fps: Rational,
    interlaced: bool,
    color_space: Option<String>,
}

impl Default for FormatInfo {
    fn default() -> Self {
        Self {
            width: 1920,
            height: 1080,
            fps: Rational::FPS_25,
            interlaced: false,
            color_space: None,
        }
    }
}

#[derive(Debug, Clone)]
struct AssetInfo {
    id: String,
    name: String,
    path: String,
    proxy_path: Option<String>,
    media_kind: MediaKind,
    has_video: bool,
    has_audio: bool,
    format_id: Option<String>,
    start: FcpTime,
    duration: FcpTime,
    audio_channels: u32,
    audio_stream_channels: Vec<u32>,
    audio_sample_rate: u32,
    markers: Vec<Marker>,
    metadata: BTreeMap<String, String>,
}

impl AssetInfo {
    fn effective_format(&self, formats: &HashMap<String, FormatInfo>) -> FormatInfo {
        self.format_id
            .as_deref()
            .and_then(|fid| formats.get(fid))
            .cloned()
            .unwrap_or_default()
    }

    fn to_media_asset(&self, formats: &HashMap<String, FormatInfo>) -> MediaAsset {
        let fmt = self.effective_format(formats);
        let fps = fmt.fps;
        let source_tc_frame = self.start.to_frames(fps).max(0);
        let duration_frames = if self.media_kind == MediaKind::Image {
            0
        } else {
            self.duration.to_frames(fps).max(0)
        };
        MediaAsset {
            id: self.id.clone(),
            name: self.name.clone(),
            path: self.path.clone(),
            proxy_path: self.proxy_path.clone(),
            audio_stream_channels: self.audio_stream_channels.clone(),
            audio_track_mappings: Vec::new(),
            media_kind: self.media_kind,
            width: if self.has_video { fmt.width } else { 0 },
            height: if self.has_video { fmt.height } else { 0 },
            frame_rate: fps,
            duration_frames,
            source_tc_frame,
            source_tc_string: frames_to_timecode(source_tc_frame, fps),
            audio_channels: self.audio_channels,
            audio_sample_rate: self.audio_sample_rate,
            color_space: fmt.color_space,
            video_codec: None,
            audio_codec: None,
            alpha_mode: AlphaMode::Default,
            data_levels: DataLevels::Auto,
            pixel_aspect_ratio: None,
            rotation_deg: if self.has_video {
                nle_core::probe_mov_mp4_rotation(&self.path)
            } else {
                None
            },
            label_name: None,
            label_preset_index: None,
            mark_in: None,
            mark_out: None,
            markers: self.markers.clone(),
            metadata: self.metadata.clone(),
            custom_metadata: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone)]
struct EffectInfo {
    name: String,
    uid: String,
}

#[derive(Debug, Clone)]
enum MediaDef {
    Compound(Sequence),
    Multicam {
        seq: Sequence,
        /// `angleID -> angle name` (e.g. `"angle-1" -> "Camera A"`)
        angle_names: HashMap<String, String>,
    },
}

struct ParseContext {
    formats: HashMap<String, FormatInfo>,
    format_order: Vec<String>,
    primary_color_space: Option<String>,
    assets: HashMap<String, AssetInfo>,
    asset_order: Vec<String>,
    effects: HashMap<String, EffectInfo>,
    media_defs: HashMap<String, MediaDef>,
    next_id: usize,
}

impl ParseContext {
    fn new() -> Self {
        Self {
            formats: HashMap::new(),
            format_order: Vec::new(),
            primary_color_space: None,
            assets: HashMap::new(),
            asset_order: Vec::new(),
            effects: HashMap::new(),
            media_defs: HashMap::new(),
            next_id: 1,
        }
    }

    fn alloc_id(&mut self, prefix: &str) -> String {
        let id = format!("{prefix}-{}", self.next_id);
        self.next_id += 1;
        id
    }

    fn parse_resources(&mut self, res_node: Node<'_, '_>) {
        // Pass 1: formats, assets, effects (so <media> compound/multicam can reference them)
        for child in res_node.children().filter(|n| n.is_element()) {
            match child.tag_name().name() {
                "format" => self.parse_format(child),
                "asset" => self.parse_asset(child),
                "effect" => self.parse_effect(child),
                _ => {}
            }
        }

        // Pass 2: <media> compound clips & multicam clips
        for child in res_node
            .children()
            .filter(|n| n.is_element() && n.has_tag_name("media"))
        {
            self.parse_media_resource(child);
        }
    }

    fn parse_format(&mut self, node: Node<'_, '_>) {
        let Some(id) = node.attribute("id") else {
            return;
        };
        let width = node
            .attribute("width")
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(1920);
        let height = node
            .attribute("height")
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(1080);
        let fps = node
            .attribute("frameDuration")
            .and_then(parse_frame_duration_to_fps)
            .unwrap_or(Rational::FPS_25);
        let color_space = node
            .attribute("colorSpace")
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.to_string());
        let interlaced = node
            .attribute("fieldOrder")
            .is_some_and(|fo| {
                let l = fo.trim().to_ascii_lowercase();
                l.contains("upper") || l.contains("lower")
            })
            || node
                .attribute("name")
                .and_then(|n| n.strip_prefix("FFVideoFormat"))
                .is_some_and(|b| {
                    let core = b.split('_').next().unwrap_or(b);
                    (core.contains('i') && !core.contains('p'))
                        || core.eq_ignore_ascii_case("PAL")
                        || core.eq_ignore_ascii_case("NTSC")
                });

        self.format_order.push(id.to_string());
        self.formats.insert(
            id.to_string(),
            FormatInfo {
                width,
                height,
                fps,
                interlaced,
                color_space,
            },
        );
    }

    fn parse_asset(&mut self, node: Node<'_, '_>) {
        let Some(res_id) = node.attribute("id") else {
            return;
        };
        let uid = node
            .attribute("uid")
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("fcp-asset-{res_id}"));

        // Locate original and proxy media URLs:
        // - original: prefer <media-rep kind="original-media" src="..."/>, then any non-proxy <media-rep src="..."/>,
        //   then legacy asset@src, then proxy-media as last resort if the export is proxy-only.
        // - proxy: <media-rep kind="proxy-media" src="..."/>
        let proxy_url = node
            .children()
            .find(|n| {
                n.is_element()
                    && n.has_tag_name("media-rep")
                    && n.attribute("kind") == Some("proxy-media")
                    && n.attribute("src").is_some()
            })
            .and_then(|n| n.attribute("src"));

        let src_url = node
            .children()
            .find(|n| {
                n.is_element()
                    && n.has_tag_name("media-rep")
                    && n.attribute("kind") == Some("original-media")
                    && n.attribute("src").is_some()
            })
            .and_then(|n| n.attribute("src"))
            .or_else(|| {
                node.children()
                    .find(|n| {
                        n.is_element()
                            && n.has_tag_name("media-rep")
                            && n.attribute("kind") != Some("proxy-media")
                            && n.attribute("src").is_some()
                    })
                    .and_then(|n| n.attribute("src"))
            })
            .or_else(|| node.attribute("src"))
            .or(proxy_url)
            .unwrap_or("");

        let path = file_url_to_path(src_url);
        let proxy_path = proxy_url
            .map(file_url_to_path)
            .filter(|p| !p.trim().is_empty());
        let name = node
            .attribute("name")
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.to_string())
            .or_else(|| {
                Path::new(&path)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .map(|s| s.to_string())
            })
            .unwrap_or_else(|| res_id.to_string());

        let has_video = node
            .attribute("hasVideo")
            .map(|s| s == "1")
            .unwrap_or(false);
        let has_audio = node
            .attribute("hasAudio")
            .map(|s| s == "1")
            .unwrap_or(false);
        let start = node
            .attribute("start")
            .and_then(FcpTime::parse)
            .unwrap_or(FcpTime::ZERO);
        let duration = node
            .attribute("duration")
            .and_then(FcpTime::parse)
            .unwrap_or(FcpTime::ZERO);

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
                        | "dpx"
                )
            })
            .unwrap_or(false);

        let media_kind = if (has_video && duration == FcpTime::ZERO && !has_audio) || is_image_ext {
            MediaKind::Image
        } else if has_video {
            MediaKind::Video
        } else if has_audio {
            MediaKind::Audio
        } else {
            MediaKind::Unknown
        };

        let audio_sources = node
            .attribute("audioSources")
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(1)
            .max(1);
        let per_source_channels = node
            .attribute("audioChannels")
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(if has_audio { 2 } else { 0 });
        let audio_channels = if has_audio {
            per_source_channels
                .max(1)
                .saturating_mul(audio_sources)
                .min(32)
        } else {
            0
        };
        let audio_stream_channels = if has_audio {
            vec![per_source_channels.max(1); audio_sources.min(32) as usize]
        } else {
            Vec::new()
        };
        let audio_sample_rate = node
            .attribute("audioRate")
            .and_then(parse_audio_rate)
            .unwrap_or(if has_audio { 48_000 } else { 0 });

        let metadata = parse_fcp_metadata(node);

        let info = AssetInfo {
            id: uid,
            name,
            path,
            proxy_path,
            media_kind,
            has_video: has_video || media_kind == MediaKind::Image,
            has_audio,
            format_id: node.attribute("format").map(|s| s.to_string()),
            start,
            duration,
            audio_channels,
            audio_stream_channels,
            audio_sample_rate,
            markers: Vec::new(),
            metadata,
        };
        self.asset_order.push(res_id.to_string());
        self.assets.insert(res_id.to_string(), info);
    }

    fn parse_effect(&mut self, node: Node<'_, '_>) {
        let Some(id) = node.attribute("id") else {
            return;
        };
        let name = node.attribute("name").unwrap_or("Effect").to_string();
        let uid = node.attribute("uid").unwrap_or("").to_string();
        self.effects
            .insert(id.to_string(), EffectInfo { name, uid });
    }

    fn parse_media_resource(&mut self, node: Node<'_, '_>) {
        let Some(res_id) = node.attribute("id") else {
            return;
        };
        let name = node
            .attribute("name")
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("Compound Clip")
            .to_string();
        let seq_id = node
            .attribute("uid")
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| Uuid::new_v4().to_string());

        if let Some(seq_node) = node
            .children()
            .find(|n| n.is_element() && n.has_tag_name("sequence"))
        {
            let seq =
                self.parse_sequence_node(seq_node, &seq_id, &name, SequenceKind::CompoundClip);
            self.media_defs
                .insert(res_id.to_string(), MediaDef::Compound(seq));
        } else if let Some(mc_node) = node
            .children()
            .find(|n| n.is_element() && n.has_tag_name("multicam"))
        {
            let (seq, angle_names) = self.parse_multicam_node(mc_node, &seq_id, &name);
            self.media_defs
                .insert(res_id.to_string(), MediaDef::Multicam { seq, angle_names });
        }
    }

    fn parse_multicam_node(
        &mut self,
        mc_node: Node<'_, '_>,
        seq_id: &str,
        name: &str,
    ) -> (Sequence, HashMap<String, String>) {
        let fmt = mc_node
            .attribute("format")
            .and_then(|fid| self.formats.get(fid))
            .cloned()
            .unwrap_or_default();
        let tc_start = mc_node
            .attribute("tcStart")
            .and_then(FcpTime::parse)
            .unwrap_or(FcpTime::ZERO);
        let start_tc_frame = tc_start.to_frames(fmt.fps).max(0);

        let mut video_tracks = Vec::new();
        let mut audio_tracks = Vec::new();
        let mut angle_names = HashMap::new();
        let mut markers = Vec::new();

        for (idx, angle_node) in mc_node
            .children()
            .filter(|n| n.is_element() && n.has_tag_name("mc-angle"))
            .enumerate()
        {
            let angle_name = angle_node
                .attribute("name")
                .filter(|s| !s.trim().is_empty())
                .map(|s| s.to_string())
                .unwrap_or_else(|| format!("Camera {}", idx + 1));
            if let Some(aid) = angle_node.attribute("angleID") {
                angle_names.insert(aid.to_string(), angle_name.clone());
            }

            let mut tb = TrackBuilder::new(fmt.width, fmt.height, fmt.fps, tc_start);
            self.walk_spine_children(angle_node, tc_start, 0, &mut tb, &mut markers);
            let (mut v_tracks, mut a_tracks, _, _) = tb.finish();

            let v_clips = if !v_tracks.is_empty() {
                v_tracks.remove(0).clips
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

            if !a_tracks.is_empty() {
                let mut at = a_tracks.remove(0);
                at.index = audio_tracks.len() + 1;
                at.name = format!("A{}", at.index);
                audio_tracks.push(at);
            }
        }

        let mut seq = Sequence {
            id: seq_id.to_string(),
            name: name.to_string(),
            kind: SequenceKind::MulticamClip,
            width: fmt.width,
            height: fmt.height,
            frame_rate: fmt.fps,
            duration_frames: 0,
            start_tc_frame,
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
        (seq, angle_names)
    }

    fn parse_event(
        &mut self,
        event_node: Node<'_, '_>,
        bins: &mut Vec<ProjectBin>,
        sequences: &mut Vec<Sequence>,
    ) {
        let bin_name = event_node
            .attribute("name")
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("Event")
            .to_string();
        let bin_id = event_node
            .attribute("uid")
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| self.alloc_id("event"));

        let mut media_paths: Vec<String> = Vec::new();
        let mut seen_paths: HashSet<String> = HashSet::new();
        let mut sequence_ids: Vec<String> = Vec::new();

        for child in event_node.children().filter(|n| n.is_element()) {
            match child.tag_name().name() {
                "project" => {
                    if let Some(seq) = self.parse_project_node(child) {
                        sequence_ids.push(seq.id.clone());
                        sequences.push(seq);
                    }
                }
                "asset-clip" | "clip" | "sync-clip" => {
                    // Browser clip inside the event: attach notes, ratings, keywords, metadata & display name onto asset and record in bin
                    let ref_id = child.attribute("ref").or_else(|| {
                        child
                            .children()
                            .find(|n| {
                                n.is_element()
                                    && (n.has_tag_name("video") || n.has_tag_name("audio"))
                            })
                            .and_then(|n| n.attribute("ref"))
                    });
                    if let Some(rid) = ref_id {
                        let clip_name = child
                            .attribute("name")
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string);
                        let clip_note = child
                            .children()
                            .find(|n| n.is_element() && n.has_tag_name("note"))
                            .and_then(|n| n.text())
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string);
                        let clip_meta = parse_fcp_metadata(child);
                        let mut is_favorite = false;
                        let mut is_rejected = false;
                        for r in child
                            .children()
                            .filter(|n| n.is_element() && n.has_tag_name("rating"))
                        {
                            match r.attribute("value").map(|s| s.trim().to_ascii_lowercase()) {
                                Some(ref v) if v == "favorite" => is_favorite = true,
                                Some(ref v) if v == "rejected" => is_rejected = true,
                                _ => {}
                            }
                        }
                        let keywords: Vec<String> = child
                            .children()
                            .filter(|n| n.is_element() && n.has_tag_name("keyword"))
                            .filter_map(|n| n.attribute("value"))
                            .map(|s| s.to_string())
                            .collect();
                        let clip_start_attr = child.attribute("start").and_then(FcpTime::parse);
                        let raw_markers: Vec<(bool, Option<FcpTime>, FcpTime, String, String, String)> = child
                            .children()
                            .filter(|n| {
                                n.is_element()
                                    && matches!(n.tag_name().name(), "marker" | "chapter-marker")
                            })
                            .map(|m| {
                                let is_ch = m.has_tag_name("chapter-marker");
                                let ms = m.attribute("start").and_then(FcpTime::parse);
                                let md = m
                                    .attribute("duration")
                                    .and_then(FcpTime::parse)
                                    .unwrap_or(FcpTime::ZERO);
                                let mname = m
                                    .attribute("value")
                                    .filter(|s| !s.trim().is_empty())
                                    .unwrap_or(if is_ch { "Chapter" } else { "Marker" })
                                    .to_string();
                                let mnote = m.attribute("note").unwrap_or("").to_string();
                                let mcolor = if is_ch {
                                    "Orange"
                                } else {
                                    match m.attribute("completed") {
                                        Some("0") => "Red",
                                        Some("1") => "Green",
                                        _ => "Blue",
                                    }
                                }
                                .to_string();
                                (is_ch, ms, md, mname, mnote, mcolor)
                            })
                            .collect();
                        if let Some(asset) = self.assets.get_mut(rid) {
                            if let Some(cn) = clip_name {
                                let norm_path = asset.path.replace('\\', "/");
                                let file_name = std::path::Path::new(&norm_path)
                                    .file_name()
                                    .and_then(|s| s.to_str())
                                    .unwrap_or("");
                                if asset.name.is_empty()
                                    || (asset.name == file_name && cn != file_name)
                                {
                                    asset.name = cn;
                                }
                            }
                            if let Some(note) = clip_note {
                                asset.metadata.insert("Description".to_string(), note);
                            }
                            for (k, v) in clip_meta {
                                asset.metadata.entry(k).or_insert(v);
                            }
                            if is_favorite {
                                asset
                                    .metadata
                                    .entry("Good Take".to_string())
                                    .or_insert_with(|| "true".to_string());
                            }
                            if is_rejected {
                                asset
                                    .metadata
                                    .entry("Hide".to_string())
                                    .or_insert_with(|| "true".to_string());
                            }
                            if !keywords.is_empty() {
                                let existing =
                                    asset.metadata.entry("Keywords".to_string()).or_default();
                                for kw in keywords {
                                    if !existing.split(',').any(|k| k.trim() == kw) {
                                        if !existing.is_empty() {
                                            existing.push_str(", ");
                                        }
                                        existing.push_str(&kw);
                                    }
                                }
                            }
                            if !raw_markers.is_empty() {
                                let asset_fps = asset.effective_format(&self.formats).fps;
                                let origin = clip_start_attr.unwrap_or(asset.start);
                                for (is_ch, ms, md, mname, mnote, mcolor) in raw_markers {
                                    let frame = ms
                                        .map(|s| (s - origin).to_frames(asset_fps).max(0))
                                        .unwrap_or(0);
                                    let duration_frames = md.to_frames(asset_fps).max(1);
                                    let dup = asset.markers.iter().any(|e| {
                                        e.frame == frame && e.name == mname && e.comment == mnote
                                    });
                                    if !dup {
                                        asset.markers.push(Marker {
                                            frame,
                                            duration_frames,
                                            name: mname,
                                            comment: mnote,
                                            color: mcolor,
                                            scope: MarkerScope::Clip,
                                            marker_type: if is_ch {
                                                MarkerType::Chapter
                                            } else {
                                                MarkerType::Comment
                                            },
                                            ..Default::default()
                                        });
                                    }
                                }
                                asset.markers.sort_by_key(|m| m.frame);
                            }
                            if !asset.path.is_empty() && seen_paths.insert(asset.path.clone()) {
                                media_paths.push(asset.path.clone());
                            }
                        }
                    }
                }
                "ref-clip" | "mc-clip" => {
                    if let Some(rid) = child.attribute("ref")
                        && let Some(mdef) = self.media_defs.get(rid)
                    {
                        let sid = match mdef {
                            MediaDef::Compound(s) => s.id.clone(),
                            MediaDef::Multicam { seq, .. } => seq.id.clone(),
                        };
                        if !sequence_ids.contains(&sid) {
                            sequence_ids.push(sid);
                        }
                    }
                }
                _ => {}
            }
        }

        bins.push(ProjectBin {
            id: bin_id,
            name: bin_name,
            parent_id: None,
            media_paths,
            sequence_ids,
            label_name: None,
            label_preset_index: None,
            metadata: BTreeMap::new(),
            custom_metadata: BTreeMap::new(),
        });
    }

    fn parse_project_node(&mut self, proj_node: Node<'_, '_>) -> Option<Sequence> {
        let seq_node = proj_node
            .children()
            .find(|n| n.is_element() && n.has_tag_name("sequence"))?;
        let name = proj_node
            .attribute("name")
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("Untitled Timeline")
            .to_string();
        let id = proj_node
            .attribute("uid")
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| Uuid::new_v4().to_string());

        Some(self.parse_sequence_node(seq_node, &id, &name, SequenceKind::Timeline))
    }

    fn parse_sequence_node(
        &mut self,
        seq_node: Node<'_, '_>,
        id: &str,
        name: &str,
        kind: SequenceKind,
    ) -> Sequence {
        let fmt = seq_node
            .attribute("format")
            .and_then(|fid| self.formats.get(fid))
            .cloned()
            .unwrap_or_default();
        if kind == SequenceKind::Timeline
            && self.primary_color_space.is_none()
            && let Some(cs) = &fmt.color_space
        {
            self.primary_color_space = Some(cs.clone());
        }

        let tc_start = seq_node
            .attribute("tcStart")
            .and_then(FcpTime::parse)
            .unwrap_or(FcpTime::ZERO);
        let start_tc_frame = tc_start.to_frames(fmt.fps).max(0);
        let declared_dur = seq_node
            .attribute("duration")
            .and_then(FcpTime::parse)
            .map(|t| t.to_frames(fmt.fps).max(0))
            .unwrap_or(0);

        let mut tb = TrackBuilder::new(fmt.width, fmt.height, fmt.fps, tc_start);
        let mut markers: Vec<Marker> = Vec::new();

        if let Some(spine) = seq_node
            .children()
            .find(|n| n.is_element() && n.has_tag_name("spine"))
        {
            self.walk_spine_children(spine, tc_start, 0, &mut tb, &mut markers);
        }

        let mut metadata = BTreeMap::new();
        if let Some(cs) = fmt.color_space {
            metadata.insert("color_space".to_string(), cs);
        }
        if fmt.interlaced {
            metadata.insert("interlaced".to_string(), "true".to_string());
        }

        let (video_tracks, audio_tracks, subtitle_tracks, audio_buses) = tb.finish();
        let mut seq = Sequence {
            id: id.to_string(),
            name: name.to_string(),
            kind,
            width: fmt.width,
            height: fmt.height,
            frame_rate: fmt.fps,
            duration_frames: declared_dur,
            start_tc_frame,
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
        seq
    }

    fn walk_spine_children(
        &mut self,
        spine_node: Node<'_, '_>,
        spine_origin: FcpTime,
        spine_lane: i32,
        tb: &mut TrackBuilder,
        markers: &mut Vec<Marker>,
    ) {
        if tb.depth >= MAX_FCPXML_DEPTH {
            return;
        }
        tb.depth += 1;
        let children: Vec<Node<'_, '_>> =
            spine_node.children().filter(|n| n.is_element()).collect();
        let is_secondary = spine_lane != 0;
        let mut cursor = spine_origin;
        // Defer secondary-spine transitions until after the spine's clips have been placed so
        // video transitions on a negative-lane secondary storyline (e.g. `<spine lane="-1">`
        // holding an A/V clip whose video bumped to V2) attach to the actual video track!
        let mut deferred_secondary_transitions: Vec<(Node<'_, '_>, FcpTime, &'static str)> =
            Vec::new();
        let prev_last_video_slot = tb.last_video_slot;
        tb.last_video_slot = None;

        for (idx, child) in children.iter().copied().enumerate() {
            let tag = child.tag_name().name();
            if tag == "transition" {
                let has_prev =
                    idx > 0 && !matches!(children[idx - 1].tag_name().name(), "gap" | "transition");
                let has_next = idx + 1 < children.len()
                    && !matches!(children[idx + 1].tag_name().name(), "gap" | "transition");
                let alignment = match (has_prev, has_next) {
                    (false, true) => "start",
                    (true, false) => "end",
                    _ => "center",
                };
                if is_secondary {
                    deferred_secondary_transitions.push((child, cursor, alignment));
                } else {
                    self.parse_transition(
                        child,
                        cursor,
                        None,
                        spine_lane,
                        None,
                        alignment,
                        tb,
                        markers,
                    );
                }
                continue;
            }
            let elem_offset = match child.attribute("offset").and_then(FcpTime::parse) {
                Some(raw_off) if is_secondary => spine_origin + raw_off,
                Some(raw_off) => raw_off,
                None => cursor,
            };
            let elem_dur = child
                .attribute("duration")
                .and_then(FcpTime::parse)
                .unwrap_or(FcpTime::ZERO);

            self.parse_timeline_item(child, elem_offset, spine_lane, tb, markers);
            if elem_dur.num > 0 {
                cursor = elem_offset + elem_dur;
            }
        }
        let spine_video_slot = tb.last_video_slot;
        tb.last_video_slot = prev_last_video_slot.or(spine_video_slot);
        for (tr_node, tr_cursor, alignment) in deferred_secondary_transitions {
            self.parse_transition(
                tr_node,
                tr_cursor,
                Some(spine_origin),
                spine_lane,
                spine_video_slot,
                alignment,
                tb,
                markers,
            );
        }
        tb.depth -= 1;
    }

    fn parse_timeline_item(
        &mut self,
        node: Node<'_, '_>,
        timeline_offset: FcpTime,
        lane: i32,
        tb: &mut TrackBuilder,
        markers: &mut Vec<Marker>,
    ) {
        if tb.depth >= MAX_FCPXML_DEPTH {
            return;
        }
        tb.depth += 1;
        let tag = node.tag_name().name();
        match tag {
            "audition" => {
                // Active pick is the first element child of <audition>
                if let Some(active) = node.children().find(|n| n.is_element()) {
                    self.parse_timeline_item(active, timeline_offset, lane, tb, markers);
                }
            }
            "gap" => {
                let local_start = node
                    .attribute("start")
                    .and_then(FcpTime::parse)
                    .unwrap_or(FcpTime::ZERO);
                self.collect_item_markers(node, timeline_offset, local_start, tb, markers);
                self.walk_connected_children(node, timeline_offset, local_start, tb, markers);
            }
            "asset-clip" => {
                self.parse_asset_clip(node, timeline_offset, lane, tb, markers);
            }
            "clip" | "sync-clip" => {
                self.parse_compound_wrapper_clip(node, timeline_offset, lane, tb, markers);
            }
            "video" => {
                self.parse_bare_media_component(
                    node,
                    timeline_offset,
                    lane,
                    true,
                    None,
                    tb,
                    markers,
                );
            }
            "audio" => {
                self.parse_bare_media_component(
                    node,
                    timeline_offset,
                    lane,
                    false,
                    None,
                    tb,
                    markers,
                );
            }
            "ref-clip" => {
                self.parse_ref_clip(node, timeline_offset, lane, tb, markers);
            }
            "mc-clip" => {
                self.parse_mc_clip(node, timeline_offset, lane, tb, markers);
            }
            "title" => {
                self.parse_title_item(node, timeline_offset, lane, tb, markers);
            }
            "caption" => {
                self.parse_caption_item(node, timeline_offset, lane, tb);
            }
            _ => {}
        }
        tb.depth -= 1;
    }

    fn walk_connected_children(
        &mut self,
        parent: Node<'_, '_>,
        parent_timeline_offset: FcpTime,
        parent_local_start: FcpTime,
        tb: &mut TrackBuilder,
        markers: &mut Vec<Marker>,
    ) {
        let saved_last_video_slot = tb.last_video_slot;
        for child in parent.children().filter(|n| n.is_element()) {
            let Some(lane_str) = child.attribute("lane") else {
                continue;
            };
            let lane = lane_str.parse::<i32>().unwrap_or(0);
            let child_offset = child
                .attribute("offset")
                .and_then(FcpTime::parse)
                .unwrap_or(parent_local_start);
            let child_timeline_offset =
                parent_timeline_offset + (child_offset - parent_local_start);

            if child.has_tag_name("spine") {
                self.walk_spine_children(child, child_timeline_offset, lane, tb, markers);
            } else {
                self.parse_timeline_item(child, child_timeline_offset, lane, tb, markers);
            }
        }
        tb.last_video_slot = saved_last_video_slot;
    }

    fn parse_asset_clip(
        &mut self,
        node: Node<'_, '_>,
        timeline_offset: FcpTime,
        lane: i32,
        tb: &mut TrackBuilder,
        markers: &mut Vec<Marker>,
    ) {
        let Some(ref_id) = node.attribute("ref") else {
            return;
        };
        let Some(asset) = self.assets.get(ref_id).cloned() else {
            return;
        };

        let asset_fmt = asset.effective_format(&self.formats);
        let dur_time = node
            .attribute("duration")
            .and_then(FcpTime::parse)
            .unwrap_or(asset.duration);
        let local_start = node
            .attribute("start")
            .and_then(FcpTime::parse)
            .unwrap_or(asset.start);

        let start_frame = (timeline_offset - tb.tc_start).to_frames(tb.seq_fps).max(0);
        let end_frame = (timeline_offset + dur_time - tb.tc_start)
            .to_frames(tb.seq_fps)
            .max(start_frame.saturating_add(1));

        let clip_name = node
            .attribute("name")
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&asset.name)
            .to_string();
        let enabled = node.attribute("enabled").map(|s| s != "0").unwrap_or(true);

        let conform_scale = node
            .children()
            .find(|n| n.is_element() && n.has_tag_name("conform-rate"))
            .filter(|cr| cr.attribute("scaleEnabled") != Some("0"))
            .and_then(|cr| cr.attribute("srcFrameRate").and_then(|s| s.parse::<f64>().ok()))
            .filter(|&sf| sf.is_finite() && sf > 0.0 && tb.seq_fps.as_f64() > 0.0)
            .map(|src_fps| src_fps / tb.seq_fps.as_f64())
            .filter(|&s| (s - 1.0).abs() > 1e-4)
            .unwrap_or(1.0);

        let has_time_map = node
            .children()
            .any(|n| n.is_element() && n.has_tag_name("timeMap"));
        let (mut speed_percent, reversed, src_in_frame, mut src_out_frame, speed_keyframes) =
            parse_retiming_and_source_range(
                node,
                local_start,
                dur_time,
                asset.start,
                asset_fmt.fps,
            );
        if (conform_scale - 1.0).abs() > 1e-4 && !has_time_map && speed_keyframes.is_empty() {
            speed_percent /= conform_scale;
            let conformed_src_dur =
                ((dur_time.as_seconds() / conform_scale) * asset_fmt.fps.as_f64())
                    .round()
                    .max(1.0) as i64;
            src_out_frame = src_in_frame + conformed_src_dur;
        }

        let adj = self.parse_clip_adjustments_and_effects(
            node,
            local_start,
            dur_time,
            tb.seq_fps,
            tb.seq_width,
            tb.seq_height,
            TrackKind::Video,
        );

        // Determine whether video and/or audio should be emitted for this <asset-clip>
        let src_enable = node.attribute("srcEnable").unwrap_or("all");
        let audio_channel_sources: Vec<Node<'_, '_>> = node
            .children()
            .filter(|n| n.is_element() && n.has_tag_name("audio-channel-source"))
            .collect();
        let all_audio_disabled = !audio_channel_sources.is_empty()
            && audio_channel_sources
                .iter()
                .all(|n| n.attribute("active") == Some("0"));

        let emit_video = asset.has_video && src_enable != "audio";
        let emit_audio = asset.has_audio && src_enable != "video" && !all_audio_disabled;

        let link_group_id = if emit_video && emit_audio {
            Some(self.alloc_id("fcp-link"))
        } else {
            None
        };

        // Split audio filters onto the audio clip if both video & audio exist
        let (video_effects, audio_effects) = if emit_video && emit_audio {
            let mut v_fx = Vec::new();
            let mut a_fx = Vec::new();
            for fx in adj.effects {
                if fx.media_kind == TrackKind::Audio {
                    a_fx.push(fx);
                } else {
                    v_fx.push(fx);
                }
            }
            (v_fx, a_fx)
        } else if emit_video {
            (adj.effects, Vec::new())
        } else {
            (Vec::new(), adj.effects)
        };

        if emit_video {
            let mut v_motion = adj.motion;
            apply_fcp_spatial_conform(
                &mut v_motion,
                adj.conform_mode,
                asset_fmt.width,
                asset_fmt.height,
                tb.seq_width,
                tb.seq_height,
            );
            let v_clip = Clip {
                id: self.alloc_id("clip"),
                name: clip_name.clone(),
                media_id: asset.id.clone(),
                media_path: asset.path.clone(),
                media_kind: asset.media_kind,
                source_kind: ClipSourceKind::Media,
                solid_color: None,
                active_angle: None,
                start_frame,
                end_frame,
                source_in_frame: src_in_frame,
                source_out_frame: src_out_frame,
                start_ticks: None,
                end_ticks: None,
                source_in_ticks: None,
                source_out_ticks: None,
                source_fps: asset_fmt.fps,
                source_width: asset_fmt.width,
                source_height: asset_fmt.height,
                speed_percent,
                reversed,
                speed_keyframes: speed_keyframes.clone(),
                retime_interpolation: RetimeInterpolation::Default,
                maintain_audio_pitch: None,
                enabled,
                audio_channel: 0,
                audio_source_channels: Vec::new(),
                link_group_id: link_group_id.clone(),
                label_name: None,
                label_preset_index: None,
                motion: v_motion,
                opacity: adj.opacity,
                opacity_keyframes: adj.opacity_keyframes,
                blend_mode: adj.blend_mode,
                volume_db: 0.0,
                volume_keyframes: Vec::new(),
                pan: 0.0,
                pan_keyframes: Vec::new(),
                pitch_semitones: 0.0,
                fade_in_frames: adj.video_fade_in_frames,
                fade_out_frames: adj.video_fade_out_frames,
                fade_in_curve: None,
                fade_out_curve: None,
                lumetri_effects: adj.lumetri_effects,
                effects: video_effects,
                markers: Vec::new(),
                title_data: None,
            };
            let pref_v = lane.max(0) as usize;
            tb.place_video_clip(pref_v, v_clip);
        }

        if emit_audio {
            let pref_a = if lane < 0 {
                lane.unsigned_abs().saturating_sub(1) as usize
            } else {
                0
            };
            let clip_audio_role = node.attribute("audioRole").or_else(|| node.attribute("role"));
            let audio_env_start = node
                .attribute("audioStart")
                .and_then(FcpTime::parse)
                .unwrap_or(local_start);
            let audio_env_dur = node
                .attribute("audioDuration")
                .and_then(FcpTime::parse)
                .unwrap_or(dur_time);
            // When `<conform-rate>` is active (e.g. 24fps in 25fps -> conform_scale = 0.96),
            // `start` and `audioStart` are in unconformed media seconds while `duration`,
            // `audioDuration`, `<audio-channel-source start/duration>`, and keyframe timestamps
            // are in conformed timeline seconds (`media_sec * conform_scale`).
            let local_start_conf_sec = local_start.as_seconds() * conform_scale;
            let audio_env_start_conf_sec = audio_env_start.as_seconds() * conform_scale;
            let audio_env_dur_sec = audio_env_dur.as_seconds().max(0.0);
            let audio_env_end_conf_sec = audio_env_start_conf_sec + audio_env_dur_sec;
            let retime_speed = if !has_time_map
                && speed_keyframes.is_empty()
                && (conform_scale - 1.0).abs() > 1e-4
            {
                1.0
            } else if speed_percent.abs() > 1e-3 {
                speed_percent / 100.0
            } else {
                1.0
            };
            // Parent volume keyframes from `parse_clip_adjustments_and_effects` are relative to
            // `local_start_conf_sec`; shift to `audio_env_start_conf_sec` for envelope-local composition.
            let parent_vol_shift = local_start_conf_sec - audio_env_start_conf_sec;
            let parent_env_vol_kfs: Vec<ScalarKeyframe> = adj
                .volume_keyframes
                .iter()
                .map(|kf| ScalarKeyframe {
                    time_sec: kf.time_sec + parent_vol_shift,
                    value: kf.value,
                    interpolation: Default::default(),
                })
                .collect();

            if !audio_channel_sources.is_empty() {
                for (idx, acs_node) in audio_channel_sources.iter().enumerate() {
                    let channels: Vec<u32> = acs_node
                        .attribute("srcCh")
                        .map(|s| {
                            s.split(',')
                                .filter_map(|tok| tok.trim().parse::<u32>().ok())
                                .filter(|&c| c > 0)
                                .collect()
                        })
                        .unwrap_or_default();
                    let first_ch = channels.first().copied().unwrap_or((idx as u32) + 1);
                    let ch_width = (channels.len() as u32).max(1);
                    let src_ch_pairs = map_fcp_src_channels(
                        if channels.is_empty() {
                            std::slice::from_ref(&first_ch)
                        } else {
                            &channels
                        },
                        &asset.audio_stream_channels,
                    );
                    let acs_active = acs_node
                        .attribute("active")
                        .map(|s| s != "0")
                        .unwrap_or(true);
                    let acs_enabled = acs_node
                        .attribute("enabled")
                        .map(|s| s != "0")
                        .unwrap_or(true);
                    let comp_enabled = enabled && acs_active && acs_enabled;
                    let comp_role = acs_node.attribute("role").or(clip_audio_role);

                    let explicit_start = acs_node.attribute("start").and_then(FcpTime::parse);
                    let explicit_dur = acs_node.attribute("duration").and_then(FcpTime::parse);
                    let comp_start_conf_sec = explicit_start
                        .map(FcpTime::as_seconds)
                        .unwrap_or(audio_env_start_conf_sec);
                    // In FCPXML, when `<audio-channel-source>` specifies `start` without `duration`,
                    // the component runs until the parent audio envelope end (not `start + audioDuration`).
                    let comp_dur_conf_sec = match explicit_dur {
                        Some(d) => d.as_seconds().max(0.0),
                        None => (audio_env_end_conf_sec - comp_start_conf_sec).max(0.0),
                    };
                    let comp_start_conf =
                        FcpTime::new((comp_start_conf_sec * 720_000.0).round() as i128, 720_000);
                    let comp_dur_conf =
                        FcpTime::new((comp_dur_conf_sec * 720_000.0).round() as i128, 720_000);

                    let comp_tl_offset_sec = timeline_offset.as_seconds()
                        + (comp_start_conf_sec - local_start_conf_sec) / retime_speed;
                    // When `<timeMap>` is present, `<asset-clip duration>` / `audioDuration` /
                    // `<audio-channel-source duration>` are already post-retime timeline seconds.
                    let comp_tl_dur_sec = if has_time_map {
                        comp_dur_conf_sec.max(0.0)
                    } else {
                        (comp_dur_conf_sec / retime_speed).max(0.0)
                    };
                    let comp_start_frame = ((comp_tl_offset_sec - tb.tc_start.as_seconds())
                        * tb.seq_fps.as_f64())
                    .round()
                    .max(0.0) as i64;
                    let comp_end_frame = ((comp_tl_offset_sec + comp_tl_dur_sec
                        - tb.tc_start.as_seconds())
                        * tb.seq_fps.as_f64())
                    .round()
                    .max(comp_start_frame.saturating_add(1) as f64)
                        as i64;

                    let comp_unconf_start = FcpTime::new(
                        ((comp_start_conf_sec / conform_scale) * 720_000.0).round() as i128,
                        720_000,
                    );
                    let comp_unconf_dur = FcpTime::new(
                        ((comp_dur_conf_sec / conform_scale) * 720_000.0).round() as i128,
                        720_000,
                    );
                    let (_, _, comp_src_in, comp_src_out, _) = parse_retiming_and_source_range(
                        node,
                        comp_unconf_start,
                        comp_unconf_dur,
                        asset.start,
                        asset_fmt.fps,
                    );

                    let comp_adj = self.parse_clip_adjustments_and_effects(
                        *acs_node,
                        comp_start_conf,
                        comp_dur_conf,
                        tb.seq_fps,
                        tb.seq_width,
                        tb.seq_height,
                        TrackKind::Audio,
                    );
                    let has_own_pan = acs_node
                        .children()
                        .any(|n| n.is_element() && n.has_tag_name("adjust-panner"));

                    // Compose parent clip `<adjust-volume>` (gain + keyframes + fades) additively
                    // with this component's `<adjust-volume>`.
                    let (vol_db, vol_kfs, fade_in, fade_out) = compose_fcp_volume_curves(
                        adj.volume_db,
                        &parent_env_vol_kfs,
                        adj.audio_fade_in_frames,
                        adj.audio_fade_out_frames,
                        audio_env_start_conf_sec,
                        audio_env_dur_sec,
                        comp_adj.volume_db,
                        &comp_adj.volume_keyframes,
                        comp_adj.audio_fade_in_frames,
                        comp_adj.audio_fade_out_frames,
                        comp_start_conf_sec,
                        comp_dur_conf_sec,
                        tb.seq_fps,
                    );
                    let (pan, pan_kfs) = if has_own_pan {
                        (comp_adj.pan, comp_adj.pan_keyframes)
                    } else {
                        let shift = local_start_conf_sec - comp_start_conf_sec;
                        let kfs = adj
                            .pan_keyframes
                            .iter()
                            .map(|kf| ScalarKeyframe {
                                time_sec: (kf.time_sec + shift).clamp(0.0, comp_dur_conf_sec),
                                value: kf.value,
                                interpolation: Default::default(),
                            })
                            .collect();
                        (adj.pan, kfs)
                    };

                    let mut comp_fx = comp_adj.effects;
                    if comp_enabled {
                        for pf in &audio_effects {
                            if !comp_fx.iter().any(|e| e.match_name == pf.match_name) {
                                comp_fx.push(pf.clone());
                            }
                        }
                    }

                    let a_clip = Clip {
                        id: self.alloc_id("clip"),
                        name: clip_name.clone(),
                        media_id: asset.id.clone(),
                        media_path: asset.path.clone(),
                        media_kind: if emit_video {
                            asset.media_kind
                        } else {
                            MediaKind::Audio
                        },
                        source_kind: ClipSourceKind::Media,
                        solid_color: None,
                        active_angle: None,
                        start_frame: comp_start_frame,
                        end_frame: comp_end_frame,
                        source_in_frame: comp_src_in,
                        source_out_frame: comp_src_out,
                        start_ticks: None,
                        end_ticks: None,
                        source_in_ticks: None,
                        source_out_ticks: None,
                        source_fps: asset_fmt.fps,
                        source_width: asset_fmt.width,
                        source_height: asset_fmt.height,
                        speed_percent,
                        reversed,
                        speed_keyframes: speed_keyframes.clone(),
                        retime_interpolation: RetimeInterpolation::Default,
                        maintain_audio_pitch: None,
                        enabled: comp_enabled,
                        audio_channel: first_ch,
                        audio_source_channels: src_ch_pairs,
                        link_group_id: link_group_id.clone(),
                        label_name: None,
                        label_preset_index: None,
                        motion: MotionTransform::default(),
                        opacity: 100.0,
                        opacity_keyframes: Vec::new(),
                        blend_mode: BlendMode::Normal,
                        volume_db: vol_db,
                        volume_keyframes: vol_kfs,
                        pan,
                        pan_keyframes: pan_kfs,
                        pitch_semitones: 0.0,
                        fade_in_frames: fade_in,
                        fade_out_frames: fade_out,
                        fade_in_curve: None,
                        fade_out_curve: None,
                        lumetri_effects: Vec::new(),
                        effects: comp_fx,
                        markers: Vec::new(),
                        title_data: None,
                    };
                    tb.place_audio_clip(pref_a + idx, a_clip, ch_width, comp_role);
                }
            } else {
                let a_tl_offset_sec = timeline_offset.as_seconds()
                    + (audio_env_start_conf_sec - local_start_conf_sec) / retime_speed;
                let a_tl_dur_sec = if has_time_map {
                    audio_env_dur_sec.max(0.0)
                } else {
                    (audio_env_dur_sec / retime_speed).max(0.0)
                };
                let a_start_frame = if audio_env_start == local_start {
                    start_frame
                } else {
                    ((a_tl_offset_sec - tb.tc_start.as_seconds()) * tb.seq_fps.as_f64())
                        .round()
                        .max(0.0) as i64
                };
                let a_end_frame = if audio_env_start == local_start && audio_env_dur == dur_time {
                    end_frame
                } else {
                    ((a_tl_offset_sec + a_tl_dur_sec - tb.tc_start.as_seconds())
                        * tb.seq_fps.as_f64())
                    .round()
                    .max(a_start_frame.saturating_add(1) as f64) as i64
                };
                let (a_src_in, a_src_out) =
                    if audio_env_start == local_start && audio_env_dur == dur_time {
                        (src_in_frame, src_out_frame)
                    } else {
                        let env_unconf_dur = FcpTime::new(
                            ((audio_env_dur_sec / conform_scale) * 720_000.0).round() as i128,
                            720_000,
                        );
                        let (_, _, si, so, _) = parse_retiming_and_source_range(
                            node,
                            audio_env_start,
                            env_unconf_dur,
                            asset.start,
                            asset_fmt.fps,
                        );
                        (si, so)
                    };
                let (vol_db, vol_kfs) =
                    slice_db_curve(adj.volume_db, &parent_env_vol_kfs, audio_env_dur_sec);
                let pan_kfs = if parent_vol_shift.abs() > 1e-6 {
                    adj.pan_keyframes
                        .into_iter()
                        .map(|kf| ScalarKeyframe {
                            time_sec: (kf.time_sec + parent_vol_shift).clamp(0.0, audio_env_dur_sec),
                            value: kf.value,
                            interpolation: Default::default(),
                        })
                        .collect()
                } else {
                    adj.pan_keyframes
                };
                let ch_width = asset.audio_channels.max(1);
                let src_ch_pairs = map_fcp_src_channels(
                    &(1..=ch_width).collect::<Vec<_>>(),
                    &asset.audio_stream_channels,
                );
                let a_clip = Clip {
                    id: self.alloc_id("clip"),
                    name: clip_name,
                    media_id: asset.id.clone(),
                    media_path: asset.path.clone(),
                    media_kind: if emit_video {
                        asset.media_kind
                    } else {
                        MediaKind::Audio
                    },
                    source_kind: ClipSourceKind::Media,
                    solid_color: None,
                    active_angle: None,
                    start_frame: a_start_frame,
                    end_frame: a_end_frame,
                    source_in_frame: a_src_in,
                    source_out_frame: a_src_out,
                    start_ticks: None,
                    end_ticks: None,
                    source_in_ticks: None,
                    source_out_ticks: None,
                    source_fps: asset_fmt.fps,
                    source_width: asset_fmt.width,
                    source_height: asset_fmt.height,
                    speed_percent,
                    reversed,
                    speed_keyframes: speed_keyframes.clone(),
                    retime_interpolation: RetimeInterpolation::Default,
                    maintain_audio_pitch: None,
                    enabled,
                    audio_channel: 1,
                    audio_source_channels: src_ch_pairs,
                    link_group_id,
                    label_name: None,
                    label_preset_index: None,
                    motion: MotionTransform::default(),
                    opacity: 100.0,
                    opacity_keyframes: Vec::new(),
                    blend_mode: BlendMode::Normal,
                    volume_db: vol_db,
                    volume_keyframes: vol_kfs,
                    pan: adj.pan,
                    pan_keyframes: pan_kfs,
                    pitch_semitones: 0.0,
                    fade_in_frames: adj.audio_fade_in_frames,
                    fade_out_frames: adj.audio_fade_out_frames,
                    fade_in_curve: None,
                    fade_out_curve: None,
                    lumetri_effects: Vec::new(),
                    effects: audio_effects,
                    markers: Vec::new(),
                    title_data: None,
                };
                tb.place_audio_clip(pref_a, a_clip, ch_width, clip_audio_role);
            }
        }

        self.collect_item_markers(node, timeline_offset, local_start, tb, markers);
        self.walk_connected_children(node, timeline_offset, local_start, tb, markers);
    }

    fn parse_compound_wrapper_clip(
        &mut self,
        node: Node<'_, '_>,
        timeline_offset: FcpTime,
        lane: i32,
        tb: &mut TrackBuilder,
        markers: &mut Vec<Marker>,
    ) {
        let local_start = node
            .attribute("start")
            .and_then(FcpTime::parse)
            .unwrap_or(FcpTime::ZERO);
        let wrapper_dur = node
            .attribute("duration")
            .and_then(FcpTime::parse)
            .unwrap_or(FcpTime::ZERO);
        let wrapper_window = if wrapper_dur.num > 0 {
            Some((timeline_offset, timeline_offset + wrapper_dur))
        } else {
            None
        };
        let wrapper_name = node.attribute("name").map(|s| s.to_string());
        let wrapper_enabled = node.attribute("enabled").map(|s| s != "0").unwrap_or(true);

        let wrapper_adj = self.parse_clip_adjustments_and_effects(
            node,
            local_start,
            wrapper_dur,
            tb.seq_fps,
            tb.seq_width,
            tb.seq_height,
            TrackKind::Video,
        );

        let link_group_id = self.alloc_id("fcp-link");

        // Direct non-lane <video> / <audio> children inside <clip> / <sync-clip>
        let mut has_direct_media = false;
        for child in node.children().filter(|n| n.is_element()) {
            if child.attribute("lane").is_some() {
                continue;
            }
            match child.tag_name().name() {
                "video" => {
                    has_direct_media = true;
                    let child_off = child
                        .attribute("offset")
                        .and_then(FcpTime::parse)
                        .unwrap_or(local_start);
                    let child_tl_off = timeline_offset + (child_off - local_start);
                    self.parse_bare_media_component_with_overrides(
                        child,
                        child_tl_off,
                        lane,
                        true,
                        Some(link_group_id.clone()),
                        wrapper_name.as_deref(),
                        wrapper_window,
                        wrapper_enabled,
                        Some(&wrapper_adj),
                        tb,
                        markers,
                    );
                }
                "audio" => {
                    has_direct_media = true;
                    let child_off = child
                        .attribute("offset")
                        .and_then(FcpTime::parse)
                        .unwrap_or(local_start);
                    let child_tl_off = timeline_offset + (child_off - local_start);
                    self.parse_bare_media_component_with_overrides(
                        child,
                        child_tl_off,
                        lane,
                        false,
                        Some(link_group_id.clone()),
                        wrapper_name.as_deref(),
                        wrapper_window,
                        wrapper_enabled,
                        Some(&wrapper_adj),
                        tb,
                        markers,
                    );
                }
                _ => {}
            }
        }

        // Also handle connected audio/video inside <sync-clip> or <clip>
        self.collect_item_markers(node, timeline_offset, local_start, tb, markers);
        if has_direct_media
            || node
                .children()
                .any(|c| c.is_element() && c.attribute("lane").is_some())
        {
            self.walk_connected_children(node, timeline_offset, local_start, tb, markers);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn parse_bare_media_component(
        &mut self,
        node: Node<'_, '_>,
        timeline_offset: FcpTime,
        lane: i32,
        is_video: bool,
        link_group_id: Option<String>,
        tb: &mut TrackBuilder,
        markers: &mut Vec<Marker>,
    ) {
        self.parse_bare_media_component_with_overrides(
            node,
            timeline_offset,
            lane,
            is_video,
            link_group_id,
            None,
            None,
            true,
            None,
            tb,
            markers,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn parse_bare_media_component_with_overrides(
        &mut self,
        node: Node<'_, '_>,
        timeline_offset: FcpTime,
        lane: i32,
        is_video: bool,
        link_group_id: Option<String>,
        fallback_name: Option<&str>,
        clamp_window: Option<(FcpTime, FcpTime)>,
        parent_enabled: bool,
        parent_adj: Option<&ClipAdjustments>,
        tb: &mut TrackBuilder,
        markers: &mut Vec<Marker>,
    ) {
        let Some(ref_id) = node.attribute("ref") else {
            return;
        };
        let Some(asset) = self.assets.get(ref_id).cloned() else {
            // Native FCP 11 Adjustment Clip generator: <video ref="r_effect"> where effect uid="FFAdjustmentEffect"
            let local_start = node
                .attribute("start")
                .and_then(FcpTime::parse)
                .unwrap_or(FcpTime::ZERO);
            if is_video
                && let Some(eff) = self.effects.get(ref_id).cloned()
                && (eff.uid == "FFAdjustmentEffect"
                    || eff.name.to_ascii_lowercase().contains("adjustment")
                    || node
                        .attribute("name")
                        .is_some_and(|n| n.to_ascii_lowercase().contains("adjustment")))
            {
                let dur = node
                    .attribute("duration")
                    .and_then(FcpTime::parse)
                    .unwrap_or(FcpTime::ZERO);
                let start_frame = (timeline_offset - tb.tc_start).to_frames(tb.seq_fps).max(0);
                let dur_frames = dur.to_frames(tb.seq_fps).max(1);
                let clip_name = node
                    .attribute("name")
                    .filter(|s| !s.trim().is_empty())
                    .or(fallback_name)
                    .unwrap_or(&eff.name)
                    .to_string();
                let enabled =
                    parent_enabled && node.attribute("enabled").map(|s| s != "0").unwrap_or(true);
                let adj = self.parse_clip_adjustments_and_effects(
                    node,
                    local_start,
                    dur,
                    tb.seq_fps,
                    tb.seq_width,
                    tb.seq_height,
                    TrackKind::Video,
                );
                let preferred_track = if lane > 0 { lane as usize } else { 0 };
                tb.place_video_clip(
                    preferred_track,
                    Clip {
                        id: self.alloc_id("adj"),
                        name: clip_name,
                        media_kind: MediaKind::Video,
                        source_kind: ClipSourceKind::AdjustmentLayer,
                        start_frame,
                        end_frame: start_frame + dur_frames,
                        source_in_frame: 0,
                        source_out_frame: dur_frames,
                        source_fps: tb.seq_fps,
                        source_width: tb.seq_width,
                        source_height: tb.seq_height,
                        enabled,
                        motion: adj.motion,
                        opacity: adj.opacity,
                        opacity_keyframes: adj.opacity_keyframes,
                        blend_mode: adj.blend_mode,
                        fade_in_frames: adj.video_fade_in_frames,
                        fade_out_frames: adj.video_fade_out_frames,
                        fade_in_curve: None,
                        fade_out_curve: None,
                        lumetri_effects: adj.lumetri_effects,
                        effects: adj.effects,
                        ..Default::default()
                    },
                );
                self.collect_item_markers(node, timeline_offset, local_start, tb, markers);
                self.walk_connected_children(node, timeline_offset, local_start, tb, markers);
                return;
            }
            if is_video
                && let Some(eff) = self.effects.get(ref_id).cloned()
                && (eff.uid.contains("Solids.localized")
                    || eff.uid.contains("Generators.localized/Solids"))
            {
                let dur = node
                    .attribute("duration")
                    .and_then(FcpTime::parse)
                    .unwrap_or(FcpTime::ZERO);
                let start_frame = (timeline_offset - tb.tc_start).to_frames(tb.seq_fps).max(0);
                let dur_frames = dur.to_frames(tb.seq_fps).max(1);
                let clip_name = node
                    .attribute("name")
                    .filter(|s| !s.trim().is_empty())
                    .or(fallback_name)
                    .unwrap_or(&eff.name)
                    .to_string();
                let enabled =
                    parent_enabled && node.attribute("enabled").map(|s| s != "0").unwrap_or(true);
                let solid = parse_fcpxml_solid_color_data(node);
                let adj = self.parse_clip_adjustments_and_effects(
                    node,
                    local_start,
                    dur,
                    tb.seq_fps,
                    tb.seq_width,
                    tb.seq_height,
                    TrackKind::Video,
                );
                let preferred_track = if lane > 0 { lane as usize } else { 0 };
                tb.place_video_clip(
                    preferred_track,
                    Clip {
                        id: self.alloc_id("solid"),
                        name: clip_name,
                        media_kind: MediaKind::Video,
                        source_kind: ClipSourceKind::SolidColor,
                        solid_color: Some(solid),
                        start_frame,
                        end_frame: start_frame + dur_frames,
                        source_in_frame: 0,
                        source_out_frame: dur_frames,
                        source_fps: tb.seq_fps,
                        source_width: tb.seq_width,
                        source_height: tb.seq_height,
                        enabled,
                        motion: adj.motion,
                        opacity: adj.opacity,
                        opacity_keyframes: adj.opacity_keyframes,
                        blend_mode: adj.blend_mode,
                        fade_in_frames: adj.video_fade_in_frames,
                        fade_out_frames: adj.video_fade_out_frames,
                        fade_in_curve: None,
                        fade_out_curve: None,
                        lumetri_effects: adj.lumetri_effects,
                        effects: adj.effects,
                        ..Default::default()
                    },
                );
                self.collect_item_markers(node, timeline_offset, local_start, tb, markers);
                self.walk_connected_children(node, timeline_offset, local_start, tb, markers);
                return;
            }
            // Other generator <video ref="r_effect"> — walk its connected children/markers anyway
            self.collect_item_markers(node, timeline_offset, local_start, tb, markers);
            self.walk_connected_children(node, timeline_offset, local_start, tb, markers);
            return;
        };

        let asset_fmt = asset.effective_format(&self.formats);
        let raw_dur = node
            .attribute("duration")
            .and_then(FcpTime::parse)
            .unwrap_or(asset.duration);
        let raw_local_start = node
            .attribute("start")
            .and_then(FcpTime::parse)
            .unwrap_or(asset.start);

        // Clamp component to parent <clip> trimming window when nested inside a <clip>
        let (eff_tl_offset, eff_local_start, eff_dur) =
            if let Some((win_start, win_end)) = clamp_window {
                let raw_end = timeline_offset + raw_dur;
                let clamped_start = if timeline_offset < win_start {
                    win_start
                } else {
                    timeline_offset
                };
                let clamped_end = if raw_end > win_end { win_end } else { raw_end };
                let trim_in = clamped_start - timeline_offset;
                let dur = clamped_end - clamped_start;
                (clamped_start, raw_local_start + trim_in, dur)
            } else {
                (timeline_offset, raw_local_start, raw_dur)
            };

        if clamp_window.is_some() && eff_dur.num <= 0 {
            return;
        }

        let start_frame = (eff_tl_offset - tb.tc_start).to_frames(tb.seq_fps).max(0);
        let end_frame = (eff_tl_offset + eff_dur - tb.tc_start)
            .to_frames(tb.seq_fps)
            .max(start_frame.saturating_add(1));

        let clip_name = node
            .attribute("name")
            .filter(|s| !s.trim().is_empty())
            .or(fallback_name)
            .unwrap_or(&asset.name)
            .to_string();
        let enabled = parent_enabled && node.attribute("enabled").map(|s| s != "0").unwrap_or(true);

        let (speed_percent, reversed, src_in_frame, src_out_frame, speed_keyframes) =
            parse_retiming_and_source_range(
                node,
                eff_local_start,
                eff_dur,
                asset.start,
                asset_fmt.fps,
            );

        let mut own = self.parse_clip_adjustments_and_effects(
            node,
            eff_local_start,
            eff_dur,
            tb.seq_fps,
            tb.seq_width,
            tb.seq_height,
            if is_video {
                TrackKind::Video
            } else {
                TrackKind::Audio
            },
        );
        let mut motion = if !is_video {
            MotionTransform::default()
        } else if !own.motion.is_identity() {
            own.motion
        } else {
            parent_adj.map(|p| p.motion.clone()).unwrap_or_default()
        };
        if is_video {
            let eff_conform = if own.explicit_conform {
                own.conform_mode
            } else {
                parent_adj
                    .map(|p| p.conform_mode)
                    .unwrap_or(own.conform_mode)
            };
            apply_fcp_spatial_conform(
                &mut motion,
                eff_conform,
                asset_fmt.width,
                asset_fmt.height,
                tb.seq_width,
                tb.seq_height,
            );
        }
        let opacity = if !is_video {
            100.0
        } else if (own.opacity - 100.0).abs() > 1e-3 || own.opacity_keyframes.len() > 1 {
            own.opacity
        } else {
            parent_adj.map(|p| p.opacity).unwrap_or(100.0)
        };
        let opacity_keyframes = if !is_video {
            Vec::new()
        } else if own.opacity_keyframes.len() > 1 {
            own.opacity_keyframes
        } else {
            parent_adj
                .map(|p| p.opacity_keyframes.clone())
                .unwrap_or_default()
        };
        let blend_mode = if !is_video {
            BlendMode::Normal
        } else if !own.blend_mode.is_normal() {
            own.blend_mode
        } else {
            parent_adj
                .map(|p| p.blend_mode)
                .unwrap_or(BlendMode::Normal)
        };
        let volume_db = if is_video {
            0.0
        } else if own.volume_db.abs() > 1e-3 || own.volume_keyframes.len() > 1 {
            own.volume_db
        } else {
            parent_adj.map(|p| p.volume_db).unwrap_or(0.0)
        };
        let volume_keyframes = if is_video {
            Vec::new()
        } else if own.volume_keyframes.len() > 1 {
            own.volume_keyframes
        } else {
            parent_adj
                .map(|p| p.volume_keyframes.clone())
                .unwrap_or_default()
        };
        let (fade_in_frames, fade_out_frames) = if is_video {
            (
                if own.video_fade_in_frames > 0 {
                    own.video_fade_in_frames
                } else {
                    parent_adj.map(|p| p.video_fade_in_frames).unwrap_or(0)
                },
                if own.video_fade_out_frames > 0 {
                    own.video_fade_out_frames
                } else {
                    parent_adj.map(|p| p.video_fade_out_frames).unwrap_or(0)
                },
            )
        } else {
            (
                if own.audio_fade_in_frames > 0 {
                    own.audio_fade_in_frames
                } else {
                    parent_adj.map(|p| p.audio_fade_in_frames).unwrap_or(0)
                },
                if own.audio_fade_out_frames > 0 {
                    own.audio_fade_out_frames
                } else {
                    parent_adj.map(|p| p.audio_fade_out_frames).unwrap_or(0)
                },
            )
        };
        if let Some(p) = parent_adj {
            for fx in &p.effects {
                if (is_video && fx.media_kind == TrackKind::Video)
                    || (!is_video && fx.media_kind == TrackKind::Audio)
                {
                    own.effects.push(fx.clone());
                }
            }
        }

        let (pan, pan_keyframes) = if !is_video {
            let p = if own.pan.abs() > 1e-3 {
                own.pan
            } else {
                parent_adj.map(|pa| pa.pan).unwrap_or(0.0)
            };
            let pk = if !own.pan_keyframes.is_empty() {
                own.pan_keyframes
            } else {
                parent_adj
                    .map(|pa| pa.pan_keyframes.clone())
                    .unwrap_or_default()
            };
            (p, pk)
        } else {
            (0.0, Vec::new())
        };

        let clip = Clip {
            id: self.alloc_id("clip"),
            name: clip_name,
            media_id: asset.id.clone(),
            media_path: asset.path.clone(),
            media_kind: if is_video {
                asset.media_kind
            } else {
                MediaKind::Audio
            },
            source_kind: ClipSourceKind::Media,
            solid_color: None,
            active_angle: None,
            start_frame,
            end_frame,
            source_in_frame: src_in_frame,
            source_out_frame: src_out_frame,
            start_ticks: None,
            end_ticks: None,
            source_in_ticks: None,
            source_out_ticks: None,
            source_fps: asset_fmt.fps,
            source_width: asset_fmt.width,
            source_height: asset_fmt.height,
            speed_percent,
            reversed,
            speed_keyframes: speed_keyframes.clone(),
            retime_interpolation: RetimeInterpolation::Default,
            maintain_audio_pitch: None,
            enabled,
            audio_channel: if is_video { 0 } else { 1 },
            audio_source_channels: Vec::new(),
            link_group_id: link_group_id.clone(),
            label_name: None,
            label_preset_index: None,
            motion,
            opacity,
            opacity_keyframes,
            blend_mode,
            volume_db,
            volume_keyframes,
            pan,
            pan_keyframes,
            pitch_semitones: 0.0,
            fade_in_frames,
            fade_out_frames,
            fade_in_curve: None,
            fade_out_curve: None,
            lumetri_effects: if is_video {
                let mut lums = own.lumetri_effects;
                if let Some(p) = parent_adj {
                    lums.extend(p.lumetri_effects.iter().cloned());
                }
                lums
            } else {
                Vec::new()
            },
            effects: own.effects,
            markers: Vec::new(),
            title_data: None,
        };

        if is_video {
            tb.place_video_clip(lane.clamp(0, 256) as usize, clip);
        } else {
            let pref_a = if lane < 0 {
                (lane.unsigned_abs().saturating_sub(1)).min(256) as usize
            } else {
                0
            };
            let bare_role = node.attribute("role").or_else(|| node.attribute("audioRole"));
            let mut clip = clip;
            let dur_sec = ((end_frame - start_frame).max(0) as f64) / tb.seq_fps.as_f64().max(1.0);
            let (vdb, vkfs) = slice_db_curve(clip.volume_db, &clip.volume_keyframes, dur_sec);
            clip.volume_db = vdb;
            clip.volume_keyframes = vkfs;
            let ch_w = node
                .attribute("srcCh")
                .map(|s| {
                    s.split(',')
                        .filter_map(|tok| tok.trim().parse::<u32>().ok())
                        .filter(|&c| c > 0)
                        .collect::<Vec<_>>()
                })
                .filter(|v| !v.is_empty());
            let width = if let Some(ref chs) = ch_w {
                clip.audio_channel = chs[0];
                clip.audio_source_channels =
                    map_fcp_src_channels(chs, &asset.audio_stream_channels);
                chs.len() as u32
            } else {
                let w = asset.audio_channels.max(1);
                clip.audio_source_channels =
                    map_fcp_src_channels(&(1..=w).collect::<Vec<_>>(), &asset.audio_stream_channels);
                w
            };
            tb.place_audio_clip(pref_a, clip, width, bare_role);
        }

        // Handle nested <audio> inside <video> (both un-laned and lane="-1" embedded audio in <clip><video><audio .../></video></clip>)
        for child in node
            .children()
            .filter(|n| n.is_element() && n.has_tag_name("audio"))
        {
            let child_lane = child
                .attribute("lane")
                .and_then(|s| s.parse::<i32>().ok())
                .unwrap_or(-1);
            let child_off = child
                .attribute("offset")
                .and_then(FcpTime::parse)
                .unwrap_or(raw_local_start);
            let child_tl_off = timeline_offset + (child_off - raw_local_start);
            self.parse_bare_media_component_with_overrides(
                child,
                child_tl_off,
                child_lane,
                false,
                link_group_id.clone(),
                fallback_name,
                clamp_window,
                parent_enabled,
                parent_adj,
                tb,
                markers,
            );
        }

        self.collect_item_markers(node, timeline_offset, raw_local_start, tb, markers);
        // Walk any OTHER connected children (excluding <audio> already handled above)
        for child in node
            .children()
            .filter(|n| n.is_element() && !n.has_tag_name("audio"))
        {
            let Some(lane_str) = child.attribute("lane") else {
                continue;
            };
            let child_lane = lane_str.parse::<i32>().unwrap_or(0);
            let child_offset = child
                .attribute("offset")
                .and_then(FcpTime::parse)
                .unwrap_or(raw_local_start);
            let child_timeline_offset = timeline_offset + (child_offset - raw_local_start);
            if child.has_tag_name("spine") {
                self.walk_spine_children(child, child_timeline_offset, child_lane, tb, markers);
            } else {
                self.parse_timeline_item(child, child_timeline_offset, child_lane, tb, markers);
            }
        }
    }

    fn parse_ref_clip(
        &mut self,
        node: Node<'_, '_>,
        timeline_offset: FcpTime,
        lane: i32,
        tb: &mut TrackBuilder,
        markers: &mut Vec<Marker>,
    ) {
        let Some(ref_id) = node.attribute("ref") else {
            return;
        };
        let Some(MediaDef::Compound(comp_seq)) = self.media_defs.get(ref_id).cloned() else {
            return;
        };

        let dur_time = node
            .attribute("duration")
            .and_then(FcpTime::parse)
            .unwrap_or_else(|| FcpTime::from_frames(comp_seq.duration_frames, comp_seq.frame_rate));
        let comp_start = FcpTime::from_frames(comp_seq.start_tc_frame, comp_seq.frame_rate);
        let local_start = node
            .attribute("start")
            .and_then(FcpTime::parse)
            .unwrap_or(comp_start);

        let start_frame = (timeline_offset - tb.tc_start).to_frames(tb.seq_fps).max(0);
        let end_frame = (timeline_offset + dur_time - tb.tc_start)
            .to_frames(tb.seq_fps)
            .max(start_frame.saturating_add(1));
        let clip_name = node
            .attribute("name")
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&comp_seq.name)
            .to_string();
        let enabled = node.attribute("enabled").map(|s| s != "0").unwrap_or(true);

        let (speed_percent, reversed, src_in_frame, src_out_frame, speed_keyframes) =
            parse_retiming_and_source_range(
                node,
                local_start,
                dur_time,
                comp_start,
                comp_seq.frame_rate,
            );
        let adj = self.parse_clip_adjustments_and_effects(
            node,
            local_start,
            dur_time,
            tb.seq_fps,
            tb.seq_width,
            tb.seq_height,
            TrackKind::Video,
        );

        let src_enable = node.attribute("srcEnable").unwrap_or("all");
        let emit_video = src_enable != "audio";
        let emit_audio = !comp_seq.audio_tracks.is_empty() && src_enable != "video";
        let link_group_id = if emit_video && emit_audio {
            Some(self.alloc_id("fcp-link"))
        } else {
            None
        };

        if emit_video {
            let mut comp_motion = adj.motion;
            apply_fcp_spatial_conform(
                &mut comp_motion,
                adj.conform_mode,
                comp_seq.width,
                comp_seq.height,
                tb.seq_width,
                tb.seq_height,
            );
            let v_clip = Clip {
                id: self.alloc_id("clip"),
                name: clip_name.clone(),
                media_id: comp_seq.id.clone(),
                media_path: String::new(),
                media_kind: MediaKind::Video,
                source_kind: ClipSourceKind::CompoundClip,
                solid_color: None,
                active_angle: None,
                start_frame,
                end_frame,
                source_in_frame: src_in_frame,
                source_out_frame: src_out_frame,
                start_ticks: None,
                end_ticks: None,
                source_in_ticks: None,
                source_out_ticks: None,
                source_fps: comp_seq.frame_rate,
                source_width: comp_seq.width,
                source_height: comp_seq.height,
                speed_percent,
                reversed,
                speed_keyframes: speed_keyframes.clone(),
                retime_interpolation: RetimeInterpolation::Default,
                maintain_audio_pitch: None,
                enabled,
                audio_channel: 0,
                audio_source_channels: Vec::new(),
                link_group_id: link_group_id.clone(),
                label_name: None,
                label_preset_index: None,
                motion: comp_motion,
                opacity: adj.opacity,
                opacity_keyframes: adj.opacity_keyframes,
                blend_mode: adj.blend_mode,
                volume_db: 0.0,
                volume_keyframes: Vec::new(),
                pan: 0.0,
                pan_keyframes: Vec::new(),
                pitch_semitones: 0.0,
                fade_in_frames: adj.video_fade_in_frames,
                fade_out_frames: adj.video_fade_out_frames,
                fade_in_curve: None,
                fade_out_curve: None,
                lumetri_effects: adj.lumetri_effects,
                effects: adj.effects,
                markers: Vec::new(),
                title_data: None,
            };
            tb.place_video_clip(lane.max(0) as usize, v_clip);
        }

        if emit_audio {
            let (vol_db, vol_kfs) =
                slice_db_curve(adj.volume_db, &adj.volume_keyframes, dur_time.as_seconds());
            let a_clip = Clip {
                id: self.alloc_id("clip"),
                name: clip_name,
                media_id: comp_seq.id.clone(),
                media_path: String::new(),
                media_kind: MediaKind::Audio,
                source_kind: ClipSourceKind::CompoundClip,
                solid_color: None,
                active_angle: None,
                start_frame,
                end_frame,
                source_in_frame: src_in_frame,
                source_out_frame: src_out_frame,
                start_ticks: None,
                end_ticks: None,
                source_in_ticks: None,
                source_out_ticks: None,
                source_fps: comp_seq.frame_rate,
                source_width: comp_seq.width,
                source_height: comp_seq.height,
                speed_percent,
                reversed,
                speed_keyframes: speed_keyframes.clone(),
                retime_interpolation: RetimeInterpolation::Default,
                maintain_audio_pitch: None,
                enabled,
                audio_channel: 1,
                audio_source_channels: Vec::new(),
                link_group_id,
                label_name: None,
                label_preset_index: None,
                motion: MotionTransform::default(),
                opacity: 100.0,
                opacity_keyframes: Vec::new(),
                blend_mode: BlendMode::Normal,
                volume_db: vol_db,
                volume_keyframes: vol_kfs,
                pan: adj.pan,
                pan_keyframes: adj.pan_keyframes,
                pitch_semitones: 0.0,
                fade_in_frames: adj.audio_fade_in_frames,
                fade_out_frames: adj.audio_fade_out_frames,
                fade_in_curve: None,
                fade_out_curve: None,
                lumetri_effects: Vec::new(),
                effects: Vec::new(),
                markers: Vec::new(),
                title_data: None,
            };
            let role = node.attribute("audioRole").or_else(|| node.attribute("role"));
            let pref_a = if lane < 0 { ((-lane) - 1) as usize } else { 0 };
            tb.place_audio_clip(pref_a, a_clip, 2, role);
        }

        self.collect_item_markers(node, timeline_offset, local_start, tb, markers);
        self.walk_connected_children(node, timeline_offset, local_start, tb, markers);
    }

    fn parse_mc_clip(
        &mut self,
        node: Node<'_, '_>,
        timeline_offset: FcpTime,
        lane: i32,
        tb: &mut TrackBuilder,
        markers: &mut Vec<Marker>,
    ) {
        let Some(ref_id) = node.attribute("ref") else {
            return;
        };
        let Some(MediaDef::Multicam {
            seq: mc_seq,
            angle_names,
        }) = self.media_defs.get(ref_id).cloned()
        else {
            return;
        };

        let dur_time = node
            .attribute("duration")
            .and_then(FcpTime::parse)
            .unwrap_or_else(|| FcpTime::from_frames(mc_seq.duration_frames, mc_seq.frame_rate));
        let mc_start = FcpTime::from_frames(mc_seq.start_tc_frame, mc_seq.frame_rate);
        let local_start = node
            .attribute("start")
            .and_then(FcpTime::parse)
            .unwrap_or(mc_start);

        let start_frame = (timeline_offset - tb.tc_start).to_frames(tb.seq_fps).max(0);
        let end_frame = (timeline_offset + dur_time - tb.tc_start)
            .to_frames(tb.seq_fps)
            .max(start_frame.saturating_add(1));
        let clip_name = node
            .attribute("name")
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&mc_seq.name)
            .to_string();
        let enabled = node.attribute("enabled").map(|s| s != "0").unwrap_or(true);

        // Determine active video & audio angles from <mc-source angleID="..." srcEnable="..."/>
        // and remember the active video <mc-source> node so its DTD-compliant video adjustments/filters are parsed.
        let mut video_angle: Option<String> = None;
        let mut audio_angle: Option<String> = None;
        let mut has_mc_sources = false;
        let mut has_video_source = false;
        let mut has_audio_source = false;
        let mut video_mc_source: Option<Node<'_, '_>> = None;
        for src in node
            .children()
            .filter(|n| n.is_element() && n.has_tag_name("mc-source"))
        {
            has_mc_sources = true;
            let aid = src.attribute("angleID").unwrap_or("");
            let resolved_angle = angle_names.get(aid).cloned().or_else(|| {
                if !aid.is_empty() {
                    Some(aid.to_string())
                } else {
                    None
                }
            });
            match src.attribute("srcEnable").unwrap_or("all") {
                "video" => {
                    has_video_source = true;
                    video_angle = resolved_angle;
                    video_mc_source = Some(src);
                }
                "audio" => {
                    has_audio_source = true;
                    audio_angle = resolved_angle;
                }
                _ => {
                    has_video_source = true;
                    video_angle = resolved_angle.clone();
                    audio_angle = resolved_angle;
                    has_audio_source = true;
                    video_mc_source = Some(src);
                }
            }
        }
        let emit_video = !has_mc_sources || has_video_source;
        if emit_video && video_angle.is_none() {
            video_angle = mc_seq.video_tracks.first().map(|t| t.name.clone());
        }

        let (speed_percent, reversed, src_in_frame, src_out_frame, speed_keyframes) =
            parse_retiming_and_source_range(
                node,
                local_start,
                dur_time,
                mc_start,
                mc_seq.frame_rate,
            );
        let mut adj = self.parse_clip_adjustments_and_effects(
            node,
            local_start,
            dur_time,
            tb.seq_fps,
            tb.seq_width,
            tb.seq_height,
            TrackKind::Video,
        );
        if let Some(v_src) = video_mc_source {
            let src_adj = self.parse_clip_adjustments_and_effects(
                v_src,
                local_start,
                dur_time,
                tb.seq_fps,
                tb.seq_width,
                tb.seq_height,
                TrackKind::Video,
            );
            if !src_adj.motion.is_identity() {
                adj.motion = src_adj.motion;
            }
            if src_adj.explicit_conform {
                adj.conform_mode = src_adj.conform_mode;
                adj.explicit_conform = true;
            }
            if (src_adj.opacity - 100.0).abs() > 1e-4 || !src_adj.opacity_keyframes.is_empty() {
                adj.opacity = src_adj.opacity;
                adj.opacity_keyframes = src_adj.opacity_keyframes;
            }
            if !src_adj.blend_mode.is_normal() {
                adj.blend_mode = src_adj.blend_mode;
            }
            if src_adj.video_fade_in_frames > 0 {
                adj.video_fade_in_frames = src_adj.video_fade_in_frames;
            }
            if src_adj.video_fade_out_frames > 0 {
                adj.video_fade_out_frames = src_adj.video_fade_out_frames;
            }
            adj.lumetri_effects.extend(src_adj.lumetri_effects);
            adj.effects.extend(src_adj.effects);
        }

        let emit_audio = has_audio_source && !mc_seq.audio_tracks.is_empty();
        let link_group_id = if emit_video && emit_audio {
            Some(self.alloc_id("fcp-link"))
        } else {
            None
        };

        if emit_video {
            let mut mc_motion = adj.motion;
            apply_fcp_spatial_conform(
                &mut mc_motion,
                adj.conform_mode,
                mc_seq.width,
                mc_seq.height,
                tb.seq_width,
                tb.seq_height,
            );

            let v_clip = Clip {
                id: self.alloc_id("clip"),
                name: clip_name.clone(),
                media_id: mc_seq.id.clone(),
                media_path: String::new(),
                media_kind: MediaKind::Video,
                source_kind: ClipSourceKind::MulticamClip,
                solid_color: None,
                active_angle: video_angle,
                start_frame,
                end_frame,
                source_in_frame: src_in_frame,
                source_out_frame: src_out_frame,
                start_ticks: None,
                end_ticks: None,
                source_in_ticks: None,
                source_out_ticks: None,
                source_fps: mc_seq.frame_rate,
                source_width: mc_seq.width,
                source_height: mc_seq.height,
                speed_percent,
                reversed,
                speed_keyframes: speed_keyframes.clone(),
                retime_interpolation: RetimeInterpolation::Default,
                maintain_audio_pitch: None,
                enabled,
                audio_channel: 0,
                audio_source_channels: Vec::new(),
                link_group_id: link_group_id.clone(),
                label_name: None,
                label_preset_index: None,
                motion: mc_motion,
                opacity: adj.opacity,
                opacity_keyframes: adj.opacity_keyframes,
                blend_mode: adj.blend_mode,
                volume_db: 0.0,
                volume_keyframes: Vec::new(),
                pan: 0.0,
                pan_keyframes: Vec::new(),
                pitch_semitones: 0.0,
                fade_in_frames: adj.video_fade_in_frames,
                fade_out_frames: adj.video_fade_out_frames,
                fade_in_curve: None,
                fade_out_curve: None,
                lumetri_effects: adj.lumetri_effects,
                effects: adj.effects,
                markers: Vec::new(),
                title_data: None,
            };
            tb.place_video_clip(lane.max(0) as usize, v_clip);
        }

        if emit_audio {
            let (vol_db, vol_kfs) =
                slice_db_curve(adj.volume_db, &adj.volume_keyframes, dur_time.as_seconds());
            let a_clip = Clip {
                id: self.alloc_id("clip"),
                name: clip_name,
                media_id: mc_seq.id.clone(),
                media_path: String::new(),
                media_kind: MediaKind::Audio,
                source_kind: ClipSourceKind::MulticamClip,
                solid_color: None,
                active_angle: audio_angle,
                start_frame,
                end_frame,
                source_in_frame: src_in_frame,
                source_out_frame: src_out_frame,
                start_ticks: None,
                end_ticks: None,
                source_in_ticks: None,
                source_out_ticks: None,
                source_fps: mc_seq.frame_rate,
                source_width: mc_seq.width,
                source_height: mc_seq.height,
                speed_percent,
                reversed,
                speed_keyframes: speed_keyframes.clone(),
                retime_interpolation: RetimeInterpolation::Default,
                maintain_audio_pitch: None,
                enabled,
                audio_channel: 1,
                audio_source_channels: Vec::new(),
                link_group_id,
                label_name: None,
                label_preset_index: None,
                motion: MotionTransform::default(),
                opacity: 100.0,
                opacity_keyframes: Vec::new(),
                blend_mode: BlendMode::Normal,
                volume_db: vol_db,
                volume_keyframes: vol_kfs,
                pan: adj.pan,
                pan_keyframes: adj.pan_keyframes,
                pitch_semitones: 0.0,
                fade_in_frames: adj.audio_fade_in_frames,
                fade_out_frames: adj.audio_fade_out_frames,
                fade_in_curve: None,
                fade_out_curve: None,
                lumetri_effects: Vec::new(),
                effects: Vec::new(),
                markers: Vec::new(),
                title_data: None,
            };
            let role = node.attribute("audioRole").or_else(|| node.attribute("role"));
            let pref_a = if lane < 0 { ((-lane) - 1) as usize } else { 0 };
            tb.place_audio_clip(pref_a, a_clip, 2, role);
        }

        self.collect_item_markers(node, timeline_offset, local_start, tb, markers);
        self.walk_connected_children(node, timeline_offset, local_start, tb, markers);
    }

    fn parse_title_item(
        &mut self,
        node: Node<'_, '_>,
        timeline_offset: FcpTime,
        lane: i32,
        tb: &mut TrackBuilder,
        markers: &mut Vec<Marker>,
    ) {
        let local_start = node
            .attribute("start")
            .and_then(FcpTime::parse)
            .unwrap_or(FcpTime::ZERO);
        let dur_time = node
            .attribute("duration")
            .and_then(FcpTime::parse)
            .unwrap_or(FcpTime::ZERO);
        let start_frame = (timeline_offset - tb.tc_start).to_frames(tb.seq_fps).max(0);
        let dur_frames = dur_time.to_frames(tb.seq_fps).max(1);
        let enabled = node.attribute("enabled").map(|s| s != "0").unwrap_or(true);

        let effect_name: Option<String> = node
            .attribute("ref")
            .and_then(|rid| self.effects.get(rid))
            .map(|e| e.name.clone());
        let title_name: String = node
            .attribute("name")
            .filter(|s| !s.trim().is_empty())
            .map(str::to_string)
            .or_else(|| effect_name.clone())
            .unwrap_or_else(|| "Title".to_string());

        // Extract visible text inside <text><text-style>...</text-style></text>
        let (text_body, style) = extract_fcpxml_text_and_style(node);

        let lower_name = title_name.to_ascii_lowercase();
        let lower_fx = effect_name.as_deref().unwrap_or("").to_ascii_lowercase();
        let is_adjustment = text_body.is_empty()
            && (lower_name.contains("adjustment") || lower_fx.contains("adjustment"));

        let adj = self.parse_clip_adjustments_and_effects(
            node,
            local_start,
            dur_time,
            tb.seq_fps,
            tb.seq_width,
            tb.seq_height,
            TrackKind::Video,
        );

        let preferred_track = if lane > 0 { lane as usize } else { 0 };
        if is_adjustment {
            tb.place_video_clip(
                preferred_track,
                Clip {
                    id: self.alloc_id("adj"),
                    name: title_name.to_string(),
                    media_kind: MediaKind::Video,
                    source_kind: ClipSourceKind::AdjustmentLayer,
                    start_frame,
                    end_frame: start_frame.saturating_add(dur_frames),
                    source_in_frame: 0,
                    source_out_frame: dur_frames,
                    source_fps: tb.seq_fps,
                    source_width: tb.seq_width,
                    source_height: tb.seq_height,
                    enabled,
                    motion: adj.motion,
                    opacity: adj.opacity,
                    opacity_keyframes: adj.opacity_keyframes,
                    blend_mode: adj.blend_mode,
                    fade_in_frames: adj.video_fade_in_frames,
                    fade_out_frames: adj.video_fade_out_frames,
                    lumetri_effects: adj.lumetri_effects,
                    effects: adj.effects,
                    ..Default::default()
                },
            );
        } else {
            let final_text = if text_body.is_empty() {
                title_name.to_string()
            } else {
                text_body.clone()
            };
            let display_name = final_text
                .lines()
                .next()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(title_name.as_str())
                .to_string();
            tb.place_video_clip(
                preferred_track,
                Clip {
                    id: self.alloc_id("title"),
                    name: display_name,
                    media_kind: MediaKind::Video,
                    source_kind: ClipSourceKind::Title,
                    start_frame,
                    end_frame: start_frame.saturating_add(dur_frames),
                    source_in_frame: 0,
                    source_out_frame: dur_frames,
                    source_fps: tb.seq_fps,
                    source_width: tb.seq_width,
                    source_height: tb.seq_height,
                    enabled,
                    motion: adj.motion,
                    opacity: adj.opacity,
                    opacity_keyframes: adj.opacity_keyframes,
                    blend_mode: adj.blend_mode,
                    fade_in_frames: adj.video_fade_in_frames,
                    fade_out_frames: adj.video_fade_out_frames,
                    lumetri_effects: adj.lumetri_effects,
                    effects: adj.effects,
                    title_data: Some(TitleData {
                        text: final_text,
                        kind: TitleKind::Basic,
                        style,
                    }),
                    ..Default::default()
                },
            );
        }

        self.collect_item_markers(node, timeline_offset, local_start, tb, markers);
        self.walk_connected_children(node, timeline_offset, local_start, tb, markers);
    }

    fn parse_caption_item(
        &mut self,
        node: Node<'_, '_>,
        timeline_offset: FcpTime,
        lane: i32,
        tb: &mut TrackBuilder,
    ) {
        let dur_time = node
            .attribute("duration")
            .and_then(FcpTime::parse)
            .unwrap_or(FcpTime::ZERO);
        let start_frame = (timeline_offset - tb.tc_start).to_frames(tb.seq_fps).max(0);
        let dur_frames = dur_time.to_frames(tb.seq_fps).max(1);
        let enabled = node.attribute("enabled").map(|s| s != "0").unwrap_or(true);
        let role = node.attribute("role").unwrap_or("iTT");
        let (text_body, style) = extract_fcpxml_text_and_style(node);
        let text = if text_body.is_empty() {
            node.attribute("name").unwrap_or("").trim().to_string()
        } else {
            text_body
        };
        if text.is_empty() {
            return;
        }
        let language = role
            .split("captionFormat=")
            .nth(1)
            .and_then(|rest| rest.split('.').nth(1))
            .map(|s| s.split('&').next().unwrap_or(s).to_string())
            .filter(|s| !s.is_empty());
        let track_key = format!("{role}#{lane}");
        let track_name = role.split('?').next().unwrap_or("Subtitles").to_string();
        let cue = SubtitleCue {
            id: self.alloc_id("cap"),
            start_frame,
            end_frame: start_frame.saturating_add(dur_frames),
            text,
            enabled,
            style_override: None,
        };
        tb.add_caption(track_key, track_name, language, style, cue);
    }

    #[allow(clippy::too_many_arguments)]
    fn parse_transition(
        &mut self,
        node: Node<'_, '_>,
        fallback_offset: FcpTime,
        secondary_origin: Option<FcpTime>,
        lane: i32,
        video_track_override: Option<usize>,
        alignment: &str,
        tb: &mut TrackBuilder,
        markers: &mut Vec<Marker>,
    ) {
        let offset = match node.attribute("offset").and_then(FcpTime::parse) {
            Some(raw_off) => match secondary_origin {
                Some(origin) => origin + raw_off,
                None => raw_off,
            },
            None => fallback_offset,
        };
        let dur = node
            .attribute("duration")
            .and_then(FcpTime::parse)
            .unwrap_or(FcpTime::ZERO);
        let start_frame = (offset - tb.tc_start).to_frames(tb.seq_fps).max(0);
        let end_frame = (offset + dur - tb.tc_start)
            .to_frames(tb.seq_fps)
            .max(start_frame.saturating_add(1));

        let tr_name = node
            .attribute("name")
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("Cross Dissolve")
            .to_string();

        let video_filter = node
            .children()
            .find(|n| n.is_element() && n.has_tag_name("filter-video"));
        let audio_filter = node
            .children()
            .find(|n| n.is_element() && n.has_tag_name("filter-audio"));

        if let Some(vf) = video_filter {
            let (fx_name, fx_id) = self.resolve_effect_ref(vf, &tr_name);
            let track_idx = video_track_override.unwrap_or_else(|| lane.max(0) as usize);
            tb.add_video_transition(
                track_idx,
                Transition {
                    name: fx_name,
                    effect_id: fx_id,
                    start_frame,
                    end_frame,
                    alignment: alignment.to_string(),
                    parameters: extract_fcpxml_transition_params(vf),
                },
            );
        } else if audio_filter.is_none() {
            // Bare <transition name="Cross Dissolve" .../> without explicit filter child
            if lane >= 0 || video_track_override.is_some() {
                let track_idx = video_track_override.unwrap_or_else(|| lane.max(0) as usize);
                tb.add_video_transition(
                    track_idx,
                    Transition {
                        name: tr_name.clone(),
                        effect_id: tr_name.clone(),
                        start_frame,
                        end_frame,
                        alignment: alignment.to_string(),
                        parameters: BTreeMap::new(),
                    },
                );
            }
        }

        if let Some(af) = audio_filter {
            let (fx_name, fx_id) = self.resolve_effect_ref(af, "Constant Power");
            let track_idx = if lane < 0 {
                (lane.unsigned_abs().saturating_sub(1)).min(256) as usize
            } else {
                0
            };
            tb.add_audio_transition(
                track_idx,
                Transition {
                    name: fx_name,
                    effect_id: fx_id,
                    start_frame,
                    end_frame,
                    alignment: alignment.to_string(),
                    parameters: extract_fcpxml_transition_params(af),
                },
            );
        }

        self.collect_item_markers(node, offset, FcpTime::ZERO, tb, markers);
    }

    fn resolve_effect_ref(
        &self,
        filter_node: Node<'_, '_>,
        fallback_name: &str,
    ) -> (String, String) {
        let res_info = filter_node
            .attribute("ref")
            .and_then(|rid| self.effects.get(rid));
        let name = filter_node
            .attribute("name")
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.to_string())
            .or_else(|| res_info.map(|e| e.name.clone()))
            .unwrap_or_else(|| fallback_name.to_string());
        let effect_id = res_info
            .map(|e| {
                if e.uid.is_empty() {
                    e.name.clone()
                } else {
                    format!("{} ({})", e.name, e.uid)
                }
            })
            .unwrap_or_else(|| name.clone());
        (name, effect_id)
    }

    #[allow(clippy::too_many_arguments)]
    fn parse_clip_adjustments_and_effects(
        &mut self,
        node: Node<'_, '_>,
        clip_local_start: FcpTime,
        clip_dur: FcpTime,
        seq_fps: Rational,
        seq_width: u32,
        seq_height: u32,
        default_kind: TrackKind,
    ) -> ClipAdjustments {
        let mut motion = MotionTransform::default();
        let mut conform_mode = FcpConformMode::Fit;
        let mut explicit_conform = false;
        let mut opacity = 100.0_f64;
        let mut opacity_keyframes: Vec<ScalarKeyframe> = Vec::new();
        let mut blend_mode = BlendMode::Normal;
        let mut volume_db = 0.0_f64;
        let mut volume_keyframes: Vec<ScalarKeyframe> = Vec::new();
        let mut pan = 0.0_f64;
        let mut pan_keyframes: Vec<ScalarKeyframe> = Vec::new();
        let mut video_fade_in_frames = 0i64;
        let mut video_fade_out_frames = 0i64;
        let mut audio_fade_in_frames = 0i64;
        let mut audio_fade_out_frames = 0i64;
        let mut lumetri_effects: Vec<LumetriData> = Vec::new();
        let mut effects = Vec::new();
        // Resolve the clip's own media pixel dimensions for <mask-shape> coordinates
        // (FCP expresses Shape Mask Radius/Position in the clip's native pixel space,
        // falling back to sequence dimensions for Adjustment Clips / generators).
        let (mask_w, mask_h) = {
            let clip_fmt_id = node.attribute("format").or_else(|| {
                node.attribute("ref")
                    .and_then(|rid| self.assets.get(rid))
                    .and_then(|a| a.format_id.as_deref())
            });
            if let Some(fid) = clip_fmt_id
                && let Some(fmt) = self.formats.get(fid)
                && fmt.width > 0
                && fmt.height > 0
            {
                (fmt.width as f64, fmt.height as f64)
            } else {
                (seq_width.max(1) as f64, seq_height.max(1) as f64)
            }
        };
        let aspect = if seq_width > 0 && seq_height > 0 {
            seq_width as f64 / seq_height as f64
        } else {
            16.0 / 9.0
        };
        let clip_dur_sec = clip_dur.as_seconds().max(1e-3);
        // When FCP conforms a clip's frame rate (`<conform-rate srcFrameRate="24"/>` without
        // `scaleEnabled="0"`), effect & mask `<keyframe time="...">` values are stored in
        // conformed-rate time (`start * src_fps / seq_fps`).
        let kf_local_start = node
            .children()
            .find(|n| n.is_element() && n.has_tag_name("conform-rate"))
            .filter(|cr| cr.attribute("scaleEnabled") != Some("0"))
            .and_then(|cr| cr.attribute("srcFrameRate").and_then(|s| s.parse::<f64>().ok()))
            .filter(|&sf| sf.is_finite() && sf > 0.0 && seq_fps.as_f64() > 0.0)
            .map(|src_fps| {
                let scaled_sec = clip_local_start.as_seconds() * (src_fps / seq_fps.as_f64());
                FcpTime::new((scaled_sec * 10_000.0).round() as i128, 10_000)
            })
            .unwrap_or(clip_local_start);

        for child in node.children().filter(|n| n.is_element()) {
            match child.tag_name().name() {
                "adjust-corners" => {
                    if child.attribute("enabled") == Some("0") {
                        continue;
                    }
                    let tl = child
                        .attribute("topLeft")
                        .and_then(parse_f64_pair)
                        .unwrap_or((0.0, 0.0));
                    let tr = child
                        .attribute("topRight")
                        .and_then(parse_f64_pair)
                        .unwrap_or((0.0, 0.0));
                    let bl = child
                        .attribute("botLeft")
                        .and_then(parse_f64_pair)
                        .unwrap_or((0.0, 0.0));
                    let br = child
                        .attribute("botRight")
                        .and_then(parse_f64_pair)
                        .unwrap_or((0.0, 0.0));
                    let cp = CornerPin {
                        top_left: tl,
                        top_right: tr,
                        bot_left: bl,
                        bot_right: br,
                    };
                    if !cp.is_identity() {
                        motion.corner_pin = Some(cp);
                    }
                }
                "adjust-conform" => {
                    explicit_conform = true;
                    conform_mode = match child.attribute("type").unwrap_or("fit") {
                        "fill" => FcpConformMode::Fill,
                        "none" => FcpConformMode::None,
                        _ => FcpConformMode::Fit,
                    };
                }
                "adjust-transform" => {
                    if child.attribute("enabled") == Some("0") {
                        continue;
                    }
                    if let Some(pos) = child.attribute("position") {
                        let vals = parse_f64_pair(pos);
                        if let Some((fx, fy)) = vals {
                            motion.position_x = (fx / 100.0) / aspect;
                            motion.position_y = fy / 100.0;
                        }
                    }
                    if let Some(sc) = child.attribute("scale")
                        && let Some((sx, sy)) = parse_f64_pair(sc)
                    {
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
                    if let Some(rot) = child
                        .attribute("rotation")
                        .and_then(|s| s.parse::<f64>().ok())
                        .filter(|v| v.is_finite())
                    {
                        // FCPXML rotation is CCW-positive; IR rotation is CW-positive (Premiere convention)
                        motion.rotation = -rot;
                    }
                    if let Some(anc) = child.attribute("anchor")
                        && let Some((ax, ay)) = parse_f64_pair(anc)
                    {
                        motion.anchor_x = (ax / 100.0) / aspect;
                        motion.anchor_y = -(ay / 100.0);
                    }
                    for param in child
                        .children()
                        .filter(|n| n.is_element() && n.has_tag_name("param"))
                    {
                        let pname = param.attribute("name").unwrap_or("").to_ascii_lowercase();
                        match pname.as_str() {
                            "position" => {
                                let kfs = parse_fcpxml_point_keyframes(
                                    param,
                                    kf_local_start,
                                    clip_dur_sec,
                                    |fx, fy| ((fx / 100.0) / aspect, fy / 100.0),
                                );
                                if let Some(first) = kfs.first() {
                                    motion.position_x = first.x;
                                    motion.position_y = first.y;
                                }
                                if kfs.len() > 1 {
                                    motion.position_keyframes = kfs;
                                    motion.has_keyframes = true;
                                }
                            }
                            "scale" => {
                                let kfs = parse_fcpxml_point_keyframes(
                                    param,
                                    kf_local_start,
                                    clip_dur_sec,
                                    |sx, sy| (sx * 100.0, sy * 100.0),
                                );
                                if let Some(first) = kfs.first() {
                                    if first.x < 0.0 {
                                        motion.flip_h = true;
                                    }
                                    if first.y < 0.0 {
                                        motion.flip_v = true;
                                    }
                                    let ax = first.x.abs();
                                    let ay = first.y.abs();
                                    motion.scale = ax;
                                    if (ax - ay).abs() > 1e-2 {
                                        motion.scale_y = Some(ay);
                                    }
                                }
                                if kfs.len() > 1 {
                                    let non_uniform =
                                        kfs.iter().any(|k| (k.x.abs() - k.y.abs()).abs() > 1e-2);
                                    motion.scale_keyframes = kfs
                                        .iter()
                                        .map(|k| ScalarKeyframe {
                                            time_sec: k.time_sec,
                                            value: k.x.abs(),
                                            interpolation: Default::default(),
                                        })
                                        .collect();
                                    if non_uniform {
                                        motion.scale_y_keyframes = kfs
                                            .iter()
                                            .map(|k| ScalarKeyframe {
                                                time_sec: k.time_sec,
                                                value: k.y.abs(),
                                                interpolation: Default::default(),
                                            })
                                            .collect();
                                    }
                                    motion.has_keyframes = true;
                                }
                            }
                            "rotation" => {
                                let kfs = parse_fcpxml_scalar_keyframes(
                                    param,
                                    kf_local_start,
                                    clip_dur_sec,
                                    |s| s.trim().parse::<f64>().ok().filter(|v| v.is_finite()).map(|r| -r),
                                );
                                if let Some(first) = kfs.first() {
                                    motion.rotation = first.value;
                                }
                                if kfs.len() > 1 {
                                    motion.rotation_keyframes = kfs;
                                    motion.has_keyframes = true;
                                }
                            }
                            "anchor" => {
                                let kfs = parse_fcpxml_point_keyframes(
                                    param,
                                    kf_local_start,
                                    clip_dur_sec,
                                    |ax, ay| ((ax / 100.0) / aspect, -(ay / 100.0)),
                                );
                                if let Some(first) = kfs.first() {
                                    motion.anchor_x = first.x;
                                    motion.anchor_y = first.y;
                                }
                                if kfs.len() > 1 {
                                    motion.anchor_keyframes = kfs;
                                    motion.has_keyframes = true;
                                }
                            }
                            _ => {}
                        }
                    }
                    if has_keyframe_animation(child) {
                        motion.has_keyframes = true;
                    }
                }
                "adjust-crop" => {
                    if child.attribute("enabled") == Some("0") {
                        continue;
                    }
                    if let Some(trim) = child
                        .children()
                        .find(|n| n.is_element() && n.has_tag_name("trim-rect"))
                    {
                        if let Some(v) = trim
                            .attribute("left")
                            .and_then(|s| s.parse::<f64>().ok())
                            .filter(|v| v.is_finite())
                        {
                            motion.crop_left = (v / aspect).clamp(0.0, 100.0);
                        }
                        if let Some(v) = trim
                            .attribute("right")
                            .and_then(|s| s.parse::<f64>().ok())
                            .filter(|v| v.is_finite())
                        {
                            motion.crop_right = (v / aspect).clamp(0.0, 100.0);
                        }
                        if let Some(v) = trim
                            .attribute("top")
                            .and_then(|s| s.parse::<f64>().ok())
                            .filter(|v| v.is_finite())
                        {
                            motion.crop_top = v.clamp(0.0, 100.0);
                        }
                        if let Some(v) = trim
                            .attribute("bottom")
                            .and_then(|s| s.parse::<f64>().ok())
                            .filter(|v| v.is_finite())
                        {
                            motion.crop_bottom = v.clamp(0.0, 100.0);
                        }
                        for param in trim
                            .children()
                            .filter(|n| n.is_element() && n.has_tag_name("param"))
                        {
                            let pname = param.attribute("name").unwrap_or("").to_ascii_lowercase();
                            match pname.as_str() {
                                "left" => {
                                    let kfs = parse_fcpxml_scalar_keyframes(
                                        param,
                                        kf_local_start,
                                        clip_dur_sec,
                                        |s| {
                                            s.trim()
                                                .parse::<f64>()
                                                .ok()
                                                .filter(|v| v.is_finite())
                                                .map(|v| (v / aspect).clamp(0.0, 100.0))
                                        },
                                    );
                                    if let Some(first) = kfs.first() {
                                        motion.crop_left = first.value;
                                    }
                                    if kfs.len() > 1 {
                                        motion.crop_left_keyframes = kfs;
                                        motion.has_keyframes = true;
                                    }
                                }
                                "right" => {
                                    let kfs = parse_fcpxml_scalar_keyframes(
                                        param,
                                        kf_local_start,
                                        clip_dur_sec,
                                        |s| {
                                            s.trim()
                                                .parse::<f64>()
                                                .ok()
                                                .filter(|v| v.is_finite())
                                                .map(|v| (v / aspect).clamp(0.0, 100.0))
                                        },
                                    );
                                    if let Some(first) = kfs.first() {
                                        motion.crop_right = first.value;
                                    }
                                    if kfs.len() > 1 {
                                        motion.crop_right_keyframes = kfs;
                                        motion.has_keyframes = true;
                                    }
                                }
                                "top" => {
                                    let kfs = parse_fcpxml_scalar_keyframes(
                                        param,
                                        kf_local_start,
                                        clip_dur_sec,
                                        |s| {
                                            s.trim()
                                                .parse::<f64>()
                                                .ok()
                                                .filter(|v| v.is_finite())
                                                .map(|v| v.clamp(0.0, 100.0))
                                        },
                                    );
                                    if let Some(first) = kfs.first() {
                                        motion.crop_top = first.value;
                                    }
                                    if kfs.len() > 1 {
                                        motion.crop_top_keyframes = kfs;
                                        motion.has_keyframes = true;
                                    }
                                }
                                "bottom" => {
                                    let kfs = parse_fcpxml_scalar_keyframes(
                                        param,
                                        kf_local_start,
                                        clip_dur_sec,
                                        |s| {
                                            s.trim()
                                                .parse::<f64>()
                                                .ok()
                                                .filter(|v| v.is_finite())
                                                .map(|v| v.clamp(0.0, 100.0))
                                        },
                                    );
                                    if let Some(first) = kfs.first() {
                                        motion.crop_bottom = first.value;
                                    }
                                    if kfs.len() > 1 {
                                        motion.crop_bottom_keyframes = kfs;
                                        motion.has_keyframes = true;
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    if has_keyframe_animation(child) {
                        motion.has_keyframes = true;
                    }
                }
                "adjust-blend" => {
                    if child.attribute("enabled") == Some("0") {
                        continue;
                    }
                    if let Some(amt) = child
                        .attribute("amount")
                        .and_then(|s| s.parse::<f64>().ok())
                        .filter(|v| v.is_finite())
                    {
                        opacity = (amt * 100.0).clamp(0.0, 100.0);
                    }
                    let (fi, fo) = parse_fcpxml_fades(child, seq_fps);
                    if fi > 0 {
                        video_fade_in_frames = fi;
                    }
                    if fo > 0 {
                        video_fade_out_frames = fo;
                    }
                    for param in child
                        .children()
                        .filter(|n| n.is_element() && n.has_tag_name("param"))
                    {
                        let pname = param.attribute("name").unwrap_or("").to_ascii_lowercase();
                        if pname == "amount" || pname == "opacity" {
                            let (pfi, pfo) = parse_fcpxml_fades(param, seq_fps);
                            if pfi > 0 {
                                video_fade_in_frames = pfi;
                            }
                            if pfo > 0 {
                                video_fade_out_frames = pfo;
                            }
                            let kfs = parse_fcpxml_scalar_keyframes(
                                param,
                                kf_local_start,
                                clip_dur_sec,
                                |s| {
                                    s.trim()
                                        .parse::<f64>()
                                        .ok()
                                        .filter(|v| v.is_finite())
                                        .map(|v| (v * 100.0).clamp(0.0, 100.0))
                                },
                            );
                            if let Some(first) = kfs.first() {
                                opacity = first.value;
                            }
                            if kfs.len() > 1 {
                                opacity_keyframes = kfs;
                            }
                        }
                    }
                    if let Some(mode) = child.attribute("mode").filter(|m| {
                        let low = m.trim().to_ascii_lowercase();
                        !low.is_empty() && low != "normal" && !low.ends_with("(normal)")
                    }) {
                        if let Some(bm) = BlendMode::parse_name(mode) {
                            blend_mode = bm;
                        } else {
                            effects.push(EffectInstance {
                                id: self.alloc_id("fx"),
                                match_name: "fcp.compositing".to_string(),
                                display_name: format!("Blend Mode ({mode})"),
                                category: EffectCategory::Transform,
                                media_kind: TrackKind::Video,
                                enabled: true,
                                is_intrinsic: false,
                                is_animated: has_keyframe_animation(child),
                                parameters: vec![EffectParameter {
                                    id: "mode".to_string(),
                                    name: "Blend Mode".to_string(),
                                    value: mode.to_string(),
                                    is_animated: false,
                                }],
                                masks: Vec::new(),
                            });
                        }
                    }
                }
                "adjust-volume" => {
                    if let Some(amt) = child.attribute("amount").and_then(parse_fcpxml_db) {
                        volume_db = amt;
                    }
                    let (fi, fo) = parse_fcpxml_fades(child, seq_fps);
                    if fi > 0 {
                        audio_fade_in_frames = fi;
                    }
                    if fo > 0 {
                        audio_fade_out_frames = fo;
                    }
                    for param in child
                        .children()
                        .filter(|n| n.is_element() && n.has_tag_name("param"))
                    {
                        let pname = param.attribute("name").unwrap_or("").to_ascii_lowercase();
                        if pname == "amount" || pname == "volume" || pname.is_empty() {
                            let (pfi, pfo) = parse_fcpxml_fades(param, seq_fps);
                            if pfi > 0 {
                                audio_fade_in_frames = pfi;
                            }
                            if pfo > 0 {
                                audio_fade_out_frames = pfo;
                            }
                            let kfs = parse_fcpxml_scalar_keyframes_unclamped(
                                param,
                                kf_local_start,
                                clip_dur_sec,
                                parse_fcpxml_db,
                            );
                            if let Some(first) = kfs.first() {
                                volume_db = first.value;
                            }
                            if kfs.len() > 1 {
                                volume_keyframes = kfs;
                            }
                        }
                    }
                }
                "adjust-panner" => {
                    if let Some(amt) = child
                        .attribute("amount")
                        .and_then(|s| s.trim().parse::<f64>().ok())
                        .filter(|v| v.is_finite())
                    {
                        pan = amt.clamp(-100.0, 100.0);
                    }
                    for param in child
                        .children()
                        .filter(|n| n.is_element() && n.has_tag_name("param"))
                    {
                        let pname = param.attribute("name").unwrap_or("").to_ascii_lowercase();
                        if pname == "amount" || pname == "pan" || pname.is_empty() {
                            let kfs = parse_fcpxml_scalar_keyframes(
                                param,
                                kf_local_start,
                                clip_dur_sec,
                                |s| {
                                    s.trim()
                                        .parse::<f64>()
                                        .ok()
                                        .filter(|v| v.is_finite())
                                        .map(|v| v.clamp(-100.0, 100.0))
                                },
                            );
                            if let Some(first) = kfs.first() {
                                pan = first.value;
                            }
                            if kfs.len() > 1 {
                                pan_keyframes = kfs;
                            }
                        }
                    }
                }
                "adjust-stabilization" => {
                    let stab_type = child.attribute("type").unwrap_or("automatic");
                    let mut params = vec![EffectParameter {
                        id: "type".to_string(),
                        name: "Method".to_string(),
                        value: stab_type.to_string(),
                        is_animated: false,
                    }];
                    for p in child
                        .children()
                        .filter(|n| n.is_element() && n.has_tag_name("param"))
                    {
                        if let Some(pname) = p.attribute("name") {
                            params.push(EffectParameter {
                                id: pname.to_string(),
                                name: pname.to_string(),
                                value: p.attribute("value").unwrap_or("").to_string(),
                                is_animated: has_keyframe_animation(p),
                            });
                        }
                    }
                    effects.push(EffectInstance {
                        id: self.alloc_id("fx"),
                        match_name: "fcp.stabilization".to_string(),
                        display_name: "Stabilization".to_string(),
                        category: EffectCategory::Stabilization,
                        media_kind: TrackKind::Video,
                        enabled: child.attribute("enabled").map(|s| s != "0").unwrap_or(true),
                        is_intrinsic: false,
                        is_animated: false,
                        parameters: params,
                        masks: Vec::new(),
                    });
                }
                "adjust-voiceIsolation" => {
                    let amt = child.attribute("amount").unwrap_or("50");
                    effects.push(EffectInstance {
                        id: self.alloc_id("fx"),
                        match_name: "fcp.voice_isolation".to_string(),
                        display_name: "Voice Isolation".to_string(),
                        category: EffectCategory::Audio,
                        media_kind: TrackKind::Audio,
                        enabled: child.attribute("enabled").map(|s| s != "0").unwrap_or(true),
                        is_intrinsic: false,
                        is_animated: false,
                        parameters: vec![EffectParameter {
                            id: "amount".to_string(),
                            name: "Amount".to_string(),
                            value: amt.to_string(),
                            is_animated: false,
                        }],
                        masks: Vec::new(),
                    });
                }
                "adjust-EQ" => {
                    let mode = child.attribute("mode").unwrap_or("flat");
                    effects.push(EffectInstance {
                        id: self.alloc_id("fx"),
                        match_name: "fcp.eq".to_string(),
                        display_name: "EQ".to_string(),
                        category: EffectCategory::Audio,
                        media_kind: TrackKind::Audio,
                        enabled: child.attribute("enabled").map(|s| s != "0").unwrap_or(true),
                        is_intrinsic: false,
                        is_animated: false,
                        parameters: vec![EffectParameter {
                            id: "mode".to_string(),
                            name: "Preset".to_string(),
                            value: mode.to_string(),
                            is_animated: false,
                        }],
                        masks: Vec::new(),
                    });
                }
                "filter-video-mask" => {
                    let mask_fx_enabled =
                        child.attribute("enabled").map(|s| s != "0").unwrap_or(true);
                    let mut mask_names = Vec::new();
                    let mut parsed_masks = Vec::new();
                    for mnode in child
                        .children()
                        .filter(|n| n.is_element() && n.tag_name().name().starts_with("mask-"))
                    {
                        let mname = mnode
                            .attribute("name")
                            .unwrap_or(mnode.tag_name().name())
                            .to_string();
                        mask_names.push(mname.clone());
                        if mnode.has_tag_name("mask-shape")
                            && let Some(layer) = parse_fcpxml_mask_shape(
                                mnode,
                                &mname,
                                mask_w,
                                mask_h,
                                kf_local_start,
                                clip_dur_sec,
                            )
                        {
                            parsed_masks.push(layer);
                        } else if mnode.has_tag_name("mask-semantic") {
                            let label = mnode.attribute("type").unwrap_or("").to_string();
                            let blend_mode = match mnode
                                .attribute("blendMode")
                                .unwrap_or("add")
                                .to_ascii_lowercase()
                                .as_str()
                            {
                                "subtract" => MaskBlendMode::Subtract,
                                "intersect" => MaskBlendMode::Intersect,
                                _ => MaskBlendMode::Add,
                            };
                            parsed_masks.push(MaskLayer {
                                name: mname,
                                enabled: mnode.attribute("enabled").map(|v| v != "0").unwrap_or(true),
                                blend_mode,
                                inverted: false,
                                opacity: 100.0,
                                feather: 0.0,
                                expansion: 0.0,
                                geometry: MaskGeometry::AiMask {
                                    ai_kind: nle_core::AiMaskKind::AutoMask,
                                    prompts: Vec::new(),
                                    subject_hint: (!label.is_empty()).then_some(label),
                                },
                                keyframes: Vec::new(),
                            });
                        }
                    }
                    let is_inverted = child
                        .attribute("inverted")
                        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
                        .unwrap_or(false);
                    if is_inverted && !parsed_masks.is_empty() {
                        parsed_masks = super::color::invert_masks_for_outside_grade(&parsed_masks);
                    }
                    let inner_filters: Vec<Node<'_, '_>> = child
                        .children()
                        .filter(|n| n.is_element() && n.has_tag_name("filter-video"))
                        .collect();
                    let is_dual_color_pair = inner_filters.len() == 2
                        && inner_filters.iter().all(|f| {
                            f.attribute("ref")
                                .and_then(|rid| self.effects.get(rid))
                                .is_some_and(|e| {
                                    e.uid == super::color::FCP_COLOR_ADJUSTMENTS_UID
                                        || e.uid == super::color::FCP_MATCH_COLOR_UID
                                })
                        });
                    for (fidx, inner) in inner_filters.into_iter().enumerate() {
                        let uid = inner
                            .attribute("ref")
                            .and_then(|rid| self.effects.get(rid))
                            .map(|e| e.uid.clone())
                            .unwrap_or_default();
                        if super::color::is_fcp_color_effect_uid(&uid) {
                            if !mask_fx_enabled {
                                continue;
                            }
                            let masks_for_grade = if is_dual_color_pair && fidx == 1 {
                                super::color::invert_masks_for_outside_grade(&parsed_masks)
                            } else {
                                parsed_masks.clone()
                            };
                            if let Some(lum) = super::color::parse_fcpxml_color_filter(
                                inner,
                                &uid,
                                &masks_for_grade,
                            ) {
                                lumetri_effects.push(lum);
                            }
                            continue;
                        }
                        let mut fx = self.parse_filter_node(inner, TrackKind::Video);
                        fx.enabled &= mask_fx_enabled;
                        if !mask_names.is_empty() {
                            fx.parameters.push(EffectParameter {
                                id: "mask".to_string(),
                                name: "Mask".to_string(),
                                value: mask_names.join(", "),
                                is_animated: false,
                            });
                        }
                        if !parsed_masks.is_empty() {
                            if parsed_masks.iter().any(|m| m.is_tracked()) {
                                fx.is_animated = true;
                            }
                            fx.masks = parsed_masks.clone();
                        }
                        effects.push(fx);
                    }
                }
                "filter-video" | "filter-audio" => {
                    if child.has_tag_name("filter-video") {
                        let uid = child
                            .attribute("ref")
                            .and_then(|rid| self.effects.get(rid))
                            .map(|e| e.uid.clone())
                            .unwrap_or_default();
                        if super::color::is_fcp_color_effect_uid(&uid) {
                            if let Some(lum) =
                                super::color::parse_fcpxml_color_filter(child, &uid, &[])
                            {
                                lumetri_effects.push(lum);
                            }
                            continue;
                        }
                    }
                    let kind = if child.has_tag_name("filter-audio") {
                        TrackKind::Audio
                    } else {
                        default_kind
                    };
                    effects.push(self.parse_filter_node(child, kind));
                }
                _ => {}
            }
        }

        ClipAdjustments {
            motion,
            conform_mode,
            explicit_conform,
            opacity,
            opacity_keyframes,
            blend_mode,
            volume_db,
            volume_keyframes,
            pan,
            pan_keyframes,
            video_fade_in_frames,
            video_fade_out_frames,
            audio_fade_in_frames,
            audio_fade_out_frames,
            lumetri_effects,
            effects,
        }
    }

    fn parse_filter_node(&mut self, child: Node<'_, '_>, kind: TrackKind) -> EffectInstance {
        let res_info = child.attribute("ref").and_then(|rid| self.effects.get(rid));
        let display_name = child
            .attribute("name")
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.to_string())
            .or_else(|| res_info.map(|e| e.name.clone()))
            .unwrap_or_else(|| "Effect".to_string());
        let match_name = res_info
            .filter(|e| !e.uid.is_empty())
            .map(|e| format!("fcp.{}:{}", display_name, e.uid))
            .unwrap_or_else(|| format!("fcp.{display_name}"));
        let enabled = child.attribute("enabled").map(|s| s != "0").unwrap_or(true);
        let mut parameters = Vec::new();
        let mut is_animated = false;
        for p in child
            .children()
            .filter(|n| n.is_element() && n.has_tag_name("param"))
        {
            let anim = has_keyframe_animation(p);
            is_animated |= anim;
            if let Some(pname) = p.attribute("name") {
                parameters.push(EffectParameter {
                    id: p.attribute("key").unwrap_or(pname).to_string(),
                    name: pname.to_string(),
                    value: p.attribute("value").unwrap_or("").to_string(),
                    is_animated: anim,
                });
            }
        }
        let category = infer_fcp_effect_category(&display_name, &match_name, kind);
        EffectInstance {
            id: self.alloc_id("fx"),
            match_name,
            display_name,
            category,
            media_kind: kind,
            enabled,
            is_intrinsic: false,
            is_animated,
            parameters,
            masks: Vec::new(),
        }
    }

    fn collect_item_markers(
        &self,
        node: Node<'_, '_>,
        item_timeline_offset: FcpTime,
        item_local_start: FcpTime,
        tb: &TrackBuilder,
        markers: &mut Vec<Marker>,
    ) {
        for child in node.children().filter(|n| n.is_element()) {
            let tag = child.tag_name().name();
            if !matches!(tag, "marker" | "chapter-marker") {
                continue;
            }
            let m_start = child
                .attribute("start")
                .and_then(FcpTime::parse)
                .unwrap_or(item_local_start);
            let m_dur = child
                .attribute("duration")
                .and_then(FcpTime::parse)
                .unwrap_or(FcpTime::ZERO);

            let timeline_pos = item_timeline_offset + (m_start - item_local_start);
            let frame = (timeline_pos - tb.tc_start).to_frames(tb.seq_fps).max(0);
            let duration_frames = m_dur.to_frames(tb.seq_fps).max(1);

            let name = child
                .attribute("value")
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(if tag == "chapter-marker" {
                    "Chapter"
                } else {
                    "Marker"
                })
                .to_string();
            let comment = child.attribute("note").unwrap_or("").to_string();
            let color = if tag == "chapter-marker" {
                "Orange"
            } else {
                match child.attribute("completed") {
                    Some("0") => "Red",
                    Some("1") => "Green",
                    _ => "Blue",
                }
            }
            .to_string();

            markers.push(Marker {
                frame,
                duration_frames,
                name,
                comment,
                color,
                scope: MarkerScope::Sequence,
                marker_type: if tag == "chapter-marker" {
                    MarkerType::Chapter
                } else {
                    MarkerType::Comment
                },
                ..Default::default()
            });
        }
    }
}

// ── Track Placement Builder ─────────────────────────────────────────────

const MAX_FCPXML_DEPTH: usize = 64;

struct TrackBuilder {
    seq_width: u32,
    seq_height: u32,
    seq_fps: Rational,
    tc_start: FcpTime,
    video_tracks: Vec<Track>,
    audio_pool: FcpAudioTrackPool,
    subtitle_tracks: BTreeMap<String, SubtitleTrack>,
    last_video_slot: Option<usize>,
    depth: usize,
}

impl TrackBuilder {
    fn new(seq_width: u32, seq_height: u32, seq_fps: Rational, tc_start: FcpTime) -> Self {
        Self {
            seq_width,
            seq_height,
            seq_fps,
            tc_start,
            video_tracks: Vec::new(),
            audio_pool: FcpAudioTrackPool::new(),
            subtitle_tracks: BTreeMap::new(),
            last_video_slot: None,
            depth: 0,
        }
    }

    fn add_caption(
        &mut self,
        track_key: String,
        track_name: String,
        language: Option<String>,
        style: TextStyle,
        cue: SubtitleCue,
    ) {
        let entry = self
            .subtitle_tracks
            .entry(track_key)
            .or_insert_with(|| SubtitleTrack {
                index: 1,
                name: track_name,
                language,
                enabled: true,
                locked: false,
                style: style.clone(),
                cues: Vec::new(),
            });
        if entry.style.is_empty() && !style.is_empty() {
            entry.style = style;
        }
        entry.cues.push(cue);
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

    fn add_video_transition(&mut self, track_idx: usize, tr: Transition) {
        let idx = self.ensure_video_track(track_idx);
        self.video_tracks[idx].transitions.push(tr);
    }

    fn add_audio_transition(&mut self, track_idx: usize, tr: Transition) {
        self.audio_pool.add_transition(track_idx, tr);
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
        let mut subs: Vec<SubtitleTrack> = self.subtitle_tracks.into_values().collect();
        for (i, st) in subs.iter_mut().enumerate() {
            st.index = i + 1;
            st.cues.sort_by_key(|c| c.start_frame);
        }
        (self.video_tracks, audio_tracks, subs, audio_buses)
    }
}

/// Extract text content and `<text-style-def>` typography from an FCPXML `<title>` or `<caption>`.
fn extract_fcpxml_text_and_style(node: Node<'_, '_>) -> (String, TextStyle) {
    let mut style = TextStyle::default();
    let mut style_defs: HashMap<&str, Node<'_, '_>> = HashMap::new();
    for def in node
        .descendants()
        .filter(|n| n.is_element() && n.has_tag_name("text-style-def"))
    {
        if let Some(id) = def.attribute("id")
            && let Some(ts) = def
                .children()
                .find(|c| c.is_element() && c.has_tag_name("text-style"))
        {
            style_defs.insert(id, ts);
        }
    }

    let mut lines: Vec<String> = Vec::new();
    let mut first_ref: Option<&str> = None;
    for text_el in node
        .children()
        .filter(|n| n.is_element() && n.has_tag_name("text"))
    {
        let mut line = String::new();
        for ts in text_el
            .children()
            .filter(|n| n.is_element() && n.has_tag_name("text-style"))
        {
            if first_ref.is_none() {
                first_ref = ts.attribute("ref");
            }
            if let Some(t) = ts.text() {
                line.push_str(t);
            }
        }
        let normalized = line.replace("\r\n", "\n").replace('\r', "\n");
        if !normalized.trim().is_empty() {
            lines.push(normalized);
        }
    }

    let style_node = first_ref
        .and_then(|r| style_defs.get(r).copied())
        .or_else(|| style_defs.values().next().copied());
    if let Some(sn) = style_node {
        if let Some(f) = sn.attribute("font").filter(|s| !s.is_empty()) {
            style.font_family = Some(f.to_string());
        }
        if let Some(fs) = sn.attribute("fontFace").filter(|s| !s.is_empty()) {
            style.font_style = Some(fs.to_string());
        }
        if let Some(sz) = sn
            .attribute("fontSize")
            .and_then(|s| s.trim().parse::<f64>().ok())
            .filter(|v| v.is_finite() && *v > 0.0)
        {
            style.font_size = Some(sz);
        }
        if let Some(fc) = sn.attribute("fontColor") {
            let comps: Vec<f64> = fc
                .split_whitespace()
                .filter_map(|p| p.parse::<f64>().ok())
                .collect();
            if comps.len() >= 3 {
                let to_u8 = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
                style.color_rgb = Some([to_u8(comps[0]), to_u8(comps[1]), to_u8(comps[2])]);
            }
        }
        if let Some(al) = sn.attribute("alignment") {
            style.alignment = match al.trim().to_ascii_lowercase().as_str() {
                "left" => TextAlignment::Left,
                "right" => TextAlignment::Right,
                _ => TextAlignment::Center,
            };
        }
        if sn.attribute("shadowColor").is_some() {
            style.shadow_enabled = true;
        }
    }

    (lines.join("\n"), style)
}

// ── Helper Parsers ──────────────────────────────────────────────────────

fn parse_retiming_and_source_range(
    node: Node<'_, '_>,
    local_start: FcpTime,
    dur_time: FcpTime,
    asset_start: FcpTime,
    src_fps: Rational,
) -> (f64, bool, i64, i64, Vec<SpeedKeyframe>) {
    let default_in = (local_start - asset_start).to_frames(src_fps).max(0);
    let default_out = ((local_start + dur_time) - asset_start)
        .to_frames(src_fps)
        .max(default_in.saturating_add(1));

    let Some(tmap) = node
        .children()
        .find(|n| n.is_element() && n.has_tag_name("timeMap"))
    else {
        return (100.0, false, default_in, default_out, Vec::new());
    };

    let pts: Vec<(FcpTime, FcpTime, f64, f64)> = tmap
        .children()
        .filter(|n| n.is_element() && n.has_tag_name("timept"))
        .filter_map(|p| {
            let t = p.attribute("time").and_then(FcpTime::parse)?;
            let v = p.attribute("value").and_then(FcpTime::parse)?;
            let in_ease = p
                .attribute("inTime")
                .and_then(FcpTime::parse)
                .map(|ft| ft.as_f64().max(0.0))
                .unwrap_or(0.0);
            let out_ease = p
                .attribute("outTime")
                .and_then(FcpTime::parse)
                .map(|ft| ft.as_f64().max(0.0))
                .unwrap_or(0.0);
            Some((t, v, in_ease, out_ease))
        })
        .collect();

    if pts.len() < 2 {
        return (100.0, false, default_in, default_out, Vec::new());
    }

    let speed_keyframes = if pts.len() > 2 {
        let t0 = pts[0].0;
        pts.iter()
            .map(|&(t, v, ein, eout)| {
                SpeedKeyframe::eased(
                    (t - t0).as_f64().max(0.0),
                    (v - asset_start).as_f64().max(0.0),
                    ein,
                    eout,
                )
            })
            .collect()
    } else {
        Vec::new()
    };

    let (t0, v0, _, _) = pts[0];
    let (t1, v1, _, _) = *pts.last().unwrap();
    let dt = (t1 - t0).as_f64();
    let dv = (v1 - v0).as_f64();

    if dt.abs() < 1e-9 {
        return (100.0, false, default_in, default_out, Vec::new());
    }

    if dv.abs() < 1e-6 && speed_keyframes.is_empty() {
        // Freeze frame
        let hold_frame = (v0 - asset_start).to_frames(src_fps).max(0);
        return (0.0, false, hold_frame, hold_frame + 1, Vec::new());
    }

    let reversed = dv < 0.0;
    let total_path_dv: f64 = pts
        .windows(2)
        .map(|w| (w[1].1 - w[0].1).as_f64().abs())
        .sum();
    let eff_dv = if speed_keyframes.len() > 2 && total_path_dv > dv.abs() {
        total_path_dv
    } else {
        dv.abs()
    };
    let speed = ((eff_dv / dt.abs()) * 100.0).clamp(0.1, 10_000.0);
    let mut v_min = pts[0].1;
    let mut v_max = pts[0].1;
    for &(_, v, _, _) in &pts[1..] {
        if v < v_min {
            v_min = v;
        }
        if v > v_max {
            v_max = v;
        }
    }
    let src_in = (v_min - asset_start).to_frames(src_fps).max(0);
    let src_out = (v_max - asset_start).to_frames(src_fps).max(src_in.saturating_add(1));

    (speed, reversed, src_in, src_out, speed_keyframes)
}

fn parse_audio_rate(raw: &str) -> Option<u32> {
    let s = raw.trim().to_ascii_lowercase();
    if let Some(k) = s.strip_suffix('k') {
        let v = k.parse::<f64>().ok()?;
        Some((v * 1000.0).round() as u32)
    } else {
        s.parse::<u32>().ok()
    }
}

fn parse_f64_pair(raw: &str) -> Option<(f64, f64)> {
    let mut parts = raw.split_whitespace();
    let a = parts.next()?.parse::<f64>().ok()?;
    let b = parts.next()?.parse::<f64>().ok()?;
    (a.is_finite() && b.is_finite()).then_some((a, b))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum FcpConformMode {
    #[default]
    Fit,
    Fill,
    None,
}

/// Convert Final Cut Pro's Spatial Conform-relative `<adjust-transform scale="...">`
/// into canonical pixel-native `MotionTransform.scale` (Premiere convention: 100% = 1:1
/// source pixels; 200% = 4K fitted into 8K; 50% = 4K fitted into 1080p).
fn apply_fcp_spatial_conform(
    motion: &mut MotionTransform,
    mode: FcpConformMode,
    src_w: u32,
    src_h: u32,
    seq_w: u32,
    seq_h: u32,
) {
    if mode == FcpConformMode::None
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
        FcpConformMode::Fit => rx.min(ry),
        FcpConformMode::Fill => rx.max(ry),
        FcpConformMode::None => 1.0,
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

struct ClipAdjustments {
    motion: MotionTransform,
    conform_mode: FcpConformMode,
    explicit_conform: bool,
    opacity: f64,
    opacity_keyframes: Vec<ScalarKeyframe>,
    blend_mode: BlendMode,
    volume_db: f64,
    volume_keyframes: Vec<ScalarKeyframe>,
    pan: f64,
    pan_keyframes: Vec<ScalarKeyframe>,
    video_fade_in_frames: i64,
    video_fade_out_frames: i64,
    audio_fade_in_frames: i64,
    audio_fade_out_frames: i64,
    lumetri_effects: Vec<LumetriData>,
    effects: Vec<EffectInstance>,
}

fn parse_fcpxml_db(raw: &str) -> Option<f64> {
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("-inf") || lower == "-∞db" || lower == "-∞" {
        return Some(nle_core::AUDIO_SILENCE_DB);
    }
    let num_str = trimmed
        .trim_end_matches(|c: char| c.is_ascii_alphabetic() || c.is_whitespace())
        .trim();
    num_str
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .map(|v| v.clamp(nle_core::AUDIO_SILENCE_DB, 24.0))
}

fn parse_fcpxml_fades(node: Node<'_, '_>, seq_fps: Rational) -> (i64, i64) {
    let mut fade_in = node
        .attribute("fadeInOffset")
        .and_then(FcpTime::parse)
        .map(|t| t.to_frames(seq_fps).max(0))
        .unwrap_or(0);
    let mut fade_out = node
        .attribute("fadeOutOffset")
        .and_then(FcpTime::parse)
        .map(|t| t.to_frames(seq_fps).max(0))
        .unwrap_or(0);
    for child in node.children().filter(|n| n.is_element()) {
        match child.tag_name().name() {
            "fadeIn" => {
                if let Some(d) = child.attribute("duration").and_then(FcpTime::parse) {
                    fade_in = d.to_frames(seq_fps).max(0);
                }
            }
            "fadeOut" => {
                if let Some(d) = child.attribute("duration").and_then(FcpTime::parse) {
                    fade_out = d.to_frames(seq_fps).max(0);
                }
            }
            _ => {}
        }
    }
    (fade_in, fade_out)
}

fn parse_fcpxml_scalar_keyframes_unclamped<F>(
    param: Node<'_, '_>,
    clip_local_start: FcpTime,
    clip_dur_sec: f64,
    parse_val: F,
) -> Vec<ScalarKeyframe>
where
    F: Fn(&str) -> Option<f64>,
{
    let Some(kfa) = param
        .children()
        .find(|n| n.is_element() && n.has_tag_name("keyframeAnimation"))
    else {
        return Vec::new();
    };
    let mut raw_kfs: Vec<(f64, f64)> = Vec::new();
    for kf in kfa
        .children()
        .filter(|n| n.is_element() && n.has_tag_name("keyframe"))
    {
        let Some(t) = kf.attribute("time").and_then(FcpTime::parse) else {
            continue;
        };
        let Some(v) = kf.attribute("value").and_then(&parse_val) else {
            continue;
        };
        if !v.is_finite() {
            continue;
        }
        raw_kfs.push((t.as_seconds(), v));
    }
    let origin = resolve_unclamped_kf_origin_sec(
        raw_kfs.iter().map(|(t, _)| *t),
        clip_local_start.as_seconds(),
        clip_dur_sec,
    );
    let mut out: Vec<ScalarKeyframe> = raw_kfs
        .into_iter()
        .map(|(t, value)| ScalarKeyframe {
            time_sec: t - origin,
            value,
            interpolation: Default::default(),
        })
        .collect();
    out.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
    out
}

fn resolve_unclamped_kf_origin_sec(
    times: impl Iterator<Item = f64>,
    expected_origin: f64,
    clip_dur_sec: f64,
) -> f64 {
    let mut min_t = f64::INFINITY;
    let mut max_t = f64::NEG_INFINITY;
    for t in times {
        min_t = min_t.min(t);
        max_t = max_t.max(t);
    }
    if !min_t.is_finite() {
        return expected_origin;
    }
    // For unclamped audio volume curves (sliced later by `slice_db_curve` /
    // `compose_fcp_volume_curves`), keyframes slightly outside `[expected_origin,
    // expected_origin + clip_dur_sec]` are trimmed-off pre/post-roll ramps and must NOT be
    // shifted into `[0, clip_dur_sec]`. Only rebase when `expected_origin == 0.0` or when
    // all keyframes live in an entirely different timecode epoch (> 600s away).
    let outside_epoch =
        max_t < expected_origin - 600.0 || min_t > expected_origin + clip_dur_sec + 600.0;
    let missing_origin =
        expected_origin.abs() < 1e-6 && (max_t < -0.5 || min_t > clip_dur_sec + 0.5);
    if (outside_epoch || missing_origin) && (max_t - min_t) > 1e-4 {
        min_t
    } else {
        expected_origin
    }
}

fn parse_fcpxml_scalar_keyframes<F>(
    param: Node<'_, '_>,
    clip_local_start: FcpTime,
    clip_dur_sec: f64,
    parse_val: F,
) -> Vec<ScalarKeyframe>
where
    F: Fn(&str) -> Option<f64>,
{
    let Some(kfa) = param
        .children()
        .find(|n| n.is_element() && n.has_tag_name("keyframeAnimation"))
    else {
        return Vec::new();
    };
    let mut raw_kfs: Vec<(f64, f64)> = Vec::new();
    for kf in kfa
        .children()
        .filter(|n| n.is_element() && n.has_tag_name("keyframe"))
    {
        let Some(t) = kf.attribute("time").and_then(FcpTime::parse) else {
            continue;
        };
        let Some(v) = kf.attribute("value").and_then(&parse_val) else {
            continue;
        };
        if !v.is_finite() {
            continue;
        }
        raw_kfs.push((t.as_seconds(), v));
    }
    let origin = resolve_kf_origin_sec(
        raw_kfs.iter().map(|(t, _)| *t),
        clip_local_start.as_seconds(),
        clip_dur_sec,
    );
    let mut out: Vec<ScalarKeyframe> = raw_kfs
        .into_iter()
        .map(|(t, value)| ScalarKeyframe {
            time_sec: (t - origin).clamp(0.0, clip_dur_sec),
            value,
            interpolation: Default::default(),
        })
        .collect();
    out.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
    out
}

fn resolve_kf_origin_sec(
    times: impl Iterator<Item = f64>,
    expected_origin: f64,
    clip_dur_sec: f64,
) -> f64 {
    let mut min_t = f64::INFINITY;
    let mut max_t = f64::NEG_INFINITY;
    for t in times {
        min_t = min_t.min(t);
        max_t = max_t.max(t);
    }
    if !min_t.is_finite() {
        return expected_origin;
    }
    // If every keyframe falls well outside [expected_origin, expected_origin + clip_dur_sec]
    // (e.g. due to rate conforming or compound/media TC offset), anchor to min_t so we never
    // collapse an animated track to a single clamped endpoint.
    if (max_t < expected_origin - 0.5 || min_t > expected_origin + clip_dur_sec + 0.5)
        && (max_t - min_t) > 1e-4
    {
        min_t
    } else {
        expected_origin
    }
}

fn parse_fcpxml_point_keyframes<F>(
    param: Node<'_, '_>,
    clip_local_start: FcpTime,
    clip_dur_sec: f64,
    map_xy: F,
) -> Vec<PointKeyframe>
where
    F: Fn(f64, f64) -> (f64, f64),
{
    let Some(kfa) = param
        .children()
        .find(|n| n.is_element() && n.has_tag_name("keyframeAnimation"))
    else {
        return Vec::new();
    };
    let mut raw_kfs: Vec<(f64, f64, f64)> = Vec::new();
    for kf in kfa
        .children()
        .filter(|n| n.is_element() && n.has_tag_name("keyframe"))
    {
        let Some(t) = kf.attribute("time").and_then(FcpTime::parse) else {
            continue;
        };
        let Some((rx, ry)) = kf.attribute("value").and_then(parse_f64_pair) else {
            continue;
        };
        let (x, y) = map_xy(rx, ry);
        if !x.is_finite() || !y.is_finite() {
            continue;
        }
        raw_kfs.push((t.as_seconds(), x, y));
    }
    let origin = resolve_kf_origin_sec(
        raw_kfs.iter().map(|(t, _, _)| *t),
        clip_local_start.as_seconds(),
        clip_dur_sec,
    );
    let mut out: Vec<PointKeyframe> = raw_kfs
        .into_iter()
        .map(|(t, x, y)| PointKeyframe {
            time_sec: (t - origin).clamp(0.0, clip_dur_sec),
            x,
            y,
            interpolation: Default::default(),
        })
        .collect();
    out.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
    out
}

fn has_keyframe_animation(node: Node<'_, '_>) -> bool {
    node.descendants()
        .any(|n| n.is_element() && n.has_tag_name("keyframeAnimation"))
}

fn parse_fcp_metadata(node: Node<'_, '_>) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let Some(md_container) = node
        .children()
        .find(|n| n.is_element() && n.has_tag_name("metadata"))
    else {
        return out;
    };
    for md in md_container
        .children()
        .filter(|n| n.is_element() && n.has_tag_name("md"))
    {
        let Some(key) = md.attribute("key") else {
            continue;
        };
        let Some(val) = md.attribute("value").filter(|v| !v.trim().is_empty()) else {
            continue;
        };
        let canonical = match key {
            "com.apple.proapps.studio.reel" => Some("Tape Name"),
            "com.apple.proapps.studio.scene" => Some("Scene"),
            "com.apple.proapps.studio.shot" => Some("Shot"),
            "com.apple.proapps.studio.take" => Some("Take"),
            "com.apple.proapps.mio.cameraName" | "com.apple.proapps.cameraName" => Some("Camera #"),
            "com.apple.proapps.mio.cameraAngle" => Some("Angle"),
            "com.apple.proapps.spotlight.kMDItemFinderComment" => Some("Comments"),
            "com.apple.proapps.share.description" | "com.apple.proapps.studio.notes" => {
                Some("Description")
            }
            _ => None,
        };
        if let Some(c) = canonical {
            out.insert(c.to_string(), val.to_string());
        }
    }
    out
}

fn infer_fcp_effect_category(name: &str, match_name: &str, kind: TrackKind) -> EffectCategory {
    if kind == TrackKind::Audio {
        return EffectCategory::Audio;
    }
    let lower = format!("{name} {match_name}").to_ascii_lowercase();
    if lower.contains("color")
        || lower.contains("lut")
        || lower.contains("hue")
        || lower.contains("curves")
    {
        EffectCategory::Color
    } else if lower.contains("blur") || lower.contains("defocus") {
        EffectCategory::Blur
    } else if lower.contains("keyer") || lower.contains("key") || lower.contains("matte") {
        EffectCategory::Keying
    } else if lower.contains("stabiliz") {
        EffectCategory::Stabilization
    } else if lower.contains("sharpen")
        || lower.contains("vignette")
        || lower.contains("glow")
        || lower.contains("pixellate")
        || lower.contains("mosaic")
    {
        EffectCategory::Stylize
    } else if lower.contains("distort") || lower.contains("corner") || lower.contains("fisheye") {
        EffectCategory::Distort
    } else if lower.contains("title") || lower.contains("text") {
        EffectCategory::Title
    } else {
        EffectCategory::Plugin
    }
}

fn parse_fcpxml_mask_shape(
    mnode: Node<'_, '_>,
    name: &str,
    frame_w: f64,
    frame_h: f64,
    clip_local_start: FcpTime,
    clip_dur_sec: f64,
) -> Option<MaskLayer> {
    let enabled = mnode.attribute("enabled").map(|v| v != "0").unwrap_or(true);
    let blend_mode = match mnode
        .attribute("blendMode")
        .unwrap_or("add")
        .to_ascii_lowercase()
        .as_str()
    {
        "subtract" => MaskBlendMode::Subtract,
        "intersect" => MaskBlendMode::Intersect,
        _ => MaskBlendMode::Add,
    };

    let mut rad_x = frame_h * 0.25;
    let mut rad_y = frame_h * 0.25;
    let mut curvature = 1.0_f64;
    let mut feather_px = 0.0_f64;
    let mut invert = false;
    let mut pos_x = 0.0_f64;
    let mut pos_y = 0.0_f64;
    let mut scale_x = 1.0_f64;
    let mut scale_y = 1.0_f64;
    let mut rot_deg = 0.0_f64;

    let mut pos_kfs: Vec<PointKeyframe> = Vec::new();
    let mut scale_kfs: Vec<PointKeyframe> = Vec::new();
    let mut rot_kfs: Vec<ScalarKeyframe> = Vec::new();

    for p in mnode
        .descendants()
        .filter(|n| n.is_element() && n.has_tag_name("param"))
    {
        let pname = p.attribute("name").unwrap_or("").to_ascii_lowercase();
        let pkey = p.attribute("key").unwrap_or("").trim();
        // FCP 11 omits `value="..."` on `<param>` when `<keyframeAnimation>` is present
        // (even for a single static keyframe), so fall back to the first `<keyframe>` value.
        let val = p
            .attribute("value")
            .filter(|v| !v.trim().is_empty())
            .or_else(|| {
                p.descendants()
                    .find(|n| n.is_element() && n.has_tag_name("keyframe"))
                    .and_then(|kf| kf.attribute("value"))
            })
            .unwrap_or("")
            .trim();
        match (pname.as_str(), pkey) {
            ("radius", _) | (_, "160") => {
                if let Some((rx, ry)) = parse_f64_pair(val) {
                    rad_x = rx.abs().max(1.0);
                    rad_y = ry.abs().max(1.0);
                }
            }
            ("curvature", _) | (_, "159") => {
                if let Ok(c) = val.trim_end_matches('%').parse::<f64>()
                    && c.is_finite()
                {
                    curvature = if val.ends_with('%') || c > 1.0 {
                        (c / 100.0).clamp(0.0, 1.0)
                    } else {
                        c.clamp(0.0, 1.0)
                    };
                }
            }
            ("feather", _) | (_, "102") => {
                if let Ok(f) = val.parse::<f64>()
                    && f.is_finite()
                {
                    feather_px = f.max(0.0);
                }
            }
            ("invert mask" | "invert", _) => {
                invert = val == "1" || val.eq_ignore_ascii_case("true");
            }
            ("position", _) | (_, "201") => {
                if let Some((x, y)) = parse_f64_pair(val) {
                    pos_x = x;
                    pos_y = y;
                }
                let kfs =
                    parse_fcpxml_point_keyframes(p, clip_local_start, clip_dur_sec, |x, y| (x, y));
                if kfs.len() > 1 {
                    pos_kfs = kfs;
                }
            }
            ("scale", _) | (_, "203") => {
                if let Some((sx, sy)) = parse_f64_pair(val) {
                    scale_x = sx.abs().max(1e-4);
                    scale_y = sy.abs().max(1e-4);
                }
                let kfs =
                    parse_fcpxml_point_keyframes(p, clip_local_start, clip_dur_sec, |x, y| (x, y));
                if kfs.len() > 1 {
                    scale_kfs = kfs;
                }
            }
            ("rotation", _) | (_, "202") => {
                if let Ok(r) = val.parse::<f64>()
                    && r.is_finite()
                {
                    rot_deg = -r;
                }
                let kfs = parse_fcpxml_scalar_keyframes(p, clip_local_start, clip_dur_sec, |s| {
                    s.parse::<f64>().ok().filter(|v| v.is_finite()).map(|r| -r)
                });
                if kfs.len() > 1 {
                    rot_kfs = kfs;
                }
            }
            _ => {}
        }
    }

    let feather = (feather_px / frame_w.max(1.0)).clamp(0.0, 0.5);
    let cx = 0.5 + pos_x / frame_w;
    let cy = 0.5 - pos_y / frame_h;
    let rx = ((rad_x * scale_x) / frame_w).max(1e-4);
    let ry = ((rad_y * scale_y) / frame_h).max(1e-4);

    let geometry = if curvature >= 0.5 {
        MaskGeometry::Ellipse {
            center_x: cx,
            center_y: cy,
            radius_x: rx,
            radius_y: ry,
            rotation_deg: rot_deg,
        }
    } else {
        let rad = rot_deg.to_radians();
        let (sin_r, cos_r) = rad.sin_cos();
        let rot_corner = |dx_n: f64, dy_n: f64| -> (f64, f64) {
            let px = dx_n * frame_w;
            let py = dy_n * frame_h;
            let rpx = px * cos_r - py * sin_r;
            let rpy = px * sin_r + py * cos_r;
            (cx + rpx / frame_w, cy + rpy / frame_h)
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

    let mut times: Vec<f64> = Vec::new();
    for k in &pos_kfs {
        times.push(k.time_sec);
    }
    for k in &scale_kfs {
        times.push(k.time_sec);
    }
    for k in &rot_kfs {
        times.push(k.time_sec);
    }
    times.sort_by(|a, b| a.total_cmp(b));
    times.dedup_by(|a, b| (*a - *b).abs() < 1e-4);

    let sample_pt = |kfs: &[PointKeyframe], t: f64, def: (f64, f64)| -> (f64, f64) {
        if kfs.is_empty() {
            return def;
        }
        if t <= kfs[0].time_sec {
            return (kfs[0].x, kfs[0].y);
        }
        if t >= kfs[kfs.len() - 1].time_sec {
            let l = kfs.last().unwrap();
            return (l.x, l.y);
        }
        for w in kfs.windows(2) {
            if t >= w[0].time_sec && t <= w[1].time_sec {
                let dt = w[1].time_sec - w[0].time_sec;
                let a = if dt > 1e-9 {
                    (t - w[0].time_sec) / dt
                } else {
                    0.0
                };
                return (
                    w[0].x + (w[1].x - w[0].x) * a,
                    w[0].y + (w[1].y - w[0].y) * a,
                );
            }
        }
        def
    };
    let sample_sc = |kfs: &[ScalarKeyframe], t: f64, def: f64| -> f64 {
        if kfs.is_empty() {
            return def;
        }
        if t <= kfs[0].time_sec {
            return kfs[0].value;
        }
        if t >= kfs[kfs.len() - 1].time_sec {
            return kfs.last().unwrap().value;
        }
        for w in kfs.windows(2) {
            if t >= w[0].time_sec && t <= w[1].time_sec {
                let dt = w[1].time_sec - w[0].time_sec;
                let a = if dt > 1e-9 {
                    (t - w[0].time_sec) / dt
                } else {
                    0.0
                };
                return w[0].value + (w[1].value - w[0].value) * a;
            }
        }
        def
    };

    let mut keyframes = Vec::new();
    if times.len() > 1 {
        for t in times {
            let (px, py) = sample_pt(&pos_kfs, t, (pos_x, pos_y));
            let (sx, sy) = sample_pt(&scale_kfs, t, (scale_x, scale_y));
            let rr = sample_sc(&rot_kfs, t, rot_deg);
            keyframes.push(MaskKeyframe {
                time_sec: t,
                center_x: 0.5 + px / frame_w,
                center_y: 0.5 - py / frame_h,
                radius_x: ((rad_x * sx.abs()) / frame_w).max(1e-4),
                radius_y: ((rad_y * sy.abs()) / frame_h).max(1e-4),
                rotation_deg: rr,
                feather: Some(feather),
                homography: None,
            });
        }
    }

    Some(MaskLayer {
        name: name.to_string(),
        blend_mode,
        inverted: invert,
        enabled,
        opacity: 100.0,
        feather,
        expansion: 0.0,
        geometry,
        keyframes,
    })
}

/// Extract Solid Color generator `<param name="Color" value="r g b [a]"/>` (0..=1 floats),
/// defaulting to opaque black `[0, 0, 0]`.
fn parse_fcpxml_solid_color_data(node: Node<'_, '_>) -> SolidColorData {
    for child in node.children().filter(|n| n.is_element() && n.has_tag_name("param")) {
        let name = child.attribute("name").unwrap_or("");
        if name.eq_ignore_ascii_case("Color")
            && let Some(val) = child.attribute("value")
        {
            let nums: Vec<f64> = val
                .split_whitespace()
                .filter_map(|s| s.parse::<f64>().ok())
                .filter(|v| v.is_finite())
                .collect();
            if nums.len() >= 3 {
                let to_u8 = |v: f64| -> u8 { (v.clamp(0.0, 1.0) * 255.0).round() as u8 };
                let alpha = nums.get(3).copied().unwrap_or(1.0).clamp(0.0, 1.0);
                return SolidColorData {
                    color_rgb: [to_u8(nums[0]), to_u8(nums[1]), to_u8(nums[2])],
                    alpha,
                };
            }
        }
    }
    SolidColorData {
        color_rgb: [0, 0, 0],
        alpha: 1.0,
    }
}

/// Extract `<param name="..." value="..."/>` entries from an FCPXML `<filter-video>` or
/// `<filter-audio>` transition child, normalizing `"Direction"` into `"direction"` (`left`/`right`/`up`/`down`).
fn extract_fcpxml_transition_params(filter_node: Node<'_, '_>) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for p in filter_node
        .children()
        .filter(|n| n.is_element() && n.has_tag_name("param"))
    {
        let Some(name) = p.attribute("name").map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        let Some(val) = p.attribute("value").map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        if name.eq_ignore_ascii_case("Graphics HDR Level") {
            continue;
        }
        out.insert(name.to_string(), val.to_string());
        if name.eq_ignore_ascii_case("Direction") {
            let lower = val.to_ascii_lowercase();
            let dir = if lower.contains("left to right") {
                Some("right")
            } else if lower.contains("right to left") {
                Some("left")
            } else if lower.contains("bottom to top") {
                Some("up")
            } else if lower.contains("top to bottom") {
                Some("down")
            } else if lower.contains("right") {
                Some("right")
            } else if lower.contains("left") {
                Some("left")
            } else if lower.contains("up") || lower.contains("top") {
                Some("up")
            } else if lower.contains("down") || lower.contains("bottom") {
                Some("down")
            } else {
                None
            };
            if let Some(d) = dir {
                out.insert("direction".to_string(), d.to_string());
            }
        }
    }
    out
}

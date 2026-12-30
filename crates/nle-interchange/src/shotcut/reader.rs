//! Shotcut (`.mlt`) project reader.
//!
//! Shotcut stores projects as plain MLT XML. The structure reused here is shared with the
//! Kdenlive reader (producers, chains, timewarp, filters), but Shotcut has its own conventions:
//!
//! * The main timeline is the `<tractor>` carrying `<property name="shotcut">1</property>`.
//! * Its first track is the `background` playlist (a `black` color producer) and is skipped.
//! * Every other track is a `<playlist>` flagged with `shotcut:video` / `shotcut:audio` and
//!   named via `shotcut:name`; locking is `shotcut:lock`.
//! * Clips on video tracks play their audio too, so each video-track media clip is split into a
//!   video clip plus a linked audio clip on a companion audio track.
//! * Transitions are small `<tractor>`s (`shotcut:transition`) placed inside a playlist between
//!   two clips, overlapping both; they are converted back into centered transitions with the
//!   neighbouring clips extended across the overlap.
//! * Timeline markers live in `<properties name="shotcut:markers">` on the main tractor.

use crate::kdenlive::reader::filters::map_mlt_transition;
use crate::kdenlive::reader::keyframes::hex_to_marker_color_name;
use crate::kdenlive::reader::producers::{
    ProducerInfo, RawMltFilter, parse_producer_node, register_media_asset,
};
use crate::kdenlive::reader::profile::{
    MAX_MLT_FRAMES, MltProfile, collect_props, get_prop, parse_f64_locale,
    parse_mlt_time_to_frames, parse_profile,
};
use crate::kdenlive::reader::timeline::build_entry_clip;
use nle_core::{
    Clip, ClipSourceKind, ColorConfig, EffectInstance, Marker, MarkerScope, MediaAsset, MediaKind,
    NleError, NleFormat, NleResult, Project, ProjectReader, Sequence, SequenceKind, TextAlignment,
    TextStyle, TitleData, TitleKind, Track, TrackKind, Transition,
};
use roxmltree::{Document, Node};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

pub struct ShotcutReader;

impl ProjectReader for ShotcutReader {
    fn format(&self) -> NleFormat {
        NleFormat::Shotcut
    }

    fn read_file(&self, path: &Path) -> NleResult<Project> {
        read_shotcut_file(path)
    }
}

/// Read a Shotcut (`.mlt` MLT XML) project file from disk into the canonical `Project` IR.
pub fn read_shotcut_file(path: &Path) -> NleResult<Project> {
    let xml = crate::read_file_string_bounded(path, ".mlt file")?;
    let default_name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("Shotcut Project");
    let mut project = parse_shotcut_str_with_base(&xml, default_name, Some(path))?;
    project.source_path = Some(path.to_string_lossy().into_owned());
    Ok(project)
}

/// Parse a Shotcut MLT XML document string into the canonical `Project` IR.
pub fn parse_shotcut_str(xml: &str, default_name: &str) -> NleResult<Project> {
    parse_shotcut_str_with_base(xml, default_name, None)
}

/// Heuristic: does this MLT XML document look like a Shotcut project (vs. Kdenlive / plain MLT)?
pub fn is_shotcut_mlt_str(xml: &str) -> bool {
    // Kdenlive documents always carry `kdenlive:` properties on the main bin / tractors.
    if xml.contains("kdenlive:docproperties") || xml.contains("kdenlive:uuid") {
        return false;
    }
    xml.contains("name=\"shotcut\"")
        || xml.contains("name=\"shotcut:")
        || xml.contains("title=\"Shotcut")
}

/// Per-track parse result: the clips of one pass plus the producer id each clip came from.
struct TrackPass {
    clips: Vec<Clip>,
    producer_ids: Vec<String>,
    transitions: Vec<Transition>,
}

/// Shared read-only context used while walking playlists.
struct Ctx<'a, 'doc, 'input> {
    profile: &'a MltProfile,
    producers: &'a HashMap<String, ProducerInfo>,
    tractors: &'a HashMap<String, Node<'doc, 'input>>,
    empty_set: HashSet<String>,
    empty_map: HashMap<String, String>,
    empty_markers: HashMap<String, Vec<Marker>>,
}

struct MutState {
    media_assets: Vec<MediaAsset>,
    asset_id_by_kid: HashMap<String, String>,
    asset_id_by_path: HashMap<String, String>,
    next_clip_uid: usize,
}

pub(crate) fn parse_shotcut_str_with_base(
    xml: &str,
    default_name: &str,
    project_file_path: Option<&Path>,
) -> NleResult<Project> {
    let cleaned = nle_core::strip_safe_xml_doctype(xml)?;
    let doc = Document::parse_with_options(&cleaned, crate::SAFE_XML_OPTIONS)
        .map_err(|e| NleError::Xml(format!("Invalid Shotcut MLT XML document: {e}")))?;
    let root = doc.root_element();
    if root.tag_name().name() != "mlt" {
        return Err(NleError::InvalidFormat(format!(
            "Expected root <mlt> element for Shotcut project, found <{}>",
            root.tag_name().name()
        )));
    }

    let mlt_root_dir = root
        .attribute("root")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    let profile = parse_profile(root);
    let project_dir = project_file_path.and_then(Path::parent);

    // ── Index top-level producers / chains / playlists / tractors ────────────
    let mut producers: HashMap<String, ProducerInfo> = HashMap::new();
    let mut playlists: HashMap<String, Node<'_, '_>> = HashMap::new();
    let mut tractors: HashMap<String, Node<'_, '_>> = HashMap::new();
    let mut tractor_order: Vec<String> = Vec::new();

    for child in root.children().filter(|n| n.is_element()) {
        let Some(id) = child.attribute("id") else {
            continue;
        };
        match child.tag_name().name() {
            "producer" | "chain" => {
                let mut info = parse_producer_node(
                    child,
                    profile.frame_rate,
                    mlt_root_dir.as_deref(),
                    project_dir,
                );
                if let Some(caption) = get_prop(child, "shotcut:caption")
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                {
                    info.clip_name = Some(caption);
                }
                if let Some(comment) = get_prop(child, "shotcut:comment")
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                {
                    info.metadata.insert("description".into(), comment);
                }
                // Shotcut's `black` background producer is a `color` producer with resource `0`.
                if id == "black" && info.is_color_clip() {
                    info.is_black_track = true;
                }
                producers.insert(id.to_string(), info);
            }
            "playlist" => {
                playlists.insert(id.to_string(), child);
            }
            "tractor" => {
                tractors.insert(id.to_string(), child);
                tractor_order.push(id.to_string());
            }
            _ => {}
        }
    }

    // ── Locate the main multitrack tractor ───────────────────────────────────
    let main_tractor_id = tractor_order
        .iter()
        .rev()
        .find(|id| get_prop(tractors[*id], "shotcut").as_deref() == Some("1"))
        .or_else(|| {
            tractor_order.iter().rev().find(|id| {
                let t = tractors[*id];
                get_prop(t, "shotcut:transition").is_none()
                    && t.children()
                        .filter(|n| n.is_element() && n.has_tag_name("track"))
                        .filter_map(|n| n.attribute("producer"))
                        .any(|p| playlists.contains_key(p))
            })
        })
        .cloned()
        .ok_or_else(|| {
            NleError::InvalidFormat(
                "Shotcut project has no multitrack <tractor> timeline".to_string(),
            )
        })?;
    let main_tractor = tractors[&main_tractor_id];

    // ── Split each producer's filters into video-only and audio-only views ───
    let mut producers_video: HashMap<String, ProducerInfo> = HashMap::new();
    let mut producers_audio: HashMap<String, ProducerInfo> = HashMap::new();
    let mut opacity_by_producer: HashMap<String, f64> = HashMap::new();
    for (id, info) in &producers {
        let (vf, af, opacity) = split_shotcut_filters(&info.filters, profile.frame_rate);
        if let Some(op) = opacity {
            opacity_by_producer.insert(id.clone(), op);
        }
        let mut v = info.clone();
        v.filters = vf;
        producers_video.insert(id.clone(), v);
        let mut a = info.clone();
        a.filters = af;
        producers_audio.insert(id.clone(), a);
    }

    let mut state = MutState {
        media_assets: Vec::new(),
        asset_id_by_kid: HashMap::new(),
        asset_id_by_path: HashMap::new(),
        next_clip_uid: 1,
    };

    // ── Register bin media (Shotcut playlist `main_bin`) first ───────────────
    if let Some(bin) = playlists.get("main_bin") {
        for entry in bin
            .children()
            .filter(|n| n.is_element() && n.has_tag_name("entry"))
        {
            if let Some(pinfo) = entry.attribute("producer").and_then(|p| producers.get(p))
                && pinfo.is_real_media()
            {
                register_media_asset(
                    pinfo,
                    profile.frame_rate,
                    &mut state.media_assets,
                    &mut state.asset_id_by_kid,
                    &mut state.asset_id_by_path,
                );
            }
        }
    }

    let ctx_v = Ctx {
        profile: &profile,
        producers: &producers_video,
        tractors: &tractors,
        empty_set: HashSet::new(),
        empty_map: HashMap::new(),
        empty_markers: HashMap::new(),
    };
    let ctx_a = Ctx {
        profile: &profile,
        producers: &producers_audio,
        tractors: &tractors,
        empty_set: HashSet::new(),
        empty_map: HashMap::new(),
        empty_markers: HashMap::new(),
    };

    // ── Walk the main tractor's tracks ───────────────────────────────────────
    let mut video_tracks: Vec<Track> = Vec::new();
    let mut companion_audio_tracks: Vec<Track> = Vec::new();
    let mut audio_tracks: Vec<Track> = Vec::new();
    let mut project_audio_channels: u32 = get_prop(main_tractor, "shotcut:projectAudioChannels")
        .and_then(|s| s.trim().parse::<u32>().ok())
        .filter(|&c| c > 0)
        .unwrap_or(2);
    project_audio_channels = project_audio_channels.min(16);

    for tr_el in main_tractor
        .children()
        .filter(|n| n.is_element() && n.has_tag_name("track"))
    {
        let Some(prod_id) = tr_el.attribute("producer") else {
            continue;
        };
        let Some(&pl_node) = playlists.get(prod_id) else {
            continue;
        };
        if is_background_playlist(prod_id, pl_node, &producers) {
            continue;
        }
        let hide = tr_el.attribute("hide").unwrap_or("");
        let pl_props = collect_props(pl_node);
        let is_audio_track = pl_props.get("shotcut:audio").is_some_and(|v| v == "1")
            || (!pl_props.get("shotcut:video").is_some_and(|v| v == "1") && hide == "video");
        let name = pl_props
            .get("shotcut:name")
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        let locked = pl_props
            .get("shotcut:lock")
            .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
        let audio_hidden = hide == "audio" || hide == "both";
        let video_hidden = hide == "video" || hide == "both";

        if is_audio_track {
            let pass = parse_shotcut_playlist(pl_node, TrackKind::Audio, &ctx_a, &mut state);
            let mut track = new_track(TrackKind::Audio, name);
            track.locked = locked;
            track.muted = audio_hidden;
            track.audio_channels = project_audio_channels;
            track.clips = pass.clips;
            track.transitions = pass.transitions;
            audio_tracks.push(track);
            continue;
        }

        // Video track: video pass + audio pass (Shotcut video-track clips carry their audio).
        let mut vpass = parse_shotcut_playlist(pl_node, TrackKind::Video, &ctx_v, &mut state);
        for (clip, pid) in vpass.clips.iter_mut().zip(vpass.producer_ids.iter()) {
            if let Some(&op) = opacity_by_producer.get(pid) {
                clip.opacity = op;
            }
            promote_text_clip(clip, profile.width, profile.height);
        }
        let apass = parse_shotcut_playlist(pl_node, TrackKind::Audio, &ctx_a, &mut state);

        let mut audio_clips: Vec<Clip> = Vec::new();
        for (mut aclip, pid) in apass.clips.into_iter().zip(apass.producer_ids.iter()) {
            let Some(pinfo) = producers.get(pid) else {
                continue;
            };
            if !producer_has_audio(pinfo) {
                continue;
            }
            // Pair with the matching video clip to form a link group.
            if let Some(vclip) = vpass.clips.iter_mut().find(|v| {
                v.start_frame == aclip.start_frame
                    && v.end_frame == aclip.end_frame
                    && v.media_path == aclip.media_path
            }) {
                let gid = vclip
                    .link_group_id
                    .get_or_insert_with(|| format!("shotcut_link_{}", vclip.id))
                    .clone();
                aclip.link_group_id = Some(gid);
                aclip.enabled = vclip.enabled;
                aclip.name = vclip.name.clone();
            }
            aclip.id = format!("{}_audio", aclip.id);
            aclip.media_kind = MediaKind::Video;
            audio_clips.push(aclip);
        }

        let mut vtrack = new_track(TrackKind::Video, name.clone());
        vtrack.enabled = !video_hidden;
        vtrack.locked = locked;
        vtrack.clips = vpass.clips;
        vtrack.transitions = vpass.transitions;
        let video_index = video_tracks.len() + 1;
        video_tracks.push(vtrack);

        if !audio_clips.is_empty() {
            let label = if name.is_empty() {
                format!("V{video_index}")
            } else {
                name
            };
            let mut atrack = new_track(TrackKind::Audio, format!("{label} Audio"));
            atrack.muted = audio_hidden;
            atrack.locked = locked;
            atrack.audio_channels = project_audio_channels;
            // Keep audio crossfades for transitions whose clips carry audio.
            atrack.transitions = apass
                .transitions
                .into_iter()
                .filter(|t| {
                    audio_clips
                        .iter()
                        .any(|c| c.start_frame < t.end_frame && c.end_frame > t.start_frame)
                })
                .collect();
            atrack.clips = audio_clips;
            companion_audio_tracks.push(atrack);
        }
    }

    let mut all_audio: Vec<Track> = companion_audio_tracks;
    all_audio.extend(audio_tracks);
    for (idx, t) in video_tracks.iter_mut().enumerate() {
        t.index = idx + 1;
        if t.name.is_empty() {
            t.name = format!("V{}", idx + 1);
        }
    }
    for (idx, t) in all_audio.iter_mut().enumerate() {
        t.index = idx + 1;
        if t.name.is_empty() {
            t.name = format!("A{}", idx + 1);
        }
    }

    // ── Markers ──────────────────────────────────────────────────────────────
    let markers = parse_shotcut_markers(main_tractor, profile.frame_rate);

    // ── Sequence ─────────────────────────────────────────────────────────────
    let duration_frames = main_tractor
        .attribute("out")
        .and_then(|s| parse_mlt_time_to_frames(s, profile.frame_rate))
        .map(|o| o.saturating_add(1).max(0))
        .unwrap_or(0);
    let mut seq = Sequence {
        id: main_tractor_id.clone(),
        name: default_name.to_string(),
        kind: SequenceKind::Timeline,
        width: profile.width,
        height: profile.height,
        frame_rate: profile.frame_rate,
        duration_frames,
        start_tc_frame: 0,
        mark_in: None,
        mark_out: None,
        video_tracks,
        audio_tracks: all_audio,
        subtitle_tracks: Vec::new(),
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
    let computed = seq.computed_duration_frames();
    if seq.duration_frames < computed {
        seq.duration_frames = computed;
    }

    // ── Project metadata ─────────────────────────────────────────────────────
    let mut metadata: BTreeMap<String, String> = BTreeMap::new();
    if let Some(v) = root.attribute("version").filter(|s| !s.is_empty()) {
        metadata.insert("mlt_version".into(), v.to_string());
    }
    if let Some(title) = root
        .attribute("title")
        .or_else(|| main_tractor.attribute("title"))
        && let Some(ver) = title.trim().strip_prefix("Shotcut version ")
    {
        metadata.insert("shotcut_version".into(), ver.trim().to_string());
    }
    if !profile.description.is_empty() {
        metadata.insert("mlt_profile".into(), profile.description.clone());
    }

    let mut project = Project {
        name: default_name.to_string(),
        source_format: NleFormat::Shotcut,
        source_path: None,
        color_config: ColorConfig {
            working_space: profile.color_space.clone(),
            output_space: profile.color_space.clone(),
        },
        scale_to_frame_size: true,
        bins: Vec::new(),
        media_assets: state.media_assets,
        sequences: vec![seq],
        metadata,
        custom_metadata_schema: BTreeMap::new(),
        custom_metadata_types: BTreeMap::new(),
    };
    rename_ids(&mut project);
    Ok(project)
}

fn new_track(kind: TrackKind, name: String) -> Track {
    Track {
        index: 0,
        kind,
        name,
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

fn is_background_playlist(
    id: &str,
    pl_node: Node<'_, '_>,
    producers: &HashMap<String, ProducerInfo>,
) -> bool {
    if get_prop(pl_node, "shotcut:video").is_some() || get_prop(pl_node, "shotcut:audio").is_some()
    {
        return false;
    }
    if id == "background" {
        return true;
    }
    let mut any = false;
    for e in pl_node
        .children()
        .filter(|n| n.is_element() && n.has_tag_name("entry"))
    {
        any = true;
        let is_black = e
            .attribute("producer")
            .and_then(|p| producers.get(p))
            .is_some_and(|p| p.is_black_track);
        if !is_black {
            return false;
        }
    }
    any
}

fn producer_has_audio(pinfo: &ProducerInfo) -> bool {
    if !pinfo.is_real_media() {
        return false;
    }
    if pinfo.audio_index == Some(-1) || pinfo.set_test_audio {
        return false;
    }
    if pinfo.has_audio_stream {
        return true;
    }
    if pinfo.has_video_stream {
        // Stream metadata present but no audio stream.
        return false;
    }
    !matches!(pinfo.media_kind(), MediaKind::Image)
}

const AUDIO_SERVICES: &[&str] = &[
    "volume",
    "panner",
    "audiobalance",
    "mono",
    "channelcopy",
    "audiolevel",
    "audiomap",
    "audiopan",
    "audioseam",
    "audiowave",
    "rbpitch",
    "sox",
    "loudness",
    "dynamic_loudness",
    "lift_gamma_gain_audio",
];

fn is_audio_filter(svc: &str) -> bool {
    let s = svc.to_ascii_lowercase();
    AUDIO_SERVICES.contains(&s.as_str())
        || s.starts_with("ladspa")
        || s.starts_with("lv2.")
        || s.starts_with("vst2.")
        || s.starts_with("sox")
        || s.starts_with("avfilter.a")
        || s == "avfilter.loudnorm"
        || s == "avfilter.compand"
        || s == "avfilter.equalizer"
        || s == "avfilter.highpass"
        || s == "avfilter.lowpass"
        || s == "avfilter.bandpass"
        || s == "avfilter.bass"
        || s == "avfilter.treble"
        || s == "avfilter.extrastereo"
        || s == "avfilter.stereotools"
        || s == "avfilter.dynaudnorm"
}

/// Duration in frames of a Shotcut animated fade filter (`shotcut:animIn` / `shotcut:animOut`,
/// falling back to the filter `in`/`out` span).
fn fade_frames(f: &RawMltFilter, anim_key: &str, fps: nle_core::Rational) -> Option<i64> {
    if let Some(n) = f
        .props
        .get(anim_key)
        .and_then(|s| parse_mlt_time_to_frames(s, fps))
        .filter(|&n| n > 0)
    {
        return Some(n);
    }
    let fin = f
        .in_raw
        .as_deref()
        .and_then(|s| parse_mlt_time_to_frames(s, fps))?;
    let fout = f
        .out_raw
        .as_deref()
        .and_then(|s| parse_mlt_time_to_frames(s, fps))?;
    let n = fout.saturating_sub(fin).saturating_add(1);
    (n > 0).then_some(n)
}

/// Normalize Shotcut filters into the forms understood by the shared MLT filter mapper, and split
/// them into the filters relevant to the video clip vs. the (linked) audio clip.
/// Returns `(video_filters, audio_filters, static_opacity_percent)`.
fn split_shotcut_filters(
    filters: &[RawMltFilter],
    fps: nle_core::Rational,
) -> (Vec<RawMltFilter>, Vec<RawMltFilter>, Option<f64>) {
    let mut video = Vec::new();
    let mut audio = Vec::new();
    let mut opacity = None;
    for f in filters {
        let sc = f
            .props
            .get("shotcut:filter")
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        let svc = f.mlt_service.to_ascii_lowercase();
        let rewrite_fade = |kid: &str, anim_key: &str| -> Option<RawMltFilter> {
            // The shared mapper derives fade length from `in`/`out`; rewrite as a frame span.
            let n = fade_frames(f, anim_key, fps)?;
            let mut nf = f.clone();
            nf.kdenlive_id = kid.to_string();
            nf.in_raw = Some("0".into());
            nf.out_raw = Some((n - 1).to_string());
            Some(nf)
        };
        match sc.as_str() {
            "fadeinbrightness" | "fadeinmovit" | "fadeinopacity" => {
                if let Some(nf) = rewrite_fade("fadein", "shotcut:animIn") {
                    video.push(nf);
                }
                continue;
            }
            "fadeoutbrightness" | "fadeoutmovit" | "fadeoutopacity" => {
                if let Some(nf) = rewrite_fade("fadeout", "shotcut:animOut") {
                    video.push(nf);
                }
                continue;
            }
            "fadeinvolume" => {
                if let Some(nf) = rewrite_fade("fadein", "shotcut:animIn") {
                    audio.push(nf);
                }
                continue;
            }
            "fadeoutvolume" => {
                if let Some(nf) = rewrite_fade("fadeout", "shotcut:animOut") {
                    audio.push(nf);
                }
                continue;
            }
            "brightnessopacity" | "movitopacity" => {
                if !f.disabled {
                    let raw = f.props.get("alpha").or_else(|| f.props.get("opacity"));
                    if let Some(v) = raw.and_then(|s| first_scalar(s)) {
                        opacity = Some((v * 100.0).clamp(0.0, 100.0));
                    }
                }
                continue;
            }
            _ => {}
        }
        if svc == "freeze" {
            // Handled as a generic video effect; `promote_freeze` interprets it after building.
            video.push(f.clone());
            continue;
        }
        if is_audio_filter(&svc) {
            audio.push(f.clone());
        } else {
            video.push(f.clone());
        }
    }
    (video, audio, opacity)
}

fn first_scalar(raw: &str) -> Option<f64> {
    let first = raw.split(';').next()?.trim();
    let val = first.split_once('=').map_or(first, |(_, v)| v);
    parse_f64_locale(val)
}

struct PendingTail {
    /// Producer id of the transition's incoming (B) side.
    prod_id: String,
    /// Timeline frame where the B clip should start (middle of the transition).
    start_frame: i64,
    /// Producer in-frame for the B clip at `start_frame`.
    in_f: i64,
    /// Producer out-frame of the B side inside the transition (B entry must follow at `+1`).
    b_out: i64,
}

struct BuiltEntry<'a, 'input> {
    node: Node<'a, 'input>,
    prod_id: String,
    in_f: i64,
    out_f: i64,
    start_frame: i64,
}

fn resolved_path<'p>(producers: &'p HashMap<String, ProducerInfo>, id: &str) -> Option<&'p str> {
    producers.get(id).map(|p| p.resolved_path.as_str())
}

fn same_source(producers: &HashMap<String, ProducerInfo>, a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    match (resolved_path(producers, a), resolved_path(producers, b)) {
        (Some(pa), Some(pb)) => !pa.is_empty() && pa == pb,
        _ => false,
    }
}

#[allow(clippy::too_many_arguments)]
fn build(
    node: Node<'_, '_>,
    prod_id: &str,
    in_f: i64,
    out_f: i64,
    start_frame: i64,
    kind: TrackKind,
    ctx: &Ctx<'_, '_, '_>,
    state: &mut MutState,
) -> Option<Clip> {
    let mut clip = build_entry_clip(
        node,
        prod_id,
        in_f,
        out_f,
        start_frame,
        kind,
        ctx.profile,
        ctx.producers,
        &ctx.empty_set,
        &ctx.empty_map,
        &ctx.empty_map,
        &ctx.empty_markers,
        &ctx.empty_map,
        &mut state.media_assets,
        &mut state.asset_id_by_kid,
        &mut state.asset_id_by_path,
        &mut state.next_clip_uid,
    )?;
    promote_freeze(&mut clip, ctx.profile.frame_rate);
    Some(clip)
}

/// Upper bound for the playlist cursor. Individual MLT times are clamped to `±MAX_MLT_FRAMES`,
/// so keeping the cursor below this leaves ample headroom for the unchecked `start + half`
/// style arithmetic in the transition-merge logic.
const MAX_PLAYLIST_CURSOR: i64 = MAX_MLT_FRAMES << 10;

/// Walk one Shotcut playlist, producing clips for a single pass (video or audio).
fn parse_shotcut_playlist<'a, 'input>(
    pl_node: Node<'a, 'input>,
    kind: TrackKind,
    ctx: &Ctx<'_, 'a, 'input>,
    state: &mut MutState,
) -> TrackPass {
    let fps = ctx.profile.frame_rate;
    let mut clips: Vec<Clip> = Vec::new();
    let mut producer_ids: Vec<String> = Vec::new();
    let mut transitions: Vec<Transition> = Vec::new();
    let mut cursor = 0i64;
    let mut last: Option<BuiltEntry<'a, 'input>> = None;
    let mut pending: Option<PendingTail> = None;

    for child in pl_node.children().filter(|n| n.is_element()) {
        match child.tag_name().name() {
            "blank" => {
                if let Some(len) = child
                    .attribute("length")
                    .and_then(|s| parse_mlt_time_to_frames(s, fps))
                {
                    cursor = cursor.saturating_add(len.max(0)).min(MAX_PLAYLIST_CURSOR);
                }
                last = None;
                pending = None;
            }
            "entry" => {
                let Some(prod_id) = child.attribute("producer") else {
                    continue;
                };
                let in_f = child
                    .attribute("in")
                    .and_then(|s| parse_mlt_time_to_frames(s, fps))
                    .unwrap_or(0)
                    .max(0);
                let out_f = child
                    .attribute("out")
                    .and_then(|s| parse_mlt_time_to_frames(s, fps))
                    .or_else(|| ctx.producers.get(prod_id).and_then(|p| p.out_frames))
                    .unwrap_or(in_f);
                let dur = out_f.saturating_sub(in_f).saturating_add(1).max(0);
                if dur == 0 {
                    continue;
                }
                let start = cursor;
                cursor = cursor.saturating_add(dur).min(MAX_PLAYLIST_CURSOR);

                // ── Transition tractor ─────────────────────────────────────────
                if let Some(&tnode) = ctx.tractors.get(prod_id) {
                    let tracks: Vec<Node<'a, 'input>> = tnode
                        .children()
                        .filter(|n| n.is_element() && n.has_tag_name("track"))
                        .collect();
                    if tracks.len() < 2 {
                        last = None;
                        pending = None;
                        continue;
                    }
                    let track_range = |t: Node<'_, '_>| -> Option<(String, i64)> {
                        let pid = t.attribute("producer")?.to_string();
                        let tin = t
                            .attribute("in")
                            .and_then(|s| parse_mlt_time_to_frames(s, fps))
                            .unwrap_or(0)
                            .max(0);
                        Some((pid, tin))
                    };
                    let (Some((a_pid, a_in)), Some((b_pid, b_in))) =
                        (track_range(tracks[0]), track_range(tracks[1]))
                    else {
                        last = None;
                        pending = None;
                        continue;
                    };
                    // Use the tractor-local window [in, out] relative to the entry in/out.
                    let half_a = dur / 2;
                    let a_in = a_in.saturating_add(in_f);
                    let b_in = b_in.saturating_add(in_f);

                    // Extend the previous clip (A side) across the first half.
                    let mut extended = false;
                    if half_a > 0
                        && let Some(prev) = last.take()
                        && same_source(ctx.producers, &prev.prod_id, &a_pid)
                        && (prev.out_f + 1 - a_in).abs() <= 1
                        && prev.start_frame.saturating_add(prev.out_f - prev.in_f + 1) == start
                        && let Some(pos) = clips.len().checked_sub(1)
                        && let Some(rebuilt) = build(
                            prev.node,
                            &prev.prod_id,
                            prev.in_f,
                            prev.out_f.saturating_add(half_a),
                            prev.start_frame,
                            kind,
                            ctx,
                            state,
                        )
                    {
                        clips[pos] = rebuilt;
                        extended = true;
                    }
                    if !extended
                        && half_a > 0
                        && let Some(c) = build(
                            tracks[0],
                            &a_pid,
                            a_in,
                            a_in + half_a - 1,
                            start,
                            kind,
                            ctx,
                            state,
                        )
                    {
                        clips.push(c);
                        producer_ids.push(a_pid.clone());
                    }

                    // Defer the B side so it can merge into the following entry.
                    pending = Some(PendingTail {
                        prod_id: b_pid,
                        start_frame: start + half_a,
                        in_f: b_in + half_a,
                        b_out: b_in + dur - 1,
                    });

                    // Transition type from the inner luma / mix transitions.
                    let mut luma_resource: Option<String> = None;
                    let mut has_luma = false;
                    for t in tnode
                        .children()
                        .filter(|n| n.is_element() && n.has_tag_name("transition"))
                    {
                        let props = collect_props(t);
                        let svc = props.get("mlt_service").map(String::as_str).unwrap_or("");
                        if svc == "luma" || svc == "movit.luma_mix" {
                            has_luma = true;
                            luma_resource = props.get("resource").cloned();
                        }
                    }
                    let svc = if kind == TrackKind::Audio || !has_luma {
                        "mix"
                    } else {
                        "luma"
                    };
                    let mut tr = map_mlt_transition(
                        svc,
                        "",
                        luma_resource.as_deref().unwrap_or(""),
                        kind,
                        start,
                        start + dur,
                    );
                    if kind == TrackKind::Video
                        && let Some(name) = get_prop(tnode, "shotcut:transition")
                    {
                        tr.parameters.insert("shotcut_transition".into(), name);
                    }
                    transitions.push(tr);
                    last = None;
                    continue;
                }

                // ── Regular clip entry (possibly absorbing a pending B side) ──
                let (b_start, b_in) = match pending.take() {
                    Some(p)
                        if same_source(ctx.producers, &p.prod_id, prod_id)
                            && (p.b_out + 1 - in_f).abs() <= 1 =>
                    {
                        (p.start_frame, p.in_f)
                    }
                    Some(p) => {
                        // Could not merge: emit the B half as its own clip.
                        let len = start - p.start_frame;
                        if len > 0
                            && let Some(c) = build(
                                child,
                                &p.prod_id,
                                p.in_f,
                                p.in_f + len - 1,
                                p.start_frame,
                                kind,
                                ctx,
                                state,
                            )
                        {
                            clips.push(c);
                            producer_ids.push(p.prod_id.clone());
                        }
                        (start, in_f)
                    }
                    None => (start, in_f),
                };
                if let Some(c) = build(child, prod_id, b_in, out_f, b_start, kind, ctx, state) {
                    clips.push(c);
                    producer_ids.push(prod_id.to_string());
                    last = Some(BuiltEntry {
                        node: child,
                        prod_id: prod_id.to_string(),
                        in_f: b_in,
                        out_f,
                        start_frame: b_start,
                    });
                } else {
                    last = None;
                }
            }
            _ => {}
        }
    }

    // A trailing transition with no following clip: keep its B half as a clip.
    if let Some(p) = pending.take() {
        let len = cursor - p.start_frame;
        if len > 0
            && let Some(c) = build(
                pl_node,
                &p.prod_id,
                p.in_f,
                p.in_f + len - 1,
                p.start_frame,
                kind,
                ctx,
                state,
            )
        {
            clips.push(c);
            producer_ids.push(p.prod_id);
        }
    }

    TrackPass {
        clips,
        producer_ids,
        transitions,
    }
}

/// Interpret a Shotcut `freeze` filter (Freeze Frame) as a speed-0 hold.
fn promote_freeze(clip: &mut Clip, seq_fps: nle_core::Rational) {
    let Some(pos) = clip
        .effects
        .iter()
        .position(|e| e.match_name.eq_ignore_ascii_case("freeze") && e.enabled)
    else {
        return;
    };
    let eff = clip.effects.remove(pos);
    if let Some(f) = param(&eff, "frame").and_then(|s| parse_mlt_time_to_frames(s, seq_fps)) {
        let ratio = clip.source_fps.as_f64().max(1.0) / seq_fps.as_f64().max(1.0);
        clip.source_in_frame = ((f.max(0) as f64) * ratio).round() as i64;
    }
    clip.source_out_frame = clip.source_in_frame;
    clip.speed_percent = 0.0;
}

fn param<'e>(eff: &'e EffectInstance, id: &str) -> Option<&'e str> {
    eff.parameters
        .iter()
        .find(|p| p.id == id)
        .map(|p| p.value.as_str())
}

/// Convert a transparent/solid color clip carrying a Shotcut text filter into a title clip.
fn promote_text_clip(clip: &mut Clip, seq_w: u32, seq_h: u32) {
    if clip.source_kind != ClipSourceKind::SolidColor {
        return;
    }
    let Some(pos) = clip.effects.iter().position(|e| {
        matches!(
            e.match_name.to_ascii_lowercase().as_str(),
            "dynamictext" | "qtext" | "richtext" | "kdenlivetitle"
        )
    }) else {
        return;
    };
    let eff = clip.effects.remove(pos);
    let text = param(&eff, "argument")
        .map(str::to_string)
        .or_else(|| param(&eff, "text").map(str::to_string))
        .or_else(|| param(&eff, "html").map(strip_html))
        .unwrap_or_default();
    let mut style = TextStyle::default();
    if let Some(fam) = param(&eff, "family").filter(|s| !s.trim().is_empty()) {
        style.font_family = Some(fam.trim().to_string());
    }
    if let Some(size) = param(&eff, "size")
        .and_then(parse_f64_locale)
        .filter(|v| *v > 0.0)
    {
        // Shotcut sizes are in profile pixels; normalize to the 1080p reference height.
        style.font_size = Some(size * 1080.0 / f64::from(seq_h.max(1)));
    }
    if let Some(rgb) = param(&eff, "fgcolour").and_then(parse_mlt_rgb) {
        style.color_rgb = Some(rgb);
    }
    style.alignment = match param(&eff, "halign").map(str::trim) {
        Some("left") => TextAlignment::Left,
        Some("right") => TextAlignment::Right,
        _ => TextAlignment::Center,
    };
    if let Some(geom) = param(&eff, "geometry").or_else(|| param(&eff, "rect")) {
        let first = geom.split(';').next().unwrap_or("");
        let first = first.split_once('=').map_or(first, |(_, v)| v);
        let nums: Vec<f64> = first
            .split_whitespace()
            .filter_map(|t| {
                t.strip_suffix('%')
                    .and_then(parse_f64_locale)
                    .map(|p| p / 100.0)
                    .or_else(|| parse_f64_locale(t))
            })
            .collect();
        if nums.len() >= 4 {
            let pct = geom.contains('%');
            let (w, h) = (f64::from(seq_w.max(1)), f64::from(seq_h.max(1)));
            let (x, y, rw, rh) = if pct {
                (nums[0] * w, nums[1] * h, nums[2] * w, nums[3] * h)
            } else {
                (nums[0], nums[1], nums[2], nums[3])
            };
            let valign = param(&eff, "valign").map(str::trim).unwrap_or("middle");
            let cy = match valign {
                "top" => y,
                "bottom" => y + rh,
                _ => y + rh / 2.0,
            };
            let cx = match style.alignment {
                TextAlignment::Left => x,
                TextAlignment::Right => x + rw,
                TextAlignment::Center => x + rw / 2.0,
            };
            style.position_x = Some((cx / w).clamp(0.0, 1.0));
            style.position_y = Some((cy / h).clamp(0.0, 1.0));
        }
    }
    if let Some(bg) = param(&eff, "bgcolour").and_then(parse_mlt_rgba)
        && bg[3] > 0
    {
        style.background_enabled = true;
        style.background_rgb = Some([bg[0], bg[1], bg[2]]);
    }
    if clip.name.is_empty()
        || clip.name == "Color Clip"
        || clip.name.eq_ignore_ascii_case("transparent")
    {
        clip.name = text
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .unwrap_or("Text")
            .to_string();
    }
    clip.source_kind = ClipSourceKind::Title;
    clip.solid_color = None;
    clip.title_data = Some(TitleData {
        text,
        kind: TitleKind::default(),
        style,
    });
}

fn strip_html(html: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    let mut tag = String::new();
    for ch in html.chars() {
        match ch {
            '<' => {
                in_tag = true;
                tag.clear();
            }
            '>' if in_tag => {
                in_tag = false;
                let t = tag.trim().to_ascii_lowercase();
                if (t.starts_with("br") || t == "/p" || t == "/div")
                    && !out.ends_with('\n')
                    && !out.is_empty()
                {
                    out.push('\n');
                }
            }
            _ if in_tag => tag.push(ch),
            _ => out.push(ch),
        }
    }
    let decoded = out
        .replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&");
    // Drop a leading Qt `<style>` payload if present and trim trailing blank lines.
    decoded
        .lines()
        .map(str::trim_end)
        .filter(|l| !l.trim_start().starts_with("p, li {"))
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

/// Parse MLT colors (`#RRGGBB`, `#AARRGGBB`, `0xRRGGBBAA`) to `[R, G, B, A]`.
pub(crate) fn parse_mlt_rgba(raw: &str) -> Option<[u8; 4]> {
    let s = raw.trim();
    let hex = |h: &str| u8::from_str_radix(h, 16).ok();
    if let Some(h) = s.strip_prefix('#') {
        if !h.is_ascii() {
            return None;
        }
        return match h.len() {
            6 => Some([hex(&h[0..2])?, hex(&h[2..4])?, hex(&h[4..6])?, 255]),
            8 => Some([
                hex(&h[2..4])?,
                hex(&h[4..6])?,
                hex(&h[6..8])?,
                hex(&h[0..2])?,
            ]),
            _ => None,
        };
    }
    if let Some(h) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        if !h.is_ascii() || h.len() != 8 {
            return None;
        }
        return Some([
            hex(&h[0..2])?,
            hex(&h[2..4])?,
            hex(&h[4..6])?,
            hex(&h[6..8])?,
        ]);
    }
    None
}

fn parse_mlt_rgb(raw: &str) -> Option<[u8; 3]> {
    parse_mlt_rgba(raw).map(|c| [c[0], c[1], c[2]])
}

/// Parse `<properties name="shotcut:markers">` on the main tractor.
fn parse_shotcut_markers(tractor: Node<'_, '_>, fps: nle_core::Rational) -> Vec<Marker> {
    let mut out = Vec::new();
    let Some(list) = tractor.children().find(|n| {
        n.is_element()
            && n.has_tag_name("properties")
            && n.attribute("name") == Some("shotcut:markers")
    }) else {
        return out;
    };
    for m in list
        .children()
        .filter(|n| n.is_element() && n.has_tag_name("properties"))
    {
        let props = collect_props(m);
        let Some(start) = props
            .get("start")
            .and_then(|s| parse_mlt_time_to_frames(s, fps))
        else {
            continue;
        };
        let end = props
            .get("end")
            .and_then(|s| parse_mlt_time_to_frames(s, fps))
            .unwrap_or(start)
            .max(start);
        let color = props
            .get("color")
            .and_then(|c| parse_mlt_rgb(c))
            .map(|[r, g, b]| hex_to_marker_color_name(&format!("#{r:02x}{g:02x}{b:02x}")))
            .unwrap_or_else(|| "Green".to_string());
        out.push(Marker {
            frame: start.max(0),
            duration_frames: if end > start { end - start } else { 1 },
            name: props.get("text").cloned().unwrap_or_default(),
            comment: String::new(),
            color,
            scope: MarkerScope::Sequence,
            ..Default::default()
        });
    }
    out.sort_by_key(|m| m.frame);
    out
}

/// Replace the Kdenlive-flavoured ids produced by the shared MLT helpers with Shotcut ones.
fn rename_ids(project: &mut Project) {
    let fix = |s: &mut String| {
        if let Some(rest) = s.strip_prefix("kdenlive-asset-") {
            *s = format!("shotcut-asset-{rest}");
        } else if let Some(rest) = s.strip_prefix("kdenlive-clip-") {
            *s = format!("shotcut-clip-{rest}");
        }
    };
    for a in &mut project.media_assets {
        fix(&mut a.id);
    }
    for seq in &mut project.sequences {
        for t in seq
            .video_tracks
            .iter_mut()
            .chain(seq.audio_tracks.iter_mut())
        {
            for c in &mut t.clips {
                fix(&mut c.id);
                fix(&mut c.media_id);
                if let Some(g) = c.link_group_id.as_mut()
                    && let Some(rest) = g.strip_prefix("shotcut_link_kdenlive-clip-")
                {
                    *g = format!("shotcut_link_{rest}");
                }
            }
        }
    }
}

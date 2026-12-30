//! Shotcut (`.mlt`) project writer.
//!
//! Emits the MLT XML layout Shotcut itself saves: a `main_bin` playlist, a `black` background
//! producer/playlist, one producer (or `<chain>`) per timeline clip carrying that clip's filters,
//! one `<playlist>` per track (`shotcut:video` / `shotcut:audio`, `shotcut:name`), transitions as
//! nested `<tractor>`s (`shotcut:transition`) overlapping the adjacent clips, and the main
//! multitrack `<tractor>` (`shotcut=1`) with per-track `mix` / blend transitions and
//! `shotcut:markers`.
//!
//! Shotcut video tracks play clip audio, so a video clip and its linked audio clip (same media,
//! same timing) are merged back into a single entry; any remaining audio goes to audio tracks.

use crate::fcpxml::time::xml_escape;
use nle_core::{
    Clip, ClipSourceKind, ConversionMessage, ConversionOptions, ConversionReport, MediaAsset,
    MediaKind, NleError, NleFormat, NleResult, PointKeyframe, Project, ProjectWriter, Rational,
    ScalarKeyframe, Sequence, SequenceKind, Severity, TextAlignment, Track, TrackKind,
    apply_relink_rules, flatten_nested_and_multicam_clips,
};
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;
use std::path::Path;

/// Shotcut version written to the document `title` (controls Shotcut's upgrade prompts).
pub const SHOTCUT_VERSION: &str = "24.11.17";
/// MLT framework version bundled with [`SHOTCUT_VERSION`].
pub const SHOTCUT_MLT_VERSION: &str = "7.28.0";

pub struct ShotcutWriter;

impl ProjectWriter for ShotcutWriter {
    fn format(&self) -> NleFormat {
        NleFormat::Shotcut
    }

    fn write_file(
        &self,
        project: &Project,
        output_path: &Path,
        options: &ConversionOptions,
    ) -> NleResult<ConversionReport> {
        write_shotcut_file(project, output_path, options)
    }
}

/// Write a canonical [`Project`] IR to a Shotcut `.mlt` project file.
pub fn write_shotcut_file(
    project: &Project,
    output_path: &Path,
    options: &ConversionOptions,
) -> NleResult<ConversionReport> {
    let (xml, report) = encode_shotcut_project(project, output_path, options)?;
    if let Some(parent) = output_path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    nle_core::atomic_write_bytes(output_path, xml.as_bytes())?;
    Ok(report)
}

/// Encode a canonical [`Project`] IR to a Shotcut `.mlt` XML string + [`ConversionReport`].
pub fn encode_shotcut_str(
    project: &Project,
    options: &ConversionOptions,
) -> NleResult<(String, ConversionReport)> {
    encode_shotcut_project(project, Path::new("project.mlt"), options)
}

// ─────────────────────────────────────────────────────────────────────────────
// Small helpers
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Default)]
struct Ids {
    chain: usize,
    producer: usize,
    playlist: usize,
    tractor: usize,
    filter: usize,
    transition: usize,
}

impl Ids {
    fn chain(&mut self) -> String {
        let id = format!("chain{}", self.chain);
        self.chain += 1;
        id
    }
    fn producer(&mut self) -> String {
        let id = format!("producer{}", self.producer);
        self.producer += 1;
        id
    }
    fn playlist(&mut self) -> String {
        let id = format!("playlist{}", self.playlist);
        self.playlist += 1;
        id
    }
    fn tractor(&mut self) -> String {
        let id = format!("tractor{}", self.tractor);
        self.tractor += 1;
        id
    }
    fn filter(&mut self) -> String {
        let id = format!("filter{}", self.filter);
        self.filter += 1;
        id
    }
    fn transition(&mut self) -> String {
        let id = format!("transition{}", self.transition);
        self.transition += 1;
        id
    }
}

fn prop(out: &mut String, indent: usize, name: &str, value: &str) {
    let _ = writeln!(
        out,
        "{:indent$}<property name=\"{}\">{}</property>",
        "",
        xml_escape(name),
        xml_escape(value),
        indent = indent
    );
}

fn fmt_num(v: f64) -> String {
    if !v.is_finite() {
        return "0".into();
    }
    let s = format!("{v:.6}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() || s == "-0" {
        "0".into()
    } else {
        s.to_string()
    }
}

fn warn(
    messages: &mut Vec<ConversionMessage>,
    code: &str,
    seq: &str,
    clip: Option<&str>,
    msg: String,
) {
    messages.push(ConversionMessage {
        severity: Severity::Warning,
        code: code.into(),
        sequence: Some(seq.to_string()),
        clip: clip.map(str::to_string),
        message: msg,
    });
}

fn convert_frames(frames: i64, from: Rational, to: Rational) -> i64 {
    let f = from.as_f64();
    let t = to.as_f64();
    if f <= 0.0 || t <= 0.0 {
        return frames;
    }
    ((frames as f64) * t / f).round() as i64
}

/// Linear interpolation of scalar keyframes at `t` seconds (clamped at the ends).
fn interp_scalar(kfs: &[ScalarKeyframe], t: f64, default: f64) -> f64 {
    let Some(first) = kfs.first() else {
        return default;
    };
    if t <= first.time_sec {
        return first.value;
    }
    for w in kfs.windows(2) {
        if t <= w[1].time_sec {
            let span = w[1].time_sec - w[0].time_sec;
            if span <= 1e-9 {
                return w[1].value;
            }
            let k = (t - w[0].time_sec) / span;
            return w[0].value + (w[1].value - w[0].value) * k;
        }
    }
    kfs.last().map_or(default, |k| k.value)
}

fn interp_point(kfs: &[PointKeyframe], t: f64, default: (f64, f64)) -> (f64, f64) {
    let Some(first) = kfs.first() else {
        return default;
    };
    if t <= first.time_sec {
        return (first.x, first.y);
    }
    for w in kfs.windows(2) {
        if t <= w[1].time_sec {
            let span = w[1].time_sec - w[0].time_sec;
            if span <= 1e-9 {
                return (w[1].x, w[1].y);
            }
            let k = (t - w[0].time_sec) / span;
            return (
                w[0].x + (w[1].x - w[0].x) * k,
                w[0].y + (w[1].y - w[0].y) * k,
            );
        }
    }
    kfs.last().map_or(default, |k| (k.x, k.y))
}

fn marker_color_hex(name: &str) -> &'static str {
    match name.trim().to_ascii_lowercase().as_str() {
        "purple" | "violet" | "lavender" => "#9b59b6",
        "blue" | "sky" | "iris" => "#3daee9",
        "cyan" | "teal" | "mint" | "caribbean" => "#1abc9c",
        "green" | "forest" => "#1cdc9a",
        "yellow" | "lemon" | "sand" | "cream" => "#c9ce3b",
        "orange" | "mango" | "cocoa" | "tan" => "#f39c1f",
        "red" => "#da4453",
        "pink" | "rose" | "magenta" | "fuchsia" => "#f477b4",
        "white" => "#ffffff",
        "black" => "#000000",
        _ => "#008000",
    }
}

fn reduced_ratio(a: u64, b: u64) -> (u64, u64) {
    fn gcd(mut a: u64, mut b: u64) -> u64 {
        while b != 0 {
            let t = a % b;
            a = b;
            b = t;
        }
        a.max(1)
    }
    let g = gcd(a, b);
    (a / g, b / g)
}

fn par_to_ratio(par: f64) -> (u64, u64) {
    if !par.is_finite() || (par - 1.0).abs() < 1e-4 {
        return (1, 1);
    }
    for (n, d) in [
        (10u64, 11u64),
        (40, 33),
        (12, 11),
        (16, 11),
        (59, 54),
        (4, 3),
        (3, 2),
        (2, 1),
        (8, 9),
        (32, 27),
    ] {
        if (par - n as f64 / d as f64).abs() < 1e-3 {
            return (n, d);
        }
    }
    reduced_ratio((par * 10_000.0).round().max(1.0) as u64, 10_000)
}

// ─────────────────────────────────────────────────────────────────────────────
// Planning
// ─────────────────────────────────────────────────────────────────────────────

/// One clip placed on a Shotcut playlist after transition trimming.
struct Planned<'a> {
    clip: &'a Clip,
    /// Linked audio clip merged into this video-track entry.
    audio: Option<&'a Clip>,
    /// Original timeline span (used for filter/keyframe origins).
    orig_start: i64,
    orig_end: i64,
    /// Current playlist entry span after transition trimming.
    start: i64,
    end: i64,
    /// Producer frame at `orig_start`.
    base_in: i64,
    /// Producer frames used by transitions, extending the needed producer range.
    span_lo: i64,
    span_hi: i64,
    /// Producer length in profile frames (`None` = unbounded generator / unknown).
    length: Option<i64>,
    fade_in: i64,
    fade_out: i64,
    audio_fade_in: i64,
    audio_fade_out: i64,
    kind: ProducerKind,
    producer_id: String,
}

#[derive(Clone, Copy, PartialEq)]
enum ProducerKind {
    Media,
    Image,
    Warp { speed: f64 },
    Freeze { frame: i64 },
    Color,
    Title,
}

struct PlannedTransition {
    a: usize,
    b: usize,
    t0: i64,
    t1: i64,
    luma_resource: Option<String>,
    shotcut_name: String,
}

impl Planned<'_> {
    /// Producer frame at timeline frame `t`.
    fn in_at(&self, t: i64) -> i64 {
        self.base_in + (t - self.orig_start)
    }
}

struct TrackPlan<'a> {
    kind: TrackKind,
    track: &'a Track,
    clips: Vec<Planned<'a>>,
    transitions: Vec<PlannedTransition>,
    /// True if any entry on this video track carries merged audio.
    has_audio: bool,
}

struct Ctx<'a> {
    seq: &'a Sequence,
    seq_fps: Rational,
    assets_by_id: HashMap<&'a str, &'a MediaAsset>,
    assets_by_path: HashMap<&'a str, &'a MediaAsset>,
}

impl<'a> Ctx<'a> {
    fn asset_for(&self, clip: &Clip) -> Option<&'a MediaAsset> {
        self.assets_by_id
            .get(clip.media_id.as_str())
            .or_else(|| self.assets_by_path.get(clip.media_path.as_str()))
            .copied()
    }

    fn media_path(&self, clip: &Clip) -> String {
        if !clip.media_path.is_empty() {
            return clip.media_path.clone();
        }
        self.asset_for(clip)
            .map(|a| a.path.clone())
            .unwrap_or_default()
    }

    /// Source media length converted to profile frames, when known.
    fn source_len_seq(&self, clip: &Clip) -> Option<i64> {
        let a = self.asset_for(clip)?;
        if a.duration_frames <= 0 {
            return None;
        }
        let fps = if a.frame_rate.num > 0 && a.frame_rate.den > 0 {
            a.frame_rate
        } else {
            clip.source_fps
        };
        Some(convert_frames(a.duration_frames, fps, self.seq_fps))
    }
}

fn is_image(ctx: &Ctx<'_>, clip: &Clip) -> bool {
    if clip.media_kind == MediaKind::Image {
        return true;
    }
    if ctx
        .asset_for(clip)
        .is_some_and(|a| a.media_kind == MediaKind::Image)
    {
        return true;
    }
    let p = ctx.media_path(clip).to_ascii_lowercase();
    [
        ".png", ".jpg", ".jpeg", ".tif", ".tiff", ".bmp", ".webp", ".gif", ".svg", ".exr", ".dpx",
        ".tga", ".psd",
    ]
    .iter()
    .any(|ext| p.ends_with(ext))
}

fn plan_clip<'a>(ctx: &Ctx<'_>, clip: &'a Clip, audio: Option<&'a Clip>) -> Planned<'a> {
    let src_fps = if clip.source_fps.num > 0 && clip.source_fps.den > 0 {
        clip.source_fps
    } else {
        ctx.seq_fps
    };
    let src_in_seq = convert_frames(clip.source_in_frame, src_fps, ctx.seq_fps).max(0);
    let src_out_seq = convert_frames(clip.source_out_frame, src_fps, ctx.seq_fps).max(0);
    let dur = clip.end_frame - clip.start_frame;
    let speed = if clip.speed_percent.is_finite() {
        clip.speed_percent.abs() / 100.0
    } else {
        1.0
    };

    let (kind, base_in, length) = match clip.source_kind {
        ClipSourceKind::Title => (ProducerKind::Title, 0, None),
        ClipSourceKind::SolidColor | ClipSourceKind::AdjustmentLayer => {
            (ProducerKind::Color, 0, None)
        }
        _ if is_image(ctx, clip) => (ProducerKind::Image, src_in_seq, None),
        _ => {
            let src_len = ctx.source_len_seq(clip);
            if speed < 1e-3 {
                (
                    ProducerKind::Freeze { frame: src_in_seq },
                    src_in_seq,
                    src_len,
                )
            } else if (speed - 1.0).abs() > 1e-4 || clip.reversed {
                let signed = if clip.reversed { -speed } else { speed };
                let total = src_len.unwrap_or(src_out_seq.max(src_in_seq + 1)).max(1);
                let warped_len = ((total as f64) / speed).round().max(1.0) as i64;
                let base = if clip.reversed {
                    (((total - src_out_seq).max(0) as f64) / speed).round() as i64
                } else {
                    ((src_in_seq as f64) / speed).round() as i64
                };
                (
                    ProducerKind::Warp { speed: signed },
                    base.max(0),
                    Some(warped_len),
                )
            } else {
                (ProducerKind::Media, src_in_seq, src_len)
            }
        }
    };

    Planned {
        clip,
        audio,
        orig_start: clip.start_frame,
        orig_end: clip.end_frame,
        start: clip.start_frame,
        end: clip.end_frame,
        base_in,
        span_lo: base_in,
        span_hi: base_in + dur - 1,
        length,
        fade_in: clip.fade_in_frames.clamp(0, dur),
        fade_out: clip.fade_out_frames.clamp(0, dur),
        audio_fade_in: audio
            .map_or(clip.fade_in_frames, |a| a.fade_in_frames)
            .clamp(0, dur),
        audio_fade_out: audio
            .map_or(clip.fade_out_frames, |a| a.fade_out_frames)
            .clamp(0, dur),
        kind,
        producer_id: String::new(),
    }
}

fn plan_track<'a>(
    ctx: &Ctx<'_>,
    track: &'a Track,
    kind: TrackKind,
    merged_audio: &HashMap<*const Clip, &'a Clip>,
    skip_audio: &HashSet<*const Clip>,
    messages: &mut Vec<ConversionMessage>,
) -> TrackPlan<'a> {
    let seq_name = ctx.seq.name.as_str();
    let mut sorted: Vec<&'a Clip> = track
        .clips
        .iter()
        .filter(|c| !skip_audio.contains(&(*c as *const Clip)))
        .collect();
    sorted.sort_by_key(|c| (c.start_frame, c.end_frame));

    let mut clips: Vec<Planned<'a>> = Vec::new();
    let mut last_end = i64::MIN;
    for clip in sorted {
        if clip.end_frame <= clip.start_frame {
            continue;
        }
        if clip.source_kind.is_nested_container() {
            warn(
                messages,
                "SHOTCUT_NESTED_SKIPPED",
                seq_name,
                Some(&clip.name),
                format!(
                    "Nested/compound clip '{}' could not be flattened and was skipped.",
                    clip.name
                ),
            );
            continue;
        }
        if !clip.enabled {
            warn(
                messages,
                "SHOTCUT_DISABLED_CLIP_SKIPPED",
                seq_name,
                Some(&clip.name),
                format!(
                    "Disabled clip '{}' was left out (Shotcut has no per-clip disable).",
                    clip.name
                ),
            );
            continue;
        }
        if clip.start_frame < last_end {
            warn(
                messages,
                "SHOTCUT_OVERLAP_SKIPPED",
                seq_name,
                Some(&clip.name),
                format!(
                    "Clip '{}' overlaps the previous clip on track '{}' and was skipped.",
                    clip.name, track.name
                ),
            );
            continue;
        }
        if clip.source_kind == ClipSourceKind::Media && ctx.media_path(clip).is_empty() {
            warn(
                messages,
                "SHOTCUT_OFFLINE_SKIPPED",
                seq_name,
                Some(&clip.name),
                format!("Clip '{}' has no media path and was skipped.", clip.name),
            );
            continue;
        }
        if clip.source_kind == ClipSourceKind::AdjustmentLayer {
            warn(
                messages,
                "SHOTCUT_ADJUSTMENT_LAYER",
                seq_name,
                Some(&clip.name),
                format!(
                    "Adjustment layer '{}' was written as a transparent color clip; its effects apply to that clip only.",
                    clip.name
                ),
            );
        }
        if !clip.speed_keyframes.is_empty() {
            warn(
                messages,
                "SHOTCUT_SPEED_RAMP_FLATTENED",
                seq_name,
                Some(&clip.name),
                format!(
                    "Speed ramp on '{}' was written as a constant {:.1}% speed.",
                    clip.name, clip.speed_percent
                ),
            );
        }
        last_end = clip.end_frame;
        let audio = merged_audio.get(&(clip as *const Clip)).copied();
        clips.push(plan_clip(ctx, clip, audio));
    }

    // ── Transitions ────────────────────────────────────────────────────────
    let mut transitions: Vec<PlannedTransition> = Vec::new();
    let mut pair_used: HashSet<usize> = HashSet::new();
    let mut sorted_tr: Vec<&nle_core::Transition> = track.transitions.iter().collect();
    sorted_tr.sort_by_key(|t| t.start_frame);
    for t in sorted_tr {
        if t.end_frame <= t.start_frame {
            continue;
        }
        let pair = (0..clips.len().saturating_sub(1)).find(|&i| {
            let cut = clips[i].orig_end;
            clips[i + 1].orig_start == cut && t.start_frame <= cut && t.end_frame >= cut
        });
        if let Some(i) = pair
            && pair_used.insert(i)
        {
            let cut = clips[i].orig_end;
            let mut t0 = t.start_frame.max(clips[i].start + 1);
            let mut t1 = t.end_frame.min(clips[i + 1].end - 1);
            // Incoming clip needs head handle frames before its in point.
            let b_head = clips[i + 1].base_in;
            if cut - t0 > b_head {
                t0 = cut - b_head;
            }
            // Outgoing clip needs tail handle frames after its out point.
            if let Some(len) = clips[i].length {
                let max_t1 = clips[i].orig_start + (len - 1 - clips[i].base_in) + 1;
                if t1 > max_t1 {
                    t1 = max_t1;
                }
            }
            if t1 - t0 < 2 || t0 > cut || t1 < cut {
                warn(
                    messages,
                    "SHOTCUT_TRANSITION_NO_HANDLES",
                    seq_name,
                    Some(&clips[i].clip.name),
                    format!(
                        "Transition '{}' between '{}' and '{}' was dropped: not enough handle media.",
                        t.name,
                        clips[i].clip.name,
                        clips[i + 1].clip.name
                    ),
                );
                continue;
            }
            clips[i].end = t0;
            clips[i + 1].start = t1;
            let a_lo = clips[i].in_at(t0);
            let a_hi = clips[i].in_at(t1 - 1);
            clips[i].span_hi = clips[i].span_hi.max(a_hi);
            clips[i].span_lo = clips[i].span_lo.min(a_lo);
            let b_lo = clips[i + 1].in_at(t0);
            clips[i + 1].span_lo = clips[i + 1].span_lo.min(b_lo);
            let effect = t.effect_id.to_ascii_lowercase();
            let luma_resource = effect
                .strip_prefix("kdenlive.wipe:")
                .map(str::to_string)
                .or_else(|| t.parameters.get("luma_resource").cloned())
                .filter(|s| !s.is_empty());
            let shotcut_name = t
                .parameters
                .get("shotcut_transition")
                .cloned()
                .unwrap_or_else(|| "lumaMix".to_string());
            transitions.push(PlannedTransition {
                a: i,
                b: i + 1,
                t0,
                t1,
                luma_resource,
                shotcut_name,
            });
            continue;
        }
        // Edge transition (from/to nothing): approximate with a fade on the touched clip.
        if let Some(c) = clips
            .iter_mut()
            .find(|c| t.start_frame <= c.orig_start && t.end_frame > c.orig_start)
        {
            let n = (t.end_frame - c.orig_start).clamp(0, c.orig_end - c.orig_start);
            if kind == TrackKind::Video {
                c.fade_in = c.fade_in.max(n);
            }
            c.audio_fade_in = c.audio_fade_in.max(n);
        } else if let Some(c) = clips
            .iter_mut()
            .find(|c| t.start_frame < c.orig_end && t.end_frame >= c.orig_end)
        {
            let n = (c.orig_end - t.start_frame).clamp(0, c.orig_end - c.orig_start);
            if kind == TrackKind::Video {
                c.fade_out = c.fade_out.max(n);
            }
            c.audio_fade_out = c.audio_fade_out.max(n);
        }
    }

    let has_audio = clips.iter().any(|c| c.audio.is_some());
    TrackPlan {
        kind,
        track,
        clips,
        transitions,
        has_audio,
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Emission
// ─────────────────────────────────────────────────────────────────────────────

struct Emitter<'a> {
    out: String,
    ids: Ids,
    ctx: &'a Ctx<'a>,
    source_format: NleFormat,
    skipped_effects: BTreeMap<String, usize>,
    grades_skipped: usize,
}

impl Emitter<'_> {
    #[allow(clippy::too_many_arguments)]
    fn emit_fade(
        &mut self,
        anim_key: &str,
        shotcut_filter: &str,
        service: &str,
        prop_name: &str,
        from: &str,
        to: &str,
        in_f: i64,
        n: i64,
        extra: &[(&str, &str)],
    ) {
        let fid = self.ids.filter();
        let out_f = in_f + n - 1;
        let _ = writeln!(
            self.out,
            "    <filter id=\"{fid}\" in=\"{in_f}\" out=\"{out_f}\">"
        );
        if service == "brightness" {
            prop(&mut self.out, 6, "start", "1");
        }
        prop(
            &mut self.out,
            6,
            prop_name,
            &format!("0={from};{}={to}", (n - 1).max(0)),
        );
        for (k, v) in extra {
            prop(&mut self.out, 6, k, v);
        }
        prop(&mut self.out, 6, "mlt_service", service);
        prop(&mut self.out, 6, "shotcut:filter", shotcut_filter);
        prop(&mut self.out, 6, anim_key, &n.to_string());
        self.out.push_str("    </filter>\n");
    }

    /// Emit the video-side filters for a planned clip.
    fn emit_video_filters(&mut self, p: &Planned<'_>, track_pos: usize) {
        let clip = p.clip;
        let ctx = self.ctx;
        let fps = ctx.seq_fps.as_f64().max(1.0);
        let (w, h) = (
            f64::from(ctx.seq.width.max(1)),
            f64::from(ctx.seq.height.max(1)),
        );
        let span = format!("in=\"{}\" out=\"{}\"", p.span_lo, p.span_hi);
        // Keyframe origin: producer frame at the original clip start, relative to `span_lo`.
        let origin = p.base_in - p.span_lo;
        let kf_frame = |t: f64| -> i64 { origin + (t * fps).round() as i64 };

        if let ProducerKind::Freeze { frame } = p.kind {
            let fid = self.ids.filter();
            let _ = writeln!(self.out, "    <filter id=\"{fid}\" {span}>");
            prop(&mut self.out, 6, "frame", &frame.to_string());
            prop(&mut self.out, 6, "freeze_before", "0");
            prop(&mut self.out, 6, "freeze_after", "0");
            prop(&mut self.out, 6, "mlt_service", "freeze");
            self.out.push_str("    </filter>\n");
        }

        // Title text.
        if p.kind == ProducerKind::Title
            && let Some(td) = &clip.title_data
        {
            let st = &td.style;
            let fid = self.ids.filter();
            let _ = writeln!(self.out, "    <filter id=\"{fid}\" {span}>");
            prop(&mut self.out, 6, "argument", &td.text);
            prop(
                &mut self.out,
                6,
                "geometry",
                &format!("0 0 {} {} 1", ctx.seq.width, ctx.seq.height),
            );
            prop(
                &mut self.out,
                6,
                "family",
                st.font_family.as_deref().unwrap_or("Sans"),
            );
            let size_px = st.font_size.unwrap_or(96.0) * h / 1080.0;
            prop(&mut self.out, 6, "size", &fmt_num(size_px.round().max(1.0)));
            prop(&mut self.out, 6, "weight", "400");
            prop(&mut self.out, 6, "style", "normal");
            let [r, g, b] = st.color_rgb.unwrap_or([255, 255, 255]);
            prop(
                &mut self.out,
                6,
                "fgcolour",
                &format!("#ff{r:02x}{g:02x}{b:02x}"),
            );
            let bg = if st.background_enabled {
                let [r, g, b] = st.background_rgb.unwrap_or([0, 0, 0]);
                format!("#ff{r:02x}{g:02x}{b:02x}")
            } else {
                "#00000000".to_string()
            };
            prop(&mut self.out, 6, "bgcolour", &bg);
            prop(&mut self.out, 6, "olcolour", "#aa000000");
            prop(
                &mut self.out,
                6,
                "outline",
                if st.shadow_enabled { "2" } else { "0" },
            );
            prop(&mut self.out, 6, "pad", "0");
            let halign = match st.alignment {
                TextAlignment::Left => "left",
                TextAlignment::Right => "right",
                TextAlignment::Center => "center",
            };
            prop(&mut self.out, 6, "halign", halign);
            let valign = match st.position_y {
                Some(y) if y < 0.34 => "top",
                Some(y) if y > 0.66 => "bottom",
                _ => "middle",
            };
            prop(&mut self.out, 6, "valign", valign);
            prop(&mut self.out, 6, "mlt_service", "dynamictext");
            prop(&mut self.out, 6, "shotcut:filter", "dynamicText");
            prop(&mut self.out, 6, "shotcut:usePointSize", "0");
            self.out.push_str("    </filter>\n");
        }

        let m = &clip.motion;
        // Crop (source pixels).
        if m.crop_left > 1e-6 || m.crop_right > 1e-6 || m.crop_top > 1e-6 || m.crop_bottom > 1e-6 {
            let sw = f64::from(clip.source_width.max(1));
            let sh = f64::from(clip.source_height.max(1));
            let fid = self.ids.filter();
            let _ = writeln!(self.out, "    <filter id=\"{fid}\" {span}>");
            prop(
                &mut self.out,
                6,
                "left",
                &fmt_num((m.crop_left / 100.0 * sw).round()),
            );
            prop(
                &mut self.out,
                6,
                "right",
                &fmt_num((m.crop_right / 100.0 * sw).round()),
            );
            prop(
                &mut self.out,
                6,
                "top",
                &fmt_num((m.crop_top / 100.0 * sh).round()),
            );
            prop(
                &mut self.out,
                6,
                "bottom",
                &fmt_num((m.crop_bottom / 100.0 * sh).round()),
            );
            prop(&mut self.out, 6, "center", "0");
            prop(&mut self.out, 6, "mlt_service", "crop");
            self.out.push_str("    </filter>\n");
        }
        if m.flip_h {
            let fid = self.ids.filter();
            let _ = writeln!(self.out, "    <filter id=\"{fid}\" {span}>");
            prop(&mut self.out, 6, "mlt_service", "avfilter.hflip");
            self.out.push_str("    </filter>\n");
        }
        if m.flip_v {
            let fid = self.ids.filter();
            let _ = writeln!(self.out, "    <filter id=\"{fid}\" {span}>");
            prop(&mut self.out, 6, "mlt_service", "avfilter.vflip");
            self.out.push_str("    </filter>\n");
        }

        // Size, Position & Rotate (`affine`).
        let has_transform = (m.scale - 100.0).abs() > 1e-6
            || m.scale_y.is_some()
            || m.position_x.abs() > 1e-6
            || m.position_y.abs() > 1e-6
            || m.rotation.abs() > 1e-6
            || !m.position_keyframes.is_empty()
            || !m.scale_keyframes.is_empty()
            || !m.scale_y_keyframes.is_empty()
            || !m.rotation_keyframes.is_empty();
        if has_transform {
            let rect_at = |t: f64| -> String {
                let (px, py) = interp_point(&m.position_keyframes, t, (m.position_x, m.position_y));
                let sx = interp_scalar(&m.scale_keyframes, t, m.scale);
                let sy = if m.scale_y_keyframes.is_empty() {
                    m.scale_y.unwrap_or(sx)
                } else {
                    interp_scalar(&m.scale_y_keyframes, t, m.scale_y.unwrap_or(sx))
                };
                let rw = sx / 100.0 * w;
                let rh = sy / 100.0 * h;
                let cx = (px + 0.5) * w;
                let cy = (0.5 - py) * h;
                format!(
                    "{} {} {} {} 1",
                    fmt_num(cx - rw / 2.0),
                    fmt_num(cy - rh / 2.0),
                    fmt_num(rw),
                    fmt_num(rh)
                )
            };
            let mut times: Vec<f64> = m
                .position_keyframes
                .iter()
                .map(|k| k.time_sec)
                .chain(m.scale_keyframes.iter().map(|k| k.time_sec))
                .chain(m.scale_y_keyframes.iter().map(|k| k.time_sec))
                .collect();
            times.sort_by(f64::total_cmp);
            times.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
            let rect = if times.len() > 1 {
                times
                    .iter()
                    .map(|&t| format!("{}={}", kf_frame(t), rect_at(t)))
                    .collect::<Vec<_>>()
                    .join(";")
            } else {
                rect_at(times.first().copied().unwrap_or(0.0))
            };
            let rotation = if m.rotation_keyframes.len() > 1 {
                m.rotation_keyframes
                    .iter()
                    .map(|k| format!("{}={}", kf_frame(k.time_sec), fmt_num(k.value)))
                    .collect::<Vec<_>>()
                    .join(";")
            } else {
                fmt_num(m.rotation_keyframes.first().map_or(m.rotation, |k| k.value))
            };
            let distort = m.scale_y.is_some() || !m.scale_y_keyframes.is_empty();
            let fid = self.ids.filter();
            let _ = writeln!(self.out, "    <filter id=\"{fid}\" {span}>");
            prop(&mut self.out, 6, "background", "color:0");
            prop(&mut self.out, 6, "mlt_service", "affine");
            prop(&mut self.out, 6, "shotcut:filter", "affineSizePosition");
            prop(&mut self.out, 6, "transition.fill", "1");
            prop(
                &mut self.out,
                6,
                "transition.distort",
                if distort { "1" } else { "0" },
            );
            prop(&mut self.out, 6, "transition.rect", &rect);
            prop(&mut self.out, 6, "transition.valign", "middle");
            prop(&mut self.out, 6, "transition.halign", "center");
            prop(&mut self.out, 6, "transition.threads", "0");
            prop(&mut self.out, 6, "transition.fix_rotate_x", &rotation);
            self.out.push_str("    </filter>\n");
        }

        // Opacity.
        if (clip.opacity - 100.0).abs() > 1e-6 || clip.opacity_keyframes.len() > 1 {
            let alpha = if clip.opacity_keyframes.len() > 1 {
                clip.opacity_keyframes
                    .iter()
                    .map(|k| {
                        format!(
                            "{}={}",
                            kf_frame(k.time_sec),
                            fmt_num((k.value / 100.0).clamp(0.0, 1.0))
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(";")
            } else {
                fmt_num((clip.opacity / 100.0).clamp(0.0, 1.0))
            };
            let fid = self.ids.filter();
            let _ = writeln!(self.out, "    <filter id=\"{fid}\" {span}>");
            prop(&mut self.out, 6, "level", "1");
            prop(&mut self.out, 6, "alpha", &alpha);
            prop(&mut self.out, 6, "mlt_service", "brightness");
            prop(&mut self.out, 6, "shotcut:filter", "brightnessOpacity");
            self.out.push_str("    </filter>\n");
        }

        // Fades (brightness to black on V1, alpha on upper tracks).
        let fade_prop = if track_pos == 0 { "level" } else { "alpha" };
        let extra: &[(&str, &str)] = if track_pos == 0 {
            &[]
        } else {
            &[("level", "1")]
        };
        if p.fade_in > 0 {
            self.emit_fade(
                "shotcut:animIn",
                "fadeInBrightness",
                "brightness",
                fade_prop,
                "0",
                "1",
                p.base_in,
                p.fade_in,
                extra,
            );
        }
        if p.fade_out > 0 {
            let dur = p.orig_end - p.orig_start;
            self.emit_fade(
                "shotcut:animOut",
                "fadeOutBrightness",
                "brightness",
                fade_prop,
                "1",
                "0",
                p.base_in + dur - p.fade_out,
                p.fade_out,
                extra,
            );
        }

        if !clip.lumetri_effects.is_empty() {
            self.grades_skipped += clip.lumetri_effects.len();
        }
        self.emit_generic_effects(clip, TrackKind::Video, &span);
    }

    /// Emit the audio-side filters (gain, pan, fades) for a clip.
    fn emit_audio_filters(&mut self, p: &Planned<'_>, aclip: &Clip) {
        let fps = self.ctx.seq_fps.as_f64().max(1.0);
        let span = format!("in=\"{}\" out=\"{}\"", p.span_lo, p.span_hi);
        let origin = p.base_in - p.span_lo;
        if aclip.volume_db.abs() > 1e-6 || aclip.volume_keyframes.len() > 1 {
            let level = if aclip.volume_keyframes.len() > 1 {
                aclip
                    .volume_keyframes
                    .iter()
                    .map(|k| {
                        format!(
                            "{}={}",
                            origin + (k.time_sec * fps).round() as i64,
                            fmt_num(k.value)
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(";")
            } else {
                fmt_num(aclip.volume_db)
            };
            let fid = self.ids.filter();
            let _ = writeln!(self.out, "    <filter id=\"{fid}\" {span}>");
            prop(&mut self.out, 6, "window", "75");
            prop(&mut self.out, 6, "max_gain", "20dB");
            prop(&mut self.out, 6, "level", &level);
            prop(&mut self.out, 6, "mlt_service", "volume");
            self.out.push_str("    </filter>\n");
        }
        if aclip.pan.abs() > 1e-6 {
            let fid = self.ids.filter();
            let _ = writeln!(self.out, "    <filter id=\"{fid}\" {span}>");
            prop(&mut self.out, 6, "channel", "-1");
            prop(
                &mut self.out,
                6,
                "start",
                &fmt_num((aclip.pan / 200.0 + 0.5).clamp(0.0, 1.0)),
            );
            prop(&mut self.out, 6, "mlt_service", "panner");
            self.out.push_str("    </filter>\n");
        }
        let gain: &[(&str, &str)] = &[("window", "75"), ("max_gain", "20dB")];
        if p.audio_fade_in > 0 {
            self.emit_fade(
                "shotcut:animIn",
                "fadeInVolume",
                "volume",
                "level",
                "-60",
                "0",
                p.base_in,
                p.audio_fade_in,
                gain,
            );
        }
        if p.audio_fade_out > 0 {
            let dur = p.orig_end - p.orig_start;
            self.emit_fade(
                "shotcut:animOut",
                "fadeOutVolume",
                "volume",
                "level",
                "0",
                "-60",
                p.base_in + dur - p.audio_fade_out,
                p.audio_fade_out,
                gain,
            );
        }
        self.emit_generic_effects(aclip, TrackKind::Audio, &span);
    }

    /// Pass through MLT-native effects from MLT-based sources; report everything else.
    fn emit_generic_effects(&mut self, clip: &Clip, kind: TrackKind, span: &str) {
        let mlt_source = matches!(self.source_format, NleFormat::Shotcut | NleFormat::Kdenlive);
        for eff in &clip.effects {
            if eff.media_kind != kind {
                continue;
            }
            let name = eff.match_name.trim();
            let looks_mlt = !name.is_empty()
                && name.is_ascii()
                && !name.contains(char::is_whitespace)
                && !name.contains('/');
            if !(mlt_source && looks_mlt) {
                *self
                    .skipped_effects
                    .entry(eff.display_name.clone())
                    .or_default() += 1;
                continue;
            }
            let fid = self.ids.filter();
            let _ = writeln!(self.out, "    <filter id=\"{fid}\" {span}>");
            for p in &eff.parameters {
                if matches!(p.id.as_str(), "mlt_service" | "kdenlive_id" | "disable")
                    || p.id.starts_with("kdenlive:")
                {
                    continue;
                }
                prop(&mut self.out, 6, &p.id, &p.value);
            }
            prop(&mut self.out, 6, "mlt_service", name);
            if !eff.enabled {
                prop(&mut self.out, 6, "disable", "1");
            }
            self.out.push_str("    </filter>\n");
        }
    }

    /// Emit the producer/chain for one planned clip (assigning its id).
    fn emit_producer(&mut self, p: &mut Planned<'_>, track_kind: TrackKind, track_pos: usize) {
        let ctx = self.ctx;
        let clip = p.clip;
        let fps_f = ctx.seq_fps.as_f64().max(1.0);
        let generator_len = (fps_f * 14_400.0).round() as i64; // 4 hours
        let path = ctx.media_path(clip);
        let caption = if clip.name.trim().is_empty() {
            Path::new(&path)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("Clip")
                .to_string()
        } else {
            clip.name.clone()
        };
        let needed = p.span_hi + 1;

        let (tag, id) = match p.kind {
            ProducerKind::Media | ProducerKind::Freeze { .. } => ("chain", self.ids.chain()),
            _ => ("producer", self.ids.producer()),
        };
        p.producer_id = id.clone();
        let length = match p.kind {
            ProducerKind::Image | ProducerKind::Color | ProducerKind::Title => {
                generator_len.max(needed)
            }
            _ => p.length.unwrap_or(needed).max(needed),
        };
        let _ = writeln!(self.out, "  <{tag} id=\"{id}\" out=\"{}\">", length - 1);
        prop(&mut self.out, 4, "length", &length.to_string());
        prop(&mut self.out, 4, "eof", "pause");
        match p.kind {
            ProducerKind::Media | ProducerKind::Freeze { .. } => {
                prop(&mut self.out, 4, "resource", &path);
                prop(&mut self.out, 4, "mlt_service", "avformat-novalidate");
                prop(&mut self.out, 4, "seekable", "1");
                if track_kind == TrackKind::Video && p.audio.is_none() {
                    // Audio for this entry lives on an audio track (or is absent).
                    prop(&mut self.out, 4, "audio_index", "-1");
                }
                prop(&mut self.out, 4, "mute_on_pause", "0");
            }
            ProducerKind::Warp { speed } => {
                let sp = fmt_num(speed);
                prop(&mut self.out, 4, "resource", &format!("{sp}:{path}"));
                prop(&mut self.out, 4, "mlt_service", "timewarp");
                prop(&mut self.out, 4, "shotcut:producer", "avformat-novalidate");
                prop(&mut self.out, 4, "warp_speed", &sp);
                prop(&mut self.out, 4, "warp_resource", &path);
                let pitch = p
                    .audio
                    .unwrap_or(clip)
                    .maintain_audio_pitch
                    .unwrap_or(false);
                prop(
                    &mut self.out,
                    4,
                    "warp_pitch",
                    if pitch { "1" } else { "0" },
                );
                prop(&mut self.out, 4, "seekable", "1");
                if track_kind == TrackKind::Video && p.audio.is_none() {
                    prop(&mut self.out, 4, "audio_index", "-1");
                }
            }
            ProducerKind::Image => {
                prop(&mut self.out, 4, "resource", &path);
                prop(&mut self.out, 4, "ttl", "1");
                prop(&mut self.out, 4, "aspect_ratio", "1");
                prop(&mut self.out, 4, "meta.media.progressive", "1");
                prop(&mut self.out, 4, "seekable", "1");
                prop(&mut self.out, 4, "mlt_service", "qimage");
            }
            ProducerKind::Color | ProducerKind::Title => {
                let res = match (p.kind, clip.solid_color) {
                    (ProducerKind::Color, Some(sc)) => {
                        let [r, g, b] = sc.color_rgb;
                        let a = (sc.alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
                        format!("#{a:02x}{r:02x}{g:02x}{b:02x}")
                    }
                    _ => "#00000000".to_string(),
                };
                prop(&mut self.out, 4, "resource", &res);
                prop(&mut self.out, 4, "aspect_ratio", "1");
                prop(&mut self.out, 4, "mlt_service", "color");
                prop(&mut self.out, 4, "mlt_image_format", "rgba");
            }
        }
        prop(&mut self.out, 4, "shotcut:caption", &caption);
        if track_kind == TrackKind::Video {
            self.emit_video_filters(p, track_pos);
            if let Some(a) = p.audio {
                self.emit_audio_filters(p, a);
            }
        } else {
            self.emit_audio_filters(p, clip);
        }
        let _ = writeln!(self.out, "  </{tag}>");
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Top level
// ─────────────────────────────────────────────────────────────────────────────

fn pick_primary_sequence<'a>(
    proj: &'a Project,
    options: &ConversionOptions,
) -> Option<&'a Sequence> {
    for sid in &options.selected_sequence_ids {
        if let Some(s) = proj.sequences.iter().find(|s| &s.id == sid) {
            return Some(s);
        }
    }
    if let Some(active) = proj.active_sequence_id()
        && let Some(s) = proj.sequences.iter().find(|s| s.id == active)
    {
        return Some(s);
    }
    proj.sequences
        .iter()
        .find(|s| s.kind == SequenceKind::Timeline)
        .or_else(|| proj.sequences.first())
}

fn encode_shotcut_project(
    project: &Project,
    output_path: &Path,
    options: &ConversionOptions,
) -> NleResult<(String, ConversionReport)> {
    let mut messages: Vec<ConversionMessage> = Vec::new();

    // Shotcut has a single timeline: always flatten nested / compound / multicam clips.
    let needs_flatten = project.sequences.iter().any(|s| {
        s.video_tracks
            .iter()
            .chain(s.audio_tracks.iter())
            .any(|t| t.clips.iter().any(|c| c.source_kind.is_nested_container()))
    });
    let project_cow: Cow<'_, Project> = if needs_flatten
        || options.flatten_nested_and_multicam
        || !options.relink_rules.is_empty()
    {
        let mut cloned = project.clone();
        if !options.relink_rules.is_empty() {
            apply_relink_rules(&mut cloned, &options.relink_rules);
        }
        if needs_flatten || options.flatten_nested_and_multicam {
            let stats = flatten_nested_and_multicam_clips(&mut cloned);
            if stats.clips_flattened > 0 {
                messages.push(ConversionMessage {
                        severity: Severity::Info,
                        code: "SHOTCUT_FLATTENED_NESTED".into(),
                        sequence: None,
                        clip: None,
                        message: format!(
                            "Flattened {} nested/compound/multicam clip(s) for single-timeline Shotcut .mlt output.",
                            stats.clips_flattened
                        ),
                    });
            }
        }
        Cow::Owned(cloned)
    } else {
        Cow::Borrowed(project)
    };
    let proj = project_cow.as_ref();

    let seq = pick_primary_sequence(proj, options)
        .ok_or_else(|| NleError::InvalidFormat("No sequence to export to Shotcut".into()))?;
    let timeline_count = proj
        .sequences
        .iter()
        .filter(|s| s.kind == SequenceKind::Timeline)
        .count();
    if timeline_count > 1 && options.selected_sequence_ids.len() != 1 {
        messages.push(ConversionMessage {
            severity: Severity::Warning,
            code: "SHOTCUT_SINGLE_SEQUENCE".into(),
            sequence: Some(seq.name.clone()),
            clip: None,
            message: format!(
                "Shotcut .mlt holds one timeline per project file; exported '{}' ({} additional timeline(s) omitted). Use --sequence to pick a specific timeline.",
                seq.name,
                timeline_count - 1
            ),
        });
    }
    if !seq.subtitle_tracks.is_empty() {
        warn(
            &mut messages,
            "SHOTCUT_SUBTITLES_SKIPPED",
            &seq.name,
            None,
            format!(
                "{} subtitle track(s) were not written to the Shotcut project.",
                seq.subtitle_tracks.len()
            ),
        );
    }

    let seq_fps = if seq.frame_rate.num > 0 && seq.frame_rate.den > 0 {
        seq.frame_rate
    } else {
        Rational::FPS_25
    };
    let ctx = Ctx {
        seq,
        seq_fps,
        assets_by_id: proj
            .media_assets
            .iter()
            .map(|a| (a.id.as_str(), a))
            .collect(),
        assets_by_path: proj
            .media_assets
            .iter()
            .filter(|a| !a.path.is_empty())
            .map(|a| (a.path.as_str(), a))
            .collect(),
    };

    // ── Merge linked audio into video-track entries ──────────────────────────
    let mut audio_by_group: HashMap<&str, Vec<&Clip>> = HashMap::new();
    for t in &seq.audio_tracks {
        for c in &t.clips {
            if let Some(g) = c.link_group_id.as_deref() {
                audio_by_group.entry(g).or_default().push(c);
            }
        }
    }
    let mut merged: HashMap<*const Clip, &Clip> = HashMap::new();
    let mut merged_audio_ptrs: HashSet<*const Clip> = HashSet::new();
    for t in &seq.video_tracks {
        for v in &t.clips {
            let Some(g) = v.link_group_id.as_deref() else {
                continue;
            };
            let Some(cands) = audio_by_group.get(g) else {
                continue;
            };
            let vpath = ctx.media_path(v);
            if let Some(a) = cands.iter().copied().find(|a| {
                !merged_audio_ptrs.contains(&(*a as *const Clip))
                    && !vpath.is_empty()
                    && ctx.media_path(a) == vpath
                    && a.start_frame == v.start_frame
                    && a.end_frame == v.end_frame
                    && a.source_in_frame == v.source_in_frame
                    && a.source_out_frame == v.source_out_frame
                    && a.enabled == v.enabled
                    && (a.speed_percent - v.speed_percent).abs() < 1e-6
                    && a.reversed == v.reversed
            }) {
                merged.insert(v as *const Clip, a);
                merged_audio_ptrs.insert(a as *const Clip);
            }
        }
    }

    // ── Plan tracks ──────────────────────────────────────────────────────────
    let mut plans: Vec<TrackPlan<'_>> = Vec::new();
    for t in &seq.video_tracks {
        plans.push(plan_track(
            &ctx,
            t,
            TrackKind::Video,
            &merged,
            &HashSet::new(),
            &mut messages,
        ));
    }
    for t in &seq.audio_tracks {
        let plan = plan_track(
            &ctx,
            t,
            TrackKind::Audio,
            &HashMap::new(),
            &merged_audio_ptrs,
            &mut messages,
        );
        // Drop audio tracks emptied by the A/V merge (companion tracks of Shotcut video tracks).
        if plan.clips.is_empty() && !t.clips.is_empty() {
            continue;
        }
        plans.push(plan);
    }
    if plans.iter().all(|p| p.kind != TrackKind::Video) {
        // Shotcut expects at least one video track.
        plans.insert(
            0,
            TrackPlan {
                kind: TrackKind::Video,
                track: &EMPTY_VIDEO_TRACK,
                clips: Vec::new(),
                transitions: Vec::new(),
                has_audio: false,
            },
        );
    }

    let total = plans
        .iter()
        .flat_map(|p| p.clips.iter().map(|c| c.end))
        .max()
        .unwrap_or(0)
        .max(seq.duration_frames)
        .max(1);

    // ── Header & profile ─────────────────────────────────────────────────────
    let mut em = Emitter {
        out: String::new(),
        ids: Ids::default(),
        ctx: &ctx,
        source_format: proj.source_format,
        skipped_effects: BTreeMap::new(),
        grades_skipped: 0,
    };
    let width = seq.width.max(1);
    let height = seq.height.max(1);
    let par = seq
        .metadata
        .get("pixel_aspect_ratio")
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|v| v.is_finite() && (0.05..=20.0).contains(v))
        .unwrap_or(1.0);
    let (par_n, par_d) = par_to_ratio(par);
    let (dar_n, dar_d) = reduced_ratio(u64::from(width) * par_n, u64::from(height) * par_d);
    let interlaced = seq.metadata.get("interlaced").is_some_and(|v| v == "true");
    let colorspace = match proj.color_config.working_space.as_deref().unwrap_or("") {
        s if s.contains("2020") => "2020",
        s if s.contains("601") => "601",
        _ => "709",
    };
    let fps_label = fmt_num(seq_fps.as_f64());
    em.out
        .push_str("<?xml version=\"1.0\" standalone=\"no\"?>\n");
    let _ = writeln!(
        em.out,
        "<mlt LC_NUMERIC=\"C\" version=\"{SHOTCUT_MLT_VERSION}\" title=\"Shotcut version {SHOTCUT_VERSION}\" producer=\"main_bin\">"
    );
    let _ = writeln!(
        em.out,
        "  <profile description=\"{w}x{h} {fps_label} fps\" width=\"{w}\" height=\"{h}\" progressive=\"{prog}\" sample_aspect_num=\"{par_n}\" sample_aspect_den=\"{par_d}\" display_aspect_num=\"{dar_n}\" display_aspect_den=\"{dar_d}\" frame_rate_num=\"{fnum}\" frame_rate_den=\"{fden}\" colorspace=\"{colorspace}\"/>",
        w = width,
        h = height,
        prog = if interlaced { 0 } else { 1 },
        fnum = seq_fps.num,
        fden = seq_fps.den,
    );

    // ── Bin (playlist panel) ─────────────────────────────────────────────────
    let used_paths: HashSet<String> = seq
        .video_tracks
        .iter()
        .chain(seq.audio_tracks.iter())
        .flat_map(|t| t.clips.iter())
        .map(|c| ctx.media_path(c))
        .filter(|p| !p.is_empty())
        .collect();
    let mut bin_entries: Vec<(String, i64)> = Vec::new();
    let mut seen_bin: HashSet<&str> = HashSet::new();
    if options.include_bins {
        for asset in &proj.media_assets {
            if asset.path.is_empty() || !seen_bin.insert(asset.path.as_str()) {
                continue;
            }
            if !options.include_unused_media && !used_paths.contains(&asset.path) {
                continue;
            }
            let fps = if asset.frame_rate.num > 0 && asset.frame_rate.den > 0 {
                asset.frame_rate
            } else {
                seq_fps
            };
            let image = asset.media_kind == MediaKind::Image;
            let len = if image {
                (seq_fps.as_f64() * 14_400.0).round() as i64
            } else {
                convert_frames(asset.duration_frames, fps, seq_fps).max(1)
            };
            let (tag, id) = if image {
                ("producer", em.ids.producer())
            } else {
                ("chain", em.ids.chain())
            };
            let _ = writeln!(em.out, "  <{tag} id=\"{id}\" out=\"{}\">", len - 1);
            prop(&mut em.out, 4, "length", &len.to_string());
            prop(&mut em.out, 4, "eof", "pause");
            prop(&mut em.out, 4, "resource", &asset.path);
            if image {
                prop(&mut em.out, 4, "ttl", "1");
                prop(&mut em.out, 4, "aspect_ratio", "1");
                prop(&mut em.out, 4, "mlt_service", "qimage");
            } else {
                prop(&mut em.out, 4, "mlt_service", "avformat-novalidate");
                prop(&mut em.out, 4, "seekable", "1");
            }
            let name = if asset.name.trim().is_empty() {
                Path::new(&asset.path)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("Clip")
                    .to_string()
            } else {
                asset.name.clone()
            };
            prop(&mut em.out, 4, "shotcut:caption", &name);
            let _ = writeln!(em.out, "  </{tag}>");
            bin_entries.push((
                id,
                if image {
                    len.min((seq_fps.as_f64() * 5.0).round() as i64)
                } else {
                    len
                },
            ));
        }
    }
    em.out.push_str("  <playlist id=\"main_bin\">\n");
    prop(&mut em.out, 4, "xml_retain", "1");
    for (id, len) in &bin_entries {
        let _ = writeln!(
            em.out,
            "    <entry producer=\"{id}\" in=\"0\" out=\"{}\"/>",
            (len - 1).max(0)
        );
    }
    em.out.push_str("  </playlist>\n");

    // ── Background ───────────────────────────────────────────────────────────
    let _ = writeln!(
        em.out,
        "  <producer id=\"black\" in=\"0\" out=\"{}\">",
        total - 1
    );
    prop(&mut em.out, 4, "length", &total.to_string());
    prop(&mut em.out, 4, "eof", "pause");
    prop(&mut em.out, 4, "resource", "0");
    prop(&mut em.out, 4, "aspect_ratio", "1");
    prop(&mut em.out, 4, "mlt_service", "color");
    prop(&mut em.out, 4, "mlt_image_format", "rgba");
    prop(&mut em.out, 4, "set.test_audio", "0");
    em.out.push_str("  </producer>\n");
    em.out.push_str("  <playlist id=\"background\">\n");
    let _ = writeln!(
        em.out,
        "    <entry producer=\"black\" in=\"0\" out=\"{}\"/>",
        total - 1
    );
    em.out.push_str("  </playlist>\n");

    // ── Tracks ───────────────────────────────────────────────────────────────
    let mut video_clips_converted = 0usize;
    let mut audio_clips_converted = 0usize;
    let mut track_refs: Vec<(String, String, TrackKind)> = Vec::new(); // (playlist id, hide, kind)
    let mut video_pos = 0usize;
    let mut audio_pos = 0usize;
    let mut project_audio_channels = 2u32;
    for plan in &mut plans {
        let kind = plan.kind;
        let pos = if kind == TrackKind::Video {
            video_pos
        } else {
            audio_pos
        };
        for p in plan.clips.iter_mut() {
            em.emit_producer(p, kind, pos);
            match kind {
                TrackKind::Video => {
                    video_clips_converted += 1;
                    if p.audio.is_some() {
                        audio_clips_converted += 1;
                    }
                }
                TrackKind::Audio => audio_clips_converted += 1,
            }
        }
        if kind == TrackKind::Audio {
            project_audio_channels = project_audio_channels.max(plan.track.audio_channels.min(16));
        }

        // Transition tractors.
        let mut tractor_ids: Vec<String> = Vec::with_capacity(plan.transitions.len());
        for tr in &plan.transitions {
            let a = &plan.clips[tr.a];
            let b = &plan.clips[tr.b];
            let d = tr.t1 - tr.t0;
            let tid = em.ids.tractor();
            let _ = writeln!(
                em.out,
                "  <tractor id=\"{tid}\" in=\"0\" out=\"{}\">",
                d - 1
            );
            prop(&mut em.out, 4, "shotcut:transition", &tr.shotcut_name);
            let a_in = a.in_at(tr.t0);
            let b_in = b.in_at(tr.t0);
            let _ = writeln!(
                em.out,
                "    <track producer=\"{}\" in=\"{}\" out=\"{}\"/>",
                a.producer_id,
                a_in,
                a_in + d - 1
            );
            let _ = writeln!(
                em.out,
                "    <track producer=\"{}\" in=\"{}\" out=\"{}\"/>",
                b.producer_id,
                b_in,
                b_in + d - 1
            );
            if kind == TrackKind::Video {
                let lid = em.ids.transition();
                let _ = writeln!(em.out, "    <transition id=\"{lid}\" out=\"{}\">", d - 1);
                prop(&mut em.out, 6, "a_track", "0");
                prop(&mut em.out, 6, "b_track", "1");
                prop(&mut em.out, 6, "factory", "loader");
                prop(&mut em.out, 6, "mlt_service", "luma");
                if let Some(res) = &tr.luma_resource {
                    prop(&mut em.out, 6, "resource", res);
                }
                prop(&mut em.out, 6, "alpha_over", "1");
                prop(&mut em.out, 6, "fix_background_alpha", "1");
                em.out.push_str("    </transition>\n");
            }
            let mid = em.ids.transition();
            let _ = writeln!(em.out, "    <transition id=\"{mid}\" out=\"{}\">", d - 1);
            prop(&mut em.out, 6, "a_track", "0");
            prop(&mut em.out, 6, "b_track", "1");
            prop(&mut em.out, 6, "start", "-1");
            prop(&mut em.out, 6, "accepts_blanks", "1");
            prop(&mut em.out, 6, "mlt_service", "mix");
            em.out.push_str("    </transition>\n");
            em.out.push_str("  </tractor>\n");
            tractor_ids.push(tid);
        }

        // Playlist.
        let pid = em.ids.playlist();
        let _ = writeln!(em.out, "  <playlist id=\"{pid}\">");
        prop(
            &mut em.out,
            4,
            if kind == TrackKind::Video {
                "shotcut:video"
            } else {
                "shotcut:audio"
            },
            "1",
        );
        let name = if plan.track.name.trim().is_empty() {
            match kind {
                TrackKind::Video => format!("V{}", video_pos + 1),
                TrackKind::Audio => format!("A{}", audio_pos + 1),
            }
        } else {
            plan.track.name.clone()
        };
        prop(&mut em.out, 4, "shotcut:name", &name);
        if plan.track.locked {
            prop(&mut em.out, 4, "shotcut:lock", "1");
        }
        let mut cursor = 0i64;
        let mut tr_by_a: HashMap<usize, usize> = HashMap::new();
        for (ti, tr) in plan.transitions.iter().enumerate() {
            tr_by_a.insert(tr.a, ti);
        }
        for (ci, p) in plan.clips.iter().enumerate() {
            if p.end > p.start {
                if p.start > cursor {
                    let _ = writeln!(em.out, "    <blank length=\"{}\"/>", p.start - cursor);
                }
                let in_f = p.in_at(p.start);
                let _ = writeln!(
                    em.out,
                    "    <entry producer=\"{}\" in=\"{}\" out=\"{}\"/>",
                    p.producer_id,
                    in_f,
                    in_f + (p.end - p.start) - 1
                );
                cursor = p.end;
            }
            if let Some(&ti) = tr_by_a.get(&ci) {
                let tr = &plan.transitions[ti];
                if tr.t0 > cursor {
                    let _ = writeln!(em.out, "    <blank length=\"{}\"/>", tr.t0 - cursor);
                }
                let _ = writeln!(
                    em.out,
                    "    <entry producer=\"{}\" in=\"0\" out=\"{}\"/>",
                    tractor_ids[ti],
                    tr.t1 - tr.t0 - 1
                );
                cursor = tr.t1;
            }
        }
        em.out.push_str("  </playlist>\n");

        let hide = match kind {
            TrackKind::Video => {
                let audio_off = !plan.has_audio || plan.track.muted;
                match (!plan.track.enabled, audio_off) {
                    (true, true) => "both",
                    (true, false) => "video",
                    (false, true) => "audio",
                    (false, false) => "",
                }
            }
            TrackKind::Audio => {
                if plan.track.muted || !plan.track.enabled {
                    "both"
                } else {
                    "video"
                }
            }
        };
        track_refs.push((pid, hide.to_string(), kind));
        match kind {
            TrackKind::Video => video_pos += 1,
            TrackKind::Audio => audio_pos += 1,
        }
    }

    // ── Main tractor ─────────────────────────────────────────────────────────
    let main_id = em.ids.tractor();
    let _ = writeln!(
        em.out,
        "  <tractor id=\"{main_id}\" title=\"Shotcut version {SHOTCUT_VERSION}\" in=\"0\" out=\"{}\">",
        total - 1
    );
    prop(&mut em.out, 4, "shotcut", "1");
    prop(
        &mut em.out,
        4,
        "shotcut:projectAudioChannels",
        &project_audio_channels.to_string(),
    );
    prop(&mut em.out, 4, "shotcut:projectFolder", "0");
    let mut markers_written = 0usize;
    if options.include_markers && !seq.markers.is_empty() {
        em.out
            .push_str("    <properties name=\"shotcut:markers\">\n");
        for (i, m) in seq.markers.iter().enumerate() {
            let start = m.frame.max(0);
            let end = if m.duration_frames > 1 {
                start + m.duration_frames
            } else {
                start
            };
            let text = if m.name.trim().is_empty() {
                m.comment.as_str()
            } else {
                m.name.as_str()
            };
            let _ = writeln!(em.out, "      <properties name=\"{i}\">");
            prop(&mut em.out, 8, "text", text);
            prop(&mut em.out, 8, "start", &start.to_string());
            prop(&mut em.out, 8, "end", &end.to_string());
            prop(&mut em.out, 8, "color", marker_color_hex(&m.color));
            em.out.push_str("      </properties>\n");
            markers_written += 1;
        }
        em.out.push_str("    </properties>\n");
    }
    em.out.push_str("    <track producer=\"background\"/>\n");
    for (pid, hide, _) in &track_refs {
        if hide.is_empty() {
            let _ = writeln!(em.out, "    <track producer=\"{pid}\"/>");
        } else {
            let _ = writeln!(em.out, "    <track producer=\"{pid}\" hide=\"{hide}\"/>");
        }
    }
    let mut first_video = true;
    for (i, (_, _, kind)) in track_refs.iter().enumerate() {
        let b = (i + 1).to_string();
        let mid = em.ids.transition();
        let _ = writeln!(em.out, "    <transition id=\"{mid}\">");
        prop(&mut em.out, 6, "a_track", "0");
        prop(&mut em.out, 6, "b_track", &b);
        prop(&mut em.out, 6, "mlt_service", "mix");
        prop(&mut em.out, 6, "always_active", "1");
        prop(&mut em.out, 6, "sum", "1");
        em.out.push_str("    </transition>\n");
        if *kind == TrackKind::Video {
            let bid = em.ids.transition();
            let _ = writeln!(em.out, "    <transition id=\"{bid}\">");
            prop(&mut em.out, 6, "a_track", "0");
            prop(&mut em.out, 6, "b_track", &b);
            prop(&mut em.out, 6, "version", "0.9");
            prop(&mut em.out, 6, "mlt_service", "frei0r.cairoblend");
            prop(&mut em.out, 6, "threads", "0");
            if first_video {
                prop(&mut em.out, 6, "disable", "1");
            }
            em.out.push_str("    </transition>\n");
            first_video = false;
        }
    }
    em.out.push_str("  </tractor>\n");
    em.out.push_str("</mlt>\n");

    // ── Report ───────────────────────────────────────────────────────────────
    let clip_markers: usize = seq
        .video_tracks
        .iter()
        .chain(seq.audio_tracks.iter())
        .flat_map(|t| t.clips.iter())
        .map(|c| c.markers.len())
        .sum();
    if options.include_markers && clip_markers > 0 {
        warn(
            &mut messages,
            "SHOTCUT_CLIP_MARKERS_SKIPPED",
            &seq.name,
            None,
            format!(
                "{clip_markers} clip marker(s) were not written (Shotcut only stores timeline markers)."
            ),
        );
    }
    if em.grades_skipped > 0 && options.include_lumetri_grades {
        warn(
            &mut messages,
            "SHOTCUT_GRADES_SKIPPED",
            &seq.name,
            None,
            format!(
                "{} color grade(s) were not written; re-apply color correction in Shotcut.",
                em.grades_skipped
            ),
        );
    }
    for (name, count) in &em.skipped_effects {
        warn(
            &mut messages,
            "SHOTCUT_EFFECT_SKIPPED",
            &seq.name,
            None,
            format!(
                "Effect '{name}' has no Shotcut equivalent and was skipped ({count} instance(s))."
            ),
        );
    }

    let report = ConversionReport {
        output_path: output_path.to_string_lossy().into_owned(),
        source_format: proj.source_format,
        target_format: NleFormat::Shotcut,
        sequences_converted: 1,
        video_clips_converted,
        audio_clips_converted,
        media_assets_linked: bin_entries.len(),
        bins_created: 0,
        markers_written,
        grades_attached: 0,
        effect_markers_injected: 0,
        messages,
    };
    Ok((em.out, report))
}

static EMPTY_VIDEO_TRACK: std::sync::LazyLock<Track> = std::sync::LazyLock::new(|| Track {
    index: 1,
    kind: TrackKind::Video,
    name: "V1".into(),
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

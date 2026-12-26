use crate::fcpxml::audio::FcpAudioTrackPool;
use crate::fcpxml::time::FcpTime;
use nle_core::{
    AudioBus, Clip, MotionTransform, Rational, SpeedKeyframe, SubtitleCue, SubtitleTrack,
    TextAlignment, TextStyle, Track, TrackKind, Transition,
};
use roxmltree::Node;
use std::collections::{BTreeMap, HashMap};

pub(super) struct TrackBuilder {
    pub(super) seq_width: u32,
    pub(super) seq_height: u32,
    pub(super) seq_fps: Rational,
    pub(super) tc_start: FcpTime,
    pub(super) video_tracks: Vec<Track>,
    pub(super) audio_pool: FcpAudioTrackPool,
    pub(super) subtitle_tracks: BTreeMap<String, SubtitleTrack>,
    pub(super) last_video_slot: Option<usize>,
    pub(super) depth: usize,
}

impl TrackBuilder {
    pub(super) fn new(seq_width: u32, seq_height: u32, seq_fps: Rational, tc_start: FcpTime) -> Self {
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

    pub(super) fn add_caption(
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

    pub(super) fn ensure_video_track(&mut self, idx: usize) -> usize {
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

    pub(super) fn place_video_clip(&mut self, preferred_idx: usize, clip: Clip) -> usize {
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

    pub(super) fn place_audio_clip(
        &mut self,
        preferred_idx: usize,
        clip: Clip,
        channels: u32,
        role: Option<&str>,
    ) {
        self.audio_pool
            .place_clip(preferred_idx, clip, channels, role);
    }

    pub(super) fn add_video_transition(&mut self, track_idx: usize, tr: Transition) {
        let idx = self.ensure_video_track(track_idx);
        self.video_tracks[idx].transitions.push(tr);
    }

    pub(super) fn add_audio_transition(&mut self, track_idx: usize, tr: Transition) {
        self.audio_pool.add_transition(track_idx, tr);
    }

    pub(super) fn finish(mut self) -> (Vec<Track>, Vec<Track>, Vec<SubtitleTrack>, Vec<AudioBus>) {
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
pub(super) fn extract_fcpxml_text_and_style(node: Node<'_, '_>) -> (String, TextStyle) {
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

pub(super) fn parse_retiming_and_source_range(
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


pub(super) fn parse_f64_pair(raw: &str) -> Option<(f64, f64)> {
    let mut parts = raw.split_whitespace();
    let a = parts.next()?.parse::<f64>().ok()?;
    let b = parts.next()?.parse::<f64>().ok()?;
    (a.is_finite() && b.is_finite()).then_some((a, b))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum FcpConformMode {
    #[default]
    Fit,
    Fill,
    None,
}

/// Convert Final Cut Pro's Spatial Conform-relative `<adjust-transform scale="...">`
/// into canonical pixel-native `MotionTransform.scale` (Premiere convention: 100% = 1:1
/// source pixels; 200% = 4K fitted into 8K; 50% = 4K fitted into 1080p).
pub(super) fn apply_fcp_spatial_conform(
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


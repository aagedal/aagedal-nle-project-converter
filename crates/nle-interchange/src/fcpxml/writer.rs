use super::audio::infer_fcp_role_from_track;
use super::time::{FcpTime, path_to_file_url, xml_escape};
use nle_core::{
    Clip, ClipSourceKind, ConversionMessage, ConversionOptions, ConversionReport, Marker,
    MarkerType, MediaAsset, MediaKind, NleError, NleFormat, NleResult, Project, ProjectWriter,
    Rational, Sequence, SequenceKind, SubtitleCue, SubtitleTrack, TextAlignment, TextStyle,
    Transition, flatten_nested_and_multicam_clips,
};
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

const FCP_CROSS_DISSOLVE_UID: &str = "FxPlug:4731E73A-8DAC-4113-9A30-AE85B1761265";
const FCP_FADE_TO_COLOR_UID: &str = "FxPlug:F779C565-486D-4633-8035-0374B4DB8F5C";
const FCP_WIPE_UID: &str = "FxPlug:857E2FBA-98DB-411B-A88C-CE6ABC1F65D8";
const FCP_SLIDE_UID: &str = "FxPlug:6AAB0D54-FCD8-4EBD-A62D-D352A5ED1648";
const FCP_PUSH_UID: &str = ".../Transitions.localized/Movements.localized/Push.localized/Push.motr";
const FCP_CROSS_ZOOM_UID: &str =
    ".../Transitions.localized/Blurs.localized/Cross Zoom.localized/Cross Zoom.motr";
const FCP_FOCUS_UID: &str =
    ".../Transitions.localized/Blurs.localized/Focus.localized/Focus.motr";
const FCP_FLOW_UID: &str = "FFFlowTransition";
const FCP_AUDIO_CROSSFADE_UID: &str = "FFAudioTransition";
const FCP_BASIC_TITLE_UID: &str =
    ".../Titles.localized/Bumper:Opener.localized/Basic Title.localized/Basic Title.moti";
const FCP_ADJUSTMENT_CLIP_UID: &str = "FFAdjustmentEffect";
const FCP_SOLID_COLOR_UID: &str =
    ".../Generators.localized/Solids.localized/Custom.localized/Custom.motn";

pub struct FcpXmlWriter;

impl ProjectWriter for FcpXmlWriter {
    fn format(&self) -> NleFormat {
        NleFormat::FinalCutPro
    }

    fn write_file(
        &self,
        project: &Project,
        output_path: &Path,
        options: &ConversionOptions,
    ) -> NleResult<ConversionReport> {
        write_fcpxml_file(project, output_path, options)
    }
}

/// Write a Final Cut Pro `.fcpxml` (v1.11) file directly from the canonical `Project` IR.
///
/// Supports multiple sequences, per-asset/per-sequence `<format>` resources, accurate `tcStart`
/// and source timecode `start`, connected video lanes (`V2+`), connected audio lanes (`A1+`) with
/// linked-audio deduplication, primary spine transitions, transforms, crop, opacity, retiming
/// (`<timeMap>`), compound clips (`<ref-clip>`), multicam clips (`<mc-clip>`), and markers.
pub fn write_fcpxml_file(
    project: &Project,
    output_path: &Path,
    options: &ConversionOptions,
) -> NleResult<ConversionReport> {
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

    let selected = collect_target_sequences(project, options);
    let has_media_pool_only =
        selected.is_empty() && options.include_unused_media && !project.media_assets.is_empty();
    if selected.is_empty() && !has_media_pool_only {
        return Err(NleError::InvalidFormat(
            "No sequences selected for FCPXML export".into(),
        ));
    }

    let mut res = ResourceRegistry::new(project);

    // 1. Pre-register formats for all selected sequences
    for seq in &selected {
        res.ensure_format(seq.width, seq.height, seq.frame_rate);
    }

    // 2. Pre-scan which asset keys appear on audio tracks or video tracks
    for seq in &selected {
        for track in &seq.video_tracks {
            for clip in &track.clips {
                if clip.source_kind == ClipSourceKind::Media {
                    res.note_clip_usage(clip, true, 0);
                }
            }
        }
        for track in &seq.audio_tracks {
            for clip in &track.clips {
                if clip.source_kind == ClipSourceKind::Media {
                    res.note_clip_usage(clip, false, track.audio_channels);
                }
            }
        }
    }

    // 3. Register all media assets referenced by selected sequences (plus unused project assets if requested)
    for seq in &selected {
        for track in seq.video_tracks.iter().chain(seq.audio_tracks.iter()) {
            for clip in &track.clips {
                match clip.source_kind {
                    ClipSourceKind::Media => {
                        res.ensure_asset_for_clip(clip);
                    }
                    ClipSourceKind::Title => {
                        res.ensure_basic_title_effect();
                    }
                    ClipSourceKind::AdjustmentLayer => {
                        res.ensure_adjustment_layer_effect();
                    }
                    ClipSourceKind::SolidColor => {
                        res.ensure_solid_color_effect();
                    }
                    _ => {}
                }
                for eff in &clip.effects {
                    res.ensure_clip_filter_effect(eff);
                }
                for lum in &clip.lumetri_effects {
                    let has_curves = super::color::lumetri_has_rgb_curves(lum);
                    let has_hsl = super::color::lumetri_has_hue_sat_curves(lum);
                    if super::color::lumetri_has_basic_adjustments(lum)
                        || (!has_curves && !has_hsl && !lum.masks.is_empty())
                    {
                        res.ensure_color_adjustments_effect();
                    }
                    if has_curves {
                        res.ensure_color_curves_effect();
                    }
                    if has_hsl {
                        res.ensure_hue_sat_curves_effect();
                    }
                }
            }
        }
        if let Some(v1) = seq.video_tracks.first() {
            for tr in &v1.transitions {
                res.ensure_transition_effect(tr);
            }
        }
        if let Some(a1) = seq.audio_tracks.first()
            && !a1.transitions.is_empty()
        {
            res.ensure_audio_transition_effect();
        }
    }
    // Warn if any actively referenced timeline asset uses a container Final Cut Pro cannot import
    let mut warned_unsupported: HashSet<String> = HashSet::new();
    for asset_rec in res.assets.values() {
        if is_fcp_unsupported_media_ext(&asset_rec.path)
            && warned_unsupported.insert(asset_rec.path.clone())
        {
            pre_messages.push(ConversionMessage {
                severity: nle_core::Severity::Warning,
                code: "FCP_UNSUPPORTED_MEDIA_FORMAT".into(),
                sequence: None,
                clip: Some(asset_rec.name.clone()),
                message: format!(
                    "Final Cut Pro cannot natively import '{}' ({}); rewrap to .mov/.mp4 before importing.",
                    asset_rec.name, asset_rec.path
                ),
            });
        }
    }
    if options.include_unused_media {
        let mut skipped_unsupported: HashSet<String> = HashSet::new();
        for asset in &project.media_assets {
            let check_path = if !asset.path.is_empty() {
                asset.path.as_str()
            } else {
                asset.name.as_str()
            };
            if is_fcp_unsupported_media_ext(check_path) {
                if !warned_unsupported.contains(check_path)
                    && skipped_unsupported.insert(check_path.to_string())
                {
                    pre_messages.push(ConversionMessage {
                        severity: nle_core::Severity::Info,
                        code: "FCP_SKIPPED_UNSUPPORTED_UNUSED_MEDIA".into(),
                        sequence: None,
                        clip: Some(asset.name.clone()),
                        message: format!(
                            "Skipped unused media asset '{}' because Final Cut Pro rejects its container format during FCPXML import.",
                            asset.name
                        ),
                    });
                }
                continue;
            }
            res.ensure_asset_from_media_asset(asset);
        }
    }

    // 4. Pre-assign <media id="..."> resource IDs for compound, multicam, and referenced nested sequences
    let mut referenced_seq_ids: HashSet<&str> = HashSet::new();
    for seq in &selected {
        for track in seq.video_tracks.iter().chain(seq.audio_tracks.iter()) {
            for clip in &track.clips {
                if clip.source_kind.is_nested_container() && !clip.media_id.is_empty() {
                    referenced_seq_ids.insert(clip.media_id.as_str());
                }
            }
        }
    }
    let media_resource_seqs: Vec<&Sequence> = selected
        .iter()
        .copied()
        .filter(|s| {
            matches!(
                s.kind,
                SequenceKind::CompoundClip | SequenceKind::MulticamClip
            ) || referenced_seq_ids.contains(s.id.as_str())
        })
        .collect();
    for seq in &media_resource_seqs {
        res.register_media_sequence(seq);
    }

    // Order <media> definitions dependencies-first so nested <ref-clip>/<mc-clip> references resolve in single pass
    let ordered_media_seqs = topo_order_sequences(&media_resource_seqs);

    // 5. Render <resources>
    let mut xml = String::new();
    xml.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    xml.push_str("<!DOCTYPE fcpxml>\n");
    xml.push_str("<fcpxml version=\"1.11\">\n");
    xml.push_str("  <resources>\n");

    res.write_formats_xml(&mut xml);
    res.write_assets_xml(&mut xml);

    // Emit compound, nested-sequence, & multicam <media> definitions inside <resources>
    let mut dummy_stats = WriteStats::default();
    for seq in &ordered_media_seqs {
        if let Some(mid) = res.media_seq_ids.get(&seq.id).cloned() {
            if seq.kind == SequenceKind::MulticamClip {
                write_multicam_media_resource(seq, &mid, &res, options, &mut xml, &mut dummy_stats);
            } else {
                xml.push_str(&format!(
                    "    <media id=\"{mid}\" name=\"{}\">\n",
                    xml_escape(&seq.name)
                ));
                write_sequence_element(seq, &res, options, 6, &mut xml, &mut dummy_stats);
                xml.push_str("    </media>\n");
            }
        }
    }

    res.write_effects_xml(&mut xml);
    xml.push_str("  </resources>\n");

    // 6. Render <library><event><project>...</project></event></library>
    let proj_name = options
        .project_name
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or(&project.name);

    xml.push_str("  <library>\n");
    xml.push_str(&format!("    <event name=\"{}\">\n", xml_escape(proj_name)));

    let mut stats = WriteStats {
        used_text_style_ids: std::mem::take(&mut dummy_stats.used_text_style_ids),
        ..WriteStats::default()
    };
    let timeline_seqs: Vec<&Sequence> = selected
        .iter()
        .copied()
        .filter(|s| s.kind == SequenceKind::Timeline)
        .collect();
    let export_timelines = if timeline_seqs.is_empty() {
        selected.clone()
    } else {
        timeline_seqs
    };

    for seq in &export_timelines {
        xml.push_str(&format!(
            "      <project name=\"{}\">\n",
            xml_escape(&seq.name)
        ));
        write_sequence_element(seq, &res, options, 8, &mut xml, &mut stats);
        xml.push_str("      </project>\n");
        stats.sequences_converted += 1;
    }

    // Emit browser <asset-clip> entries inside <event> for unplaced/annotated media so FCP's
    // Event Browser shows the clips along with their editable <note>, <rating>, <keyword>, and <metadata>.
    res.write_event_browser_clips_xml(options, &mut xml);

    xml.push_str("    </event>\n");
    xml.push_str("  </library>\n");
    xml.push_str("</fcpxml>\n");

    nle_core::atomic_write_bytes(output_path, xml.as_bytes())?;

    Ok(ConversionReport {
        output_path: output_path.to_string_lossy().into_owned(),
        source_format: project.source_format,
        target_format: NleFormat::FinalCutPro,
        sequences_converted: stats.sequences_converted,
        video_clips_converted: stats.video_clips_converted,
        audio_clips_converted: stats.audio_clips_converted,
        media_assets_linked: res.assets.len(),
        bins_created: 1,
        markers_written: stats.markers_written,
        grades_attached: stats.grades_attached,
        effect_markers_injected: 0,
        messages: pre_messages,
    })
}

/// Returns true for media container extensions that Final Cut Pro rejects with
/// "Inappropriate file type or format" during FCPXML import (e.g. MPEG Transport Streams `.ts`).
fn is_fcp_unsupported_media_ext(path: &str) -> bool {
    let clean = path
        .split('?')
        .next()
        .unwrap_or(path)
        .trim_end_matches('/');
    let Some(ext) = Path::new(clean).extension().and_then(|s| s.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "ts" | "m2ts" | "mts" | "mkv" | "webm" | "flv" | "wmv" | "avi" | "vob" | "ogv" | "ogg" | "opus" | "wma"
    )
}

#[derive(Default)]
struct WriteStats {
    sequences_converted: usize,
    video_clips_converted: usize,
    audio_clips_converted: usize,
    markers_written: usize,
    grades_attached: usize,
    used_text_style_ids: HashSet<String>,
}

impl WriteStats {
    fn alloc_text_style_id(&mut self, prefix: &str, raw_id: &str) -> String {
        let base = format!("{prefix}_{}", sanitize_xml_id(raw_id));
        if self.used_text_style_ids.insert(base.clone()) {
            return base;
        }
        let mut suffix = 2usize;
        loop {
            let candidate = format!("{base}_{suffix}");
            if self.used_text_style_ids.insert(candidate.clone()) {
                return candidate;
            }
            suffix += 1;
        }
    }
}

fn collect_target_sequences<'a>(
    project: &'a Project,
    options: &ConversionOptions,
) -> Vec<&'a Sequence> {
    let by_id: HashMap<&str, &'a Sequence> = project
        .sequences
        .iter()
        .map(|s| (s.id.as_str(), s))
        .collect();

    let mut chosen: HashSet<&str> = if options.selected_sequence_ids.is_empty() {
        project.sequences.iter().map(|s| s.id.as_str()).collect()
    } else {
        options
            .selected_sequence_ids
            .iter()
            .map(|s| s.as_str())
            .filter(|id| by_id.contains_key(id))
            .collect()
    };

    // Transitive closure for compound/multicam/nested sequences
    let mut queue: Vec<&str> = chosen.iter().copied().collect();
    while let Some(sid) = queue.pop() {
        if let Some(seq) = by_id.get(sid) {
            for track in seq.video_tracks.iter().chain(seq.audio_tracks.iter()) {
                for clip in &track.clips {
                    if clip.source_kind.is_nested_container()
                        && !clip.media_id.is_empty()
                        && by_id.contains_key(clip.media_id.as_str())
                        && chosen.insert(clip.media_id.as_str())
                    {
                        queue.push(clip.media_id.as_str());
                    }
                }
            }
        }
    }

    project
        .sequences
        .iter()
        .filter(|s| chosen.contains(s.id.as_str()))
        .collect()
}

// ── Resource Registry ───────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct FormatKey {
    width: u32,
    height: u32,
    fps_num: i64,
    fps_den: i64,
}

struct RegisteredAsset {
    res_id: String,
    name: String,
    path: String,
    proxy_path: Option<String>,
    media_kind: MediaKind,
    format_id: Option<String>,
    fps: Rational,
    start_tc_frame: i64,
    duration_frames: i64,
    has_video: bool,
    has_audio: bool,
    audio_channels: u32,
    mono_audio_sources: bool,
    audio_sample_rate: u32,
    standard_metadata: BTreeMap<String, String>,
    markers: Vec<Marker>,
}

struct RegisteredEffect {
    res_id: String,
    name: String,
    uid: String,
}

struct ResourceRegistry<'a> {
    next_res: usize,
    formats: BTreeMap<FormatKey, (String, Rational)>,
    format_order: Vec<(FormatKey, String, Rational)>,
    asset_by_id: HashMap<&'a str, &'a MediaAsset>,
    asset_by_path: HashMap<String, &'a MediaAsset>,
    assets: BTreeMap<String, RegisteredAsset>,
    asset_order: Vec<String>,
    used_as_video: HashSet<String>,
    used_as_audio: HashSet<String>,
    used_as_mono_audio: HashSet<String>,
    seen_audio_channels: HashMap<String, HashSet<u32>>,
    max_audio_channel: HashMap<String, u32>,
    effects: BTreeMap<String, RegisteredEffect>,
    media_seq_ids: HashMap<String, String>,
    media_seq_start_tc: HashMap<String, FcpTime>,
    /// `seq_id -> Vec<(angle_name, angle_id)>`
    multicam_angles: HashMap<String, Vec<(String, String)>>,
    /// `seq_id -> default active audio angle_id` (first non-muted audio angle for Premiere fixed-camera multicam)
    multicam_default_audio_angle: HashMap<String, String>,
    /// True when the source project stores Premiere pixel-native `MotionTransform.scale`
    /// (Premiere Pro / DaVinci Resolve IR) and must be normalized against FCP's Fit conform.
    pixel_native_scale: bool,
}

impl<'a> ResourceRegistry<'a> {
    fn new(project: &'a Project) -> Self {
        let asset_by_id = project
            .media_assets
            .iter()
            .map(|a| (a.id.as_str(), a))
            .collect();
        let asset_by_path = project
            .media_assets
            .iter()
            .filter(|a| !a.path.is_empty())
            .map(|a| (asset_key(&a.path, &a.name), a))
            .collect();
        Self {
            next_res: 1,
            formats: BTreeMap::new(),
            format_order: Vec::new(),
            asset_by_id,
            asset_by_path,
            assets: BTreeMap::new(),
            asset_order: Vec::new(),
            used_as_video: HashSet::new(),
            used_as_audio: HashSet::new(),
            used_as_mono_audio: HashSet::new(),
            seen_audio_channels: HashMap::new(),
            max_audio_channel: HashMap::new(),
            effects: BTreeMap::new(),
            media_seq_ids: HashMap::new(),
            media_seq_start_tc: HashMap::new(),
            multicam_angles: HashMap::new(),
            multicam_default_audio_angle: HashMap::new(),
            pixel_native_scale: matches!(
                project.source_format,
                NleFormat::PremierePro | NleFormat::DaVinciResolve | NleFormat::FinalCutPro
            ),
        }
    }

    fn alloc_res_id(&mut self) -> String {
        let id = format!("r{}", self.next_res);
        self.next_res += 1;
        id
    }

    fn ensure_format(&mut self, width: u32, height: u32, fps: Rational) -> String {
        let w = if width == 0 { 1920 } else { width };
        let h = if height == 0 { 1080 } else { height };
        let key = FormatKey {
            width: w,
            height: h,
            fps_num: fps.num,
            fps_den: fps.den,
        };
        if let Some((id, _)) = self.formats.get(&key) {
            return id.clone();
        }
        let id = self.alloc_res_id();
        self.formats.insert(key.clone(), (id.clone(), fps));
        self.format_order.push((key, id.clone(), fps));
        id
    }

    fn note_clip_usage(&mut self, clip: &Clip, is_video: bool, track_audio_channels: u32) {
        let key = asset_key(&clip.media_path, &clip.name);
        if is_video {
            self.used_as_video.insert(key);
        } else {
            if track_audio_channels == 1 {
                self.used_as_mono_audio.insert(key.clone());
            }
            if clip.audio_channel > 0 {
                self.seen_audio_channels
                    .entry(key.clone())
                    .or_default()
                    .insert(clip.audio_channel);
                let entry = self.max_audio_channel.entry(key.clone()).or_insert(0);
                *entry = (*entry).max(clip.audio_channel);
            }
            self.used_as_audio.insert(key);
        }
    }

    fn lookup_asset_for_clip(&self, clip: &Clip) -> Option<&RegisteredAsset> {
        if !clip.media_id.is_empty()
            && let Some(ma) = self.asset_by_id.get(clip.media_id.as_str())
        {
            let mkey = asset_key(&ma.path, &ma.name);
            if let Some(reg) = self.assets.get(&mkey) {
                return Some(reg);
            }
        }
        let key = asset_key(&clip.media_path, &clip.name);
        self.assets.get(&key)
    }

    fn ensure_asset_for_clip(&mut self, clip: &Clip) -> String {
        let key = asset_key(&clip.media_path, &clip.name);
        let matched = self
            .asset_by_id
            .get(clip.media_id.as_str())
            .copied()
            .or_else(|| self.asset_by_path.get(&key).copied());

        if let Some(ma) = matched {
            let rid = self.ensure_asset_from_media_asset(ma);
            let mkey = asset_key(&ma.path, &ma.name);
            if let Some(existing) = self.assets.get_mut(&mkey) {
                let needed_dur = clip.source_out_frame.max(1);
                if existing.media_kind != MediaKind::Image && needed_dur > existing.duration_frames
                {
                    existing.duration_frames = needed_dur;
                }
            }
            return rid;
        }

        if let Some(existing) = self.assets.get_mut(&key) {
            // Only compare source_out_frame (which is in asset FPS, not timeline FPS)
            let needed_dur = clip.source_out_frame.max(1);
            if existing.media_kind != MediaKind::Image && needed_dur > existing.duration_frames {
                existing.duration_frames = needed_dur;
            }
            return existing.res_id.clone();
        }

        let is_video = clip.media_kind != MediaKind::Audio || self.used_as_video.contains(&key);
        let is_audio = clip.media_kind != MediaKind::Image
            && (clip.media_kind == MediaKind::Audio || self.used_as_audio.contains(&key));
        let format_id = if is_video {
            Some(self.ensure_format(clip.source_width, clip.source_height, clip.source_fps))
        } else {
            None
        };
        let rid = self.alloc_res_id();
        let dur_frames = if clip.media_kind == MediaKind::Image {
            0
        } else {
            clip.source_out_frame.max(clip.duration_frames()).max(1)
        };
        let observed_max_ch = self.max_audio_channel.get(&key).copied().unwrap_or(0);
        let has_discrete_channels = self
            .seen_audio_channels
            .get(&key)
            .map(|s| s.len() > 1)
            .unwrap_or(false);
        let audio_channels = if is_audio {
            observed_max_ch.max(2)
        } else {
            0
        };
        let mono_audio_sources = is_audio
            && audio_channels > 1
            && (self.used_as_mono_audio.contains(&key) || has_discrete_channels);
        let reg = RegisteredAsset {
            res_id: rid.clone(),
            name: clip.name.clone(),
            path: if clip.media_path.is_empty() {
                clip.name.clone()
            } else {
                clip.media_path.clone()
            },
            proxy_path: None,
            media_kind: clip.media_kind,
            format_id,
            fps: clip.source_fps,
            start_tc_frame: 0,
            duration_frames: dur_frames,
            has_video: is_video,
            has_audio: is_audio,
            audio_channels,
            mono_audio_sources,
            audio_sample_rate: if is_audio { 48_000 } else { 0 },
            standard_metadata: BTreeMap::new(),
            markers: Vec::new(),
        };
        self.asset_order.push(key.clone());
        self.assets.insert(key, reg);
        rid
    }

    fn ensure_asset_from_media_asset(&mut self, ma: &MediaAsset) -> String {
        let key = asset_key(&ma.path, &ma.name);
        if let Some(existing) = self.assets.get(&key) {
            return existing.res_id.clone();
        }
        let has_video = ma.media_kind != MediaKind::Audio
            && (ma.width > 0
                || ma.height > 0
                || self.used_as_video.contains(&key)
                || ma.media_kind == MediaKind::Video
                || ma.media_kind == MediaKind::Image);
        let has_audio = ma.media_kind != MediaKind::Image
            && (ma.media_kind == MediaKind::Audio
                || ma.audio_channels > 0
                || self.used_as_audio.contains(&key));
        let format_id = if has_video {
            Some(self.ensure_format(ma.width, ma.height, ma.frame_rate))
        } else {
            None
        };
        let rid = self.alloc_res_id();
        let dur_frames = if ma.media_kind == MediaKind::Image {
            0
        } else {
            ma.duration_frames.max(1)
        };
        let observed_max_ch = self.max_audio_channel.get(&key).copied().unwrap_or(0);
        let has_discrete_channels = self
            .seen_audio_channels
            .get(&key)
            .map(|s| s.len() > 1)
            .unwrap_or(false);
        let audio_channels = if has_audio {
            ma.audio_channels.max(observed_max_ch).max(1)
        } else {
            0
        };
        let mono_audio_sources = has_audio
            && audio_channels > 1
            && (self.used_as_mono_audio.contains(&key) || has_discrete_channels);
        let reg = RegisteredAsset {
            res_id: rid.clone(),
            name: ma.name.clone(),
            path: if ma.path.is_empty() {
                ma.name.clone()
            } else {
                ma.path.clone()
            },
            proxy_path: ma
                .proxy_path
                .as_deref()
                .map(str::trim)
                .filter(|p| !p.is_empty())
                .map(str::to_string),
            media_kind: ma.media_kind,
            format_id,
            fps: ma.frame_rate,
            start_tc_frame: ma.source_tc_frame.max(0),
            duration_frames: dur_frames,
            has_video,
            has_audio,
            audio_channels,
            mono_audio_sources,
            audio_sample_rate: if has_audio {
                if ma.audio_sample_rate > 0 {
                    ma.audio_sample_rate
                } else {
                    48_000
                }
            } else {
                0
            },
            // Only standard editorial metadata — never custom/third-party MAM metadata!
            standard_metadata: ma.metadata.clone(),
            markers: ma.markers.clone(),
        };
        self.asset_order.push(key.clone());
        self.assets.insert(key, reg);
        rid
    }

    fn ensure_transition_effect(&mut self, tr: &Transition) -> String {
        let (canonical_name, uid) = resolve_fcp_transition_effect(tr);
        let key = format!("{canonical_name}|{uid}");
        if let Some(e) = self.effects.get(&key) {
            return e.res_id.clone();
        }
        let rid = self.alloc_res_id();
        self.effects.insert(
            key,
            RegisteredEffect {
                res_id: rid.clone(),
                name: canonical_name.to_string(),
                uid: uid.to_string(),
            },
        );
        rid
    }

    fn ensure_clip_filter_effect(&mut self, eff: &nle_core::EffectInstance) -> Option<String> {
        let uid = extract_fcp_filter_uid(eff)?;
        let name = if eff.display_name.is_empty() {
            uid.to_string()
        } else {
            eff.display_name.clone()
        };
        let key = format!("{name}|{uid}");
        if let Some(e) = self.effects.get(&key) {
            return Some(e.res_id.clone());
        }
        let rid = self.alloc_res_id();
        self.effects.insert(
            key,
            RegisteredEffect {
                res_id: rid.clone(),
                name,
                uid: uid.to_string(),
            },
        );
        Some(rid)
    }

    fn clip_filter_effect_id(&self, eff: &nle_core::EffectInstance) -> Option<(&str, &str)> {
        let uid = extract_fcp_filter_uid(eff)?;
        let name = if eff.display_name.is_empty() {
            uid
        } else {
            eff.display_name.as_str()
        };
        let key = format!("{name}|{uid}");
        self.effects
            .get(&key)
            .map(|e| (e.res_id.as_str(), e.name.as_str()))
    }

    fn ensure_audio_transition_effect(&mut self) -> String {
        let key = format!("Audio Crossfade|{FCP_AUDIO_CROSSFADE_UID}");
        if let Some(e) = self.effects.get(&key) {
            return e.res_id.clone();
        }
        let rid = self.alloc_res_id();
        self.effects.insert(
            key,
            RegisteredEffect {
                res_id: rid.clone(),
                name: "Audio Crossfade".to_string(),
                uid: FCP_AUDIO_CROSSFADE_UID.to_string(),
            },
        );
        rid
    }

    fn ensure_basic_title_effect(&mut self) -> String {
        let key = format!("Basic Title|{FCP_BASIC_TITLE_UID}");
        if let Some(e) = self.effects.get(&key) {
            return e.res_id.clone();
        }
        let rid = self.alloc_res_id();
        self.effects.insert(
            key,
            RegisteredEffect {
                res_id: rid.clone(),
                name: "Basic Title".to_string(),
                uid: FCP_BASIC_TITLE_UID.to_string(),
            },
        );
        rid
    }

    fn basic_title_effect_id(&self) -> Option<&str> {
        let key = format!("Basic Title|{FCP_BASIC_TITLE_UID}");
        self.effects.get(&key).map(|e| e.res_id.as_str())
    }

    fn ensure_adjustment_layer_effect(&mut self) -> String {
        let key = format!("Adjustment Clip|{FCP_ADJUSTMENT_CLIP_UID}");
        if let Some(e) = self.effects.get(&key) {
            return e.res_id.clone();
        }
        let rid = self.alloc_res_id();
        self.effects.insert(
            key,
            RegisteredEffect {
                res_id: rid.clone(),
                name: "Adjustment Clip".to_string(),
                uid: FCP_ADJUSTMENT_CLIP_UID.to_string(),
            },
        );
        rid
    }

    fn adjustment_layer_effect_id(&self) -> Option<&str> {
        let key = format!("Adjustment Clip|{FCP_ADJUSTMENT_CLIP_UID}");
        self.effects.get(&key).map(|e| e.res_id.as_str())
    }

    fn ensure_solid_color_effect(&mut self) -> String {
        self.ensure_named_effect("Custom", FCP_SOLID_COLOR_UID)
    }

    fn solid_color_effect_id(&self) -> Option<&str> {
        self.named_effect_id("Custom", FCP_SOLID_COLOR_UID)
    }

    fn ensure_named_effect(&mut self, name: &str, uid: &str) -> String {
        let key = format!("{name}|{uid}");
        if let Some(e) = self.effects.get(&key) {
            return e.res_id.clone();
        }
        let rid = self.alloc_res_id();
        self.effects.insert(
            key,
            RegisteredEffect {
                res_id: rid.clone(),
                name: name.to_string(),
                uid: uid.to_string(),
            },
        );
        rid
    }

    fn named_effect_id(&self, name: &str, uid: &str) -> Option<&str> {
        let key = format!("{name}|{uid}");
        self.effects.get(&key).map(|e| e.res_id.as_str())
    }

    fn ensure_color_adjustments_effect(&mut self) -> String {
        self.ensure_named_effect(
            "Color Adjustments",
            super::color::FCP_COLOR_ADJUSTMENTS_UID,
        )
    }

    fn color_adjustments_effect_id(&self) -> Option<&str> {
        self.named_effect_id(
            "Color Adjustments",
            super::color::FCP_COLOR_ADJUSTMENTS_UID,
        )
    }

    fn ensure_color_curves_effect(&mut self) -> String {
        self.ensure_named_effect("Color Curves", super::color::FCP_COLOR_CURVES_UID)
    }

    fn color_curves_effect_id(&self) -> Option<&str> {
        self.named_effect_id("Color Curves", super::color::FCP_COLOR_CURVES_UID)
    }

    fn ensure_hue_sat_curves_effect(&mut self) -> String {
        self.ensure_named_effect(
            "Hue/Saturation Curves",
            super::color::FCP_HUE_SAT_CURVES_UID,
        )
    }

    fn hue_sat_curves_effect_id(&self) -> Option<&str> {
        self.named_effect_id(
            "Hue/Saturation Curves",
            super::color::FCP_HUE_SAT_CURVES_UID,
        )
    }

    fn clip_frame_dims(&self, clip: &Clip, seq: &Sequence) -> (u32, u32) {
        if clip.source_kind == ClipSourceKind::Media {
            if clip.source_width > 0 && clip.source_height > 0 {
                return (clip.source_width, clip.source_height);
            }
            let ma = self
                .asset_by_id
                .get(clip.media_id.as_str())
                .copied()
                .or_else(|| {
                    let key = asset_key(&clip.media_path, &clip.name);
                    self.asset_by_path.get(&key).copied()
                });
            if let Some(a) = ma
                && a.width > 0
                && a.height > 0
            {
                return (a.width, a.height);
            }
        }
        (seq.width.max(1), seq.height.max(1))
    }

    fn audio_transition_effect_id(&self) -> Option<(&str, &str)> {
        let key = format!("Audio Crossfade|{FCP_AUDIO_CROSSFADE_UID}");
        self.effects
            .get(&key)
            .map(|e| (e.res_id.as_str(), e.name.as_str()))
    }

    fn transition_effect_id(&self, tr: &Transition) -> Option<(&str, &str)> {
        let (canonical_name, uid) = resolve_fcp_transition_effect(tr);
        let key = format!("{canonical_name}|{uid}");
        self.effects
            .get(&key)
            .map(|e| (e.res_id.as_str(), e.name.as_str()))
    }

    fn register_media_sequence(&mut self, seq: &Sequence) {
        if self.media_seq_ids.contains_key(&seq.id) {
            return;
        }
        let rid = self.alloc_res_id();
        self.media_seq_ids.insert(seq.id.clone(), rid);
        self.media_seq_start_tc.insert(
            seq.id.clone(),
            FcpTime::from_frames(seq.start_tc_frame.max(0), seq.frame_rate),
        );
        if seq.kind == SequenceKind::MulticamClip {
            let angles: Vec<(String, String)> = seq
                .video_tracks
                .iter()
                .enumerate()
                .map(|(i, t)| (t.name.clone(), format!("angle-{}", i + 1)))
                .collect();
            // Determine default active audio angle (first video angle with unmuted audio,
            // defaulting to angle-1).
            let mut link_to_angle: HashMap<&str, usize> = HashMap::new();
            for (ai, vt) in seq.video_tracks.iter().enumerate() {
                for c in &vt.clips {
                    if let Some(lg) = c.link_group_id.as_deref() {
                        link_to_angle.entry(lg).or_insert(ai);
                    }
                }
            }
            let default_audio_idx = seq
                .audio_tracks
                .iter()
                .enumerate()
                .find(|(_, at)| !at.muted && at.enabled && !at.clips.is_empty())
                .map(|(i, at)| {
                    at.clips
                        .first()
                        .and_then(|c| c.link_group_id.as_deref())
                        .and_then(|lg| link_to_angle.get(lg).copied())
                        .unwrap_or(i.min(angles.len().saturating_sub(1)))
                })
                .unwrap_or(0);
            if let Some((_, aid)) = angles.get(default_audio_idx) {
                self.multicam_default_audio_angle
                    .insert(seq.id.clone(), aid.clone());
            }
            self.multicam_angles.insert(seq.id.clone(), angles);
        }
    }

    fn format_id_for(&self, width: u32, height: u32, fps: Rational) -> &str {
        let w = if width == 0 { 1920 } else { width };
        let h = if height == 0 { 1080 } else { height };
        let key = FormatKey {
            width: w,
            height: h,
            fps_num: fps.num,
            fps_den: fps.den,
        };
        self.formats
            .get(&key)
            .map(|(id, _)| id.as_str())
            .unwrap_or("r1")
    }

    fn write_formats_xml(&self, xml: &mut String) {
        for (key, id, fps) in &self.format_order {
            let frame_dur = FcpTime::from_frames(1, *fps).to_fcpxml_string();
            let name_attr = fcpxml_format_name(key.width, key.height, *fps)
                .map(|n| format!(" name=\"{n}\""))
                .unwrap_or_default();
            xml.push_str(&format!(
                "    <format id=\"{id}\"{name_attr} frameDuration=\"{frame_dur}\" width=\"{}\" height=\"{}\"/>\n",
                key.width, key.height
            ));
        }
    }

    fn write_assets_xml(&self, xml: &mut String) {
        for key in &self.asset_order {
            let a = &self.assets[key];
            let start_str = FcpTime::from_frames(a.start_tc_frame, a.fps).to_fcpxml_string();
            let dur_str = if a.media_kind == MediaKind::Image {
                "0s".to_string()
            } else {
                FcpTime::from_frames(a.duration_frames.max(1), a.fps).to_fcpxml_string()
            };
            let has_v = if a.has_video { "1" } else { "0" };
            let has_a = if a.has_audio { "1" } else { "0" };

            xml.push_str(&format!(
                "    <asset id=\"{}\" name=\"{}\" start=\"{start_str}\" duration=\"{dur_str}\" hasVideo=\"{has_v}\"",
                a.res_id,
                xml_escape(&a.name)
            ));
            if let Some(fid) = &a.format_id {
                xml.push_str(&format!(" format=\"{fid}\""));
            }
            xml.push_str(&format!(" hasAudio=\"{has_a}\""));
            if a.has_audio {
                let sample_rate = if a.audio_sample_rate > 0 {
                    a.audio_sample_rate
                } else {
                    48_000
                };
                if a.mono_audio_sources {
                    xml.push_str(&format!(
                        " audioSources=\"{}\" audioChannels=\"1\" audioRate=\"{sample_rate}\"",
                        a.audio_channels.max(1)
                    ));
                } else {
                    xml.push_str(&format!(
                        " audioSources=\"1\" audioChannels=\"{}\" audioRate=\"{sample_rate}\"",
                        a.audio_channels.max(1)
                    ));
                }
            }
            xml.push_str(">\n");
            let src_url = path_to_file_url(&a.path);
            xml.push_str(&format!(
                "      <media-rep kind=\"original-media\" src=\"{}\"/>\n",
                xml_escape(&src_url)
            ));
            if let Some(ref ppath) = a.proxy_path {
                let proxy_url = path_to_file_url(ppath);
                xml.push_str(&format!(
                    "      <media-rep kind=\"proxy-media\" src=\"{}\"/>\n",
                    xml_escape(&proxy_url)
                ));
            }
            write_standard_asset_metadata_xml(&a.standard_metadata, xml);
            xml.push_str("    </asset>\n");
        }
    }

    fn write_effects_xml(&self, xml: &mut String) {
        for fx in self.effects.values() {
            xml.push_str(&format!(
                "    <effect id=\"{}\" name=\"{}\" uid=\"{}\"/>\n",
                fx.res_id,
                xml_escape(&fx.name),
                xml_escape(&fx.uid)
            ));
        }
    }

    fn write_event_browser_clips_xml(&self, options: &ConversionOptions, xml: &mut String) {
        for key in &self.asset_order {
            let a = &self.assets[key];
            let note = options
                .fcp_note_mapping
                .format_for_fcp(&a.standard_metadata);
            let is_favorite = a
                .standard_metadata
                .get("Good Take")
                .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "true" | "1" | "yes"));
            let is_rejected = a
                .standard_metadata
                .get("Hide")
                .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "true" | "1" | "yes"));
            let keywords: Vec<String> = a
                .standard_metadata
                .get("Keywords")
                .map(|raw| {
                    raw.split([',', ';'])
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let has_markers = options.include_markers && !a.markers.is_empty();
            let has_browser_annotations = note.is_some()
                || is_favorite
                || is_rejected
                || !keywords.is_empty()
                || has_markers
                || !a.standard_metadata.is_empty();
            if !options.include_unused_media && !has_browser_annotations {
                continue;
            }

            let start_time = FcpTime::from_frames(a.start_tc_frame, a.fps);
            let dur_frames = if a.media_kind == MediaKind::Image {
                100
            } else {
                a.duration_frames.max(1)
            };
            let dur_time = FcpTime::from_frames(dur_frames, a.fps);
            let start_str = start_time.to_fcpxml_string();
            let dur_str = dur_time.to_fcpxml_string();
            let tc_fmt = if a.fps.is_ntsc() && a.fps.timebase() >= 30 {
                "DF"
            } else {
                "NDF"
            };

            let mut children = String::new();
            // FCPXML 1.11 DTD order inside <asset-clip>:
            // 1. <note> (first)
            if let Some(ref note_text) = note {
                children.push_str(&format!("        <note>{}</note>\n", xml_escape(note_text)));
            }
            // 2. %marker_item;* (<marker>, <chapter-marker>, <rating>, <keyword>)
            if has_markers {
                for m in &a.markers {
                    let m_start = FcpTime::from_frames(a.start_tc_frame + m.frame.max(0), a.fps);
                    write_marker_element(m, m_start, a.fps, 8, &mut children);
                    if !m.keywords.is_empty() {
                        let m_dur = FcpTime::from_frames(m.duration_frames.max(1), a.fps);
                        let ms_str = m_start.to_fcpxml_string();
                        let md_str = m_dur.to_fcpxml_string();
                        for kw in &m.keywords {
                            let trimmed = kw.trim();
                            if !trimmed.is_empty() {
                                children.push_str(&format!(
                                    "        <keyword start=\"{ms_str}\" duration=\"{md_str}\" value=\"{}\"/>\n",
                                    xml_escape(trimmed)
                                ));
                            }
                        }
                    }
                }
            }
            if is_favorite {
                children.push_str(&format!(
                    "        <rating start=\"{start_str}\" duration=\"{dur_str}\" value=\"favorite\"/>\n"
                ));
            }
            if is_rejected {
                children.push_str(&format!(
                    "        <rating start=\"{start_str}\" duration=\"{dur_str}\" value=\"rejected\"/>\n"
                ));
            }
            for kw in &keywords {
                children.push_str(&format!(
                    "        <keyword start=\"{start_str}\" duration=\"{dur_str}\" value=\"{}\"/>\n",
                    xml_escape(kw)
                ));
            }
            // 3. <metadata> (last)
            write_standard_asset_metadata_xml_indented(&a.standard_metadata, "        ", &mut children);

            xml.push_str(&format!(
                "      <asset-clip ref=\"{}\" name=\"{}\" duration=\"{dur_str}\"",
                a.res_id,
                xml_escape(&a.name)
            ));
            if a.start_tc_frame > 0 {
                xml.push_str(&format!(" start=\"{start_str}\""));
            }
            if let Some(ref fid) = a.format_id {
                xml.push_str(&format!(" format=\"{fid}\""));
            }
            xml.push_str(&format!(" tcFormat=\"{tc_fmt}\""));
            if children.is_empty() {
                xml.push_str("/>\n");
            } else {
                xml.push_str(">\n");
                xml.push_str(&children);
                xml.push_str("      </asset-clip>\n");
            }
        }
    }
}

fn asset_key(path: &str, name: &str) -> String {
    if path.is_empty() {
        name.to_string()
    } else {
        path.to_string()
    }
}

fn write_standard_asset_metadata_xml(meta: &BTreeMap<String, String>, xml: &mut String) {
    write_standard_asset_metadata_xml_indented(meta, "      ", xml);
}

fn write_standard_asset_metadata_xml_indented(
    meta: &BTreeMap<String, String>,
    indent: &str,
    xml: &mut String,
) {
    let mut entries = Vec::new();
    for (k, v) in meta {
        if v.trim().is_empty() {
            continue;
        }
        let fcp_key = match k.as_str() {
            "Tape Name" => Some("com.apple.proapps.studio.reel"),
            "Scene" => Some("com.apple.proapps.studio.scene"),
            "Shot" => Some("com.apple.proapps.studio.shot"),
            "Take" => Some("com.apple.proapps.studio.take"),
            "Camera #" => Some("com.apple.proapps.mio.cameraName"),
            "Angle" => Some("com.apple.proapps.mio.cameraAngle"),
            "Comments" => Some("com.apple.proapps.spotlight.kMDItemFinderComment"),
            "Description" => Some("com.apple.proapps.share.description"),
            _ => None,
        };
        if let Some(fk) = fcp_key {
            entries.push((fk, v.as_str()));
        }
    }
    if entries.is_empty() {
        return;
    }
    xml.push_str(&format!("{indent}<metadata>\n"));
    for (fk, val) in entries {
        xml.push_str(&format!(
            "{indent}  <md key=\"{fk}\" value=\"{}\"/>\n",
            xml_escape(val)
        ));
    }
    xml.push_str(&format!("{indent}</metadata>\n"));
}

// ── Sequence & Spine Serialization ──────────────────────────────────────

struct SpineSlot<'a> {
    start_frame: i64,
    end_frame: i64,
    /// Anchor item's local `start` time (used to compute connected clip & marker offsets).
    local_start: FcpTime,
    kind: SpineSlotKind<'a>,
    connected: Vec<ConnectedItem<'a>>,
    captions: Vec<ConnectedCaption<'a>>,
    markers: Vec<&'a Marker>,
}

struct ConnectedCaption<'a> {
    lane: i32,
    track: &'a SubtitleTrack,
    cue: &'a SubtitleCue,
}

#[derive(Clone, Copy)]
struct EmbeddedAudioChannel<'a> {
    clip: &'a Clip,
    track_channels: u32,
    track_name: &'a str,
    bus_name: Option<&'a str>,
}

enum SpineSlotKind<'a> {
    Gap,
    Clip {
        clip: &'a Clip,
        has_embedded_audio: bool,
        embedded_audio: Vec<EmbeddedAudioChannel<'a>>,
    },
}

struct ConnectedItem<'a> {
    lane: i32,
    clip: &'a Clip,
    is_audio_only: bool,
    audio_track_channels: u32,
    has_embedded_audio: bool,
    embedded_audio: Vec<EmbeddedAudioChannel<'a>>,
}

fn write_multicam_media_resource(
    seq: &Sequence,
    mid: &str,
    res: &ResourceRegistry<'_>,
    options: &ConversionOptions,
    xml: &mut String,
    stats: &mut WriteStats,
) {
    let fmt_id = res.format_id_for(seq.width, seq.height, seq.frame_rate);
    let tc_start = FcpTime::from_frames(seq.start_tc_frame.max(0), seq.frame_rate);
    let tc_format = fcpxml_tc_format(seq.frame_rate);
    xml.push_str(&format!(
        "    <media id=\"{mid}\" name=\"{}\">\n",
        xml_escape(&seq.name)
    ));
    xml.push_str(&format!(
        "      <multicam format=\"{fmt_id}\" tcStart=\"{}\" tcFormat=\"{tc_format}\">\n",
        tc_start.to_fcpxml_string()
    ));

    let angles = res.multicam_angles.get(&seq.id);
    for (idx, vtrack) in seq.video_tracks.iter().enumerate() {
        let (angle_name, angle_id) = angles
            .and_then(|a| a.get(idx))
            .map(|(n, id)| (n.as_str(), id.as_str()))
            .unwrap_or((vtrack.name.as_str(), "angle-1"));
        xml.push_str(&format!(
            "        <mc-angle name=\"{}\" angleID=\"{angle_id}\">\n",
            xml_escape(angle_name)
        ));
        let mut sorted: Vec<&Clip> = vtrack.clips.iter().collect();
        sorted.sort_by_key(|c| c.start_frame);
        let mut cursor = 0i64;
        for clip in sorted {
            if clip.start_frame > cursor {
                let gap_off = tc_start + FcpTime::from_frames(cursor, seq.frame_rate);
                let gap_dur = FcpTime::from_frames(clip.start_frame - cursor, seq.frame_rate);
                xml.push_str(&format!(
                    "          <gap name=\"Gap\" offset=\"{}\" duration=\"{}\"/>\n",
                    gap_off.to_fcpxml_string(),
                    gap_dur.to_fcpxml_string()
                ));
            }
            let off = tc_start + FcpTime::from_frames(clip.start_frame.max(0), seq.frame_rate);
            write_clip_element(
                clip,
                off,
                None,
                false,
                0,
                true,
                &[],
                seq,
                res,
                options,
                &[],
                &[],
                &[],
                10,
                xml,
                stats,
            );
            cursor = clip.end_frame.max(cursor);
        }
        xml.push_str("        </mc-angle>\n");
    }

    xml.push_str("      </multicam>\n");
    xml.push_str("    </media>\n");
}

fn write_sequence_element(
    seq: &Sequence,
    res: &ResourceRegistry<'_>,
    options: &ConversionOptions,
    indent: usize,
    xml: &mut String,
    stats: &mut WriteStats,
) {
    let pad = " ".repeat(indent);
    let fmt_id = res.format_id_for(seq.width, seq.height, seq.frame_rate);
    let total_dur = seq.computed_duration_frames().max(1);
    let dur_str = FcpTime::from_frames(total_dur, seq.frame_rate).to_fcpxml_string();
    let tc_start = FcpTime::from_frames(seq.start_tc_frame.max(0), seq.frame_rate);
    let tc_start_str = tc_start.to_fcpxml_string();
    let tc_format = fcpxml_tc_format(seq.frame_rate);

    xml.push_str(&format!(
        "{pad}<sequence format=\"{fmt_id}\" duration=\"{dur_str}\" tcStart=\"{tc_start_str}\" tcFormat=\"{tc_format}\" audioLayout=\"stereo\" audioRate=\"48k\">\n"
    ));
    xml.push_str(&format!("{pad}  <spine>\n"));

    // Match video clips to paired in-sync audio clips so embedded audio stays natively attached
    // to the video <asset-clip> on the magnetic timeline (using audioStart/audioDuration +
    // per-channel <audio-channel-source> for J/L-cuts, disabled channels, and per-channel
    // volume/fades) instead of detaching onto separate <audio> lanes.
    let mut embedded_audio_ids: HashSet<(usize, usize)> = HashSet::new();
    let mut video_embedded_audio: HashMap<(usize, usize), Vec<EmbeddedAudioChannel<'_>>> =
        HashMap::new();

    for (vt_idx, vtrack) in seq.video_tracks.iter().enumerate() {
        for (vc_idx, vclip) in vtrack.clips.iter().enumerate() {
            if !matches!(
                vclip.source_kind,
                ClipSourceKind::Media
                    | ClipSourceKind::CompoundClip
                    | ClipSourceKind::MulticamClip
                    | ClipSourceKind::NestedSequence
            ) {
                continue;
            }
            type MatchedAudioClip<'a> = (usize, usize, &'a Clip, u32, &'a str, Option<&'a str>);
            let mut matching_audio: Vec<MatchedAudioClip<'_>> = Vec::new();
            let mut claimed_channels: HashSet<u32> = HashSet::new();
            let speed = if vclip.speed_percent.abs() > 1e-3 {
                vclip.speed_percent / 100.0
            } else {
                1.0
            };
            let sync_tol_sec = (2.0 / seq.frame_rate.as_f64().max(1.0))
                .max(2.0 / vclip.source_fps.as_f64().max(1.0));
            let bus_names: HashMap<&str, &str> = seq
                .audio_buses
                .iter()
                .map(|b| (b.id.as_str(), b.name.as_str()))
                .collect();

            for (at_idx, atrack) in seq.audio_tracks.iter().enumerate() {
                let tr_bus_name = atrack
                    .output_bus_id
                    .as_deref()
                    .and_then(|id| bus_names.get(id).copied());
                for (ac_idx, aclip) in atrack.clips.iter().enumerate() {
                    if embedded_audio_ids.contains(&(at_idx, ac_idx)) {
                        continue;
                    }
                    let same_link =
                        vclip.link_group_id.is_some() && vclip.link_group_id == aclip.link_group_id;
                    let same_media = vclip.source_kind == aclip.source_kind
                        && ((vclip.source_kind == ClipSourceKind::Media
                            && asset_key(&vclip.media_path, &vclip.name)
                                == asset_key(&aclip.media_path, &aclip.name))
                            || (vclip.source_kind.is_nested_container()
                                && vclip.media_id == aclip.media_id));
                    if !same_media {
                        continue;
                    }
                    let same_speed = (vclip.speed_percent - aclip.speed_percent).abs() < 0.01
                        && vclip.reversed == aclip.reversed
                        && vclip.speed_keyframes.len() == aclip.speed_keyframes.len();
                    if !same_speed {
                        continue;
                    }

                    let can_attach = if vclip.source_kind == ClipSourceKind::Media {
                        let overlaps_video = aclip.start_frame < vclip.end_frame
                            && aclip.end_frame > vclip.start_frame;
                        if !same_link && !overlaps_video {
                            false
                        } else {
                            let tl_delta_sec = (aclip.start_frame - vclip.start_frame) as f64
                                / seq.frame_rate.as_f64().max(1.0);
                            let v_src_sec =
                                vclip.source_in_frame as f64 / vclip.source_fps.as_f64().max(1.0);
                            let a_src_sec =
                                aclip.source_in_frame as f64 / aclip.source_fps.as_f64().max(1.0);
                            let in_sync =
                                ((a_src_sec - v_src_sec) - tl_delta_sec * speed).abs() <= sync_tol_sec;
                            in_sync
                                && (same_link
                                    || vclip.link_group_id.is_none()
                                    || aclip.link_group_id.is_none())
                        }
                    } else {
                        // Nested containers (<ref-clip>/<mc-clip>): require matching clip bounds
                        vclip.start_frame == aclip.start_frame
                            && vclip.end_frame == aclip.end_frame
                            && vclip.source_in_frame == aclip.source_in_frame
                            && (same_link || vclip.link_group_id.is_none())
                    };

                    if can_attach {
                        let ch = aclip.audio_channel.max(1);
                        if claimed_channels.insert(ch) {
                            matching_audio.push((
                                at_idx,
                                ac_idx,
                                aclip,
                                atrack.audio_channels.max(1),
                                atrack.name.as_str(),
                                tr_bus_name,
                            ));
                        }
                    }
                }
            }
            if !matching_audio.is_empty() {
                matching_audio.sort_by_key(|(_, _, c, _, _, _)| c.audio_channel.max(1));
                let mut channels = Vec::with_capacity(matching_audio.len());
                for (at_idx, ac_idx, aclip, track_channels, track_name, bus_name) in matching_audio
                {
                    embedded_audio_ids.insert((at_idx, ac_idx));
                    stats.audio_clips_converted += 1;
                    channels.push(EmbeddedAudioChannel {
                        clip: aclip,
                        track_channels,
                        track_name,
                        bus_name,
                    });
                }
                video_embedded_audio.insert((vt_idx, vc_idx), channels);
            }
        }
    }

    // Build primary spine slots from V1 + gaps covering [0, total_dur]
    let mut slots: Vec<SpineSlot<'_>> = Vec::new();
    let mut cursor = 0i64;
    if let Some(v1) = seq.video_tracks.first() {
        let mut indexed: Vec<(usize, &Clip)> = v1.clips.iter().enumerate().collect();
        indexed.sort_by_key(|(_, c)| c.start_frame);

        for (vc_idx, clip) in indexed {
            let clip_start = clip.start_frame.max(0);
            let clip_end = clip.end_frame.max(clip_start + 1);
            if clip_start > cursor {
                slots.push(SpineSlot {
                    start_frame: cursor,
                    end_frame: clip_start,
                    local_start: FcpTime::ZERO,
                    kind: SpineSlotKind::Gap,
                    connected: Vec::new(),
                    captions: Vec::new(),
                    markers: Vec::new(),
                });
            }
            let local_start = clip_local_start_time(clip, res);
            let emb_audio = video_embedded_audio
                .remove(&(0, vc_idx))
                .unwrap_or_default();
            slots.push(SpineSlot {
                start_frame: clip_start,
                end_frame: clip_end,
                local_start,
                kind: SpineSlotKind::Clip {
                    clip,
                    has_embedded_audio: !emb_audio.is_empty(),
                    embedded_audio: emb_audio,
                },
                connected: Vec::new(),
                captions: Vec::new(),
                markers: Vec::new(),
            });
            cursor = clip_end.max(cursor);
            stats.video_clips_converted += 1;
        }
    }
    if cursor < total_dur || slots.is_empty() {
        slots.push(SpineSlot {
            start_frame: cursor,
            end_frame: total_dur.max(cursor + 1),
            local_start: FcpTime::ZERO,
            kind: SpineSlotKind::Gap,
            connected: Vec::new(),
            captions: Vec::new(),
            markers: Vec::new(),
        });
    }

    // Anchor V2+ clips onto positive lanes (lane = vt_idx)
    for (vt_idx, vtrack) in seq.video_tracks.iter().enumerate().skip(1) {
        let lane = vt_idx as i32;
        for (vc_idx, clip) in vtrack.clips.iter().enumerate() {
            let slot_idx = find_anchor_slot(&slots, clip.start_frame.max(0));
            let emb_audio = video_embedded_audio
                .remove(&(vt_idx, vc_idx))
                .unwrap_or_default();
            slots[slot_idx].connected.push(ConnectedItem {
                lane,
                clip,
                is_audio_only: false,
                audio_track_channels: 0,
                has_embedded_audio: !emb_audio.is_empty(),
                embedded_audio: emb_audio,
            });
            stats.video_clips_converted += 1;
        }
    }

    // Anchor remaining (non-embedded) audio clips onto negative lanes (lane = -(at_idx + 1))
    for (at_idx, atrack) in seq.audio_tracks.iter().enumerate() {
        let lane = -((at_idx as i32) + 1);
        for (ac_idx, clip) in atrack.clips.iter().enumerate() {
            if embedded_audio_ids.contains(&(at_idx, ac_idx)) {
                continue;
            }
            let slot_idx = find_anchor_slot(&slots, clip.start_frame.max(0));
            slots[slot_idx].connected.push(ConnectedItem {
                lane,
                clip,
                is_audio_only: true,
                audio_track_channels: atrack.audio_channels,
                has_embedded_audio: true,
                embedded_audio: Vec::new(),
            });
            stats.audio_clips_converted += 1;
        }
    }

    // Anchor subtitle / caption cues onto high positive lanes above video tracks
    let caption_base_lane = (seq.video_tracks.len().max(1) as i32) + 1;
    for (st_idx, strack) in seq.subtitle_tracks.iter().enumerate() {
        let lane = caption_base_lane + (st_idx as i32);
        for cue in &strack.cues {
            if cue.duration_frames() <= 0 || cue.text.trim().is_empty() {
                continue;
            }
            let slot_idx = find_anchor_slot(&slots, cue.start_frame.max(0));
            slots[slot_idx].captions.push(ConnectedCaption {
                lane,
                track: strack,
                cue,
            });
        }
    }

    // Anchor sequence markers onto overlapping primary spine slots
    if options.include_markers {
        for m in &seq.markers {
            let slot_idx = find_anchor_slot(&slots, m.frame.max(0));
            slots[slot_idx].markers.push(m);
        }
    }

    // Drop an empty trailing gap when connected clips/audio extend past V1's last clip —
    // in Final Cut Pro connected items can overhang the end of the primary spine without
    // a trailing <gap> (and an extraneous gap after a tail transition triggers FCP warnings).
    if slots.len() > 1
        && let Some(last) = slots.last()
        && matches!(last.kind, SpineSlotKind::Gap)
        && last.connected.is_empty()
        && last.captions.is_empty()
        && last.markers.is_empty()
    {
        slots.pop();
    }

    // Index V1 and A1 transitions by cut point (including head fade-ins at s_idx == 0 and tail fade-outs!)
    let v1_transitions: &[Transition] = seq
        .video_tracks
        .first()
        .map(|t| t.transitions.as_slice())
        .unwrap_or(&[]);
    let a1_transitions: &[Transition] = seq
        .audio_tracks
        .first()
        .map(|t| t.transitions.as_slice())
        .unwrap_or(&[]);
    let mut emitted_v_tr: HashSet<usize> = HashSet::new();
    let mut emitted_a_tr: HashSet<usize> = HashSet::new();

    for (s_idx, slot) in slots.iter().enumerate() {
        let cut_frame = slot.start_frame;
        for (tr_idx, tr) in v1_transitions.iter().enumerate() {
            if emitted_v_tr.contains(&tr_idx) {
                continue;
            }
            let matches_head = s_idx == 0 && tr.start_frame <= cut_frame && tr.alignment == "start";
            let matches_cut = s_idx > 0 && tr.start_frame <= cut_frame && tr.end_frame >= cut_frame;
            if matches_head || matches_cut {
                let paired_audio = a1_transitions.iter().enumerate().find_map(|(a_idx, atr)| {
                    if emitted_a_tr.contains(&a_idx) {
                        return None;
                    }
                    let a_head =
                        s_idx == 0 && atr.start_frame <= cut_frame && atr.alignment == "start";
                    let a_cut =
                        s_idx > 0 && atr.start_frame <= cut_frame && atr.end_frame >= cut_frame;
                    if (matches_head && a_head) || (matches_cut && a_cut) {
                        Some((a_idx, atr))
                    } else {
                        None
                    }
                });
                let include_audio = if let Some((a_idx, _)) = paired_audio {
                    emitted_a_tr.insert(a_idx);
                    true
                } else {
                    false
                };
                let channels = if include_audio {
                    TransitionChannels::VideoAndAudio(tr)
                } else {
                    TransitionChannels::VideoOnly(tr)
                };
                write_transition_element(channels, tc_start, seq.frame_rate, res, indent + 4, xml);
                emitted_v_tr.insert(tr_idx);
            }
        }
        // Emit any standalone A1 audio transition at this cut that didn't pair with a V1 transition
        for (a_idx, atr) in a1_transitions.iter().enumerate() {
            if emitted_a_tr.contains(&a_idx) {
                continue;
            }
            let a_head = s_idx == 0 && atr.start_frame <= cut_frame && atr.alignment == "start";
            let a_cut = s_idx > 0 && atr.start_frame <= cut_frame && atr.end_frame >= cut_frame;
            if a_head || a_cut {
                write_transition_element(
                    TransitionChannels::AudioOnly(atr),
                    tc_start,
                    seq.frame_rate,
                    res,
                    indent + 4,
                    xml,
                );
                emitted_a_tr.insert(a_idx);
            }
        }

        let slot_offset = tc_start + FcpTime::from_frames(slot.start_frame, seq.frame_rate);
        match &slot.kind {
            SpineSlotKind::Gap => {
                let dur = FcpTime::from_frames(
                    (slot.end_frame - slot.start_frame).max(1),
                    seq.frame_rate,
                );
                if slot.connected.is_empty() && slot.captions.is_empty() && slot.markers.is_empty()
                {
                    xml.push_str(&format!(
                        "{pad}    <gap name=\"Gap\" offset=\"{}\" start=\"0s\" duration=\"{}\"/>\n",
                        slot_offset.to_fcpxml_string(),
                        dur.to_fcpxml_string()
                    ));
                } else {
                    xml.push_str(&format!(
                        "{pad}    <gap name=\"Gap\" offset=\"{}\" start=\"0s\" duration=\"{}\">\n",
                        slot_offset.to_fcpxml_string(),
                        dur.to_fcpxml_string()
                    ));
                    for conn in &slot.connected {
                        let rel_off = slot.local_start
                            + FcpTime::from_frames(
                                conn.clip.start_frame - slot.start_frame,
                                seq.frame_rate,
                            );
                        write_clip_element(
                            conn.clip,
                            rel_off,
                            Some(conn.lane),
                            conn.is_audio_only,
                            conn.audio_track_channels,
                            conn.has_embedded_audio,
                            &conn.embedded_audio,
                            seq,
                            res,
                            options,
                            &[],
                            &[],
                            &[],
                            indent + 6,
                            xml,
                            stats,
                        );
                    }
                    for cap in &slot.captions {
                        let rel_off = slot.local_start
                            + FcpTime::from_frames(
                                cap.cue.start_frame - slot.start_frame,
                                seq.frame_rate,
                            );
                        write_caption_element(cap, rel_off, seq.frame_rate, indent + 6, xml, stats);
                    }
                    for m in &slot.markers {
                        let m_start = slot.local_start
                            + FcpTime::from_frames(m.frame - slot.start_frame, seq.frame_rate);
                        write_marker_element(m, m_start, seq.frame_rate, indent + 6, xml);
                        stats.markers_written += 1;
                    }
                    xml.push_str(&format!("{pad}    </gap>\n"));
                }
            }
            SpineSlotKind::Clip {
                clip,
                has_embedded_audio,
                embedded_audio,
            } => {
                write_clip_element(
                    clip,
                    slot_offset,
                    None,
                    false,
                    0,
                    *has_embedded_audio,
                    embedded_audio,
                    seq,
                    res,
                    options,
                    &slot.connected,
                    &slot.captions,
                    &slot.markers,
                    indent + 4,
                    xml,
                    stats,
                );
            }
        }
    }

    // Emit any trailing V1/A1 fade-out transitions at the end of the spine
    // (only transitions touching the spine tail; mid-clip unmatched transitions would be out-of-order).
    let last_end = slots.last().map(|s| s.end_frame).unwrap_or(0);
    for (tr_idx, tr) in v1_transitions.iter().enumerate() {
        if !emitted_v_tr.contains(&tr_idx)
            && last_end > 0
            && tr.start_frame <= last_end
            && tr.end_frame >= last_end.saturating_sub(1)
        {
            let paired_audio = a1_transitions.iter().enumerate().find(|(a_idx, atr)| {
                !emitted_a_tr.contains(a_idx)
                    && ((atr.end_frame - tr.end_frame).abs() <= 1
                        || (atr.start_frame < tr.end_frame && tr.start_frame < atr.end_frame))
            });
            let include_audio = if let Some((a_idx, _)) = paired_audio {
                emitted_a_tr.insert(a_idx);
                true
            } else {
                false
            };
            let channels = if include_audio {
                TransitionChannels::VideoAndAudio(tr)
            } else {
                TransitionChannels::VideoOnly(tr)
            };
            write_transition_element(channels, tc_start, seq.frame_rate, res, indent + 4, xml);
            emitted_v_tr.insert(tr_idx);
        }
    }
    for (a_idx, atr) in a1_transitions.iter().enumerate() {
        if !emitted_a_tr.contains(&a_idx)
            && last_end > 0
            && atr.start_frame <= last_end
            && atr.end_frame >= last_end.saturating_sub(1)
        {
            write_transition_element(
                TransitionChannels::AudioOnly(atr),
                tc_start,
                seq.frame_rate,
                res,
                indent + 4,
                xml,
            );
            emitted_a_tr.insert(a_idx);
        }
    }

    xml.push_str(&format!("{pad}  </spine>\n"));
    xml.push_str(&format!("{pad}</sequence>\n"));
}

/// Resolve an IR multicam `active_angle` string (e.g. `"Camera 2"`, `"Angle 2"`, `"V2"`,
/// `"angle-2"`, or exact track name) against the registered `(angle_name, angle_id)` list.
fn resolve_fcpxml_angle_id<'a>(angles: &'a [(String, String)], wanted: &str) -> Option<&'a str> {
    let trimmed = wanted.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some((_, id)) = angles
        .iter()
        .find(|(name, id)| name.eq_ignore_ascii_case(trimmed) || id.eq_ignore_ascii_case(trimmed))
    {
        return Some(id.as_str());
    }
    let lower = trimmed.to_ascii_lowercase();
    let num_str = lower
        .strip_prefix("camera ")
        .or_else(|| lower.strip_prefix("angle "))
        .or_else(|| lower.strip_prefix("angle-"))
        .or_else(|| lower.strip_prefix("cam "))
        .or_else(|| lower.strip_prefix("camera"))
        .or_else(|| lower.strip_prefix("angle"))
        .or_else(|| lower.strip_prefix('v'))
        .or_else(|| lower.strip_prefix('a'))
        .unwrap_or(lower.as_str())
        .trim();
    if let Ok(one_based) = num_str.parse::<usize>()
        && one_based >= 1
    {
        return angles.get(one_based - 1).map(|(_, id)| id.as_str());
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn write_clip_element(
    clip: &Clip,
    offset: FcpTime,
    lane: Option<i32>,
    is_audio_only: bool,
    audio_track_channels: u32,
    has_embedded_audio: bool,
    embedded_audio: &[EmbeddedAudioChannel<'_>],
    seq: &Sequence,
    res: &ResourceRegistry<'_>,
    options: &ConversionOptions,
    connected: &[ConnectedItem<'_>],
    captions: &[ConnectedCaption<'_>],
    seq_markers: &[&Marker],
    indent: usize,
    xml: &mut String,
    stats: &mut WriteStats,
) {
    let pad = " ".repeat(indent);
    let dur = FcpTime::from_frames(clip.duration_frames().max(1), seq.frame_rate);
    let local_start = clip_local_start_time(clip, res);
    let lane_attr = lane.map(|l| format!(" lane=\"{l}\"")).unwrap_or_default();
    let enabled_attr = if clip.enabled { "" } else { " enabled=\"0\"" };

    let (tag, ref_id, mc_angle_id, disable_audio_on_av_asset) = match clip.source_kind {
        ClipSourceKind::Title => {
            let Some(eid) = res.basic_title_effect_id() else {
                return;
            };
            ("title", eid, None, false)
        }
        ClipSourceKind::AdjustmentLayer => {
            let Some(eid) = res.adjustment_layer_effect_id() else {
                return;
            };
            ("video", eid, None, false)
        }
        ClipSourceKind::SolidColor => {
            let Some(eid) = res.solid_color_effect_id() else {
                return;
            };
            ("video", eid, None, false)
        }
        ClipSourceKind::CompoundClip | ClipSourceKind::NestedSequence => {
            if let Some(mid) = res.media_seq_ids.get(&clip.media_id) {
                ("ref-clip", mid.as_str(), None, false)
            } else if let Some(reg) = res.lookup_asset_for_clip(clip) {
                ("asset-clip", reg.res_id.as_str(), None, false)
            } else {
                return;
            }
        }
        ClipSourceKind::MulticamClip => {
            if let Some(mid) = res.media_seq_ids.get(&clip.media_id) {
                let angle_id = res.multicam_angles.get(&clip.media_id).and_then(|angles| {
                    clip.active_angle
                        .as_deref()
                        .and_then(|wanted| resolve_fcpxml_angle_id(angles, wanted))
                        .or_else(|| angles.first().map(|(_, id)| id.as_str()))
                });
                ("mc-clip", mid.as_str(), angle_id, false)
            } else if let Some(reg) = res.lookup_asset_for_clip(clip) {
                ("asset-clip", reg.res_id.as_str(), None, false)
            } else {
                return;
            }
        }
        ClipSourceKind::Media => {
            let Some(reg) = res.lookup_asset_for_clip(clip) else {
                return;
            };
            if is_audio_only {
                // FCPXML 1.11: audio-only reference to an A/V (or audio) asset MUST use <audio>,
                // because <asset-clip> does not support srcEnable="audio" and would import video.
                ("audio", reg.res_id.as_str(), None, false)
            } else {
                let mute_av_audio = !has_embedded_audio && reg.has_video && reg.has_audio;
                ("asset-clip", reg.res_id.as_str(), None, mute_av_audio)
            }
        }
    };

    let asset_reg = res.lookup_asset_for_clip(clip);
    let total_asset_ch = asset_reg.map(|a| a.audio_channels).unwrap_or(2).max(1);
    let asset_start = asset_reg
        .map(|a| FcpTime::from_frames(a.start_tc_frame, a.fps))
        .unwrap_or(FcpTime::ZERO);
    let asset_end = asset_reg.and_then(|a| {
        if a.media_kind == MediaKind::Image || a.duration_frames <= 0 {
            None
        } else {
            Some(asset_start + FcpTime::from_frames(a.duration_frames, a.fps))
        }
    });

    let is_retimed = (clip.speed_percent - 100.0).abs() > 0.05
        || clip.reversed
        || clip.speed_keyframes.len() > 2;

    // Compute clamped per-channel source ranges and overall audio envelope for attached audio
    // on <asset-clip> (supports J/L-cut split edits via audioStart/audioDuration + per-channel
    // <audio-channel-source>).
    let mut channel_ranges: Vec<(EmbeddedAudioChannel<'_>, FcpTime, FcpTime)> =
        Vec::with_capacity(embedded_audio.len());
    if tag == "asset-clip" && !embedded_audio.is_empty() {
        for &emb in embedded_audio {
            if is_retimed {
                if emb.clip.start_frame == clip.start_frame && emb.clip.end_frame == clip.end_frame
                {
                    channel_ranges.push((emb, local_start, dur));
                } else {
                    let raw_start = local_start
                        + FcpTime::from_frames(
                            emb.clip.start_frame - clip.start_frame,
                            seq.frame_rate,
                        );
                    let c_dur =
                        FcpTime::from_frames(emb.clip.duration_frames().max(1), seq.frame_rate);
                    channel_ranges.push((emb, raw_start, c_dur));
                }
                continue;
            }
            let raw_start = local_start
                + FcpTime::from_frames(emb.clip.start_frame - clip.start_frame, seq.frame_rate);
            let raw_end =
                raw_start + FcpTime::from_frames(emb.clip.duration_frames().max(1), seq.frame_rate);
            let c_start = if raw_start.as_seconds() < asset_start.as_seconds() {
                asset_start
            } else {
                raw_start
            };
            let mut c_end = if let Some(ae) = asset_end {
                if raw_end.as_seconds() > ae.as_seconds() {
                    ae
                } else {
                    raw_end
                }
            } else {
                raw_end
            };
            if c_end.as_seconds() <= c_start.as_seconds() {
                c_end = c_start + FcpTime::from_frames(1, seq.frame_rate);
            }
            channel_ranges.push((emb, c_start, c_end - c_start));
        }
    }

    let use_channel_sources = tag == "asset-clip"
        && !channel_ranges.is_empty()
        && (channel_ranges.len() > 1
            || channel_ranges.iter().any(|(e, _, _)| !e.clip.enabled)
            || (total_asset_ch > 1 && channel_ranges[0].0.track_channels < total_asset_ch));

    let mut audio_env_start = local_start;
    let mut audio_env_dur = dur;
    let mut audio_timing_attrs = String::new();
    if tag == "asset-clip" && !channel_ranges.is_empty() {
        let mut min_start: Option<FcpTime> = None;
        let mut max_end: Option<FcpTime> = None;
        for (emb, c_start, c_dur) in &channel_ranges {
            if !emb.clip.enabled {
                continue;
            }
            let c_end = *c_start + *c_dur;
            min_start = Some(match min_start {
                Some(prev) if prev.as_seconds() <= c_start.as_seconds() => prev,
                _ => *c_start,
            });
            max_end = Some(match max_end {
                Some(prev) if prev.as_seconds() >= c_end.as_seconds() => prev,
                _ => c_end,
            });
        }
        if let (Some(ms), Some(me)) = (min_start, max_end)
            && me.as_seconds() > ms.as_seconds()
        {
            audio_env_start = ms;
            audio_env_dur = me - ms;
            if audio_env_start != local_start || audio_env_dur != dur {
                audio_timing_attrs = format!(
                    " audioStart=\"{}\" audioDuration=\"{}\"",
                    audio_env_start.to_fcpxml_string(),
                    audio_env_dur.to_fcpxml_string()
                );
            }
        }
    }

    let src_ch_attr = if tag == "audio" {
        let max_ch = total_asset_ch;
        let ch = clip.audio_channel.clamp(1, max_ch);
        if max_ch == 1 {
            " srcCh=\"1\"".to_string()
        } else if audio_track_channels == 1 && clip.audio_channel > 0 {
            // Mono track explicitly selecting a single channel from a multi-channel asset
            format!(" srcCh=\"{ch}\"")
        } else if audio_track_channels > 1 && audio_track_channels < max_ch {
            let start = ch;
            let end = (start + audio_track_channels - 1).min(max_ch);
            let list: Vec<String> = (start..=end).map(|c| c.to_string()).collect();
            format!(" srcCh=\"{}\"", list.join(", "))
        } else {
            // Stereo / full-width multi-channel track: omit srcCh so FCP uses all asset channels
            String::new()
        }
    } else {
        String::new()
    };

    let role_attr = if clip.source_kind == ClipSourceKind::AdjustmentLayer {
        " role=\"adjustments\""
    } else {
        ""
    };
    let src_enable_attr = if tag == "ref-clip" {
        if is_audio_only {
            " srcEnable=\"audio\""
        } else if !has_embedded_audio {
            " srcEnable=\"video\""
        } else {
            ""
        }
    } else {
        ""
    };

    xml.push_str(&format!(
        "{pad}<{tag} ref=\"{ref_id}\"{lane_attr} offset=\"{}\" name=\"{}\" start=\"{}\" duration=\"{}\"{role_attr}{src_enable_attr}{audio_timing_attrs}{src_ch_attr}{enabled_attr}>\n",
        offset.to_fcpxml_string(),
        xml_escape(&clip.name),
        local_start.to_fcpxml_string(),
        dur.to_fcpxml_string(),
    ));

    let cpad = " ".repeat(indent + 2);
    // Per FCPXML 1.11 DTD, <title> requires (param*, text*, text-style-def*, note?, adjust-*, ...)
    if clip.source_kind == ClipSourceKind::Title {
        let td = clip.title_data.as_ref();
        let text = td.map(|t| t.text.as_str()).unwrap_or(&clip.name);
        let default_style = TextStyle::default();
        let style = td.map(|t| &t.style).unwrap_or(&default_style);
        let ts_id = stats.alloc_text_style_id("ts", &clip.id);
        write_fcpxml_text_and_style_def(text, style, &ts_id, &cpad, xml);
    } else if clip.source_kind == ClipSourceKind::SolidColor
        && let Some(sc) = clip.solid_color.as_ref()
        && sc.color_rgb != [0, 0, 0]
    {
        let r = sc.color_rgb[0] as f64 / 255.0;
        let g = sc.color_rgb[1] as f64 / 255.0;
        let b = sc.color_rgb[2] as f64 / 255.0;
        xml.push_str(&format!(
            "{cpad}<param name=\"Color\" key=\"9999/999166631/999166633/5/999166767/2\" value=\"{r:.6} {g:.6} {b:.6}\"/>\n"
        ));
    }
    let is_mc_clip = tag == "mc-clip";
    // Per FCPXML 1.11 DTD, <mc-clip> places video intrinsic params and <filter-video> inside <mc-source>,
    // whereas <asset-clip> and <ref-clip> place them directly under the clip element.
    let mut mc_video_inner = String::new();
    let v_indent_pad = if is_mc_clip {
        " ".repeat(indent + 4)
    } else {
        cpad.clone()
    };

    // 1. Retiming (<timeMap>)
    if is_retimed {
        write_timemap_element(clip, local_start, dur, seq.frame_rate, res, &cpad, xml);
    }

    // 2. Crop (<adjust-crop>), 3. Transform (<adjust-transform>), 4. Opacity/Blend (<adjust-blend>)
    if !is_audio_only {
        let xml: &mut String = if is_mc_clip { &mut mc_video_inner } else { xml };
        let cpad = &v_indent_pad;
        let m = &clip.motion;
        let aspect = if seq.height > 0 {
            seq.width as f64 / seq.height as f64
        } else {
            16.0 / 9.0
        };
        let has_crop_kfs = m.crop_left_keyframes.len() > 1
            || m.crop_right_keyframes.len() > 1
            || m.crop_top_keyframes.len() > 1
            || m.crop_bottom_keyframes.len() > 1;
        if has_crop_kfs
            || m.crop_left.abs() > 1e-4
            || m.crop_right.abs() > 1e-4
            || m.crop_top.abs() > 1e-4
            || m.crop_bottom.abs() > 1e-4
        {
            xml.push_str(&format!("{cpad}<adjust-crop mode=\"trim\">\n"));
            if has_crop_kfs {
                xml.push_str(&format!(
                    "{cpad}  <trim-rect left=\"{:.4}\" right=\"{:.4}\" top=\"{:.4}\" bottom=\"{:.4}\">\n",
                    m.crop_left * aspect,
                    m.crop_right * aspect,
                    m.crop_top,
                    m.crop_bottom
                ));
                let crop_curves: [(&str, &[nle_core::ScalarKeyframe], f64); 4] = [
                    ("left", &m.crop_left_keyframes, aspect),
                    ("right", &m.crop_right_keyframes, aspect),
                    ("top", &m.crop_top_keyframes, 1.0),
                    ("bottom", &m.crop_bottom_keyframes, 1.0),
                ];
                for (name, kfs, scale) in crop_curves {
                    if kfs.len() > 1 {
                        xml.push_str(&format!(
                            "{cpad}    <param name=\"{name}\">\n{cpad}      <keyframeAnimation>\n"
                        ));
                        for kf in kfs {
                            let t = fcpxml_kf_time(local_start, kf.time_sec, seq.frame_rate);
                            xml.push_str(&format!(
                                "{cpad}        <keyframe time=\"{}\" value=\"{:.4}\"/>\n",
                                t.to_fcpxml_string(),
                                kf.value * scale
                            ));
                        }
                        xml.push_str(&format!(
                            "{cpad}      </keyframeAnimation>\n{cpad}    </param>\n"
                        ));
                    }
                }
                xml.push_str(&format!("{cpad}  </trim-rect>\n"));
            } else {
                xml.push_str(&format!(
                    "{cpad}  <trim-rect left=\"{:.4}\" right=\"{:.4}\" top=\"{:.4}\" bottom=\"{:.4}\"/>\n",
                    m.crop_left * aspect,
                    m.crop_right * aspect,
                    m.crop_top,
                    m.crop_bottom
                ));
            }
            xml.push_str(&format!("{cpad}</adjust-crop>\n"));
        }

        // 2b. Corner Pin (<adjust-corners>)
        if let Some(cp) = m.corner_pin.filter(|c| {
            !c.is_identity()
                && [
                    c.bot_left.0,
                    c.bot_left.1,
                    c.top_left.0,
                    c.top_left.1,
                    c.top_right.0,
                    c.top_right.1,
                    c.bot_right.0,
                    c.bot_right.1,
                ]
                .into_iter()
                .all(f64::is_finite)
        }) {
            xml.push_str(&format!(
                "{cpad}<adjust-corners botLeft=\"{:.6} {:.6}\" topLeft=\"{:.6} {:.6}\" topRight=\"{:.6} {:.6}\" botRight=\"{:.6} {:.6}\"/>\n",
                cp.bot_left.0,
                cp.bot_left.1,
                cp.top_left.0,
                cp.top_left.1,
                cp.top_right.0,
                cp.top_right.1,
                cp.bot_right.0,
                cp.bot_right.1,
            ));
        }

        // 3. Transform (<adjust-transform>)
        // Final Cut Pro defaults to Spatial Conform = Fit (scale="1 1" fits source into sequence),
        // whereas canonical MotionTransform.scale uses Premiere pixel-native percent (e.g. 50% fits
        // 4K into 1080p). Normalize scale by the source-to-sequence fit ratio so cross-resolution
        // clips (4K media / 4K nested / 4K multicam in 1080p) do not double-shrink in FCP.
        let fit = if res.pixel_native_scale
            && clip.source_width > 0
            && clip.source_height > 0
            && seq.width > 0
            && seq.height > 0
        {
            (seq.width as f64 / clip.source_width as f64)
                .min(seq.height as f64 / clip.source_height as f64)
                .max(1e-6)
        } else {
            1.0
        };
        let norm_sx = (m.scale / 100.0) / fit;
        let norm_sy = (m.scale_y.unwrap_or(m.scale) / 100.0) / fit;
        let has_transform_kfs = m.position_keyframes.len() > 1
            || m.scale_keyframes.len() > 1
            || m.scale_y_keyframes.len() > 1
            || m.rotation_keyframes.len() > 1
            || m.anchor_keyframes.len() > 1;
        let has_transform = (norm_sx - 1.0).abs() > 1e-4
            || (norm_sy - 1.0).abs() > 1e-4
            || m.position_x.abs() > 1e-4
            || m.position_y.abs() > 1e-4
            || m.rotation.abs() > 1e-4
            || m.anchor_x.abs() > 1e-4
            || m.anchor_y.abs() > 1e-4
            || m.flip_h
            || m.flip_v
            || has_transform_kfs;
        if has_transform {
            let sx_sign = if m.flip_h { -1.0 } else { 1.0 };
            let sy_sign = if m.flip_v { -1.0 } else { 1.0 };
            let sx = norm_sx * sx_sign;
            let sy = norm_sy * sy_sign;
            let px = m.position_x * aspect * 100.0;
            let py = m.position_y * 100.0;
            let rot = -m.rotation; // IR CW-positive -> FCPXML CCW-positive
            let mut attrs = format!("position=\"{px:.4} {py:.4}\" scale=\"{sx:.4} {sy:.4}\"");
            if rot.abs() > 1e-4 {
                attrs.push_str(&format!(" rotation=\"{rot:.3}\""));
            }
            if m.anchor_x.abs() > 1e-4 || m.anchor_y.abs() > 1e-4 {
                let ax = m.anchor_x * aspect * 100.0;
                let ay = -m.anchor_y * 100.0;
                attrs.push_str(&format!(" anchor=\"{ax:.4} {ay:.4}\""));
            }
            if !has_transform_kfs {
                xml.push_str(&format!("{cpad}<adjust-transform {attrs}/>\n"));
            } else {
                xml.push_str(&format!("{cpad}<adjust-transform {attrs}>\n"));
                if m.position_keyframes.len() > 1 {
                    xml.push_str(&format!(
                        "{cpad}  <param name=\"position\">\n{cpad}    <keyframeAnimation>\n"
                    ));
                    for kf in &m.position_keyframes {
                        let t = fcpxml_kf_time(local_start, kf.time_sec, seq.frame_rate);
                        let kx = kf.x * aspect * 100.0;
                        let ky = kf.y * 100.0;
                        xml.push_str(&format!(
                            "{cpad}      <keyframe time=\"{}\" value=\"{kx:.4} {ky:.4}\"/>\n",
                            t.to_fcpxml_string()
                        ));
                    }
                    xml.push_str(&format!(
                        "{cpad}    </keyframeAnimation>\n{cpad}  </param>\n"
                    ));
                }
                if m.scale_keyframes.len() > 1 || m.scale_y_keyframes.len() > 1 {
                    let mut times: Vec<f64> = m
                        .scale_keyframes
                        .iter()
                        .chain(m.scale_y_keyframes.iter())
                        .map(|kf| kf.time_sec)
                        .filter(|t| t.is_finite())
                        .collect();
                    times.sort_by(|a, b| a.total_cmp(b));
                    times.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
                    let sample_scalar = |kfs: &[nle_core::ScalarKeyframe], t: f64, fallback: f64| -> f64 {
                        if kfs.is_empty() {
                            return fallback;
                        }
                        if t <= kfs[0].time_sec {
                            return kfs[0].value;
                        }
                        for w in kfs.windows(2) {
                            if t <= w[1].time_sec {
                                let dt = w[1].time_sec - w[0].time_sec;
                                if dt.abs() < 1e-9 {
                                    return w[1].value;
                                }
                                let frac = (t - w[0].time_sec) / dt;
                                return w[0].value + (w[1].value - w[0].value) * frac;
                            }
                        }
                        kfs.last().map(|k| k.value).unwrap_or(fallback)
                    };
                    let base_y = m.scale_y.unwrap_or(m.scale);
                    xml.push_str(&format!(
                        "{cpad}  <param name=\"scale\">\n{cpad}    <keyframeAnimation>\n"
                    ));
                    for t_sec in times {
                        let t = fcpxml_kf_time(local_start, t_sec, seq.frame_rate);
                        let vx = sample_scalar(&m.scale_keyframes, t_sec, m.scale);
                        let vy = if m.scale_y_keyframes.is_empty() {
                            if m.scale_y.is_some() { base_y } else { vx }
                        } else {
                            sample_scalar(&m.scale_y_keyframes, t_sec, base_y)
                        };
                        let ksx = ((vx / 100.0) / fit) * sx_sign;
                        let ksy = ((vy / 100.0) / fit) * sy_sign;
                        xml.push_str(&format!(
                            "{cpad}      <keyframe time=\"{}\" value=\"{ksx:.4} {ksy:.4}\"/>\n",
                            t.to_fcpxml_string()
                        ));
                    }
                    xml.push_str(&format!(
                        "{cpad}    </keyframeAnimation>\n{cpad}  </param>\n"
                    ));
                }
                if m.rotation_keyframes.len() > 1 {
                    xml.push_str(&format!(
                        "{cpad}  <param name=\"rotation\">\n{cpad}    <keyframeAnimation>\n"
                    ));
                    for kf in &m.rotation_keyframes {
                        let t = fcpxml_kf_time(local_start, kf.time_sec, seq.frame_rate);
                        xml.push_str(&format!(
                            "{cpad}      <keyframe time=\"{}\" value=\"{:.3}\"/>\n",
                            t.to_fcpxml_string(),
                            -kf.value
                        ));
                    }
                    xml.push_str(&format!(
                        "{cpad}    </keyframeAnimation>\n{cpad}  </param>\n"
                    ));
                }
                if m.anchor_keyframes.len() > 1 {
                    xml.push_str(&format!(
                        "{cpad}  <param name=\"anchor\">\n{cpad}    <keyframeAnimation>\n"
                    ));
                    for kf in &m.anchor_keyframes {
                        let t = fcpxml_kf_time(local_start, kf.time_sec, seq.frame_rate);
                        let kax = kf.x * aspect * 100.0;
                        let kay = -kf.y * 100.0;
                        xml.push_str(&format!(
                            "{cpad}      <keyframe time=\"{}\" value=\"{kax:.4} {kay:.4}\"/>\n",
                            t.to_fcpxml_string()
                        ));
                    }
                    xml.push_str(&format!(
                        "{cpad}    </keyframeAnimation>\n{cpad}  </param>\n"
                    ));
                }
                xml.push_str(&format!("{cpad}</adjust-transform>\n"));
            }
        }

        // 4. Opacity & Blend Mode (<adjust-blend>)
        let has_opacity = (clip.opacity - 100.0).abs() > 1e-3;
        let has_opacity_kfs = clip.opacity_keyframes.len() > 1;
        let has_video_fades = clip.fade_in_frames > 0 || clip.fade_out_frames > 0;
        let has_blend = !clip.blend_mode.is_normal();
        if has_opacity || has_opacity_kfs || has_video_fades || has_blend {
            let amt = (clip.opacity / 100.0).clamp(0.0, 1.0);
            let mut attrs = String::new();
            if has_opacity || has_opacity_kfs {
                attrs.push_str(&format!(" amount=\"{amt:.4}\""));
            }
            if has_blend {
                attrs.push_str(&format!(" mode=\"{}\"", clip.blend_mode.to_fcpxml_mode()));
            }
            if !has_opacity_kfs && !has_video_fades {
                xml.push_str(&format!("{cpad}<adjust-blend{attrs}/>\n"));
            } else {
                xml.push_str(&format!("{cpad}<adjust-blend{attrs}>\n"));
                xml.push_str(&format!("{cpad}  <param name=\"amount\">\n"));
                if clip.fade_in_frames > 0 {
                    let fd = FcpTime::from_frames(clip.fade_in_frames, seq.frame_rate);
                    xml.push_str(&format!(
                        "{cpad}    <fadeIn type=\"easeIn\" duration=\"{}\"/>\n",
                        fd.to_fcpxml_string()
                    ));
                }
                if clip.fade_out_frames > 0 {
                    let fd = FcpTime::from_frames(clip.fade_out_frames, seq.frame_rate);
                    xml.push_str(&format!(
                        "{cpad}    <fadeOut type=\"easeOut\" duration=\"{}\"/>\n",
                        fd.to_fcpxml_string()
                    ));
                }
                if has_opacity_kfs {
                    xml.push_str(&format!("{cpad}    <keyframeAnimation>\n"));
                    for kf in &clip.opacity_keyframes {
                        let t = fcpxml_kf_time(local_start, kf.time_sec, seq.frame_rate);
                        let val = (kf.value / 100.0).clamp(0.0, 1.0);
                        xml.push_str(&format!(
                            "{cpad}      <keyframe time=\"{}\" value=\"{val:.4}\"/>\n",
                            t.to_fcpxml_string()
                        ));
                    }
                    xml.push_str(&format!("{cpad}    </keyframeAnimation>\n"));
                }
                xml.push_str(&format!("{cpad}  </param>\n"));
                xml.push_str(&format!("{cpad}</adjust-blend>\n"));
            }
        }
    }

    // 4b. Audio Volume & Fade Handles (<adjust-volume>) — follows video intrinsic params per FCPXML DTD.
    // When multi-channel <audio-channel-source> elements are emitted below, each channel carries its own
    // <adjust-volume>/<adjust-panner> instead of duplicating them on the parent <asset-clip>.
    if !use_channel_sources {
        let (audio_src, audio_ref_start) = if is_audio_only {
            (Some(clip), local_start)
        } else {
            (
                embedded_audio.first().map(|e| e.clip),
                if tag == "asset-clip" {
                    audio_env_start
                } else {
                    local_start
                },
            )
        };
        if let Some(ac) = audio_src {
            write_audio_adjustments_xml(ac, audio_ref_start, seq.frame_rate, &cpad, xml);
        }
    }

    // 5. Multicam <mc-source> (contains video intrinsic params + <filter-video> per FCPXML 1.11 DTD)
    if let Some(aid) = mc_angle_id {
        let split_audio_aid: Option<&str> = if !is_audio_only && has_embedded_audio {
            let desired_audio_aid = embedded_audio
                .first()
                .and_then(|e| e.clip.active_angle.as_deref())
                .and_then(|wanted| {
                    res.multicam_angles
                        .get(&clip.media_id)
                        .and_then(|angles| resolve_fcpxml_angle_id(angles, wanted))
                })
                .or_else(|| {
                    if embedded_audio
                        .first()
                        .is_some_and(|e| e.clip.active_angle.is_none())
                    {
                        res.multicam_default_audio_angle
                            .get(&clip.media_id)
                            .map(String::as_str)
                    } else {
                        None
                    }
                });
            desired_audio_aid.filter(|&a| a != aid)
        } else {
            None
        };
        let src_enable = if is_audio_only {
            "audio"
        } else if has_embedded_audio && split_audio_aid.is_none() {
            "all"
        } else {
            "video"
        };
        if !is_audio_only {
            let (clip_w, clip_h) = res.clip_frame_dims(clip, seq);
            let allow_mask_anim = clip.source_kind != ClipSourceKind::AdjustmentLayer;
            for eff in &clip.effects {
                if let Some((fx_rid, fx_name)) = res.clip_filter_effect_id(eff) {
                    write_filter_video_element(
                        eff,
                        fx_rid,
                        fx_name,
                        local_start,
                        seq.frame_rate,
                        clip_w,
                        clip_h,
                        allow_mask_anim,
                        &v_indent_pad,
                        &mut mc_video_inner,
                    );
                }
            }
            stats.grades_attached += write_clip_lumetri_filters(
                clip,
                res,
                local_start,
                seq.frame_rate,
                clip_w,
                clip_h,
                allow_mask_anim,
                &v_indent_pad,
                &mut mc_video_inner,
            );
        }
        if let Some(audio_aid) = split_audio_aid {
            xml.push_str(&format!(
                "{cpad}<mc-source angleID=\"{}\" srcEnable=\"audio\"/>\n",
                xml_escape(audio_aid)
            ));
        }
        if mc_video_inner.is_empty() {
            xml.push_str(&format!(
                "{cpad}<mc-source angleID=\"{}\" srcEnable=\"{src_enable}\"/>\n",
                xml_escape(aid)
            ));
        } else {
            xml.push_str(&format!(
                "{cpad}<mc-source angleID=\"{}\" srcEnable=\"{src_enable}\">\n{mc_video_inner}{cpad}</mc-source>\n",
                xml_escape(aid)
            ));
        }
    }

    // 6. Connected clips & captions anchored to this clip
    for conn in connected {
        let rel_off = local_start
            + FcpTime::from_frames(conn.clip.start_frame - clip.start_frame, seq.frame_rate);
        write_clip_element(
            conn.clip,
            rel_off,
            Some(conn.lane),
            conn.is_audio_only,
            conn.audio_track_channels,
            conn.has_embedded_audio,
            &conn.embedded_audio,
            seq,
            res,
            options,
            &[],
            &[],
            &[],
            indent + 2,
            xml,
            stats,
        );
    }
    for cap in captions {
        let rel_off = local_start
            + FcpTime::from_frames(cap.cue.start_frame - clip.start_frame, seq.frame_rate);
        write_caption_element(cap, rel_off, seq.frame_rate, indent + 2, xml, stats);
    }

    // 7. Sequence markers falling within this clip + clip-level markers
    if options.include_markers {
        for m in seq_markers {
            let m_start =
                local_start + FcpTime::from_frames(m.frame - clip.start_frame, seq.frame_rate);
            write_marker_element(m, m_start, seq.frame_rate, indent + 2, xml);
            stats.markers_written += 1;
        }
        for m in &clip.markers {
            let m_start = local_start + FcpTime::from_frames(m.frame, seq.frame_rate);
            write_marker_element(m, m_start, seq.frame_rate, indent + 2, xml);
            stats.markers_written += 1;
        }
    }

    // 7b. Attached per-channel <audio-channel-source> components (or mute all channels on video-only clips).
    // Per FCPXML 1.11 DTD, <audio-channel-source> follows anchored clips & markers and precedes <filter-video>.
    if tag == "asset-clip" && use_channel_sources {
        let mut by_ch: BTreeMap<u32, (EmbeddedAudioChannel<'_>, FcpTime, FcpTime)> =
            BTreeMap::new();
        for &(emb, c_start, c_dur) in &channel_ranges {
            let ch = emb.clip.audio_channel.clamp(1, total_asset_ch);
            by_ch.entry(ch).or_insert((emb, c_start, c_dur));
        }
        let inner_pad = format!("{cpad}  ");
        let mut ch = 1u32;
        while ch <= total_asset_ch {
            let role = if let Some(&(emb, _, _)) = by_ch.get(&ch) {
                infer_fcp_role_from_track(emb.track_name, emb.bus_name, ch, total_asset_ch > 1)
            } else if total_asset_ch > 1 {
                format!("dialogue.dialogue-{ch}")
            } else {
                "dialogue".to_string()
            };
            let role_esc = xml_escape(&role);
            if let Some(&(emb, c_start, c_dur)) = by_ch.get(&ch) {
                // Only span multiple channels (e.g. "1, 2") when no subsequent channel inside that
                // span has its own discrete audio clip (Premiere Standard tracks report width=2
                // even when holding discrete mono MXF channels on A1..A4).
                let span_clear = emb.track_channels > 1
                    && ch + emb.track_channels - 1 <= total_asset_ch
                    && ((ch + 1)..(ch + emb.track_channels)).all(|c| !by_ch.contains_key(&c));
                let width = if span_clear { emb.track_channels } else { 1 };
                let src_ch = if width == 1 {
                    ch.to_string()
                } else {
                    (ch..ch + width)
                        .map(|c| c.to_string())
                        .collect::<Vec<_>>()
                        .join(", ")
                };
                if !emb.clip.enabled {
                    xml.push_str(&format!(
                        "{cpad}<audio-channel-source srcCh=\"{src_ch}\" role=\"{role_esc}\" active=\"0\"/>\n"
                    ));
                } else {
                    let timing = if c_start != audio_env_start || c_dur != audio_env_dur {
                        format!(
                            " start=\"{}\" duration=\"{}\"",
                            c_start.to_fcpxml_string(),
                            c_dur.to_fcpxml_string()
                        )
                    } else {
                        String::new()
                    };
                    let mut inner = String::new();
                    write_audio_adjustments_xml(
                        emb.clip,
                        c_start,
                        seq.frame_rate,
                        &inner_pad,
                        &mut inner,
                    );
                    if inner.is_empty() {
                        xml.push_str(&format!(
                            "{cpad}<audio-channel-source srcCh=\"{src_ch}\" role=\"{role_esc}\"{timing}/>\n"
                        ));
                    } else {
                        xml.push_str(&format!(
                            "{cpad}<audio-channel-source srcCh=\"{src_ch}\" role=\"{role_esc}\"{timing}>\n{inner}{cpad}</audio-channel-source>\n"
                        ));
                    }
                }
                ch += width;
            } else {
                xml.push_str(&format!(
                    "{cpad}<audio-channel-source srcCh=\"{ch}\" role=\"{role_esc}\" active=\"0\"/>\n"
                ));
                ch += 1;
            }
        }
    } else if tag == "asset-clip" && disable_audio_on_av_asset {
        let is_mono_sources = asset_reg.map(|a| a.mono_audio_sources).unwrap_or(false);
        if total_asset_ch == 2 && !is_mono_sources {
            xml.push_str(&format!(
                "{cpad}<audio-channel-source srcCh=\"1, 2\" role=\"dialogue\" active=\"0\"/>\n"
            ));
        } else if total_asset_ch == 1 {
            xml.push_str(&format!(
                "{cpad}<audio-channel-source srcCh=\"1\" role=\"dialogue\" active=\"0\"/>\n"
            ));
        } else {
            for i in 1..=total_asset_ch {
                xml.push_str(&format!(
                    "{cpad}<audio-channel-source srcCh=\"{i}\" role=\"dialogue.dialogue-{i}\" active=\"0\"/>\n"
                ));
            }
        }
    }

    // 8. Matched native FCP FxPlug / Motion Effect filters (<filter-video> / <filter-video-mask>)
    // Per FCPXML 1.11 DTD, <filter-video> follows connected clips and <marker>s on <asset-clip>/<ref-clip>/<video>
    // (on <mc-clip> it is already emitted inside <mc-source> above).
    if !is_audio_only && !is_mc_clip {
        let (clip_w, clip_h) = res.clip_frame_dims(clip, seq);
        let allow_mask_anim = clip.source_kind != ClipSourceKind::AdjustmentLayer;
        for eff in &clip.effects {
            if let Some((fx_rid, fx_name)) = res.clip_filter_effect_id(eff) {
                write_filter_video_element(
                    eff,
                    fx_rid,
                    fx_name,
                    local_start,
                    seq.frame_rate,
                    clip_w,
                    clip_h,
                    allow_mask_anim,
                    &cpad,
                    xml,
                );
            }
        }
        stats.grades_attached += write_clip_lumetri_filters(
            clip,
            res,
            local_start,
            seq.frame_rate,
            clip_w,
            clip_h,
            allow_mask_anim,
            &cpad,
            xml,
        );
    }

    xml.push_str(&format!("{pad}</{tag}>\n"));
}

fn write_audio_adjustments_xml(
    ac: &Clip,
    ref_start: FcpTime,
    seq_fps: Rational,
    cpad: &str,
    xml: &mut String,
) {
    let has_vol = ac.volume_db.abs() > 1e-3;
    let has_vol_kfs = ac.volume_keyframes.len() > 1;
    let has_fades = ac.fade_in_frames > 0 || ac.fade_out_frames > 0;
    if has_vol || has_vol_kfs || has_fades {
        let amt_str = format_fcpxml_db(ac.volume_db);
        if !has_vol_kfs && !has_fades {
            xml.push_str(&format!("{cpad}<adjust-volume amount=\"{amt_str}\"/>\n"));
        } else {
            xml.push_str(&format!("{cpad}<adjust-volume amount=\"{amt_str}\">\n"));
            xml.push_str(&format!("{cpad}  <param name=\"amount\">\n"));
            if ac.fade_in_frames > 0 {
                let fd = FcpTime::from_frames(ac.fade_in_frames, seq_fps);
                xml.push_str(&format!(
                    "{cpad}    <fadeIn type=\"easeIn\" duration=\"{}\"/>\n",
                    fd.to_fcpxml_string()
                ));
            }
            if ac.fade_out_frames > 0 {
                let fd = FcpTime::from_frames(ac.fade_out_frames, seq_fps);
                xml.push_str(&format!(
                    "{cpad}    <fadeOut type=\"easeOut\" duration=\"{}\"/>\n",
                    fd.to_fcpxml_string()
                ));
            }
            if has_vol_kfs {
                xml.push_str(&format!("{cpad}    <keyframeAnimation>\n"));
                for kf in &ac.volume_keyframes {
                    let t = fcpxml_kf_time(ref_start, kf.time_sec, seq_fps);
                    xml.push_str(&format!(
                        "{cpad}      <keyframe time=\"{}\" value=\"{}\"/>\n",
                        t.to_fcpxml_string(),
                        format_fcpxml_db(kf.value)
                    ));
                }
                xml.push_str(&format!("{cpad}    </keyframeAnimation>\n"));
            }
            xml.push_str(&format!("{cpad}  </param>\n"));
            xml.push_str(&format!("{cpad}</adjust-volume>\n"));
        }
    }
    let has_pan = ac.pan.abs() > 1e-3;
    let has_pan_kfs = ac.pan_keyframes.len() > 1;
    if has_pan || has_pan_kfs {
        let pan_val = ac.pan.clamp(-100.0, 100.0);
        if !has_pan_kfs {
            xml.push_str(&format!("{cpad}<adjust-panner amount=\"{pan_val:.2}\"/>\n"));
        } else {
            xml.push_str(&format!("{cpad}<adjust-panner amount=\"{pan_val:.2}\">\n"));
            xml.push_str(&format!(
                "{cpad}  <param name=\"amount\">\n{cpad}    <keyframeAnimation>\n"
            ));
            for kf in &ac.pan_keyframes {
                let t = fcpxml_kf_time(ref_start, kf.time_sec, seq_fps);
                xml.push_str(&format!(
                    "{cpad}      <keyframe time=\"{}\" value=\"{:.2}\"/>\n",
                    t.to_fcpxml_string(),
                    kf.value.clamp(-100.0, 100.0)
                ));
            }
            xml.push_str(&format!(
                "{cpad}    </keyframeAnimation>\n{cpad}  </param>\n{cpad}</adjust-panner>\n"
            ));
        }
    }
}

fn sanitize_xml_id(raw: &str) -> String {
    let s: String = raw
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    if s.is_empty() { "1".to_string() } else { s }
}

fn write_fcpxml_text_and_style_def(
    text: &str,
    style: &TextStyle,
    ts_id: &str,
    pad: &str,
    xml: &mut String,
) {
    xml.push_str(&format!(
        "{pad}<text>\n{pad}  <text-style ref=\"{ts_id}\">{}</text-style>\n{pad}</text>\n",
        xml_escape(text)
    ));
    let mut attrs = String::new();
    // DaVinci Resolve bundles "Open Sans" privately inside Resolve.app; on macOS without it
    // installed, Final Cut Pro drops the font descriptor and falls back to microscopic 12pt text.
    let (mapped_font, mapped_face) = match style.font_family.as_deref() {
        Some(f) if f.eq_ignore_ascii_case("Open Sans") => {
            let face = match style.font_style.as_deref() {
                Some(fs) if fs.eq_ignore_ascii_case("Semibold") => Some("Medium"),
                other => other,
            };
            (Some("Helvetica Neue"), face)
        }
        other => (other, style.font_style.as_deref()),
    };
    if let Some(f) = mapped_font {
        attrs.push_str(&format!(" font=\"{}\"", xml_escape(f)));
    }
    if let Some(fs) = mapped_face {
        attrs.push_str(&format!(" fontFace=\"{}\"", xml_escape(fs)));
    }
    if let Some(sz) = style.font_size {
        if (sz - sz.round()).abs() < 0.05 {
            attrs.push_str(&format!(" fontSize=\"{}\"", sz.round() as i64));
        } else {
            attrs.push_str(&format!(" fontSize=\"{sz:.1}\""));
        }
    }
    if let Some([r, g, b]) = style.color_rgb {
        attrs.push_str(&format!(
            " fontColor=\"{:.4} {:.4} {:.4} 1\"",
            r as f64 / 255.0,
            g as f64 / 255.0,
            b as f64 / 255.0
        ));
    }
    let align_str = match style.alignment {
        TextAlignment::Left => "left",
        TextAlignment::Center => "center",
        TextAlignment::Right => "right",
    };
    attrs.push_str(&format!(" alignment=\"{align_str}\""));
    if style.shadow_enabled {
        attrs.push_str(" shadowColor=\"0 0 0 0.75\" shadowOffset=\"2 315\"");
    }
    xml.push_str(&format!(
        "{pad}<text-style-def id=\"{ts_id}\">\n{pad}  <text-style{attrs}/>\n{pad}</text-style-def>\n"
    ));
}

fn write_caption_element(
    cap: &ConnectedCaption<'_>,
    offset: FcpTime,
    seq_fps: Rational,
    indent: usize,
    xml: &mut String,
    stats: &mut WriteStats,
) {
    let pad = " ".repeat(indent);
    let cpad = " ".repeat(indent + 2);
    let dur = FcpTime::from_frames(cap.cue.duration_frames().max(1), seq_fps);
    let enabled_attr = if cap.cue.enabled { "" } else { " enabled=\"0\"" };
    let lang = cap
        .track
        .language
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or("en");
    let role = format!("iTT?captionFormat=ITT.{lang}");
    let title = cap
        .cue
        .text
        .lines()
        .next()
        .unwrap_or("Caption")
        .trim();
    xml.push_str(&format!(
        "{pad}<caption lane=\"{}\" offset=\"{}\" name=\"{}\" start=\"0s\" duration=\"{}\" role=\"{}\"{enabled_attr}>\n",
        cap.lane,
        offset.to_fcpxml_string(),
        xml_escape(title),
        dur.to_fcpxml_string(),
        xml_escape(&role),
    ));
    let style = cap.cue.style_override.as_ref().unwrap_or(&cap.track.style);
    let ts_id = stats.alloc_text_style_id("cap", &cap.cue.id);
    write_fcpxml_text_and_style_def(&cap.cue.text, style, &ts_id, &cpad, xml);
    xml.push_str(&format!("{pad}</caption>\n"));
}

fn write_timemap_element(
    clip: &Clip,
    local_start: FcpTime,
    dur: FcpTime,
    seq_fps: Rational,
    res: &ResourceRegistry<'_>,
    pad: &str,
    xml: &mut String,
) {
    let asset_tc = if clip.source_kind == ClipSourceKind::Media {
        res.lookup_asset_for_clip(clip)
            .map(|a| FcpTime::from_frames(a.start_tc_frame, a.fps))
            .unwrap_or(FcpTime::ZERO)
    } else if clip.source_kind.is_nested_container() {
        res.media_seq_start_tc
            .get(&clip.media_id)
            .copied()
            .unwrap_or(FcpTime::ZERO)
    } else {
        FcpTime::ZERO
    };

    let src_in = asset_tc + FcpTime::from_frames(clip.source_in_frame.max(0), clip.source_fps);
    let src_out = asset_tc
        + FcpTime::from_frames(
            clip.source_out_frame.max(clip.source_in_frame + 1),
            clip.source_fps,
        );

    if clip.speed_keyframes.len() > 2 {
        xml.push_str(&format!("{pad}<timeMap>\n"));
        let mut prev_t: Option<FcpTime> = None;
        for (idx, pt) in clip.speed_keyframes.iter().enumerate() {
            let is_endpoint = idx == 0 || idx + 1 == clip.speed_keyframes.len();
            let t_frames = (pt.timeline_sec * seq_fps.as_f64()).round() as i64;
            let mut t_time = FcpTime::from_frames(t_frames.max(0), seq_fps);
            if let Some(prev) = prev_t
                && t_time <= prev
            {
                let fine = FcpTime::new(
                    (pt.timeline_sec.max(0.0) * 60_000.0).round() as i128,
                    60_000,
                );
                if fine > prev {
                    t_time = fine;
                } else if is_endpoint {
                    t_time = prev + FcpTime::new(1, 60_000);
                } else {
                    continue;
                }
            }
            prev_t = Some(t_time);

            let v_frames = (pt.source_sec * clip.source_fps.as_f64()).round() as i64;
            let v_time = asset_tc + FcpTime::from_frames(v_frames.max(0), clip.source_fps);
            let has_ease = pt.ease_in_sec > 1e-4 || pt.ease_out_sec > 1e-4;
            let interp = if has_ease { "smooth2" } else { "linear" };
            let mut extra_attrs = String::new();
            if pt.ease_in_sec > 1e-4 {
                let in_t = FcpTime::from_frames(
                    (pt.ease_in_sec * seq_fps.as_f64()).round().max(1.0) as i64,
                    seq_fps,
                );
                extra_attrs.push_str(&format!(" inTime=\"{}\"", in_t.to_fcpxml_string()));
            }
            if pt.ease_out_sec > 1e-4 {
                let out_t = FcpTime::from_frames(
                    (pt.ease_out_sec * seq_fps.as_f64()).round().max(1.0) as i64,
                    seq_fps,
                );
                extra_attrs.push_str(&format!(" outTime=\"{}\"", out_t.to_fcpxml_string()));
            }
            xml.push_str(&format!(
                "{pad}  <timept time=\"{}\" value=\"{}\" interp=\"{interp}\"{extra_attrs}/>\n",
                t_time.to_fcpxml_string(),
                v_time.to_fcpxml_string()
            ));
        }
        xml.push_str(&format!("{pad}</timeMap>\n"));
        return;
    }

    let safe_speed = if clip.speed_percent.is_finite() {
        clip.speed_percent
    } else {
        100.0
    };
    let is_reversed = clip.reversed || safe_speed < 0.0;
    let (v0, v1) = if safe_speed.abs() < 1e-4 {
        // Freeze frame
        (src_in, src_in)
    } else if is_reversed {
        // Reversed: play from src_out down to src_in
        (src_out, src_in)
    } else {
        // Forward speed change (convert timeline duration seconds to source frames at clip.source_fps)
        let span_src_frames = (dur.as_f64() * (safe_speed.abs() / 100.0) * clip.source_fps.as_f64())
            .round()
            .max(1.0) as i64;
        let end_v = local_start + FcpTime::from_frames(span_src_frames, clip.source_fps);
        (local_start, end_v)
    };

    xml.push_str(&format!("{pad}<timeMap>\n"));
    xml.push_str(&format!(
        "{pad}  <timept time=\"0s\" value=\"{}\" interp=\"smooth2\"/>\n",
        v0.to_fcpxml_string()
    ));
    xml.push_str(&format!(
        "{pad}  <timept time=\"{}\" value=\"{}\" interp=\"smooth2\"/>\n",
        dur.to_fcpxml_string(),
        v1.to_fcpxml_string()
    ));
    xml.push_str(&format!("{pad}</timeMap>\n"));
}

fn sanitize_fcp_transition_name(name: &str) -> &str {
    let trimmed = name.rsplit('→').next().unwrap_or(name).trim();
    if trimmed.is_empty() {
        "Cross Dissolve"
    } else {
        trimmed
    }
}

#[allow(clippy::too_many_arguments)]
fn resolve_fcp_transition_effect(tr: &Transition) -> (&'static str, &'static str) {
    let lower = format!("{} {}", tr.name, tr.effect_id).to_ascii_lowercase();
    if lower.contains("dip")
        || lower.contains("fade to color")
        || lower.contains("fade to black")
        || lower.contains("impact_blur_to_color")
    {
        ("Fade To Color", FCP_FADE_TO_COLOR_UID)
    } else if lower.contains("cross zoom")
        || lower.contains("zoom blur")
        || lower.contains("fcp.cross_zoom")
    {
        ("Cross Zoom", FCP_CROSS_ZOOM_UID)
    } else if lower.contains("flow")
        || lower.contains("morph cut")
        || lower.contains("smooth cut")
        || lower.contains("fcp.flow")
    {
        ("Flow", FCP_FLOW_UID)
    } else if lower.contains("wipe") {
        ("Wipe", FCP_WIPE_UID)
    } else if lower.contains("slide") {
        ("Slide", FCP_SLIDE_UID)
    } else if lower.contains("push") {
        ("Push", FCP_PUSH_UID)
    } else if lower.contains("focus") || lower.contains("fcp.blur") || lower.contains("blur") {
        ("Focus", FCP_FOCUS_UID)
    } else {
        ("Cross Dissolve", FCP_CROSS_DISSOLVE_UID)
    }
}

enum TransitionChannels<'a> {
    VideoOnly(&'a Transition),
    VideoAndAudio(&'a Transition),
    AudioOnly(&'a Transition),
}

fn write_transition_element(
    channels: TransitionChannels<'_>,
    tc_start: FcpTime,
    fps: Rational,
    res: &ResourceRegistry<'_>,
    indent: usize,
    xml: &mut String,
) {
    let (video_tr, include_audio, timing_tr) = match channels {
        TransitionChannels::VideoOnly(tr) => (Some(tr), false, tr),
        TransitionChannels::VideoAndAudio(tr) => (Some(tr), true, tr),
        TransitionChannels::AudioOnly(tr) => (None, true, tr),
    };
    let pad = " ".repeat(indent);
    let off = tc_start + FcpTime::from_frames(timing_tr.start_frame.max(0), fps);
    let dur = FcpTime::from_frames((timing_tr.end_frame - timing_tr.start_frame).max(1), fps);
    let display_name = sanitize_fcp_transition_name(&timing_tr.name);
    xml.push_str(&format!(
        "{pad}<transition name=\"{}\" offset=\"{}\" duration=\"{}\">\n",
        xml_escape(display_name),
        off.to_fcpxml_string(),
        dur.to_fcpxml_string()
    ));
    if let Some(vtr) = video_tr
        && let Some((fx_rid, fx_name)) = res.transition_effect_id(vtr)
    {
        xml.push_str(&format!(
            "{pad}  <filter-video ref=\"{fx_rid}\" name=\"{}\"/>\n",
            xml_escape(fx_name)
        ));
    }
    if include_audio && let Some((fx_rid, fx_name)) = res.audio_transition_effect_id() {
        xml.push_str(&format!(
            "{pad}  <filter-audio ref=\"{fx_rid}\" name=\"{}\"/>\n",
            xml_escape(fx_name)
        ));
    }
    xml.push_str(&format!("{pad}</transition>\n"));
}

fn write_marker_element(
    m: &Marker,
    start: FcpTime,
    fps: Rational,
    indent: usize,
    xml: &mut String,
) {
    let pad = " ".repeat(indent);
    let dur = FcpTime::from_frames(m.duration_frames.max(1), fps);
    let note_attr = if m.comment.is_empty() {
        String::new()
    } else {
        format!(" note=\"{}\"", xml_escape(&m.comment))
    };
    if m.marker_type == MarkerType::Chapter {
        let poster = FcpTime::from_frames(1, fps);
        xml.push_str(&format!(
            "{pad}<chapter-marker start=\"{}\" duration=\"{}\" value=\"{}\" posterOffset=\"{}\"{note_attr}/>\n",
            start.to_fcpxml_string(),
            dur.to_fcpxml_string(),
            xml_escape(&m.name),
            poster.to_fcpxml_string()
        ));
        return;
    }
    let completed_attr = match m.color.to_ascii_lowercase().as_str() {
        "red" => " completed=\"0\"",
        "green" => " completed=\"1\"",
        _ => "",
    };
    xml.push_str(&format!(
        "{pad}<marker start=\"{}\" duration=\"{}\" value=\"{}\"{completed_attr}{note_attr}/>\n",
        start.to_fcpxml_string(),
        dur.to_fcpxml_string(),
        xml_escape(&m.name)
    ));
}

fn clip_local_start_time(clip: &Clip, res: &ResourceRegistry<'_>) -> FcpTime {
    let base_tc = if clip.source_kind == ClipSourceKind::Media {
        res.lookup_asset_for_clip(clip)
            .map(|a| FcpTime::from_frames(a.start_tc_frame, a.fps))
            .unwrap_or(FcpTime::ZERO)
    } else if clip.source_kind.is_nested_container() {
        res.media_seq_start_tc
            .get(&clip.media_id)
            .copied()
            .unwrap_or(FcpTime::ZERO)
    } else {
        FcpTime::ZERO
    };
    base_tc + FcpTime::from_frames(clip.source_in_frame.max(0), clip.source_fps)
}

fn find_anchor_slot(slots: &[SpineSlot<'_>], frame: i64) -> usize {
    for (idx, slot) in slots.iter().enumerate() {
        if frame >= slot.start_frame && frame < slot.end_frame {
            return idx;
        }
    }
    slots.len().saturating_sub(1)
}

const FCP_GAUSSIAN_BLUR_UID: &str =
    ".../Effects.localized/Blur.localized/Gaussian.localized/Gaussian.moef";
const FCP_PIXELLATE_UID: &str =
    ".../Effects.localized/Stylize.localized/Pixellate.localized/Pixellate.moef";

#[allow(clippy::too_many_arguments)]
fn write_mask_shape_elements(
    active_masks: &[&nle_core::MaskLayer],
    allow_animation: bool,
    local_start: FcpTime,
    seq_fps: Rational,
    frame_width: u32,
    frame_height: u32,
    mpad: &str,
    xml: &mut String,
) {
    let w = frame_width.max(1) as f64;
    let h = frame_height.max(1) as f64;
    let ppad = format!("{mpad}  ");
    let tpad = format!("{mpad}    ");

    for (i, mask) in active_masks.iter().enumerate() {
        let (blend_mode, is_inverted) = mask.normalized_blend_and_invert();
        let blend_str = match blend_mode {
            nle_core::MaskBlendMode::Add => "add",
            nle_core::MaskBlendMode::Subtract => "subtract",
            nle_core::MaskBlendMode::Intersect => "intersect",
        };
        let mname = if mask.name.is_empty() {
            format!("Shape Mask {}", i + 1)
        } else {
            mask.name.clone()
        };
        let (cx, cy, rx, ry, rot_deg) = mask.geometry.bounding_center_and_radii_in_frame(w, h);
        let curvature = match mask.geometry {
            nle_core::MaskGeometry::Ellipse { .. } => "1",
            _ => "0",
        };
        let rad_x_px = (rx * w).max(1.0);
        let rad_y_px = (ry * h).max(1.0);
        let pos_x_px = (cx - 0.5) * w;
        let pos_y_px = (0.5 - cy) * h;
        let rot_fcp = -rot_deg;
        let feather_px = (mask.feather * w).clamp(0.0, w * 0.5);

        xml.push_str(&format!(
            "{mpad}<mask-shape name=\"{}\" blendMode=\"{blend_str}\">\n",
            xml_escape(&mname)
        ));
        if is_inverted {
            xml.push_str(&format!("{ppad}<param name=\"Invert Mask\" value=\"1\"/>\n"));
        }
        xml.push_str(&format!(
            "{ppad}<param name=\"Radius\" key=\"160\" value=\"{rad_x_px:.2} {rad_y_px:.2}\"/>\n"
        ));
        xml.push_str(&format!(
            "{ppad}<param name=\"Curvature\" key=\"159\" value=\"{curvature}\"/>\n"
        ));
        if feather_px > 1e-3 {
            xml.push_str(&format!(
                "{ppad}<param name=\"Feather\" key=\"102\" value=\"{feather_px:.2}\"/>\n"
            ));
        }
        xml.push_str(&format!("{ppad}<param name=\"Transforms\" key=\"200\">\n"));
        if allow_animation && mask.keyframes.len() > 1 {
            let kf_time = |t_sec: f64| -> String {
                let kt = local_start
                    + FcpTime::from_frames(
                        (t_sec.max(0.0) * seq_fps.as_f64().max(1.0)).round() as i64,
                        seq_fps,
                    );
                kt.to_fcpxml_string()
            };
            // Position (key="201")
            xml.push_str(&format!(
                "{tpad}<param name=\"Position\" key=\"201\">\n\
                 {tpad}  <keyframeAnimation>\n"
            ));
            for kf in &mask.keyframes {
                let kx = (kf.center_x - 0.5) * w;
                let ky = (0.5 - kf.center_y) * h;
                xml.push_str(&format!(
                    "{tpad}    <keyframe time=\"{}\" value=\"{kx:.2} {ky:.2}\" interp=\"linear\"/>\n",
                    kf_time(kf.time_sec)
                ));
            }
            xml.push_str(&format!(
                "{tpad}  </keyframeAnimation>\n\
                 {tpad}</param>\n"
            ));

            // Rotation (key="202")
            let rot_varies = mask
                .keyframes
                .iter()
                .any(|kf| (kf.rotation_deg - rot_deg).abs() > 1e-3);
            if rot_varies {
                xml.push_str(&format!(
                    "{tpad}<param name=\"Rotation\" key=\"202\">\n\
                     {tpad}  <keyframeAnimation>\n"
                ));
                for kf in &mask.keyframes {
                    let kr = -kf.rotation_deg;
                    xml.push_str(&format!(
                        "{tpad}    <keyframe time=\"{}\" value=\"{kr:.2}\" curve=\"linear\"/>\n",
                        kf_time(kf.time_sec)
                    ));
                }
                xml.push_str(&format!(
                    "{tpad}  </keyframeAnimation>\n\
                     {tpad}</param>\n"
                ));
            } else if rot_fcp.abs() > 1e-3 {
                xml.push_str(&format!(
                    "{tpad}<param name=\"Rotation\" key=\"202\" value=\"{rot_fcp:.2}\"/>\n"
                ));
            }

            // Scale (key="203")
            let scale_varies = mask.keyframes.iter().any(|kf| {
                let sx = if rx > 1e-6 { kf.radius_x / rx } else { 1.0 };
                let sy = if ry > 1e-6 { kf.radius_y / ry } else { 1.0 };
                (sx - 1.0).abs() > 1e-3 || (sy - 1.0).abs() > 1e-3
            });
            if scale_varies {
                xml.push_str(&format!(
                    "{tpad}<param name=\"Scale\" key=\"203\">\n\
                     {tpad}  <keyframeAnimation>\n"
                ));
                for kf in &mask.keyframes {
                    let sx = if rx > 1e-6 { kf.radius_x / rx } else { 1.0 };
                    let sy = if ry > 1e-6 { kf.radius_y / ry } else { 1.0 };
                    xml.push_str(&format!(
                        "{tpad}    <keyframe time=\"{}\" value=\"{sx:.4} {sy:.4}\" curve=\"linear\"/>\n",
                        kf_time(kf.time_sec)
                    ));
                }
                xml.push_str(&format!(
                    "{tpad}  </keyframeAnimation>\n\
                     {tpad}</param>\n"
                ));
            } else {
                xml.push_str(&format!(
                    "{tpad}<param name=\"Scale\" key=\"203\" value=\"1 1\"/>\n"
                ));
            }
        } else {
            xml.push_str(&format!(
                "{tpad}<param name=\"Position\" key=\"201\" value=\"{pos_x_px:.2} {pos_y_px:.2}\"/>\n"
            ));
            if rot_fcp.abs() > 1e-3 {
                xml.push_str(&format!(
                    "{tpad}<param name=\"Rotation\" key=\"202\" value=\"{rot_fcp:.2}\"/>\n"
                ));
            }
            xml.push_str(&format!(
                "{tpad}<param name=\"Scale\" key=\"203\" value=\"1 1\"/>\n"
            ));
        }
        xml.push_str(&format!("{ppad}</param>\n"));
        xml.push_str(&format!("{mpad}</mask-shape>\n"));
    }
}

#[allow(clippy::too_many_arguments)]
fn write_filter_video_element(
    eff: &nle_core::EffectInstance,
    fx_rid: &str,
    fx_name: &str,
    local_start: FcpTime,
    seq_fps: Rational,
    frame_width: u32,
    frame_height: u32,
    allow_mask_anim: bool,
    pad: &str,
    xml: &mut String,
) {
    let active_masks: Vec<&nle_core::MaskLayer> = eff
        .masks
        .iter()
        .filter(|m| m.enabled && !m.is_ai_mask())
        .collect();

    let emit_inner_filter = |inner_pad: &str, out: &mut String| {
        let lower_uid = extract_fcp_filter_uid(eff)
            .unwrap_or("")
            .to_ascii_lowercase();
        let amount_param = if lower_uid.ends_with("gaussian.moef") {
            eff.parameters.iter().find_map(|p| {
                let n = p.name.trim().to_ascii_lowercase();
                let v: f64 = p.value.trim().parse().ok()?;
                if n == "hstrength" {
                    Some(v.clamp(0.0, 1.0))
                } else if n == "amount" || n == "blurriness" {
                    Some(if v <= 1.0 {
                        v.clamp(0.0, 1.0)
                    } else {
                        (v / 60.0).clamp(0.05, 1.0)
                    })
                } else {
                    None
                }
            })
        } else {
            None
        };
        if let Some(amt) = amount_param {
            out.push_str(&format!(
                "{inner_pad}<filter-video ref=\"{fx_rid}\" name=\"{}\">\n\
                 {inner_pad}  <param name=\"Amount\" key=\"9999/986883766/100/986883767/2/100\" value=\"{amt:.4}\"/>\n\
                 {inner_pad}</filter-video>\n",
                xml_escape(fx_name)
            ));
        } else {
            out.push_str(&format!(
                "{inner_pad}<filter-video ref=\"{fx_rid}\" name=\"{}\"/>\n",
                xml_escape(fx_name)
            ));
        }
    };

    if active_masks.is_empty() {
        emit_inner_filter(pad, xml);
        return;
    }

    let mask_inverted = active_masks
        .first()
        .is_some_and(|m| m.normalized_blend_and_invert().1);
    let owned_inner: Vec<nle_core::MaskLayer>;
    let shape_masks: Vec<&nle_core::MaskLayer> = if mask_inverted {
        let cloned: Vec<nle_core::MaskLayer> = active_masks.iter().map(|m| (*m).clone()).collect();
        owned_inner = super::color::invert_masks_for_outside_grade(&cloned);
        owned_inner.iter().collect()
    } else {
        active_masks
    };
    let inv_attr = if mask_inverted { " inverted=\"1\"" } else { "" };
    xml.push_str(&format!("{pad}<filter-video-mask{inv_attr}>\n"));
    let mpad = format!("{pad}  ");
    write_mask_shape_elements(
        &shape_masks,
        allow_mask_anim,
        local_start,
        seq_fps,
        frame_width,
        frame_height,
        &mpad,
        xml,
    );
    emit_inner_filter(&mpad, xml);
    xml.push_str(&format!("{pad}</filter-video-mask>\n"));
}

#[allow(clippy::too_many_arguments)]
fn write_clip_lumetri_filters(
    clip: &Clip,
    res: &ResourceRegistry<'_>,
    local_start: FcpTime,
    seq_fps: Rational,
    frame_width: u32,
    frame_height: u32,
    allow_mask_anim: bool,
    pad: &str,
    xml: &mut String,
) -> usize {
    let mut written = 0usize;
    let mpad = format!("{pad}  ");
    for lum in &clip.lumetri_effects {
        let active_masks: Vec<&nle_core::MaskLayer> = lum
            .masks
            .iter()
            .filter(|m| m.enabled && !m.is_ai_mask())
            .collect();
        let is_outside_grade = active_masks
            .first()
            .is_some_and(|m| m.normalized_blend_and_invert().1);
        let owned_inner: Vec<nle_core::MaskLayer>;
        let shape_masks: Vec<&nle_core::MaskLayer> = if is_outside_grade {
            let cloned: Vec<nle_core::MaskLayer> =
                active_masks.iter().map(|m| (*m).clone()).collect();
            owned_inner = super::color::invert_masks_for_outside_grade(&cloned);
            owned_inner.iter().collect()
        } else {
            active_masks.clone()
        };
        let has_basic = super::color::lumetri_has_basic_adjustments(lum);
        let has_curves = super::color::lumetri_has_rgb_curves(lum);
        let has_hsl = super::color::lumetri_has_hue_sat_curves(lum);

        // 1. Primary Color Adjustments (FxPlug:7E2022A5-202B-4EEB-A311-AC2B585D01B0)
        if (has_basic || (!has_curves && !has_hsl && !active_masks.is_empty()))
            && let Some(fx_rid) = res.color_adjustments_effect_id()
        {
            if active_masks.is_empty() {
                super::color::write_color_adjustments_filter_xml(
                    lum, fx_rid, false, false, pad, xml,
                );
            } else {
                // FCP 11 Color Adjustments inside <filter-video-mask> ALWAYS uses a dual
                // <filter-video> pair: 1st = Inside Mask, 2nd = Outside Mask.
                xml.push_str(&format!("{pad}<filter-video-mask>\n"));
                write_mask_shape_elements(
                    &shape_masks,
                    allow_mask_anim,
                    local_start,
                    seq_fps,
                    frame_width,
                    frame_height,
                    &mpad,
                    xml,
                );
                super::color::write_color_adjustments_filter_xml(
                    lum,
                    fx_rid,
                    is_outside_grade,
                    false,
                    &mpad,
                    xml,
                );
                super::color::write_color_adjustments_filter_xml(
                    lum,
                    fx_rid,
                    !is_outside_grade,
                    false,
                    &mpad,
                    xml,
                );
                xml.push_str(&format!("{pad}</filter-video-mask>\n"));
            }
            written += 1;
        }

        // 2. RGB / Luma Color Curves (FxPlug:920273EF-948C-4556-8EB8-8EFEF7A34111)
        if has_curves
            && let Some(curves) = lum.curves.as_ref()
            && let Some(fx_rid) = res.color_curves_effect_id()
        {
            if active_masks.is_empty() {
                super::color::write_color_curves_filter_xml(curves, fx_rid, pad, xml);
            } else {
                let inv_attr = if is_outside_grade {
                    " inverted=\"1\""
                } else {
                    ""
                };
                xml.push_str(&format!("{pad}<filter-video-mask{inv_attr}>\n"));
                write_mask_shape_elements(
                    &shape_masks,
                    allow_mask_anim,
                    local_start,
                    seq_fps,
                    frame_width,
                    frame_height,
                    &mpad,
                    xml,
                );
                super::color::write_color_curves_filter_xml(curves, fx_rid, &mpad, xml);
                xml.push_str(&format!("{pad}</filter-video-mask>\n"));
            }
            written += 1;
        }

        // 3. Hue/Saturation Curves (FxPlug:23723AD7-62C4-4ED0-A8C6-FA5A2D7162E4)
        if has_hsl
            && let Some(hsl) = lum.hue_sat_curves.as_ref()
            && let Some(fx_rid) = res.hue_sat_curves_effect_id()
        {
            if active_masks.is_empty() {
                super::color::write_hue_sat_curves_filter_xml(hsl, fx_rid, pad, xml);
            } else {
                let inv_attr = if is_outside_grade {
                    " inverted=\"1\""
                } else {
                    ""
                };
                xml.push_str(&format!("{pad}<filter-video-mask{inv_attr}>\n"));
                write_mask_shape_elements(
                    &shape_masks,
                    allow_mask_anim,
                    local_start,
                    seq_fps,
                    frame_width,
                    frame_height,
                    &mpad,
                    xml,
                );
                super::color::write_hue_sat_curves_filter_xml(hsl, fx_rid, &mpad, xml);
                xml.push_str(&format!("{pad}</filter-video-mask>\n"));
            }
            written += 1;
        }
    }
    written
}

fn extract_fcp_filter_uid(eff: &nle_core::EffectInstance) -> Option<&str> {
    if !eff.enabled || eff.is_intrinsic || eff.media_kind != nle_core::TrackKind::Video {
        return None;
    }
    let m = eff.match_name.trim();
    if m.starts_with("FxPlug:")
        || m.starts_with("~/Effects.localized/")
        || m.starts_with(".../Effects.localized/")
        || m.ends_with(".moef")
    {
        return Some(m);
    }
    if let Some(rest) = m.strip_prefix("fcp.")
        && let Some((_, uid)) = rest.split_once(':')
    {
        let u = uid.trim();
        if u.starts_with("FxPlug:")
            || u.starts_with("~/Effects.localized/")
            || u.starts_with(".../Effects.localized/")
            || u.ends_with(".moef")
        {
            return Some(u);
        }
    }
    let lower = m.to_ascii_lowercase();
    let dlower = eff.display_name.to_ascii_lowercase();
    if lower.contains("impact_blur_fx")
        || lower.contains("resolvefx.gaussianblur")
        || lower == "fcp.gaussian_blur"
        || dlower == "gaussian blur"
        || dlower == "gaussian"
    {
        return Some(FCP_GAUSSIAN_BLUR_UID);
    }
    if lower.contains("impact_mosaic_fx")
        || lower.contains("resolvefx.mosaicblur")
        || lower == "fcp.pixellate"
        || dlower == "mosaic"
        || dlower == "mosaic blur"
        || dlower == "pixellate"
    {
        return Some(FCP_PIXELLATE_UID);
    }
    None
}

fn fcpxml_tc_format(fps: Rational) -> &'static str {
    if fps.is_ntsc() && matches!(fps.timebase(), 30 | 60) {
        "DF"
    } else {
        "NDF"
    }
}

/// Return Apple's canonical `FFVideoFormat...` preset name for standard raster/rate combinations,
/// or `None` for custom/vertical/non-standard formats (FCP omits `name` and uses `width`/`height`/`frameDuration`).
fn fcpxml_format_name(width: u32, height: u32, fps: Rational) -> Option<String> {
    let f = fps.as_f64();
    let fps_tag = if (f - 23.976).abs() < 0.02 {
        "2398"
    } else if (f - 24.0).abs() < 0.02 {
        "24"
    } else if (f - 25.0).abs() < 0.02 {
        "25"
    } else if (f - 29.97).abs() < 0.02 {
        "2997"
    } else if (f - 30.0).abs() < 0.02 {
        "30"
    } else if (f - 50.0).abs() < 0.02 {
        "50"
    } else if (f - 59.94).abs() < 0.02 {
        "5994"
    } else if (f - 60.0).abs() < 0.02 {
        "60"
    } else {
        return None;
    };
    match (width, height) {
        (1280, 720) => Some(format!("FFVideoFormat720p{fps_tag}")),
        (1920, 1080) => Some(format!("FFVideoFormat1080p{fps_tag}")),
        (3840, 2160) => Some(format!("FFVideoFormat3840x2160p{fps_tag}")),
        (4096, 2160) => Some(format!("FFVideoFormat4096x2160p{fps_tag}")),
        _ => None,
    }
}

/// Order `<media>` resource sequences dependencies-first (cycle-safe DFS postorder).
fn topo_order_sequences<'a>(seqs: &[&'a Sequence]) -> Vec<&'a Sequence> {
    let by_id: HashMap<&str, &'a Sequence> =
        seqs.iter().copied().map(|s| (s.id.as_str(), s)).collect();
    let mut visited: HashSet<&str> = HashSet::new();
    let mut visiting: HashSet<&str> = HashSet::new();
    let mut ordered: Vec<&'a Sequence> = Vec::with_capacity(seqs.len());

    fn visit<'a>(
        seq: &'a Sequence,
        by_id: &HashMap<&str, &'a Sequence>,
        visited: &mut HashSet<&'a str>,
        visiting: &mut HashSet<&'a str>,
        ordered: &mut Vec<&'a Sequence>,
    ) {
        if visited.contains(seq.id.as_str()) || !visiting.insert(seq.id.as_str()) {
            return;
        }
        for track in seq.video_tracks.iter().chain(seq.audio_tracks.iter()) {
            for clip in &track.clips {
                if clip.source_kind != ClipSourceKind::Media
                    && let Some(&dep) = by_id.get(clip.media_id.as_str())
                {
                    visit(dep, by_id, visited, visiting, ordered);
                }
            }
        }
        visiting.remove(seq.id.as_str());
        if visited.insert(seq.id.as_str()) {
            ordered.push(seq);
        }
    }

    for &seq in seqs {
        visit(seq, &by_id, &mut visited, &mut visiting, &mut ordered);
    }
    ordered
}

fn fcpxml_kf_time(local_start: FcpTime, time_sec: f64, fps: Rational) -> FcpTime {
    let frames = (time_sec.max(0.0) * fps.as_f64().max(1.0)).round() as i64;
    local_start + FcpTime::from_frames(frames, fps)
}

fn format_fcpxml_db(db: f64) -> String {
    if !db.is_finite() || db <= nle_core::AUDIO_SILENCE_DB {
        "-96dB".to_string()
    } else if db.abs() < 1e-4 {
        "0dB".to_string()
    } else {
        format!("{db:.2}dB")
    }
}

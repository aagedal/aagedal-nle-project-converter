use super::audio::{resolve_fcp_transition_effect, write_marker_element};
use super::effects::extract_fcp_filter_uid;
use super::{
    FCP_ADJUSTMENT_CLIP_UID, FCP_AUDIO_CROSSFADE_UID, FCP_BASIC_TITLE_UID, FCP_SOLID_COLOR_UID,
};
use crate::fcpxml::color;
use crate::fcpxml::time::{FcpTime, xml_escape};
use nle_core::{
    Clip, ClipSourceKind, ConversionOptions, Marker, MediaAsset, MediaKind, NleFormat, Project,
    Rational, Sequence, SequenceKind, Transition, path_to_file_url,
};
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct FormatKey {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) fps_num: i64,
    pub(super) fps_den: i64,
}

pub(super) struct RegisteredAsset {
    pub(super) res_id: String,
    pub(super) name: String,
    pub(super) path: String,
    pub(super) proxy_path: Option<String>,
    pub(super) media_kind: MediaKind,
    pub(super) format_id: Option<String>,
    pub(super) fps: Rational,
    pub(super) start_tc_frame: i64,
    pub(super) duration_frames: i64,
    pub(super) has_video: bool,
    pub(super) has_audio: bool,
    pub(super) audio_channels: u32,
    pub(super) mono_audio_sources: bool,
    pub(super) audio_sample_rate: u32,
    pub(super) standard_metadata: BTreeMap<String, String>,
    pub(super) markers: Vec<Marker>,
}

pub(super) struct RegisteredEffect {
    pub(super) res_id: String,
    pub(super) name: String,
    pub(super) uid: String,
}

pub(super) struct ResourceRegistry<'a> {
    pub(super) next_res: usize,
    pub(super) formats: BTreeMap<FormatKey, (String, Rational)>,
    pub(super) format_order: Vec<(FormatKey, String, Rational)>,
    pub(super) asset_by_id: HashMap<&'a str, &'a MediaAsset>,
    pub(super) asset_by_path: HashMap<String, &'a MediaAsset>,
    pub(super) assets: BTreeMap<String, RegisteredAsset>,
    pub(super) asset_order: Vec<String>,
    pub(super) used_as_video: HashSet<String>,
    pub(super) used_as_audio: HashSet<String>,
    pub(super) used_as_mono_audio: HashSet<String>,
    pub(super) seen_audio_channels: HashMap<String, HashSet<u32>>,
    pub(super) max_audio_channel: HashMap<String, u32>,
    pub(super) effects: BTreeMap<String, RegisteredEffect>,
    pub(super) media_seq_ids: HashMap<String, String>,
    pub(super) media_seq_start_tc: HashMap<String, FcpTime>,
    /// `seq_id -> Vec<(angle_name, angle_id)>`
    pub(super) multicam_angles: HashMap<String, Vec<(String, String)>>,
    /// `seq_id -> default active audio angle_id` (first non-muted audio angle for Premiere fixed-camera multicam)
    pub(super) multicam_default_audio_angle: HashMap<String, String>,
    /// True when the source project stores Premiere pixel-native `MotionTransform.scale`
    /// (Premiere Pro / DaVinci Resolve IR) and must be normalized against FCP's Fit conform.
    pub(super) pixel_native_scale: bool,
}

impl<'a> ResourceRegistry<'a> {
    pub(super) fn new(project: &'a Project) -> Self {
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

    pub(super) fn alloc_res_id(&mut self) -> String {
        let id = format!("r{}", self.next_res);
        self.next_res += 1;
        id
    }

    pub(super) fn ensure_format(&mut self, width: u32, height: u32, fps: Rational) -> String {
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

    pub(super) fn note_clip_usage(&mut self, clip: &Clip, is_video: bool, track_audio_channels: u32) {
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

    pub(super) fn lookup_asset_for_clip(&self, clip: &Clip) -> Option<&RegisteredAsset> {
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

    pub(super) fn ensure_asset_for_clip(&mut self, clip: &Clip) -> String {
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
            observed_max_ch.clamp(2, 64)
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

    pub(super) fn ensure_asset_from_media_asset(&mut self, ma: &MediaAsset) -> String {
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
            ma.audio_channels.max(observed_max_ch).clamp(1, 64)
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

    pub(super) fn ensure_transition_effect(&mut self, tr: &Transition) -> String {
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

    pub(super) fn ensure_clip_filter_effect(&mut self, eff: &nle_core::EffectInstance) -> Option<String> {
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

    pub(super) fn clip_filter_effect_id(&self, eff: &nle_core::EffectInstance) -> Option<(&str, &str)> {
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

    pub(super) fn ensure_audio_transition_effect(&mut self) -> String {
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

    pub(super) fn ensure_basic_title_effect(&mut self) -> String {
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

    pub(super) fn basic_title_effect_id(&self) -> Option<&str> {
        let key = format!("Basic Title|{FCP_BASIC_TITLE_UID}");
        self.effects.get(&key).map(|e| e.res_id.as_str())
    }

    pub(super) fn ensure_adjustment_layer_effect(&mut self) -> String {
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

    pub(super) fn adjustment_layer_effect_id(&self) -> Option<&str> {
        let key = format!("Adjustment Clip|{FCP_ADJUSTMENT_CLIP_UID}");
        self.effects.get(&key).map(|e| e.res_id.as_str())
    }

    pub(super) fn ensure_solid_color_effect(&mut self) -> String {
        self.ensure_named_effect("Custom", FCP_SOLID_COLOR_UID)
    }

    pub(super) fn solid_color_effect_id(&self) -> Option<&str> {
        self.named_effect_id("Custom", FCP_SOLID_COLOR_UID)
    }

    pub(super) fn ensure_named_effect(&mut self, name: &str, uid: &str) -> String {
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

    pub(super) fn named_effect_id(&self, name: &str, uid: &str) -> Option<&str> {
        let key = format!("{name}|{uid}");
        self.effects.get(&key).map(|e| e.res_id.as_str())
    }

    pub(super) fn ensure_color_adjustments_effect(&mut self) -> String {
        self.ensure_named_effect(
            "Color Adjustments",
            color::FCP_COLOR_ADJUSTMENTS_UID,
        )
    }

    pub(super) fn color_adjustments_effect_id(&self) -> Option<&str> {
        self.named_effect_id(
            "Color Adjustments",
            color::FCP_COLOR_ADJUSTMENTS_UID,
        )
    }

    pub(super) fn ensure_color_curves_effect(&mut self) -> String {
        self.ensure_named_effect("Color Curves", color::FCP_COLOR_CURVES_UID)
    }

    pub(super) fn color_curves_effect_id(&self) -> Option<&str> {
        self.named_effect_id("Color Curves", color::FCP_COLOR_CURVES_UID)
    }

    pub(super) fn ensure_hue_sat_curves_effect(&mut self) -> String {
        self.ensure_named_effect(
            "Hue/Saturation Curves",
            color::FCP_HUE_SAT_CURVES_UID,
        )
    }

    pub(super) fn hue_sat_curves_effect_id(&self) -> Option<&str> {
        self.named_effect_id(
            "Hue/Saturation Curves",
            color::FCP_HUE_SAT_CURVES_UID,
        )
    }

    pub(super) fn clip_frame_dims(&self, clip: &Clip, seq: &Sequence) -> (u32, u32) {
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

    pub(super) fn audio_transition_effect_id(&self) -> Option<(&str, &str)> {
        let key = format!("Audio Crossfade|{FCP_AUDIO_CROSSFADE_UID}");
        self.effects
            .get(&key)
            .map(|e| (e.res_id.as_str(), e.name.as_str()))
    }

    pub(super) fn transition_effect_id(&self, tr: &Transition) -> Option<(&str, &str)> {
        let (canonical_name, uid) = resolve_fcp_transition_effect(tr);
        let key = format!("{canonical_name}|{uid}");
        self.effects
            .get(&key)
            .map(|e| (e.res_id.as_str(), e.name.as_str()))
    }

    pub(super) fn register_media_sequence(&mut self, seq: &Sequence) {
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

    pub(super) fn format_id_for(&self, width: u32, height: u32, fps: Rational) -> &str {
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

    pub(super) fn write_formats_xml(&self, xml: &mut String) {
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

    pub(super) fn write_assets_xml(&self, xml: &mut String) {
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

    pub(super) fn write_effects_xml(&self, xml: &mut String) {
        for fx in self.effects.values() {
            xml.push_str(&format!(
                "    <effect id=\"{}\" name=\"{}\" uid=\"{}\"/>\n",
                fx.res_id,
                xml_escape(&fx.name),
                xml_escape(&fx.uid)
            ));
        }
    }

    pub(super) fn write_event_browser_clips_xml(&self, options: &ConversionOptions, xml: &mut String) {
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

pub(super) fn asset_key(path: &str, name: &str) -> String {
    if path.is_empty() {
        name.to_string()
    } else {
        path.to_string()
    }
}

pub(super) fn write_standard_asset_metadata_xml(meta: &BTreeMap<String, String>, xml: &mut String) {
    write_standard_asset_metadata_xml_indented(meta, "      ", xml);
}

pub(super) fn write_standard_asset_metadata_xml_indented(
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


pub(super) fn fcpxml_tc_format(fps: Rational) -> &'static str {
    if fps.is_ntsc() && matches!(fps.timebase(), 30 | 60) {
        "DF"
    } else {
        "NDF"
    }
}

/// Return Apple's canonical `FFVideoFormat...` preset name for standard raster/rate combinations,
/// or `None` for custom/vertical/non-standard formats (FCP omits `name` and uses `width`/`height`/`frameDuration`).
pub(super) fn fcpxml_format_name(width: u32, height: u32, fps: Rational) -> Option<String> {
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


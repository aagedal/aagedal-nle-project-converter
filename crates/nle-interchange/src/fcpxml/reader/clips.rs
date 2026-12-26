use super::context::{MediaDef, ParseContext};
use super::effects::{ClipAdjustments, extract_fcpxml_transition_params};
use super::keyframes::parse_fcpxml_solid_color_data;
use super::tracks::{
    TrackBuilder, apply_fcp_spatial_conform, extract_fcpxml_text_and_style,
    parse_retiming_and_source_range,
};
use crate::fcpxml::audio::{map_fcp_src_channels, slice_db_curve};
use crate::fcpxml::time::FcpTime;
use nle_core::{
    BlendMode, Clip, ClipSourceKind, Marker, MediaKind, MotionTransform, RetimeInterpolation,
    SubtitleCue, TitleData, TitleKind, TrackKind, Transition,
};
use roxmltree::Node;
use std::collections::BTreeMap;

impl ParseContext {
    pub(super) fn parse_compound_wrapper_clip(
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
    pub(super) fn parse_bare_media_component(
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
    pub(super) fn parse_bare_media_component_with_overrides(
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

    pub(super) fn parse_ref_clip(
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
            let pref_a = if lane < 0 {
                (lane.unsigned_abs().saturating_sub(1)).min(256) as usize
            } else {
                0
            };
            tb.place_audio_clip(pref_a, a_clip, 2, role);
        }

        self.collect_item_markers(node, timeline_offset, local_start, tb, markers);
        self.walk_connected_children(node, timeline_offset, local_start, tb, markers);
    }

    pub(super) fn parse_mc_clip(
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
            let pref_a = if lane < 0 {
                (lane.unsigned_abs().saturating_sub(1)).min(256) as usize
            } else {
                0
            };
            tb.place_audio_clip(pref_a, a_clip, 2, role);
        }

        self.collect_item_markers(node, timeline_offset, local_start, tb, markers);
        self.walk_connected_children(node, timeline_offset, local_start, tb, markers);
    }

    pub(super) fn parse_title_item(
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

    pub(super) fn parse_caption_item(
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
    pub(super) fn parse_transition(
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

}

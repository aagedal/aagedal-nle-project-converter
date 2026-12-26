use super::context::{MAX_FCPXML_DEPTH, ParseContext};
use super::tracks::{
    TrackBuilder, apply_fcp_spatial_conform, parse_retiming_and_source_range,
};
use crate::fcpxml::audio::{compose_fcp_volume_curves, map_fcp_src_channels, slice_db_curve};
use crate::fcpxml::time::FcpTime;
use nle_core::{
    BlendMode, Clip, ClipSourceKind, Marker, MediaKind, MotionTransform, RetimeInterpolation,
    ScalarKeyframe, Sequence, SequenceKind, TrackKind,
};
use roxmltree::Node;
use std::collections::BTreeMap;
use uuid::Uuid;

impl ParseContext {
    pub(super) fn parse_project_node(&mut self, proj_node: Node<'_, '_>) -> Option<Sequence> {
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

    pub(super) fn parse_sequence_node(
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

    pub(super) fn walk_spine_children(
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

    pub(super) fn parse_timeline_item(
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

    pub(super) fn walk_connected_children(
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

    pub(super) fn parse_asset_clip(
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

}

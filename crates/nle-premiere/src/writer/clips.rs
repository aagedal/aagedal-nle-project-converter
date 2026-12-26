use super::helpers::{
    marker_color_to_premiere_argb, premiere_channel_type_and_layout, premiere_label_color_int,
    resolve_source_channel_index, seq_is_container,
};
use super::transitions::resolve_multicam_angle_index;
use super::PrprojBuilder;
use base64::Engine as _;
use crate::text::premiere_binary_hash;
use nle_core::{
    Clip, ClipSourceKind, ConversionMessage, ConversionReport, Marker, Rational,
    RetimeInterpolation, Sequence, Severity, TrackKind, xml_escape,
};
use uuid::Uuid;

impl<'a> PrprojBuilder<'a> {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn emit_video_clip_item(
        &mut self,
        clip: &Clip,
        seq: &Sequence,
        fps: Rational,
        seq_w: u32,
        seq_h: u32,
        head_tr: Option<u64>,
        tail_tr: Option<u64>,
        report: &mut ConversionReport,
    ) -> Option<u64> {
        let (source_id, master_clip_uid, base_markers_id, asset_dur_ticks, mc_selected_idx) =
            if clip.source_kind == ClipSourceKind::AdjustmentLayer {
                let (sid, muid, mid, dur) = self.emit_synthetic_video_source(
                    "1112293707",
                    "Black Video",
                    if clip.name.is_empty() {
                        "Adjustment Layer"
                    } else {
                        &clip.name
                    },
                    true,
                    true,
                    None,
                    fps,
                    seq_w,
                    seq_h,
                );
                (sid, muid, mid, dur, None)
            } else if clip.source_kind == ClipSourceKind::SolidColor {
                let solid = clip.solid_color.unwrap_or_default();
                let is_transparent = solid.alpha.is_finite() && solid.alpha <= 1e-4;
                let (sid, muid, mid, dur) = if is_transparent {
                    self.emit_synthetic_video_source(
                        "1414680150",
                        "Transparent Video",
                        if clip.name.is_empty() {
                            "Transparent Video"
                        } else {
                            &clip.name
                        },
                        false,
                        true,
                        None,
                        fps,
                        seq_w,
                        seq_h,
                    )
                } else {
                    let [r, g, b] = solid.color_rgb;
                    let prefs_bytes = [r, g, b, 0x00, 0x01, 0x00, 0x00, 0x00];
                    let prefs_b64 = base64::engine::general_purpose::STANDARD.encode(prefs_bytes);
                    let prefs_hash = premiere_binary_hash(&prefs_bytes);
                    self.emit_synthetic_video_source(
                        "1129270354",
                        "Color Matte",
                        if clip.name.is_empty() {
                            "Color Matte"
                        } else {
                            &clip.name
                        },
                        false,
                        true,
                        Some((prefs_b64, prefs_hash)),
                        fps,
                        seq_w,
                        seq_h,
                    )
                };
                (sid, muid, mid, dur, None)
            } else if clip.source_kind == ClipSourceKind::Title {
                let (sid, muid, mid, dur) = self.emit_synthetic_video_source(
                    "1196574294",
                    "Graphic",
                    "Graphic",
                    false,
                    false,
                    None,
                    fps,
                    seq_w,
                    seq_h,
                );
                (sid, muid, mid, dur, None)
            } else {
                self.resolve_clip_source(clip, TrackKind::Video)?
            };

        let start_f = clip.start_frame.max(0);
        let end_f = clip.end_frame.max(start_f.saturating_add(1));
        let start_ticks = fps.frames_to_adobe_ticks(start_f);
        let end_ticks = fps
            .frames_to_adobe_ticks(end_f)
            .max(start_ticks.saturating_add(1));
        let clip_dur_sec = (end_f.saturating_sub(start_f).max(1) as f64) / fps.as_f64().max(1.0);
        let is_synthetic = clip.source_kind.is_synthetic();
        let native_tr = if is_synthetic {
            None
        } else {
            self.emit_native_time_remapping(&clip.speed_keyframes, clip_dur_sec, asset_dur_ticks)
        };
        let (in_ticks, out_ticks, speed_xml, reverse_xml, time_remap_xml) =
            if is_synthetic {
                // Premiere Pro 2026 places infinite synthetic video clips (Adjustment Layers &
                // Essential Graphics) at a 01:00:00:00 base offset inside their 12h media duration
                // so head/tail dissolves have full handles and no time-remapping is inferred.
                const SYNTH_ORIGIN_TICKS: i64 = 914_457_600_000_000;
                let base_in = SYNTH_ORIGIN_TICKS.saturating_add(start_ticks);
                let base_out = base_in
                    .saturating_add(end_ticks.saturating_sub(start_ticks).max(fps.frames_to_adobe_ticks(1)));
                (base_in, base_out, String::new(), String::new(), String::new())
            } else if let Some(ref tr) = native_tr {
                let rev_xml = if tr.reversed {
                    "\t\t\t<PlayBackwards>true</PlayBackwards>\n".to_string()
                } else {
                    String::new()
                };
                (
                    tr.in_ticks,
                    tr.out_ticks,
                    "\t\t\t<PlaybackSpeed>1</PlaybackSpeed>\n".to_string(),
                    rev_xml,
                    format!("\t\t\t<TimeRemapping ObjectRef=\"{}\" />\n", tr.tr_id),
                )
            } else {
                let (i, o, s, r) = self.compute_clip_source_timing(
                    clip,
                    fps,
                    end_ticks.saturating_sub(start_ticks),
                    asset_dur_ticks,
                );
                (i, o, s, r, String::new())
            };

        // Clip markers (if present and enabled)
        let markers_id = if self.options.include_markers && !clip.markers.is_empty() {
            report.markers_written += clip.markers.len();
            self.emit_markers(&clip.markers, fps)
        } else {
            base_markers_id
        };

        let mut label_xml = self.clip_label_xml(clip, seq_is_container(clip.source_kind));
        if is_synthetic {
            if label_xml.is_empty() {
                label_xml = "\t\t\t<Node Version=\"1\">\n\
                             \t\t\t\t<Properties Version=\"1\">\n\
                             \t\t\t\t\t<BE.Prefs.SyntheticMedia.DefaultIsDropFrame>false</BE.Prefs.SyntheticMedia.DefaultIsDropFrame>\n\
                             \t\t\t\t</Properties>\n\
                             \t\t\t</Node>\n"
                    .to_string();
            } else if let Some(pos) = label_xml.rfind("</Properties>") {
                label_xml.insert_str(
                    pos,
                    "\t\t\t\t<BE.Prefs.SyntheticMedia.DefaultIsDropFrame>false</BE.Prefs.SyntheticMedia.DefaultIsDropFrame>\n\t\t\t",
                );
            }
        }
        let multicam_xml = if clip.source_kind == ClipSourceKind::MulticamClip {
            let idx = mc_selected_idx.unwrap_or(0);
            format!(
                "\t\t\t<SelectedTrackIndex>{idx}</SelectedTrackIndex>\n\t\t\t<IsMulticam>true</IsMulticam>\n"
            )
        } else {
            String::new()
        };

        let time_interp_xml = match clip.retime_interpolation {
            RetimeInterpolation::FrameSampling => {
                "\t\t<TimeInterpolationType>0</TimeInterpolationType>\n"
            }
            RetimeInterpolation::FrameBlending => {
                "\t\t<TimeInterpolationType>1</TimeInterpolationType>\n"
            }
            RetimeInterpolation::OpticalFlow => {
                "\t\t<TimeInterpolationType>2</TimeInterpolationType>\n"
            }
            RetimeInterpolation::Default => "",
        };
        if let Some(ref tr) = native_tr {
            report.messages.push(ConversionMessage {
                severity: Severity::Info,
                code: "SPEED_RAMP_NATIVE".into(),
                sequence: Some(seq.name.clone()),
                clip: Some(clip.name.clone()),
                message: format!(
                    "Encoded variable speed ramp ({} keyframes, {} segment(s){}) natively as Premiere <TimeRemapping>.",
                    clip.speed_keyframes.len(),
                    tr.segment_count,
                    if tr.reversed { ", reversed" } else { "" }
                ),
            });
            if tr.has_mixed_direction {
                report.messages.push(ConversionMessage {
                    severity: Severity::Warning,
                    code: "SPEED_RAMP_MIXED_DIRECTION".into(),
                    sequence: Some(seq.name.clone()),
                    clip: Some(clip.name.clone()),
                    message: "Speed ramp mixes forward and reverse segments; Premiere Pro <TimeRemapping> may clamp reverse segments inside a forward clip.".into(),
                });
            }
        }

        let adj_xml = if clip.source_kind == ClipSourceKind::AdjustmentLayer {
            "\t\t<AdjustmentLayer>true</AdjustmentLayer>\n"
        } else {
            ""
        };

        let vc_id = self.alloc_id();
        self.push(format!(
            "\t<VideoClip ObjectID=\"{vc_id}\" ClassID=\"9308dbef-2440-4acb-9ab2-953b9a4e82ec\" Version=\"11\">\n\
             \t\t<Clip Version=\"18\">\n\
             {label_xml}\
             \t\t\t<MarkerOwner Version=\"1\"><Markers ObjectRef=\"{markers_id}\" /></MarkerOwner>\n\
             \t\t\t<Source ObjectRef=\"{source_id}\" />\n\
             {time_remap_xml}\
             \t\t\t<ClipID>{}</ClipID>\n\
             {speed_xml}\
             {reverse_xml}\
             {multicam_xml}\
             \t\t\t<InPoint>{in_ticks}</InPoint>\n\
             \t\t\t<OutPoint>{out_ticks}</OutPoint>\n\
             \t\t</Clip>\n\
             {adj_xml}\
             {time_interp_xml}\
             \t</VideoClip>",
            Uuid::new_v4()
        ));

        let subclip_name = if clip.source_kind == ClipSourceKind::Title {
            "Graphic"
        } else {
            clip.name.as_str()
        };
        let subclip_id = self.alloc_id();
        self.push(format!(
            "\t<SubClip ObjectID=\"{subclip_id}\" ClassID=\"e0c58dc9-dbdd-4166-aef7-5db7e3f22e84\" Version=\"6\">\n\
             \t\t<Clip ObjectRef=\"{vc_id}\" />\n\
             \t\t<MasterClip ObjectURef=\"{master_clip_uid}\" />\n\
             \t\t<Name>{}</Name>\n\
             \t\t<OrigChGrp>0</OrigChGrp>\n\
             \t</SubClip>",
            xml_escape(subclip_name)
        ));

        let speed_factor = if native_tr.is_some() {
            1.0
        } else if clip.speed_percent.is_finite() && clip.speed_percent.abs() > 1e-3 {
            clip.speed_percent.abs() / 100.0
        } else {
            1.0
        };
        let chain_id = self.emit_video_component_chain(
            clip,
            in_ticks,
            speed_factor,
            clip_dur_sec,
            seq_w,
            seq_h,
            report,
        );

        let ti_id = self.alloc_id();
        let start_el = if start_ticks > 0 {
            format!("\t\t\t\t<Start>{start_ticks}</Start>\n")
        } else {
            String::new()
        };
        let deact_el = if !clip.enabled {
            "\t\t\t\t<Deactivated>true</Deactivated>\n"
        } else {
            ""
        };
        let head_el = head_tr
            .map(|id| format!("\t\t\t<HeadTransition ObjectRef=\"{id}\" />\n"))
            .unwrap_or_default();
        let tail_el = tail_tr
            .map(|id| format!("\t\t\t<TailTransition ObjectRef=\"{id}\" />\n"))
            .unwrap_or_default();
        self.push(format!(
            "\t<VideoClipTrackItem ObjectID=\"{ti_id}\" ClassID=\"368b0406-29e3-4923-9fcd-094fbf9a1089\" Version=\"8\">\n\
             \t\t<ClipTrackItem Version=\"8\">\n\
             \t\t\t<ComponentOwner Version=\"1\">\n\
             \t\t\t\t<Components ObjectRef=\"{chain_id}\" />\n\
             \t\t\t</ComponentOwner>\n\
             \t\t\t<TrackItem Version=\"4\">\n\
             {start_el}\
             \t\t\t\t<End>{end_ticks}</End>\n\
             {deact_el}\
             \t\t\t</TrackItem>\n\
             \t\t\t<SubClip ObjectRef=\"{subclip_id}\" />\n\
             {head_el}\
             {tail_el}\
             \t\t</ClipTrackItem>\n\
             \t\t<ToneMapSettings>{{\"peak\":-1,\"version\":3}}</ToneMapSettings>\n\
             \t\t<FrameRect>0,0,{seq_w},{seq_h}</FrameRect>\n\
             \t\t<PixelAspectRatio>1,1</PixelAspectRatio>\n\
             \t</VideoClipTrackItem>"
        ));

        let _ = seq;
        Some(ti_id)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn emit_audio_clip_item(
        &mut self,
        clip: &Clip,
        _seq: &Sequence,
        fps: Rational,
        track_channels: u32,
        head_tr: Option<u64>,
        tail_tr: Option<u64>,
        report: &mut ConversionReport,
    ) -> Option<u64> {
        let (source_id, master_clip_uid, base_markers_id, asset_dur_ticks, mc_selected_idx) =
            self.resolve_clip_source(clip, TrackKind::Audio)?;

        let start_f = clip.start_frame.max(0);
        let end_f = clip.end_frame.max(start_f.saturating_add(1));
        let start_ticks = clip
            .start_ticks
            .filter(|&t| t >= 0)
            .unwrap_or_else(|| fps.frames_to_adobe_ticks(start_f));
        let end_ticks = clip
            .end_ticks
            .filter(|&t| t > start_ticks)
            .unwrap_or_else(|| {
                fps.frames_to_adobe_ticks(end_f)
                    .max(start_ticks.saturating_add(1))
            });
        let (in_ticks, out_ticks, speed_xml, reverse_xml) = self.compute_clip_source_timing(
            clip,
            fps,
            end_ticks.saturating_sub(start_ticks),
            asset_dur_ticks,
        );
        if clip.speed_keyframes.len() > 2 {
            report.messages.push(ConversionMessage {
                severity: Severity::Warning,
                code: "AUDIO_SPEED_RAMP".into(),
                sequence: None,
                clip: Some(clip.name.clone()),
                message: format!(
                    "Premiere Pro does not support variable speed ramps on audio clips; approximated with average constant speed ({:.1}%).",
                    clip.speed_percent
                ),
            });
        }

        let markers_id = if self.options.include_markers && !clip.markers.is_empty() {
            report.markers_written += clip.markers.len();
            self.emit_markers(&clip.markers, fps)
        } else {
            base_markers_id
        };

        let media_handle = self
            .media_by_id
            .get(&clip.media_id)
            .or_else(|| {
                self.media_by_path
                    .get(&clip.media_path.replace('\\', "/").to_ascii_lowercase())
            });
        let is_stereo = media_handle.map(|h| h.is_stereo).unwrap_or(true);
        let is_multi_mono = media_handle.map(|h| h.is_multi_mono).unwrap_or(false);
        let asset_ch = media_handle.map(|h| h.audio_channels).unwrap_or(2).max(1);
        let stream_chs = media_handle
            .map(|h| h.audio_stream_channels.as_slice())
            .unwrap_or(&[]);
        let (ch_count, start_ch, channel_indices) = if !clip.audio_source_channels.is_empty() {
            let n = clip.audio_source_channels.len() as u32;
            let desired_ch = if n >= 6 && track_channels == 6 {
                6
            } else if n >= 2 && track_channels >= 2 {
                2
            } else {
                1
            };
            let resolved: Vec<u32> = clip
                .audio_source_channels
                .iter()
                .take(desired_ch as usize)
                .map(|&(s, c)| resolve_source_channel_index(s, c, stream_chs).min(asset_ch - 1))
                .collect();
            let count = (resolved.len() as u32).max(1);
            let first = resolved.first().copied().unwrap_or(0);
            (count, first, resolved)
        } else {
            let start_ch = clip.audio_channel.saturating_sub(1).min(asset_ch - 1);
            let avail_ch = asset_ch.saturating_sub(start_ch).max(1);
            let desired_ch = if track_channels == 6 && clip.audio_channel <= 1 && avail_ch >= 6 {
                6
            } else if track_channels == 1 || is_multi_mono {
                1
            } else if track_channels >= 2 {
                if is_stereo && start_ch == 0 && avail_ch >= 2 {
                    2
                } else {
                    1
                }
            } else if is_stereo && start_ch == 0 && avail_ch >= 2 {
                2
            } else {
                1
            };
            let ch_count = desired_ch.min(avail_ch).max(1);
            let indices: Vec<u32> = (0..ch_count).map(|o| start_ch + o).collect();
            (ch_count, start_ch, indices)
        };
        let (_, audio_layout) = premiere_channel_type_and_layout(ch_count);
        let secondary_idx_xml = if ch_count == 1 && start_ch > 0 {
            format!("\t\t<SecondaryIndex>{start_ch}</SecondaryIndex>\n")
        } else {
            String::new()
        };
        let orig_ch_grp = if is_multi_mono || start_ch > 0 {
            start_ch
        } else {
            0
        };
        let sec_ids = self.emit_secondary_contents_for_channels(source_id, &channel_indices);
        let mut sec_xml = String::new();
        for (i, sid) in sec_ids.iter().enumerate() {
            sec_xml.push_str(&format!(
                "\t\t\t<SecondaryContentItem Index=\"{i}\" ObjectRef=\"{sid}\" />\n"
            ));
        }

        let label_xml = self.clip_label_xml(clip, seq_is_container(clip.source_kind));
        let multicam_xml = if clip.source_kind == ClipSourceKind::MulticamClip
            && clip.active_angle.is_some()
        {
            let idx = mc_selected_idx.unwrap_or(0);
            format!(
                "\t\t\t<SelectedTrackIndex>{idx}</SelectedTrackIndex>\n\t\t\t<IsMulticam>true</IsMulticam>\n"
            )
        } else {
            String::new()
        };

        let maintain_pitch_xml = if clip.maintain_audio_pitch == Some(true) {
            "\t\t\t<MaintainAudioPitch>true</MaintainAudioPitch>\n"
        } else {
            ""
        };
        let audio_scaler_xml = match clip.maintain_audio_pitch {
            Some(true) => {
                "\t\t<AudioTimeScalerSettings>{\"m\":2,\"mp\":true,\"p\":0,\"t\":0,\"v\":1}</AudioTimeScalerSettings>\n"
            }
            Some(false) => {
                "\t\t<AudioTimeScalerSettings>{\"m\":2,\"mp\":false,\"p\":0,\"t\":0,\"v\":1}</AudioTimeScalerSettings>\n"
            }
            None => "",
        };

        let ac_id = self.alloc_id();
        self.push(format!(
            "\t<AudioClip ObjectID=\"{ac_id}\" ClassID=\"b8830d03-de02-41ee-84ec-fe566dc70cd9\" Version=\"8\">\n\
             \t\t<Clip Version=\"18\">\n\
             {label_xml}\
             \t\t\t<MarkerOwner Version=\"1\"><Markers ObjectRef=\"{markers_id}\" /></MarkerOwner>\n\
             \t\t\t<Source ObjectRef=\"{source_id}\" />\n\
             \t\t\t<ClipID>{}</ClipID>\n\
             {maintain_pitch_xml}\
             {speed_xml}\
             {reverse_xml}\
             {multicam_xml}\
             \t\t\t<InPoint>{in_ticks}</InPoint>\n\
             \t\t\t<OutPoint>{out_ticks}</OutPoint>\n\
             \t\t</Clip>\n\
             \t\t<SecondaryContents Version=\"1\">\n\
             {sec_xml}\
             \t\t</SecondaryContents>\n\
             \t\t<AudioChannelLayout>{audio_layout}</AudioChannelLayout>\n\
             {secondary_idx_xml}\
             {audio_scaler_xml}\
             \t</AudioClip>",
            Uuid::new_v4()
        ));

        let subclip_id = self.alloc_id();
        self.push(format!(
            "\t<SubClip ObjectID=\"{subclip_id}\" ClassID=\"e0c58dc9-dbdd-4166-aef7-5db7e3f22e84\" Version=\"6\">\n\
             \t\t<Clip ObjectRef=\"{ac_id}\" />\n\
             \t\t<MasterClip ObjectURef=\"{master_clip_uid}\" />\n\
             \t\t<Name>{}</Name>\n\
             \t\t<OrigChGrp>{orig_ch_grp}</OrigChGrp>\n\
             \t</SubClip>",
            xml_escape(&clip.name)
        ));

        let speed_factor = if clip.speed_percent.is_finite() && clip.speed_percent.abs() > 1e-3 {
            clip.speed_percent.abs() / 100.0
        } else {
            1.0
        };
        let clip_dur_sec =
            (end_f.saturating_sub(start_f).max(1) as f64) / fps.as_f64().max(1.0);
        let chain_id = self.emit_audio_component_chain(
            clip,
            ch_count,
            audio_layout,
            in_ticks,
            speed_factor,
            clip_dur_sec,
        );

        let ti_id = self.alloc_id();
        let start_el = if start_ticks > 0 {
            format!("\t\t\t\t<Start>{start_ticks}</Start>\n")
        } else {
            String::new()
        };
        let deact_el = if !clip.enabled {
            "\t\t\t\t<Deactivated>true</Deactivated>\n"
        } else {
            ""
        };
        let head_el = head_tr
            .map(|id| format!("\t\t\t<HeadTransition ObjectRef=\"{id}\" />\n"))
            .unwrap_or_default();
        let tail_el = tail_tr
            .map(|id| format!("\t\t\t<TailTransition ObjectRef=\"{id}\" />\n"))
            .unwrap_or_default();

        self.push(format!(
            "\t<AudioClipTrackItem ObjectID=\"{ti_id}\" ClassID=\"064ec682-9ba6-11d5-af2d-9ca32c7d6164\" Version=\"11\">\n\
             \t\t<ClipTrackItem Version=\"8\">\n\
             \t\t\t<ComponentOwner Version=\"1\">\n\
             \t\t\t\t<Components ObjectRef=\"{chain_id}\" />\n\
             \t\t\t</ComponentOwner>\n\
             \t\t\t<TrackItem Version=\"4\">\n\
             {start_el}\
             \t\t\t\t<End>{end_ticks}</End>\n\
             {deact_el}\
             \t\t\t</TrackItem>\n\
             \t\t\t<SubClip ObjectRef=\"{subclip_id}\" />\n\
             {head_el}\
             {tail_el}\
             \t\t</ClipTrackItem>\n\
             \t\t<ID>{}</ID>\n\
             \t\t<PreRenderComponentChainHashVersion>1</PreRenderComponentChainHashVersion>\n\
             \t</AudioClipTrackItem>",
            Uuid::new_v4()
        ));

        Some(ti_id)
    }

    /// Resolve `(source_id, master_clip_uid, base_markers_id, asset_dur_ticks, multicam_angle_idx)`.
    pub(super) fn resolve_clip_source(
        &mut self,
        clip: &Clip,
        kind: TrackKind,
    ) -> Option<(u64, String, u64, i64, Option<u32>)> {
        if clip.source_kind.is_nested_container()
            && let Some(sh) = self.seq_handles.get(&clip.media_id).cloned()
        {
            let src_id = if kind == TrackKind::Video {
                sh.video_source_id
            } else {
                sh.audio_source_id
            };
            let angle_idx = if clip.source_kind == ClipSourceKind::MulticamClip {
                Some(resolve_multicam_angle_index(
                    clip.active_angle.as_deref(),
                    &sh.track_names,
                ))
            } else {
                None
            };
            let empty_markers = self.emit_markers(&[], Rational::FPS_25);
            return Some((src_id, sh.master_clip_uid, empty_markers, 0, angle_idx));
        }

        let norm_clip_path = clip.media_path.replace('\\', "/").to_ascii_lowercase();
        let handle = self
            .media_by_id
            .get(&clip.media_id)
            .or_else(|| self.media_by_path.get(&norm_clip_path))
            .cloned()?;
        let src_id = if kind == TrackKind::Video {
            handle.video_source_id.or(handle.audio_source_id)?
        } else {
            handle.audio_source_id.or(handle.video_source_id)?
        };
        Some((
            src_id,
            handle.master_clip_uid,
            handle.markers_id,
            handle.asset_duration_ticks,
            None,
        ))
    }

    pub(super) fn compute_clip_source_timing(
        &self,
        clip: &Clip,
        seq_fps: Rational,
        timeline_dur_ticks: i64,
        _asset_dur_ticks: i64,
    ) -> (i64, i64, String, String) {
        let is_reversed = clip.reversed || clip.speed_percent < 0.0;
        let abs_speed = clip.speed_percent.abs();
        let is_freeze = abs_speed < 0.01;
        let speed_factor = if is_freeze {
            0.005
        } else if abs_speed.is_finite() && abs_speed > 0.0 {
            abs_speed / 100.0
        } else {
            1.0
        };

        let speed_xml = if (speed_factor - 1.0).abs() > 1e-4 {
            format!("\t\t\t<PlaybackSpeed>{speed_factor:.6}</PlaybackSpeed>\n")
        } else {
            String::new()
        };
        let reverse_xml = if is_reversed {
            "\t\t\t<PlayBackwards>true</PlayBackwards>\n".to_string()
        } else {
            String::new()
        };

        if !is_freeze
            && let (Some(in_t), Some(out_t)) = (clip.source_in_ticks, clip.source_out_ticks)
            && out_t > in_t
        {
            return (in_t, out_t, speed_xml, reverse_xml);
        }

        let source_span = ((timeline_dur_ticks as f64) * speed_factor)
            .round()
            .max(1.0) as i64;
        // All format readers (including `nle-resolve`) normalize `clip.source_in_frame` into
        // canonical source-media frames at `clip.source_fps`.
        let in_rate = if clip.source_fps.num > 0 && clip.source_fps.den > 0 {
            clip.source_fps
        } else {
            seq_fps
        };
        let raw_in_ticks = clip
            .source_in_ticks
            .filter(|&t| t >= 0)
            .unwrap_or_else(|| in_rate.frames_to_adobe_ticks(clip.source_in_frame.max(0)));

        (raw_in_ticks, raw_in_ticks.saturating_add(source_span), speed_xml, reverse_xml)
    }

    pub(super) fn clip_label_xml(&self, clip: &Clip, is_container: bool) -> String {
        if !self.options.include_clip_colors {
            return String::new();
        }
        let preset_idx = clip.label_preset_index.or_else(|| {
            clip.label_name
                .as_deref()
                .and_then(|s| s.rsplit('.').next()?.parse::<u8>().ok())
        });
        let Some(idx) = preset_idx else {
            if is_container {
                return "\t\t\t<Node Version=\"1\"><Properties Version=\"1\">\n\
                        \t\t\t\t<asl.clip.label.color>19005</asl.clip.label.color>\n\
                        \t\t\t\t<asl.clip.label.name>BE.Prefs.LabelColors.5</asl.clip.label.name>\n\
                        \t\t\t</Properties></Node>\n"
                    .to_string();
            }
            return String::new();
        };
        let color_int = premiere_label_color_int(idx);
        format!(
            "\t\t\t<Node Version=\"1\"><Properties Version=\"1\">\n\
             \t\t\t\t<asl.clip.label.color>{color_int}</asl.clip.label.color>\n\
             \t\t\t\t<asl.clip.label.name>BE.Prefs.LabelColors.{idx}</asl.clip.label.name>\n\
             \t\t\t</Properties></Node>\n"
        )
    }

    pub(super) fn emit_markers(&mut self, markers: &[Marker], fps: Rational) -> u64 {
        let mut entries: Vec<(String, u64)> = Vec::with_capacity(markers.len());
        for m in markers {
            let marker_uid = Uuid::new_v4().to_string();
            let start_ticks = fps.frames_to_adobe_ticks(m.frame.max(0));
            let dur_ticks = if m.duration_frames > 1 {
                fps.frames_to_adobe_ticks(m.duration_frames)
            } else {
                0
            };
            let color_abgr = marker_color_to_premiere_argb(&m.color);
            let mut inner = serde_json::Map::new();
            let comment_text = if m.keywords.is_empty() {
                m.comment.clone()
            } else {
                let kw_line = format!("Keywords: {}", m.keywords.join(", "));
                if m.comment.is_empty() {
                    kw_line
                } else if m.comment.contains(&kw_line) {
                    m.comment.clone()
                } else {
                    format!("{}\n{kw_line}", m.comment)
                }
            };
            if !comment_text.is_empty() {
                inner.insert(
                    "mComment".into(),
                    serde_json::Value::String(comment_text),
                );
            }
            if dur_ticks > 0 {
                inner.insert(
                    "mDuration".into(),
                    serde_json::json!({ "ticks": dur_ticks }),
                );
            }
            let mut cue_list: Vec<serde_json::Value> = Vec::new();
            for (k, v) in &m.extra {
                if let Some(cue_key) = k.strip_prefix("cue:") {
                    cue_list.push(serde_json::json!({
                        "mKey": cue_key,
                        "mValue": v,
                    }));
                }
            }
            if let Some(abgr) = color_abgr {
                cue_list.push(serde_json::json!({
                    "mKey": format!("keywordExtDVAv1_{}", Uuid::new_v4()),
                    "mValue": format!("{{\"color\":{abgr}}}"),
                }));
            }
            if !cue_list.is_empty() {
                inner.insert("mCuePointList".into(), serde_json::Value::Array(cue_list));
            }
            if let Some(cpt) = m.extra.get("cue_point_type").filter(|s| !s.is_empty()) {
                inner.insert(
                    "mCuePointType".into(),
                    serde_json::Value::String(cpt.clone()),
                );
            }
            if let Some(loc) = m.extra.get("location").filter(|s| !s.is_empty()) {
                inner.insert("mLocation".into(), serde_json::Value::String(loc.clone()));
            }
            inner.insert(
                "mMarkerID".into(),
                serde_json::Value::String(marker_uid.clone()),
            );
            inner.insert("mName".into(), serde_json::Value::String(m.name.clone()));
            inner.insert(
                "mStartTime".into(),
                serde_json::json!({ "ticks": start_ticks }),
            );
            if let Some(target) = m.extra.get("target").filter(|s| !s.is_empty()) {
                inner.insert("mTarget".into(), serde_json::Value::String(target.clone()));
            }
            inner.insert(
                "mType".into(),
                serde_json::Value::String(m.marker_type.as_premiere_type().into()),
            );
            let payload = serde_json::json!({ "DVAMarker": inner }).to_string();

            let mid = self.alloc_id();
            self.push(format!(
                "\t<Marker ObjectID=\"{mid}\" ClassID=\"a45508e0-3ff7-4d04-90a7-2e0dfff4c910\" Version=\"3\">\n\
                 \t\t<DVAMarker>{}</DVAMarker>\n\
                 \t</Marker>",
                xml_escape(&payload)
            ));
            entries.push((marker_uid, mid));
        }

        let container_id = self.alloc_id();
        let mut inner_xml = String::new();
        if !entries.is_empty() {
            inner_xml.push_str("\t\t<Markers Version=\"1\">\n");
            for (idx, (uid, mid)) in entries.iter().enumerate() {
                inner_xml.push_str(&format!(
                    "\t\t\t<Marker Version=\"1\" Index=\"{idx}\">\n\
                     \t\t\t\t<First>{uid}</First>\n\
                     \t\t\t\t<Second ObjectRef=\"{mid}\" />\n\
                     \t\t\t</Marker>\n"
                ));
            }
            inner_xml.push_str("\t\t</Markers>\n");
        }
        self.push(format!(
            "\t<Markers ObjectID=\"{container_id}\" ClassID=\"bee50706-b524-416c-9f03-b596ce5f6866\" Version=\"4\">\n\
             {inner_xml}\
             \t\t<ByGUID>byGUID</ByGUID>\n\
             \t\t<LastMetadataState>00000000-0000-0000-0000-000000000000</LastMetadataState>\n\
             \t\t<LastContentState>00000000-0000-0000-0000-000000000000</LastContentState>\n\
             \t</Markers>"
        ));
        container_id
    }
}

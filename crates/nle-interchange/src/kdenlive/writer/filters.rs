use super::subtitles::format_mlt_clock;
use crate::fcpxml::time::xml_escape;
use crate::kdenlive::color_masks::{
    build_rotoscoping_spline_json, emit_kdenlive_mask_apply, emit_kdenlive_mask_start_chain,
    emit_lumetri_as_kdenlive_filters, mask_blend_to_roto_alpha_op,
};
use nle_core::{BlendMode, Clip, Rational, TrackKind, Transition};

#[allow(clippy::too_many_arguments)]
pub(super) fn emit_clip_filters(
    out: &mut String,
    clip: &Clip,
    kind: TrackKind,
    entry_in_f: i64,
    entry_out_f: i64,
    filter_origin_in_f: i64,
    dur_f: i64,
    seq_w: u32,
    seq_h: u32,
    seq_fps: Rational,
    include_grades: bool,
    next_filter_idx: &mut usize,
) -> usize {
    let fps_f = seq_fps.as_f64().max(1.0);
    let mut grades_emitted = 0usize;
    let logical_dur_f = (entry_out_f - filter_origin_in_f + 1).max(1);

    if kind == TrackKind::Audio {
        // Audio fade-in (anchored at logical clip start `filter_origin_in_f`)
        if clip.fade_in_frames > 0 {
            let f_dur = clip.fade_in_frames.min(logical_dur_f);
            let fid = format!("filter{next_filter_idx}");
            *next_filter_idx += 1;
            out.push_str(&format!(
                "   <filter id=\"{fid}\" in=\"{}\" out=\"{}\">\n\
                 \x20   <property name=\"window\">75</property>\n\
                 \x20   <property name=\"max_gain\">20dB</property>\n\
                 \x20   <property name=\"channel_mask\">-1</property>\n\
                 \x20   <property name=\"mlt_service\">volume</property>\n\
                 \x20   <property name=\"kdenlive_id\">fadein</property>\n\
                 \x20   <property name=\"gain\">0</property>\n\
                 \x20   <property name=\"end\">1</property>\n\
                 \x20  </filter>\n",
                format_mlt_clock(filter_origin_in_f, seq_fps),
                format_mlt_clock(
                    filter_origin_in_f.saturating_add(f_dur - 1).min(entry_out_f),
                    seq_fps
                ),
            ));
        }

        // Audio fade-out
        if clip.fade_out_frames > 0 {
            let f_dur = clip.fade_out_frames.min(dur_f);
            let fid = format!("filter{next_filter_idx}");
            *next_filter_idx += 1;
            let f_in = (entry_out_f - f_dur + 1).max(entry_in_f);
            out.push_str(&format!(
                "   <filter id=\"{fid}\" in=\"{}\" out=\"{}\">\n\
                 \x20   <property name=\"window\">75</property>\n\
                 \x20   <property name=\"max_gain\">20dB</property>\n\
                 \x20   <property name=\"channel_mask\">-1</property>\n\
                 \x20   <property name=\"mlt_service\">volume</property>\n\
                 \x20   <property name=\"kdenlive_id\">fadeout</property>\n\
                 \x20   <property name=\"gain\">1</property>\n\
                 \x20   <property name=\"end\">0</property>\n\
                 \x20  </filter>\n",
                format_mlt_clock(f_in, seq_fps),
                format_mlt_clock(entry_out_f, seq_fps),
            ));
        }

        // Audio volume (static or keyframed in dB)
        if !clip.volume_keyframes.is_empty()
            || (clip.volume_db.is_finite() && clip.volume_db.abs() > 1e-4)
        {
            let fid = format!("filter{next_filter_idx}");
            *next_filter_idx += 1;
            let level_str = if clip.volume_keyframes.len() > 1 {
                clip.volume_keyframes
                    .iter()
                    .filter(|k| k.time_sec.is_finite() && k.value.is_finite())
                    .map(|k| {
                        let offset = (k.time_sec * fps_f).round().clamp(-1e12, 1e12) as i64;
                        let abs_f = filter_origin_in_f.saturating_add(offset).max(0);
                        format!("{}={:.3}", format_mlt_clock(abs_f, seq_fps), k.value)
                    })
                    .collect::<Vec<_>>()
                    .join(";")
            } else {
                let db = if clip.volume_db.is_finite() {
                    clip.volume_db
                } else {
                    0.0
                };
                format!(
                    "{}={:.3}",
                    format_mlt_clock(filter_origin_in_f, seq_fps),
                    db
                )
            };
            if !level_str.is_empty() {
                out.push_str(&format!(
                    "   <filter id=\"{fid}\">\n\
                     \x20   <property name=\"window\">75</property>\n\
                     \x20   <property name=\"max_gain\">20dB</property>\n\
                     \x20   <property name=\"level\">{level_str}</property>\n\
                     \x20   <property name=\"channel_mask\">-1</property>\n\
                     \x20   <property name=\"mlt_service\">volume</property>\n\
                     \x20   <property name=\"kdenlive_id\">volume</property>\n\
                     \x20  </filter>\n"
                ));
            }
        }

        // Audio pan
        if !clip.pan_keyframes.is_empty() || (clip.pan.is_finite() && clip.pan.abs() > 1e-3) {
            let fid = format!("filter{next_filter_idx}");
            *next_filter_idx += 1;
            let start_str = if clip.pan_keyframes.len() > 1 {
                clip.pan_keyframes
                    .iter()
                    .filter(|k| k.time_sec.is_finite() && k.value.is_finite())
                    .map(|k| {
                        let offset = (k.time_sec * fps_f).round().clamp(-1e12, 1e12) as i64;
                        let abs_f = filter_origin_in_f.saturating_add(offset).max(0);
                        let v = (k.value / 200.0 + 0.5).clamp(0.0, 1.0);
                        format!("{}={v:.4}", format_mlt_clock(abs_f, seq_fps))
                    })
                    .collect::<Vec<_>>()
                    .join(";")
            } else {
                let pan = if clip.pan.is_finite() { clip.pan } else { 0.0 };
                let v = (pan / 200.0 + 0.5).clamp(0.0, 1.0);
                format!("{v:.4}")
            };
            if !start_str.is_empty() {
                out.push_str(&format!(
                    "   <filter id=\"{fid}\">\n\
                     \x20   <property name=\"channel\">-1</property>\n\
                     \x20   <property name=\"mlt_service\">panner</property>\n\
                     \x20   <property name=\"kdenlive_id\">panner</property>\n\
                     \x20   <property name=\"start\">{start_str}</property>\n\
                     \x20  </filter>\n"
                ));
            }
        }

        // Audio pitch shift (`rbpitch` — `data/effects/rbpitchscale.xml`)
        if clip.pitch_semitones.is_finite() && clip.pitch_semitones.abs() > 1e-3 {
            let fid = format!("filter{next_filter_idx}");
            *next_filter_idx += 1;
            let pitchscale = 2.0_f64
                .powf(clip.pitch_semitones.clamp(-24.0, 24.0) / 12.0)
                .clamp(0.1, 10.0);
            out.push_str(&format!(
                "   <filter id=\"{fid}\">\n\
                 \x20   <property name=\"mlt_service\">rbpitch</property>\n\
                 \x20   <property name=\"kdenlive_id\">rbpitch</property>\n\
                 \x20   <property name=\"pitchscale\">{pitchscale:.5}</property>\n\
                 \x20   <property name=\"stretch\">0</property>\n\
                 \x20   <property name=\"latency\">0</property>\n\
                 \x20  </filter>\n"
            ));
        }
    } else {
        // Video fade-in (`fade_from_black`, anchored at logical clip start `filter_origin_in_f`)
        if clip.fade_in_frames > 0 {
            let f_dur = clip.fade_in_frames.min(logical_dur_f);
            let fid = format!("filter{next_filter_idx}");
            *next_filter_idx += 1;
            out.push_str(&format!(
                "   <filter id=\"{fid}\" in=\"{}\" out=\"{}\">\n\
                 \x20   <property name=\"start\">1</property>\n\
                 \x20   <property name=\"level\">1</property>\n\
                 \x20   <property name=\"mlt_service\">brightness</property>\n\
                 \x20   <property name=\"kdenlive_id\">fade_from_black</property>\n\
                 \x20   <property name=\"alpha\">00:00:00.000=0;{}=1</property>\n\
                 \x20  </filter>\n",
                format_mlt_clock(filter_origin_in_f, seq_fps),
                format_mlt_clock(
                    filter_origin_in_f.saturating_add(f_dur - 1).min(entry_out_f),
                    seq_fps
                ),
                format_mlt_clock((f_dur - 1).max(0), seq_fps),
            ));
        }

        // Video fade-out (`fade_to_black`)
        if clip.fade_out_frames > 0 {
            let f_dur = clip.fade_out_frames.min(dur_f);
            let fid = format!("filter{next_filter_idx}");
            *next_filter_idx += 1;
            let f_in = (entry_out_f - f_dur + 1).max(entry_in_f);
            out.push_str(&format!(
                "   <filter id=\"{fid}\" in=\"{}\" out=\"{}\">\n\
                 \x20   <property name=\"start\">1</property>\n\
                 \x20   <property name=\"level\">1</property>\n\
                 \x20   <property name=\"mlt_service\">brightness</property>\n\
                 \x20   <property name=\"kdenlive_id\">fade_to_black</property>\n\
                 \x20   <property name=\"alpha\">00:00:00.000=1;{}=0</property>\n\
                 \x20  </filter>\n",
                format_mlt_clock(f_in, seq_fps),
                format_mlt_clock(entry_out_f, seq_fps),
                format_mlt_clock((f_dur - 1).max(0), seq_fps),
            ));
        }

        // Video Transform / Opacity / Blend / Anchor (`qtblend`)
        let has_anchor = clip.motion.anchor_x.abs() > 1e-4
            || clip.motion.anchor_y.abs() > 1e-4
            || !clip.motion.anchor_keyframes.is_empty();
        let has_transform = (clip.motion.scale - 100.0).abs() > 1e-3
            || clip.motion.scale_y.is_some()
            || clip.motion.position_x.abs() > 1e-4
            || clip.motion.position_y.abs() > 1e-4
            || clip.motion.rotation.abs() > 1e-3
            || has_anchor
            || clip.motion.has_any_keyframes()
            || (clip.opacity - 100.0).abs() > 1e-3
            || !clip.opacity_keyframes.is_empty()
            || !clip.blend_mode.is_normal();

        if has_transform {
            let fid = format!("filter{next_filter_idx}");
            *next_filter_idx += 1;
            let rect_str = build_qtblend_rect(
                clip,
                filter_origin_in_f,
                seq_w.max(1) as f64,
                seq_h.max(1) as f64,
                seq_fps,
            );
            let rot_str = build_qtblend_rotation(clip, filter_origin_in_f, seq_fps);
            let comp_code = blend_mode_to_qtblend_code(clip.blend_mode);
            out.push_str(&format!(
                "   <filter id=\"{fid}\">\n\
                 \x20   <property name=\"mlt_service\">qtblend</property>\n\
                 \x20   <property name=\"kdenlive_id\">qtblend</property>\n\
                 \x20   <property name=\"rect\">{rect_str}</property>\n\
                 \x20   <property name=\"rotation\">{rot_str}</property>\n\
                 \x20   <property name=\"compositing\">{comp_code}</property>\n\
                 \x20   <property name=\"distort\">{}</property>\n\
                 \x20   <property name=\"rotate_center\">1</property>\n",
                if clip.motion.scale_y.is_some() || !clip.motion.scale_y_keyframes.is_empty() {
                    1
                } else {
                    0
                }
            ));
            if has_anchor {
                let anchor_str = build_qtblend_anchor(clip, filter_origin_in_f, seq_fps);
                out.push_str(&format!(
                    "    <property name=\"rotate_anchor\">{anchor_str}</property>\n"
                ));
            }
            out.push_str("   </filter>\n");
        }

        // Video Flip H / Flip V
        if clip.motion.flip_h {
            let fid = format!("filter{next_filter_idx}");
            *next_filter_idx += 1;
            out.push_str(&format!(
                "   <filter id=\"{fid}\">\n\
                 \x20   <property name=\"mlt_service\">avfilter.hflip</property>\n\
                 \x20   <property name=\"kdenlive_id\">avfilter.hflip</property>\n\
                 \x20  </filter>\n"
            ));
        }
        if clip.motion.flip_v {
            let fid = format!("filter{next_filter_idx}");
            *next_filter_idx += 1;
            out.push_str(&format!(
                "   <filter id=\"{fid}\">\n\
                 \x20   <property name=\"mlt_service\">avfilter.vflip</property>\n\
                 \x20   <property name=\"kdenlive_id\">avfilter.vflip</property>\n\
                 \x20  </filter>\n"
            ));
        }

        // Video Crop: animated -> `qtcrop`, static -> `crop`
        let has_crop_kfs = clip.motion.crop_left_keyframes.len() > 1
            || clip.motion.crop_right_keyframes.len() > 1
            || clip.motion.crop_top_keyframes.len() > 1
            || clip.motion.crop_bottom_keyframes.len() > 1;
        if has_crop_kfs {
            let fid = format!("filter{next_filter_idx}");
            *next_filter_idx += 1;
            let rect_str = build_qtcrop_rect(
                clip,
                filter_origin_in_f,
                seq_w.max(1) as f64,
                seq_h.max(1) as f64,
                seq_fps,
            );
            out.push_str(&format!(
                "   <filter id=\"{fid}\">\n\
                 \x20   <property name=\"mlt_service\">qtcrop</property>\n\
                 \x20   <property name=\"kdenlive_id\">qtcrop</property>\n\
                 \x20   <property name=\"rect\">{rect_str}</property>\n\
                 \x20   <property name=\"radius\">0</property>\n\
                 \x20   <property name=\"circle\">0</property>\n\
                 \x20   <property name=\"color\">0x00000000</property>\n\
                 \x20  </filter>\n"
            ));
        } else if clip.motion.crop_left.abs() > 1e-3
            || clip.motion.crop_right.abs() > 1e-3
            || clip.motion.crop_top.abs() > 1e-3
            || clip.motion.crop_bottom.abs() > 1e-3
        {
            let fid = format!("filter{next_filter_idx}");
            *next_filter_idx += 1;
            let sw = clip.source_width.max(seq_w).max(1) as f64;
            let sh = clip.source_height.max(seq_h).max(1) as f64;
            out.push_str(&format!(
                "   <filter id=\"{fid}\">\n\
                 \x20   <property name=\"mlt_service\">crop</property>\n\
                 \x20   <property name=\"kdenlive_id\">crop</property>\n\
                 \x20   <property name=\"left\">{}</property>\n\
                 \x20   <property name=\"right\">{}</property>\n\
                 \x20   <property name=\"top\">{}</property>\n\
                 \x20   <property name=\"bottom\">{}</property>\n\
                 \x20  </filter>\n",
                (clip.motion.crop_left / 100.0 * sw).round() as i64,
                (clip.motion.crop_right / 100.0 * sw).round() as i64,
                (clip.motion.crop_top / 100.0 * sh).round() as i64,
                (clip.motion.crop_bottom / 100.0 * sh).round() as i64,
            ));
        }

        // Structured Color Grading (`LumetriData` -> native Kdenlive color filters + optional masks)
        if include_grades {
            for grade in &clip.lumetri_effects {
                if emit_lumetri_as_kdenlive_filters(
                    out,
                    grade,
                    filter_origin_in_f,
                    entry_out_f,
                    seq_w.max(1) as f64,
                    seq_h.max(1) as f64,
                    seq_fps,
                    next_filter_idx,
                ) {
                    grades_emitted += 1;
                }
            }
        }
    }

    // Native MLT / Kdenlive effects + cross-NLE mapped Blur/Mosaic & masked effect pipelines
    for eff in &clip.effects {
        if eff.is_intrinsic {
            continue;
        }
        let mn_lower = eff.match_name.to_ascii_lowercase();

        // Standalone rotoscoping or parameterless frei0r.alphaspot mask effect
        let is_standalone_mask_effect = (mn_lower == "rotoscoping"
            || (mn_lower == "frei0r.alphaspot" && eff.parameters.is_empty()))
            && !eff.masks.is_empty()
            && kind == TrackKind::Video;
        if is_standalone_mask_effect {
            let mut emitted_any = false;
            let safe_w = seq_w.max(1) as f64;
            let safe_h = seq_h.max(1) as f64;
            for mask in &eff.masks {
                if (!mask.enabled && eff.enabled) || mask.is_ai_mask() {
                    continue;
                }
                if let Some(spline_json) = build_rotoscoping_spline_json(
                    mask,
                    filter_origin_in_f,
                    entry_out_f,
                    safe_w,
                    safe_h,
                    seq_fps,
                ) {
                    let (norm_blend, norm_invert) = mask.normalized_blend_and_invert();
                    let alpha_op = mask_blend_to_roto_alpha_op(norm_blend, !emitted_any);
                    emitted_any = true;
                    let fid = format!("filter{next_filter_idx}");
                    *next_filter_idx += 1;
                    let feather_px = if mask.feather.is_finite() {
                        (mask.feather * safe_w).round().clamp(0.0, 500.0) as i64
                    } else {
                        0
                    };
                    let disable_prop = if !eff.enabled {
                        "    <property name=\"disable\">1</property>\n"
                    } else {
                        ""
                    };
                    out.push_str(&format!(
                        "   <filter id=\"{fid}\">\n\
                         \x20   <property name=\"mlt_service\">rotoscoping</property>\n\
                         \x20   <property name=\"kdenlive_id\">rotoscoping</property>\n\
                         {disable_prop}\
                         \x20   <property name=\"spline\">{}</property>\n\
                         \x20   <property name=\"mode\">alpha</property>\n\
                         \x20   <property name=\"alpha_operation\">{alpha_op}</property>\n\
                         \x20   <property name=\"invert\">{}</property>\n\
                         \x20   <property name=\"feather\">{feather_px}</property>\n\
                         \x20   <property name=\"feather_passes\">1</property>\n\
                         \x20  </filter>\n",
                        xml_escape(&spline_json),
                        if norm_invert { 1 } else { 0 },
                    ));
                }
            }
            continue;
        }

        let is_mlt_native = mn_lower.starts_with("avfilter.")
            || mn_lower.starts_with("frei0r.")
            || mn_lower.starts_with("ladspa.")
            || mn_lower == "lift_gamma_gain"
            || mn_lower == "vidstab";

        // Also support cross-NLE native censoring Blur / Mosaic effects (with or without masks)
        let mapped_cross_nle: Option<(&str, Vec<(&str, String)>)> = if is_mlt_native {
            None
        } else if kind == TrackKind::Video
            && (mn_lower.contains("blur")
                || mn_lower.contains("gblur")
                || eff.display_name.to_ascii_lowercase().contains("gaussian blur"))
        {
            let sigma = eff
                .parameters
                .iter()
                .find(|p| {
                    let n = p.name.to_ascii_lowercase();
                    n.contains("blur") || n.contains("radius") || n.contains("sigma") || n.contains("amount")
                })
                .and_then(|p| p.value.trim().parse::<f64>().ok())
                .filter(|v| v.is_finite())
                .map(|v| (v.abs() * 0.5).clamp(1.0, 100.0))
                .unwrap_or(20.0);
            Some(("avfilter.gblur", vec![("av.sigma", format!("{sigma:.2}"))]))
        } else if kind == TrackKind::Video
            && (mn_lower.contains("mosaic")
                || mn_lower.contains("pixel")
                || eff.display_name.to_ascii_lowercase().contains("mosaic")
                || eff.display_name.to_ascii_lowercase().contains("pixellate"))
        {
            Some((
                "frei0r.pixeliz0r",
                vec![
                    ("BlockSizeX", "0.04".to_string()),
                    ("BlockSizeY", "0.04".to_string()),
                ],
            ))
        } else {
            None
        };

        if !is_mlt_native && mapped_cross_nle.is_none() {
            continue;
        }

        let has_vector_masks =
            kind == TrackKind::Video && eff.masks.iter().any(|m| m.enabled && !m.is_ai_mask());
        let masked = if has_vector_masks {
            emit_kdenlive_mask_start_chain(
                out,
                &eff.masks,
                filter_origin_in_f,
                entry_out_f,
                seq_w.max(1) as f64,
                seq_h.max(1) as f64,
                seq_fps,
                next_filter_idx,
            )
        } else {
            false
        };

        let fid = format!("filter{next_filter_idx}");
        *next_filter_idx += 1;
        out.push_str(&format!("   <filter id=\"{fid}\">\n"));
        if let Some((svc_name, params)) = mapped_cross_nle {
            out.push_str(&format!(
                "    <property name=\"mlt_service\">{svc_name}</property>\n"
            ));
            out.push_str(&format!(
                "    <property name=\"kdenlive_id\">{svc_name}</property>\n"
            ));
            if !eff.enabled {
                out.push_str("    <property name=\"disable\">1</property>\n");
            }
            for (k, v) in params {
                out.push_str(&format!(
                    "    <property name=\"{k}\">{}</property>\n",
                    xml_escape(&v)
                ));
            }
        } else {
            out.push_str(&format!(
                "    <property name=\"mlt_service\">{}</property>\n",
                xml_escape(&eff.match_name)
            ));
            out.push_str(&format!(
                "    <property name=\"kdenlive_id\">{}</property>\n",
                xml_escape(&eff.match_name)
            ));
            if !eff.enabled {
                out.push_str("    <property name=\"disable\">1</property>\n");
            }
            for p in &eff.parameters {
                out.push_str(&format!(
                    "    <property name=\"{}\">{}</property>\n",
                    xml_escape(&p.name),
                    xml_escape(&p.value)
                ));
            }
        }
        out.push_str("   </filter>\n");

        if masked {
            emit_kdenlive_mask_apply(out, next_filter_idx);
        }
    }

    grades_emitted
}

pub(super) fn map_transition_to_kdenlive_service(tr: &Transition) -> (&'static str, &'static str) {
    let lower = format!(
        "{} {}",
        tr.name.to_ascii_lowercase(),
        tr.effect_id.to_ascii_lowercase()
    );
    if lower.contains("wipe") {
        ("composite", "wipe")
    } else if lower.contains("slide") || lower.contains("push") {
        ("affine", "slide")
    } else {
        ("luma", "dissolve")
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn emit_same_track_mix_transition(
    xml: &mut String,
    tr: &Transition,
    kind: TrackKind,
    in_frame: i64,
    out_frame: i64,
    mix_cut: i64,
    reverse: bool,
    seq_fps: Rational,
    next_transition_idx: &mut usize,
) {
    let tid = format!("transition{next_transition_idx}");
    *next_transition_idx += 1;
    let in_clock = format_mlt_clock(in_frame, seq_fps);
    let out_clock = format_mlt_clock((out_frame - 1).max(in_frame), seq_fps);

    if kind == TrackKind::Audio {
        // Kdenlive audio same-track mix (`trackmodel.cpp:2160-2172`)
        xml.push_str(&format!(
            "  <transition id=\"{tid}\" in=\"{in_clock}\" out=\"{out_clock}\">\n\
             \x20  <property name=\"a_track\">0</property>\n\
             \x20  <property name=\"b_track\">1</property>\n\
             \x20  <property name=\"start\">-1</property>\n\
             \x20  <property name=\"accepts_blanks\">1</property>\n\
             \x20  <property name=\"mlt_service\">mix</property>\n\
             \x20  <property name=\"kdenlive_id\">mix</property>\n\
             \x20  <property name=\"kdenlive:mixcut\">{mix_cut}</property>\n"
        ));
        if reverse {
            xml.push_str("   <property name=\"reverse\">1</property>\n");
        }
        xml.push_str("  </transition>\n");
    } else {
        // Kdenlive video same-track mix (`trackmodel.cpp:2174-2200`):
        // Always wire a_track=0 and b_track=1 so MLT never receives `a_track > b_track`.
        let (svc, kid) = map_transition_to_kdenlive_service(tr);
        let mix_kid = if svc == "luma" { "luma" } else { kid };
        xml.push_str(&format!(
            "  <transition id=\"{tid}\" in=\"{in_clock}\" out=\"{out_clock}\">\n\
             \x20  <property name=\"a_track\">0</property>\n\
             \x20  <property name=\"b_track\">1</property>\n\
             \x20  <property name=\"mlt_service\">{svc}</property>\n\
             \x20  <property name=\"kdenlive_id\">{mix_kid}</property>\n\
             \x20  <property name=\"kdenlive:mixcut\">{mix_cut}</property>\n"
        ));
        match svc {
            "luma" => {
                if reverse {
                    xml.push_str("   <property name=\"reverse\">1</property>\n");
                }
            }
            "composite" => {
                let geometry = if reverse {
                    "0=0% 0% 100% 100% 100%;-1=0% 0% 100% 100% 0%"
                } else {
                    "0=0% 0% 100% 100% 0%;-1=0% 0% 100% 100% 100%"
                };
                xml.push_str(&format!(
                    "   <property name=\"aligned\">0</property>\n\
                     \x20  <property name=\"fill\">1</property>\n\
                     \x20  <property name=\"geometry\">{geometry}</property>\n"
                ));
            }
            "affine" => {
                let rect = if reverse {
                    "0=0% 0% 100% 100% 100%;-1=-100% 0% 100% 100% 100%"
                } else {
                    "0=-100% 0% 100% 100% 100%;-1=0% 0% 100% 100% 100%"
                };
                xml.push_str(&format!(
                    "   <property name=\"rect\">{rect}</property>\n"
                ));
            }
            _ => {}
        }
        xml.push_str("  </transition>\n");
    }
}

pub(super) fn build_qtblend_anchor(clip: &Clip, entry_in_f: i64, seq_fps: Rational) -> String {
    let fps_f = seq_fps.as_f64().max(1.0);
    let kf_parts: Vec<String> = clip
        .motion
        .anchor_keyframes
        .iter()
        .filter(|k| k.time_sec.is_finite() && k.x.is_finite() && k.y.is_finite())
        .map(|k| {
            let offset = (k.time_sec * fps_f).round().clamp(-1e12, 1e12) as i64;
            let abs_f = entry_in_f.saturating_add(offset).max(0);
            let ax = k.x + 0.5;
            let ay = 0.5 + k.y;
            format!("{}={ax:.4} {ay:.4}", format_mlt_clock(abs_f, seq_fps))
        })
        .collect();
    if !kf_parts.is_empty() {
        kf_parts.join(";")
    } else {
        let ax = if clip.motion.anchor_x.is_finite() {
            clip.motion.anchor_x + 0.5
        } else {
            0.5
        };
        let ay = if clip.motion.anchor_y.is_finite() {
            0.5 + clip.motion.anchor_y
        } else {
            0.5
        };
        format!("{}={ax:.4} {ay:.4}", format_mlt_clock(entry_in_f, seq_fps))
    }
}

pub(super) fn build_qtcrop_rect(
    clip: &Clip,
    entry_in_f: i64,
    seq_w: f64,
    seq_h: f64,
    seq_fps: Rational,
) -> String {
    let fps_f = seq_fps.as_f64().max(1.0);
    let mut times: Vec<f64> = vec![0.0];
    for list in [
        &clip.motion.crop_left_keyframes,
        &clip.motion.crop_right_keyframes,
        &clip.motion.crop_top_keyframes,
        &clip.motion.crop_bottom_keyframes,
    ] {
        for k in list {
            if !times.iter().any(|t| (t - k.time_sec).abs() < 1e-4) {
                times.push(k.time_sec);
            }
        }
    }
    times.sort_by(|a, b| a.total_cmp(b));

    let eval_scalar = |kfs: &[nle_core::ScalarKeyframe], fallback: f64, t: f64| -> f64 {
        if kfs.is_empty() {
            return fallback;
        }
        if kfs.len() == 1 || t <= kfs[0].time_sec {
            return kfs[0].value;
        }
        let last = kfs[kfs.len() - 1];
        if t >= last.time_sec {
            return last.value;
        }
        for w in kfs.windows(2) {
            if t >= w[0].time_sec && t <= w[1].time_sec {
                let dt = w[1].time_sec - w[0].time_sec;
                let a = if dt.abs() > 1e-9 {
                    (t - w[0].time_sec) / dt
                } else {
                    0.0
                };
                return w[0].value + (w[1].value - w[0].value) * a;
            }
        }
        last.value
    };

    times
        .into_iter()
        .map(|t| {
            let cl = eval_scalar(&clip.motion.crop_left_keyframes, clip.motion.crop_left, t);
            let cr = eval_scalar(&clip.motion.crop_right_keyframes, clip.motion.crop_right, t);
            let ct = eval_scalar(&clip.motion.crop_top_keyframes, clip.motion.crop_top, t);
            let cb = eval_scalar(
                &clip.motion.crop_bottom_keyframes,
                clip.motion.crop_bottom,
                t,
            );
            let x = (cl / 100.0 * seq_w).round() as i64;
            let y = (ct / 100.0 * seq_h).round() as i64;
            let w = ((100.0 - cl - cr).max(0.0) / 100.0 * seq_w).round() as i64;
            let h = ((100.0 - ct - cb).max(0.0) / 100.0 * seq_h).round() as i64;
            let offset = (t * fps_f).round().clamp(-1e12, 1e12) as i64;
            let abs_f = entry_in_f.saturating_add(offset).max(0);
            format!("{}={x} {y} {w} {h}", format_mlt_clock(abs_f, seq_fps))
        })
        .collect::<Vec<_>>()
        .join(";")
}

pub(super) fn label_color_to_hex(color: &str) -> &'static str {
    match color.trim().to_ascii_lowercase().as_str() {
        "purple" | "violet" | "lavender" | "magenta" => "#9b59b6",
        "blue" | "cerulean" | "sky" | "cobalt" => "#3daee9",
        "cyan" | "teal" | "aqua" => "#1abc9c",
        "green" | "forest" | "lime" | "mint" => "#1cdc9a",
        "yellow" | "mango" | "gold" => "#c9ce3b",
        "orange" | "apricot" => "#fdbc4b",
        "red" | "rose" | "coral" | "crimson" => "#da4453",
        "pink" | "fuchsia" => "#f477b4",
        _ => "#3daee9",
    }
}

pub(super) fn build_qtblend_rect(
    clip: &Clip,
    entry_in_f: i64,
    seq_w: f64,
    seq_h: f64,
    seq_fps: Rational,
) -> String {
    let fps_f = seq_fps.as_f64().max(1.0);
    // Collect all unique keyframe timestamps
    let mut times: Vec<f64> = Vec::new();
    for k in &clip.motion.position_keyframes {
        times.push(k.time_sec);
    }
    for k in &clip.motion.scale_keyframes {
        times.push(k.time_sec);
    }
    for k in &clip.motion.scale_y_keyframes {
        times.push(k.time_sec);
    }
    for k in &clip.opacity_keyframes {
        times.push(k.time_sec);
    }
    if times.is_empty() {
        times.push(0.0);
    }
    times.sort_by(|a, b| a.total_cmp(b));
    times.dedup_by(|a, b| (*a - *b).abs() < 1e-4);

    let eval_scalar = |kfs: &[nle_core::ScalarKeyframe], t: f64, fallback: f64| -> f64 {
        if kfs.is_empty() {
            return fallback;
        }
        if t <= kfs[0].time_sec {
            return kfs[0].value;
        }
        if t >= kfs[kfs.len() - 1].time_sec {
            return kfs[kfs.len() - 1].value;
        }
        for w in kfs.windows(2) {
            if t >= w[0].time_sec && t <= w[1].time_sec {
                let dt = (w[1].time_sec - w[0].time_sec).max(1e-9);
                let a = (t - w[0].time_sec) / dt;
                return w[0].value + (w[1].value - w[0].value) * a;
            }
        }
        fallback
    };

    let eval_point = |kfs: &[nle_core::PointKeyframe], t: f64, fx: f64, fy: f64| -> (f64, f64) {
        if kfs.is_empty() {
            return (fx, fy);
        }
        if t <= kfs[0].time_sec {
            return (kfs[0].x, kfs[0].y);
        }
        if t >= kfs[kfs.len() - 1].time_sec {
            return (kfs[kfs.len() - 1].x, kfs[kfs.len() - 1].y);
        }
        for w in kfs.windows(2) {
            if t >= w[0].time_sec && t <= w[1].time_sec {
                let dt = (w[1].time_sec - w[0].time_sec).max(1e-9);
                let a = (t - w[0].time_sec) / dt;
                return (
                    w[0].x + (w[1].x - w[0].x) * a,
                    w[0].y + (w[1].y - w[0].y) * a,
                );
            }
        }
        (fx, fy)
    };

    times
        .into_iter()
        .map(|t| {
            let (px, py) = eval_point(
                &clip.motion.position_keyframes,
                t,
                clip.motion.position_x,
                clip.motion.position_y,
            );
            let sx = eval_scalar(&clip.motion.scale_keyframes, t, clip.motion.scale);
            let sy = if !clip.motion.scale_y_keyframes.is_empty() {
                eval_scalar(
                    &clip.motion.scale_y_keyframes,
                    t,
                    clip.motion.scale_y.unwrap_or(sx),
                )
            } else {
                clip.motion.scale_y.unwrap_or(sx)
            };
            let op = eval_scalar(&clip.opacity_keyframes, t, clip.opacity) / 100.0;

            let w = (sx / 100.0) * seq_w;
            let h = (sy / 100.0) * seq_h;
            let cx = (px + 0.5) * seq_w;
            let cy = (-py + 0.5) * seq_h;
            let x = cx - w * 0.5;
            let y = cy - h * 0.5;
            let offset = (t * fps_f).round().clamp(-1e12, 1e12) as i64;
            let abs_f = entry_in_f.saturating_add(offset).max(0);
            format!(
                "{}={x:.2} {y:.2} {w:.2} {h:.2} {:.6}",
                format_mlt_clock(abs_f, seq_fps),
                op.clamp(0.0, 1.0)
            )
        })
        .collect::<Vec<_>>()
        .join(";")
}

pub(super) fn build_qtblend_rotation(clip: &Clip, entry_in_f: i64, seq_fps: Rational) -> String {
    let fps_f = seq_fps.as_f64().max(1.0);
    if clip.motion.rotation_keyframes.len() > 1 {
        clip.motion
            .rotation_keyframes
            .iter()
            .filter(|k| k.time_sec.is_finite() && k.value.is_finite())
            .map(|k| {
                let offset = (k.time_sec * fps_f).round().clamp(-1e12, 1e12) as i64;
                let abs_f = entry_in_f.saturating_add(offset).max(0);
                format!("{}={:.4}", format_mlt_clock(abs_f, seq_fps), k.value)
            })
            .collect::<Vec<_>>()
            .join(";")
    } else {
        let rot = if clip.motion.rotation.is_finite() {
            clip.motion.rotation
        } else {
            0.0
        };
        format!("{}={rot:.4}", format_mlt_clock(entry_in_f, seq_fps))
    }
}

pub(super) fn blend_mode_to_qtblend_code(bm: BlendMode) -> i64 {
    match bm {
        BlendMode::Normal => 0,
        BlendMode::LinearDodgeAdd => 12,
        BlendMode::Multiply => 13,
        BlendMode::Screen => 14,
        BlendMode::Overlay => 15,
        BlendMode::Darken => 16,
        BlendMode::Lighten => 17,
        BlendMode::ColorDodge => 18,
        BlendMode::ColorBurn => 19,
        BlendMode::HardLight => 20,
        BlendMode::SoftLight => 21,
        BlendMode::Difference => 22,
        BlendMode::Exclusion => 23,
        _ => 0,
    }
}


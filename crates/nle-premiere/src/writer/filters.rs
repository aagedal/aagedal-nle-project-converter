use super::helpers::{
    EmittedTimeRemapping, finite_or, premiere_point_kf_suffix, premiere_scalar_kf_suffix,
};
use super::{PrprojBuilder, START_KF_SENTINEL};
use crate::text::premiere_binary_hash_b64;
use nle_core::{
    ADOBE_TICKS_PER_SECOND, LumetriData, PointKeyframe, ScalarKeyframe, SpeedKeyframe,
    clamped_speed_ease_handles, xml_escape,
};

impl<'a> PrprojBuilder<'a> {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn emit_lumetri_component(
        &mut self,
        lum: &LumetriData,
        comp_id_num: u32,
        in_ticks: i64,
        speed_factor: f64,
        frame_w: f64,
        frame_h: f64,
    ) -> u64 {
        let mut params = Vec::new();
        // Premiere Lumetri has no standalone 4th Offset wheel or Resolve HDR zone wheels;
        // fold Primary Offset RGB and HDR Global zone gently into Basic Correction.
        let mut temp = lum.temperature.unwrap_or(0.0);
        let mut tint = lum.tint.unwrap_or(0.0);
        let mut exp = lum.exposure.unwrap_or(0.0);
        let mut sat = lum.saturation;
        if let Some([or, og, ob]) = lum.offset_rgb
            && [or, og, ob].iter().all(|v| v.is_finite())
        {
            let oy = 0.2126 * or + 0.7152 * og + 0.0722 * ob;
            exp = (exp + oy * 1.2).clamp(-5.0, 5.0);
            temp = (temp + (or - ob) * 120.0).clamp(-100.0, 100.0);
            tint = (tint + ((or + ob) * 0.5 - og) * 120.0).clamp(-100.0, 100.0);
        }
        if let Some(ref hdr) = lum.hdr_grade
            && let Some(global) = hdr
                .zones
                .iter()
                .find(|z| z.name.eq_ignore_ascii_case("global"))
        {
            if lum.exposure.is_none() && global.exposure.is_finite() && global.exposure.abs() > 1e-4
            {
                exp = (exp + global.exposure).clamp(-5.0, 5.0);
            }
            if lum.temperature.is_none()
                && let Some(ht) = global.temp
                && ht.is_finite()
                && ht.abs() > 1e-4
            {
                temp = (temp + ht * 100.0).clamp(-100.0, 100.0);
            }
            if lum.tint.is_none()
                && let Some(hti) = global.tint
                && hti.is_finite()
                && hti.abs() > 1e-4
            {
                tint = (tint + hti * 100.0).clamp(-100.0, 100.0);
            }
            if sat.is_none()
                && let Some(hs) = global.saturation
                && hs.is_finite()
                && (hs - 1.0).abs() > 1e-4
            {
                sat = Some((hs * 100.0).clamp(0.0, 200.0));
            }
        }
        // Approximate negative Resolve Color-page Blur radius (sharpen) into Lumetri Creative Sharpen
        // when no explicit Mid/Detail Sharpen value is set.
        let eff_sharpen = lum.sharpen.or_else(|| {
            lum.blur_radius_rgb.and_then(|[r, g, b]| {
                let avg = (r + g + b) / 3.0;
                if avg.is_finite() && avg < -1e-4 {
                    Some((-avg * 1000.0).clamp(0.0, 100.0))
                } else {
                    None
                }
            })
        });
        let has_basic = lum.temperature.is_some()
            || temp.abs() > 1e-6
            || lum.tint.is_some()
            || tint.abs() > 1e-6
            || lum.exposure.is_some()
            || exp.abs() > 1e-6
            || lum.contrast.is_some()
            || lum.highlights.is_some()
            || lum.shadows.is_some()
            || lum.whites.is_some()
            || lum.blacks.is_some()
            || sat.is_some();
        if has_basic {
            params.push(self.emit_bool_param(" ", 3, true));
        }
        if lum.temperature.is_some() || temp.abs() > 1e-6 {
            params.push(self.emit_float_param("Temperature", 7, temp, -100.0, 100.0, None, None));
        }
        if lum.tint.is_some() || tint.abs() > 1e-6 {
            params.push(self.emit_float_param("Tint", 8, tint, -100.0, 100.0, None, None));
        }
        if lum.exposure.is_some() || exp.abs() > 1e-6 {
            params.push(self.emit_float_param("Exposure", 11, exp, -5.0, 5.0, None, None));
        }
        if let Some(v) = lum.contrast {
            params.push(self.emit_float_param("Contrast", 12, v, -100.0, 100.0, None, None));
        }
        if let Some(v) = lum.highlights {
            params.push(self.emit_float_param("Highlights", 13, v, -100.0, 100.0, None, None));
        }
        if let Some(v) = lum.shadows {
            params.push(self.emit_float_param("Shadows", 14, v, -100.0, 100.0, None, None));
        }
        if let Some(v) = lum.whites {
            params.push(self.emit_float_param("Whites", 15, v, -100.0, 100.0, None, None));
        }
        if let Some(v) = lum.blacks {
            params.push(self.emit_float_param("Blacks", 16, v, -100.0, 100.0, None, None));
        }
        if let Some(v) = sat {
            params.push(self.emit_float_param("Saturation", 20, v, 0.0, 200.0, None, None));
        }
        if eff_sharpen.is_some() || lum.vibrance.is_some() {
            params.push(self.emit_bool_param(" ", 23, true));
        }
        if let Some(v) = eff_sharpen {
            params.push(self.emit_float_param("Sharpen", 29, v, -100.0, 100.0, None, None));
        }
        if let Some(v) = lum.vibrance {
            params.push(self.emit_float_param("Vibrance", 30, v, -100.0, 100.0, None, None));
        }
        let has_rgb_curves = lum.curves.as_ref().is_some_and(|c| !c.is_empty());
        let has_hue_sat_curves = lum.hue_sat_curves.as_ref().is_some_and(|c| !c.is_empty());
        if has_rgb_curves || has_hue_sat_curves {
            params.push(self.emit_bool_param(" ", 37, true));
        }
        if let Some(ref curves) = lum.curves
            && !curves.is_empty()
        {
            params.push(self.emit_bool_param(" ", 118, true));
            let curves_b64 = crate::lumetri::encode_rgb_curves_param39(curves);
            params.push(self.emit_arb_param(" ", 39, 9, &curves_b64));
        }
        if let Some(ref hs) = lum.hue_sat_curves
            && !hs.is_empty()
        {
            if !hs.hue_vs_sat.is_empty() {
                params.push(self.emit_bool_param(" ", 104, true));
                let b64 = crate::lumetri::encode_hue_sat_curve_520(3, &hs.hue_vs_sat);
                params.push(self.emit_arb_param("Hue vs Sat", 42, 9, &b64));
            }
            if !hs.hue_vs_hue.is_empty() {
                params.push(self.emit_bool_param(" ", 105, true));
                let b64 = crate::lumetri::encode_hue_sat_curve_520(3, &hs.hue_vs_hue);
                params.push(self.emit_arb_param("Hue vs Hue", 106, 9, &b64));
            }
            if !hs.hue_vs_luma.is_empty() {
                params.push(self.emit_bool_param(" ", 107, true));
                let b64 = crate::lumetri::encode_hue_sat_curve_520(3, &hs.hue_vs_luma);
                params.push(self.emit_arb_param("Hue vs Luma", 108, 9, &b64));
            }
            if !hs.luma_vs_sat.is_empty() {
                params.push(self.emit_bool_param(" ", 109, true));
                let b64 = crate::lumetri::encode_hue_sat_curve_520(2, &hs.luma_vs_sat);
                params.push(self.emit_arb_param("Luma vs Sat", 110, 9, &b64));
            }
            if !hs.sat_vs_sat.is_empty() {
                params.push(self.emit_bool_param(" ", 111, true));
                let b64 = crate::lumetri::encode_hue_sat_curve_520(2, &hs.sat_vs_sat);
                params.push(self.emit_arb_param("Sat vs Sat", 112, 9, &b64));
            }
        }
        let has_wheels = lum.shadows_wheel.is_some_and(|w| !w.is_neutral())
            || lum.midtones_wheel.is_some_and(|w| !w.is_neutral())
            || lum.highlights_wheel.is_some_and(|w| !w.is_neutral());
        if has_wheels {
            params.push(self.emit_bool_param(" ", 46, true));
            let wheels_b64 = crate::lumetri::encode_color_wheels_param47(
                lum.shadows_wheel,
                lum.midtones_wheel,
                lum.highlights_wheel,
            );
            params.push(self.emit_arb_param(" ", 47, 9, &wheels_b64));
        }

        let mut params_xml = String::new();
        for (i, pid) in params.iter().enumerate() {
            params_xml.push_str(&format!(
                "\t\t\t\t<Param Index=\"{i}\" ObjectRef=\"{pid}\" />\n"
            ));
        }
        let (sub_xml, mask_count) =
            self.emit_mask_subcomponents(&lum.masks, in_ticks, speed_factor, frame_w, frame_h);
        let node_props_xml = if mask_count > 0 {
            format!(
                "\t\t\t<Node Version=\"1\">\n\
                 \t\t\t\t<Properties Version=\"1\">\n\
                 \t\t\t\t\t<BE.VideoFilterComponent.NextComponentNumber>{}</BE.VideoFilterComponent.NextComponentNumber>\n\
                 \t\t\t\t</Properties>\n\
                 \t\t\t</Node>\n",
                mask_count + 1
            )
        } else {
            String::new()
        };
        let cid = self.alloc_id();
        self.push(format!(
            "\t<VideoFilterComponent ObjectID=\"{cid}\" ClassID=\"d10da199-beea-4dd1-b941-ed3a78766d50\" Version=\"9\">\n\
             \t\t<Component Version=\"7\">\n\
             {node_props_xml}\
             \t\t\t<Params Version=\"1\">\n\
             {params_xml}\
             \t\t\t</Params>\n\
             \t\t\t<ID>{comp_id_num}</ID>\n\
             \t\t\t<DisplayName>{}</DisplayName>\n\
             \t\t</Component>\n\
             {sub_xml}\
             \t\t<VideoFilterType>2</VideoFilterType>\n\
             \t\t<MatchName>AE.ADBE Lumetri</MatchName>\n\
             \t</VideoFilterComponent>",
            xml_escape(&lum.display_name)
        ));
        cid
    }

    /// Emit native Premiere Pro `<TimeRemapping>` + `<TimeComponentParam>` objects referenced from
    /// `<VideoClip><Clip><TimeRemapping ObjectRef="..."/>` (verified against Premiere Pro 2026
    /// `Retime_v1.prproj`).
    ///
    /// Sharp knots emit `ktype=6`; eased knots emit symmetric `ktype=7` (ramp start) and `ktype=8`
    /// (ramp end) pairs whose tangent lines intersect at the exact knot midpoint. Purely reversed
    /// speed ramps are reversed into monotonically non-decreasing `u`-space with `reversed = true`
    /// (`<PlayBackwards>true</PlayBackwards>`), matching Premiere's native representation.
    pub(super) fn emit_native_time_remapping(
        &mut self,
        keyframes: &[SpeedKeyframe],
        clip_dur_sec: f64,
        asset_dur_ticks: i64,
    ) -> Option<EmittedTimeRemapping> {
        if keyframes.len() <= 2
            || !clip_dur_sec.is_finite()
            || keyframes.iter().any(|k| {
                !k.timeline_sec.is_finite()
                    || !k.source_sec.is_finite()
                    || !k.ease_in_sec.is_finite()
                    || !k.ease_out_sec.is_finite()
            })
        {
            return None;
        }
        let t_origin = keyframes[0].timeline_sec;
        let raw_span = (keyframes.last().unwrap().timeline_sec - t_origin).max(0.0);
        let span = if raw_span > 1e-4 {
            raw_span
        } else {
            clip_dur_sec.max(1e-3)
        };
        let scale = if raw_span > 1e-4 {
            clip_dur_sec.max(1e-3) / raw_span
        } else {
            1.0
        };

        let norm: Vec<SpeedKeyframe> = keyframes
            .iter()
            .map(|k| {
                SpeedKeyframe::eased(
                    ((k.timeline_sec - t_origin) * scale).clamp(0.0, clip_dur_sec.max(1e-3)),
                    k.source_sec.max(0.0),
                    k.ease_in_sec * scale,
                    k.ease_out_sec * scale,
                )
            })
            .collect();
        let _ = span;
        let clip_span = clip_dur_sec.max(1e-3);

        // Check directionality: purely reversed curves use <PlayBackwards>true</PlayBackwards>
        // with a monotonically increasing TimeRemapping curve.
        let all_non_inc = norm
            .windows(2)
            .all(|w| w[1].source_sec <= w[0].source_sec + 1e-5)
            && norm.last().unwrap().source_sec < norm[0].source_sec - 1e-5;
        let all_non_dec = norm
            .windows(2)
            .all(|w| w[1].source_sec >= w[0].source_sec - 1e-5);
        let has_mixed_direction = !all_non_inc && !all_non_dec;

        let (work_kfs, reversed): (Vec<SpeedKeyframe>, bool) = if all_non_inc {
            let rev: Vec<SpeedKeyframe> = norm
                .into_iter()
                .rev()
                .map(|k| {
                    SpeedKeyframe::eased(
                        (clip_span - k.timeline_sec).clamp(0.0, clip_span),
                        k.source_sec,
                        k.ease_out_sec,
                        k.ease_in_sec,
                    )
                })
                .collect();
            (rev, true)
        } else {
            (norm, false)
        };

        // Ensure there are at least 2 distinct speed segments or eased knots.
        let seg_count = work_kfs.len().saturating_sub(1);
        if seg_count < 2 {
            return None;
        }

        let first_src = work_kfs[0].source_sec.max(0.0);
        let last_src = work_kfs.last().unwrap().source_sec.max(0.0);
        let max_src = work_kfs
            .iter()
            .map(|k| k.source_sec.max(0.0))
            .fold(first_src, f64::max);
        let asset_dur_sec = (asset_dur_ticks.max(0) as f64) / (ADOBE_TICKS_PER_SECOND as f64);
        let media_dur = asset_dur_sec.max(max_src).max(0.04);

        // Prepend a 100% head handle [0, first_src] so Premiere's remap-domain u starts at 0.
        let u_offset = if first_src > 1e-4 { first_src } else { 0.0 };
        let in_ticks = (u_offset * ADOBE_TICKS_PER_SECOND as f64).round() as i64;
        let out_ticks = ((u_offset + clip_span) * ADOBE_TICKS_PER_SECOND as f64)
            .round()
            .max(in_ticks.saturating_add(1) as f64) as i64;

        // Premiere's type 7/8 ease pairs are symmetric around the interior knot.
        let raw_eases = clamped_speed_ease_handles(&work_kfs);
        let n = work_kfs.len();
        let mut sym_ease = vec![0.0_f64; n];
        for i in 1..(n - 1) {
            let (ein, eout) = raw_eases[i];
            if ein > 1e-4 || eout > 1e-4 {
                let e = if ein > 1e-4 && eout > 1e-4 {
                    0.5 * (ein + eout)
                } else {
                    ein.max(eout)
                };
                let dt_prev = (work_kfs[i].timeline_sec - work_kfs[i - 1].timeline_sec).max(0.0);
                let dt_next = (work_kfs[i + 1].timeline_sec - work_kfs[i].timeline_sec).max(0.0);
                sym_ease[i] = e.min(dt_prev * 0.49).min(dt_next * 0.49);
            }
        }
        // Guarantee adjacent symmetric ease pairs never overlap.
        for i in 0..(n - 1) {
            let dt = (work_kfs[i + 1].timeline_sec - work_kfs[i].timeline_sec).max(0.0);
            let sum = sym_ease[i] + sym_ease[i + 1];
            if sum > dt * 0.98 && sum > 1e-9 {
                let s = (dt * 0.98) / sum;
                sym_ease[i] *= s;
                sym_ease[i + 1] *= s;
            }
        }

        let mut pr_pts: Vec<(f64, f64, i32)> = Vec::with_capacity(n * 2 + 2);
        if u_offset > 1e-4 {
            pr_pts.push((0.0, 0.0, 6));
        }
        pr_pts.push((u_offset, first_src.clamp(0.0, media_dur), 6));
        for i in 1..(n - 1) {
            let u_i = u_offset + work_kfs[i].timeline_sec;
            let s_i = work_kfs[i].source_sec.clamp(0.0, media_dur);
            let e = sym_ease[i];
            if e > 1e-4 {
                let dt_in = (work_kfs[i].timeline_sec - work_kfs[i - 1].timeline_sec).max(1e-6);
                let dt_out = (work_kfs[i + 1].timeline_sec - work_kfs[i].timeline_sec).max(1e-6);
                let s_in = (work_kfs[i].source_sec - work_kfs[i - 1].source_sec) / dt_in;
                let s_out = (work_kfs[i + 1].source_sec - work_kfs[i].source_sec) / dt_out;
                pr_pts.push((u_i - e, (s_i - e * s_in).clamp(0.0, media_dur), 7));
                pr_pts.push((u_i + e, (s_i + e * s_out).clamp(0.0, media_dur), 8));
            } else {
                pr_pts.push((u_i, s_i, 6));
            }
        }
        pr_pts.push((u_offset + clip_span, last_src.clamp(0.0, media_dur), 6));
        if media_dur - last_src > 1e-4 {
            pr_pts.push((u_offset + clip_span + (media_dur - last_src), media_dur, 6));
        }

        let mut kfs_str = String::new();
        let mut prev_tick: i64 = -1;
        for (u_sec, src_sec, ktype) in pr_pts {
            if !u_sec.is_finite() || !src_sec.is_finite() {
                continue;
            }
            let mut ticks = (u_sec.max(0.0) * ADOBE_TICKS_PER_SECOND as f64).round() as i64;
            if ticks <= prev_tick {
                ticks = prev_tick.saturating_add(1);
            }
            prev_tick = ticks;
            kfs_str.push_str(&format!("{ticks},{src_sec:.12},{ktype},0,0,0,0,0;"));
        }

        let param_id = self.alloc_id();
        self.push(format!(
            "\t<TimeComponentParam ObjectID=\"{param_id}\" ClassID=\"278ae1f9-ab7b-4dff-a53c-21029a399a9d\" Version=\"9\">\n\
             \t\t<Name>Speed</Name>\n\
             \t\t<DiscontinuousInterpolate>false</DiscontinuousInterpolate>\n\
             \t\t<IsTimeVarying>true</IsTimeVarying>\n\
             \t\t<IsLocked>false</IsLocked>\n\
             \t\t<LowerBound>0</LowerBound>\n\
             \t\t<UpperBound>{media_dur:.12}</UpperBound>\n\
             \t\t<StartKeyframe>{START_KF_SENTINEL},0.000000000000000000000000,0,0,0,0,0,0</StartKeyframe>\n\
             \t\t<Keyframes>{kfs_str}</Keyframes>\n\
             \t\t<CurrentValue>{first_src:.12}</CurrentValue>\n\
             \t\t<Node Version=\"1\">\n\
             \t\t\t<Properties Version=\"1\">\n\
             \t\t\t\t<ECP.Slider.Expanded>true</ECP.Slider.Expanded>\n\
             \t\t\t</Properties>\n\
             \t\t</Node>\n\
             \t\t<ParameterID>-1</ParameterID>\n\
             \t</TimeComponentParam>"
        ));

        let tr_id = self.alloc_id();
        self.push(format!(
            "\t<TimeRemapping ObjectID=\"{tr_id}\" ClassID=\"ace5148e-9c9b-40ed-9f82-64cb67308464\" Version=\"2\">\n\
             \t\t<Keyframes ObjectRef=\"{param_id}\" />\n\
             \t</TimeRemapping>"
        ));

        Some(EmittedTimeRemapping {
            tr_id,
            in_ticks,
            out_ticks,
            reversed,
            segment_count: seg_count,
            has_mixed_direction,
        })
    }

    pub(super) fn emit_warp_stabilizer_component(&mut self, comp_id_num: u32) -> u64 {
        self.emit_generic_video_filter_component(
            "Warp Stabilizer",
            "AE.ADBE SubspaceStabilizer",
            comp_id_num,
        )
    }

    pub(super) fn emit_generic_video_filter_component(
        &mut self,
        display_name: &str,
        match_name: &str,
        comp_id_num: u32,
    ) -> u64 {
        let cid = self.alloc_id();
        self.push(format!(
            "\t<VideoFilterComponent ObjectID=\"{cid}\" ClassID=\"d10da199-beea-4dd1-b941-ed3a78766d50\" Version=\"9\">\n\
             \t\t<Component Version=\"7\">\n\
             \t\t\t<Params Version=\"1\" />\n\
             \t\t\t<ID>{comp_id_num}</ID>\n\
             \t\t\t<DisplayName>{}</DisplayName>\n\
             \t\t</Component>\n\
             \t\t<VideoFilterType>2</VideoFilterType>\n\
             \t\t<MatchName>{}</MatchName>\n\
             \t</VideoFilterComponent>",
            xml_escape(display_name),
            xml_escape(match_name)
        ));
        cid
    }

    pub(super) fn emit_mask_subcomponents(
        &mut self,
        masks: &[nle_core::MaskLayer],
        in_ticks: i64,
        speed_factor: f64,
        frame_w: f64,
        frame_h: f64,
    ) -> (String, usize) {
        let mut sub_ids = Vec::new();
        for mask in masks {
            let next_num = (sub_ids.len() + 1) as u32;
            let mut alloc = || self.alloc_id();
            if let Some(emitted) = crate::masks::build_aemask2_subcomponent(
                mask,
                &mut alloc,
                next_num,
                in_ticks,
                speed_factor,
                frame_w,
                frame_h,
            ) {
                for obj in emitted.xml_objects {
                    self.push(obj);
                }
                sub_ids.push(emitted.subcomponent_id);
            }
        }
        if sub_ids.is_empty() {
            (String::new(), 0)
        } else {
            let mut s = String::from("\t\t<SubComponents Version=\"1\">\n");
            for (i, sid) in sub_ids.iter().enumerate() {
                s.push_str(&format!(
                    "\t\t\t<SubComponent Index=\"{i}\" ObjectRef=\"{sid}\" />\n"
                ));
            }
            s.push_str("\t\t</SubComponents>\n");
            (s, sub_ids.len())
        }
    }

    pub(super) fn emit_impact_blur_component(
        &mut self,
        eff: &nle_core::EffectInstance,
        comp_id_num: u32,
        in_ticks: i64,
        speed_factor: f64,
        frame_w: f64,
        frame_h: f64,
    ) -> u64 {
        let amount = eff
            .parameters
            .iter()
            .find_map(|p| {
                let n = p.name.trim().to_ascii_lowercase();
                let v: f64 = p.value.trim().parse().ok()?;
                if !v.is_finite() {
                    return None;
                }
                if n == "hstrength" {
                    Some((v * 60.0).clamp(1.0, 100.0))
                } else if n == "amount" || n == "blurriness" {
                    Some(if v <= 1.0 {
                        (v * 60.0).clamp(1.0, 100.0)
                    } else {
                        v.clamp(0.0, 200.0)
                    })
                } else {
                    None
                }
            })
            .unwrap_or(20.0);

        let p_amt = self.emit_float_param("Amount", 3, amount, 0.0, 1000.0, Some(100.0), None);
        let p_thick = self.emit_float_param("Thickness", 4, amount, 0.0, 1000.0, Some(100.0), None);
        let p_unif = self.emit_bool_param("Uniform Blur", 5, true);
        let (sub_xml, mask_count) =
            self.emit_mask_subcomponents(&eff.masks, in_ticks, speed_factor, frame_w, frame_h);
        let node_props_xml = if mask_count > 0 {
            format!(
                "\t\t\t<Node Version=\"1\">\n\
                 \t\t\t\t<Properties Version=\"1\">\n\
                 \t\t\t\t\t<BE.VideoFilterComponent.NextComponentNumber>{}</BE.VideoFilterComponent.NextComponentNumber>\n\
                 \t\t\t\t</Properties>\n\
                 \t\t\t</Node>\n",
                mask_count + 1
            )
        } else {
            String::new()
        };

        let cid = self.alloc_id();
        self.push(format!(
            "\t<VideoFilterComponent ObjectID=\"{cid}\" ClassID=\"d10da199-beea-4dd1-b941-ed3a78766d50\" Version=\"9\">\n\
             \t\t<Component Version=\"7\">\n\
             {node_props_xml}\
             \t\t\t<Params Version=\"1\">\n\
             \t\t\t\t<Param Index=\"0\" ObjectRef=\"{p_amt}\" />\n\
             \t\t\t\t<Param Index=\"1\" ObjectRef=\"{p_thick}\" />\n\
             \t\t\t\t<Param Index=\"2\" ObjectRef=\"{p_unif}\" />\n\
             \t\t\t</Params>\n\
             \t\t\t<ID>{comp_id_num}</ID>\n\
             \t\t\t<DisplayName>Gaussian Blur</DisplayName>\n\
             \t\t</Component>\n\
             {sub_xml}\
             \t\t<VideoFilterType>2</VideoFilterType>\n\
             \t\t<MatchName>AE.Impact_Blur_FX</MatchName>\n\
             \t</VideoFilterComponent>"
        ));
        cid
    }

    pub(super) fn emit_impact_mosaic_component(
        &mut self,
        eff: &nle_core::EffectInstance,
        comp_id_num: u32,
        in_ticks: i64,
        speed_factor: f64,
        frame_w: f64,
        frame_h: f64,
    ) -> u64 {
        let tiles = eff
            .parameters
            .iter()
            .find_map(|p| {
                let n = p.name.trim().to_ascii_lowercase();
                if n == "num. tiles" || n == "pixelfrequency" || n == "scale" {
                    p.value
                        .trim()
                        .parse::<f64>()
                        .ok()
                        .filter(|v| v.is_finite())
                        .map(|v| v.clamp(4.0, 200.0))
                } else {
                    None
                }
            })
            .unwrap_or(48.0);

        let p_tiles = self.emit_float_param("Num. Tiles", 4, tiles, 1.0, 1000.0, Some(200.0), None);
        let p_height =
            self.emit_float_param("Tile Height", 16, 80.0, 1.0, 500.0, Some(200.0), None);
        let p_round =
            self.emit_float_param("Tile Roundness", 15, 20.0, 0.0, 100.0, Some(100.0), None);
        let (sub_xml, mask_count) =
            self.emit_mask_subcomponents(&eff.masks, in_ticks, speed_factor, frame_w, frame_h);
        let node_props_xml = if mask_count > 0 {
            format!(
                "\t\t\t<Node Version=\"1\">\n\
                 \t\t\t\t<Properties Version=\"1\">\n\
                 \t\t\t\t\t<BE.VideoFilterComponent.NextComponentNumber>{}</BE.VideoFilterComponent.NextComponentNumber>\n\
                 \t\t\t\t</Properties>\n\
                 \t\t\t</Node>\n",
                mask_count + 1
            )
        } else {
            String::new()
        };

        let cid = self.alloc_id();
        self.push(format!(
            "\t<VideoFilterComponent ObjectID=\"{cid}\" ClassID=\"d10da199-beea-4dd1-b941-ed3a78766d50\" Version=\"9\">\n\
             \t\t<Component Version=\"7\">\n\
             {node_props_xml}\
             \t\t\t<Params Version=\"1\">\n\
             \t\t\t\t<Param Index=\"0\" ObjectRef=\"{p_tiles}\" />\n\
             \t\t\t\t<Param Index=\"1\" ObjectRef=\"{p_height}\" />\n\
             \t\t\t\t<Param Index=\"2\" ObjectRef=\"{p_round}\" />\n\
             \t\t\t</Params>\n\
             \t\t\t<ID>{comp_id_num}</ID>\n\
             \t\t\t<DisplayName>Mosaic</DisplayName>\n\
             \t\t</Component>\n\
             {sub_xml}\
             \t\t<VideoFilterType>2</VideoFilterType>\n\
             \t\t<MatchName>AE.Impact_Mosaic_FX</MatchName>\n\
             \t</VideoFilterComponent>"
        ));
        cid
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn emit_generic_video_filter_with_masks(
        &mut self,
        display_name: &str,
        match_name: &str,
        eff: &nle_core::EffectInstance,
        comp_id_num: u32,
        in_ticks: i64,
        speed_factor: f64,
        frame_w: f64,
        frame_h: f64,
    ) -> u64 {
        let mut param_ids = Vec::new();
        // Translate cross-NLE Redact / Multi-Layer Anonymizer parameters when present
        if match_name.to_ascii_lowercase().contains("anonymizer") {
            let mut add_mapped = |name: &str, pid: u32, val: &str| {
                if val.eq_ignore_ascii_case("true") {
                    param_ids.push(self.emit_bool_param(name, pid, true));
                } else if val.eq_ignore_ascii_case("false") {
                    param_ids.push(self.emit_bool_param(name, pid, false));
                } else if let Ok(f) = val.parse::<f64>() {
                    param_ids.push(self.emit_float_param(name, pid, f, 0.0, 1000.0, None, None));
                }
            };
            for p in &eff.parameters {
                let n = p.name.trim().to_ascii_lowercase();
                let v = p.value.trim();
                match n.as_str() {
                    "distortamount" | "distortion amount" => add_mapped("Distortion Amount", 1, v),
                    "distortscale" | "distortion scale" => add_mapped("Distortion Scale", 2, v),
                    "blurradius" | "blur radius" => add_mapped("Blur Radius", 3, v),
                    "mosaicblocksize" | "mosaic block size" => {
                        add_mapped("Mosaic Block Size", 4, v)
                    }
                    "randomseed" | "random seed" => add_mapped("Random Seed", 5, v),
                    "temporaljitter" | "temporal jitter" => add_mapped("Temporal Jitter", 6, v),
                    "blackout" => add_mapped("Blackout", 7, v),
                    "bluraftermosaic" | "blur after mosaic" => {
                        add_mapped("Blur After Mosaic", 9, v)
                    }
                    "desaturate" => add_mapped("Desaturate", 10, v),
                    "cellnoise" | "cell noise" => add_mapped("Cell Noise", 13, v),
                    "colournoise" | "colour noise" | "color noise" => {
                        add_mapped("Colour Noise", 14, v)
                    }
                    "enabledistortion" | "enable distortion" => {
                        add_mapped("Enable Distortion", 15, v)
                    }
                    "enableblur" | "enable blur" => add_mapped("Enable Blur", 16, v),
                    "enablemosaic" | "enable mosaic" => add_mapped("Enable Mosaic", 17, v),
                    "smoothjitter" | "smooth jitter" => add_mapped("Smooth Jitter", 18, v),
                    "frostedglass" | "frosted glass" => add_mapped("Frosted Glass", 19, v),
                    "frostamount" | "frost amount" => add_mapped("Frost Amount", 20, v),
                    _ => {}
                }
            }
        }

        let params_xml = if param_ids.is_empty() {
            "\t\t\t<Params Version=\"1\" />\n".to_string()
        } else {
            let mut s = String::from("\t\t\t<Params Version=\"1\">\n");
            for (i, pid) in param_ids.iter().enumerate() {
                s.push_str(&format!(
                    "\t\t\t\t<Param Index=\"{i}\" ObjectRef=\"{pid}\" />\n"
                ));
            }
            s.push_str("\t\t\t</Params>\n");
            s
        };
        let (sub_xml, mask_count) =
            self.emit_mask_subcomponents(&eff.masks, in_ticks, speed_factor, frame_w, frame_h);
        let node_props_xml = if mask_count > 0 {
            format!(
                "\t\t\t<Node Version=\"1\">\n\
                 \t\t\t\t<Properties Version=\"1\">\n\
                 \t\t\t\t\t<BE.VideoFilterComponent.NextComponentNumber>{}</BE.VideoFilterComponent.NextComponentNumber>\n\
                 \t\t\t\t</Properties>\n\
                 \t\t\t</Node>\n",
                mask_count + 1
            )
        } else {
            String::new()
        };

        let cid = self.alloc_id();
        self.push(format!(
            "\t<VideoFilterComponent ObjectID=\"{cid}\" ClassID=\"d10da199-beea-4dd1-b941-ed3a78766d50\" Version=\"9\">\n\
             \t\t<Component Version=\"7\">\n\
             {node_props_xml}\
             {params_xml}\
             \t\t\t<ID>{comp_id_num}</ID>\n\
             \t\t\t<DisplayName>{}</DisplayName>\n\
             \t\t</Component>\n\
             {sub_xml}\
             \t\t<VideoFilterType>2</VideoFilterType>\n\
             \t\t<MatchName>{}</MatchName>\n\
             \t</VideoFilterComponent>",
            xml_escape(display_name),
            xml_escape(match_name)
        ));
        cid
    }

    pub(super) fn emit_arb_param(&mut self, name: &str, param_id: u32, control_type: u32, b64: &str) -> u64 {
        let oid = self.alloc_id();
        let val_el = if b64.is_empty() {
            "\t\t<StartKeyframeValue Encoding=\"base64\" />\n".to_string()
        } else {
            let bh = premiere_binary_hash_b64(b64);
            format!(
                "\t\t<StartKeyframeValue Encoding=\"base64\" BinaryHash=\"{bh}\">{b64}</StartKeyframeValue>\n"
            )
        };
        self.push(format!(
            "\t<ArbVideoComponentParam ObjectID=\"{oid}\" ClassID=\"313e54d4-6903-49ad-b0bf-8262cdd10f4e\" Version=\"3\">\n\
             \t\t<Name>{}</Name>\n\
             \t\t<ParameterControlType>{control_type}</ParameterControlType>\n\
             \t\t<ParameterID>{param_id}</ParameterID>\n\
             \t\t<StartKeyframePosition>{START_KF_SENTINEL}</StartKeyframePosition>\n\
             {val_el}\
             \t</ArbVideoComponentParam>",
            xml_escape(name)
        ));
        oid
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn emit_point_param_kf(
        &mut self,
        name: &str,
        param_id: u32,
        x: f64,
        y: f64,
        keyframes: &[PointKeyframe],
        in_ticks: i64,
        speed_factor: f64,
        clip_dur_sec: f64,
    ) -> u64 {
        let oid = self.alloc_id();
        let x = finite_or(x, 0.5);
        let y = finite_or(y, 0.5);
        let valid_kfs: Vec<&PointKeyframe> = keyframes
            .iter()
            .filter(|kf| kf.time_sec.is_finite() && kf.x.is_finite() && kf.y.is_finite())
            .collect();
        let (is_tv_xml, kfs_xml) = if valid_kfs.len() > 1 {
            let mut s = String::new();
            for kf in valid_kfs {
                let t = in_ticks.saturating_add(
                    (kf.time_sec.clamp(0.0, clip_dur_sec)
                        * speed_factor.max(1e-4)
                        * ADOBE_TICKS_PER_SECOND as f64)
                        .round() as i64,
                );
                let suffix = premiere_point_kf_suffix(kf.interpolation);
                s.push_str(&format!("{t},{:.6}:{:.6},{suffix};", kf.x, kf.y));
            }
            (
                "\t\t<IsTimeVarying>true</IsTimeVarying>\n".to_string(),
                format!("\t\t<Keyframes>{s}</Keyframes>\n"),
            )
        } else {
            (String::new(), String::new())
        };
        self.push(format!(
            "\t<PointComponentParam ObjectID=\"{oid}\" ClassID=\"ca81d347-309b-44d2-acc7-1c572efb973c\" Version=\"4\">\n\
             \t\t<Name>{}</Name>\n\
             \t\t<ParameterID>{param_id}</ParameterID>\n\
             {is_tv_xml}\
             \t\t<StartKeyframe>{START_KF_SENTINEL},{x:.6}:{y:.6},0,0,0,0,0,0,5,4,0,0,0,0</StartKeyframe>\n\
             {kfs_xml}\
             \t</PointComponentParam>",
            xml_escape(name)
        ));
        oid
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn emit_float_param_kf_ui(
        &mut self,
        name: &str,
        param_id: u32,
        val: f64,
        lower: f64,
        upper: f64,
        lower_ui: Option<f64>,
        upper_ui: Option<f64>,
        control_type: Option<u32>,
        keyframes: &[ScalarKeyframe],
        in_ticks: i64,
        speed_factor: f64,
        clip_dur_sec: f64,
    ) -> u64 {
        let oid = self.alloc_id();
        let val = finite_or(val, 0.0);
        let ct = control_type
            .map(|c| format!("\t\t<ParameterControlType>{c}</ParameterControlType>\n"))
            .unwrap_or_default();
        let lui = lower_ui
            .map(|l| format!("\t\t<LowerUIBound>{l}</LowerUIBound>\n"))
            .unwrap_or_default();
        let uui = upper_ui
            .map(|u| format!("\t\t<UpperUIBound>{u}</UpperUIBound>\n"))
            .unwrap_or_default();
        let valid_kfs: Vec<&ScalarKeyframe> = keyframes
            .iter()
            .filter(|kf| kf.time_sec.is_finite() && kf.value.is_finite())
            .collect();
        let (is_tv_xml, kfs_xml) = if valid_kfs.len() > 1 {
            let mut s = String::new();
            for kf in valid_kfs {
                let t = in_ticks.saturating_add(
                    (kf.time_sec.clamp(0.0, clip_dur_sec)
                        * speed_factor.max(1e-4)
                        * ADOBE_TICKS_PER_SECOND as f64)
                        .round() as i64,
                );
                let suffix = premiere_scalar_kf_suffix(kf.interpolation);
                s.push_str(&format!("{t},{:.6},{suffix};", kf.value));
            }
            (
                "\t\t<IsTimeVarying>true</IsTimeVarying>\n".to_string(),
                format!("\t\t<Keyframes>{s}</Keyframes>\n"),
            )
        } else {
            (String::new(), String::new())
        };
        self.push(format!(
            "\t<VideoComponentParam ObjectID=\"{oid}\" ClassID=\"fe47129e-6c94-4fc0-95d5-c056a517aaf3\" Version=\"10\">\n\
             \t\t<Name>{}</Name>\n\
             {ct}\
             {lui}\
             \t\t<ParameterID>{param_id}</ParameterID>\n\
             {uui}\
             {is_tv_xml}\
             \t\t<StartKeyframe>{START_KF_SENTINEL},{val},0,0,0,0,0,0</StartKeyframe>\n\
             {kfs_xml}\
             \t\t<LowerBound>{lower}</LowerBound>\n\
             \t\t<UpperBound>{upper}</UpperBound>\n\
             \t</VideoComponentParam>",
            xml_escape(name)
        ));
        oid
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn emit_float_param_kf(
        &mut self,
        name: &str,
        param_id: u32,
        val: f64,
        lower: f64,
        upper: f64,
        upper_ui: Option<f64>,
        control_type: Option<u32>,
        keyframes: &[ScalarKeyframe],
        in_ticks: i64,
        speed_factor: f64,
        clip_dur_sec: f64,
    ) -> u64 {
        self.emit_float_param_kf_ui(
            name,
            param_id,
            val,
            lower,
            upper,
            None,
            upper_ui,
            control_type,
            keyframes,
            in_ticks,
            speed_factor,
            clip_dur_sec,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn emit_float_param(
        &mut self,
        name: &str,
        param_id: u32,
        val: f64,
        lower: f64,
        upper: f64,
        upper_ui: Option<f64>,
        control_type: Option<u32>,
    ) -> u64 {
        self.emit_float_param_kf(
            name,
            param_id,
            val,
            lower,
            upper,
            upper_ui,
            control_type,
            &[],
            0,
            1.0,
            1.0,
        )
    }

    pub(super) fn emit_double_param(
        &mut self,
        name: &str,
        param_id: u32,
        val: f64,
        lower: f64,
        upper: f64,
    ) -> u64 {
        let oid = self.alloc_id();
        let val = finite_or(val, 0.0);
        self.push(format!(
            "\t<VideoComponentParam ObjectID=\"{oid}\" ClassID=\"a4ff2d6e-7ac2-44f8-9d52-17d9ca50e542\" Version=\"10\">\n\
             \t\t<Name>{}</Name>\n\
             \t\t<ParameterID>{param_id}</ParameterID>\n\
             \t\t<StartKeyframe>{START_KF_SENTINEL},{val},0,0,0,0,0,0</StartKeyframe>\n\
             \t\t<LowerBound>{lower}</LowerBound>\n\
             \t\t<UpperBound>{upper}</UpperBound>\n\
             \t</VideoComponentParam>",
            xml_escape(name)
        ));
        oid
    }

    pub(super) fn emit_bool_param(&mut self, name: &str, param_id: u32, val: bool) -> u64 {
        let oid = self.alloc_id();
        self.push(format!(
            "\t<VideoComponentParam ObjectID=\"{oid}\" ClassID=\"cc12343e-f113-4d3b-ae05-b287db77d461\" Version=\"10\">\n\
             \t\t<Name>{}</Name>\n\
             \t\t<ParameterID>{param_id}</ParameterID>\n\
             \t\t<StartKeyframe>{START_KF_SENTINEL},{val},0,0,0,0,0,0</StartKeyframe>\n\
             \t</VideoComponentParam>",
            xml_escape(name)
        ));
        oid
    }

    pub(super) fn emit_enum_param(
        &mut self,
        name: &str,
        param_id: u32,
        val: i32,
        lower: i32,
        upper: i32,
        control_type: Option<u32>,
    ) -> u64 {
        let oid = self.alloc_id();
        let ct = control_type
            .map(|c| format!("\t\t<ParameterControlType>{c}</ParameterControlType>\n"))
            .unwrap_or_default();
        self.push(format!(
            "\t<VideoComponentParam ObjectID=\"{oid}\" ClassID=\"6e02e8bb-2569-46b2-8ab1-4ab11c43e9c8\" Version=\"10\">\n\
             \t\t<Name>{}</Name>\n\
             \t\t<DiscontinuousInterpolate>true</DiscontinuousInterpolate>\n\
             {ct}\
             \t\t<ParameterID>{param_id}</ParameterID>\n\
             \t\t<StartKeyframe>{START_KF_SENTINEL},{val},0,0,0,0,0,0</StartKeyframe>\n\
             \t\t<LowerBound>{lower}</LowerBound>\n\
             \t\t<UpperBound>{upper}</UpperBound>\n\
             \t</VideoComponentParam>",
            xml_escape(name)
        ));
        oid
    }
}

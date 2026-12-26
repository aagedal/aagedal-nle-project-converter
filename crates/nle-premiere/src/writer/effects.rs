use super::helpers::{db_to_premiere_clip_level, finite_or, premiere_scalar_kf_suffix};
use super::{PrprojBuilder, START_KF_SENTINEL, TICKS_PER_48KHZ_SAMPLE};
use crate::text::premiere_binary_hash;
use nle_core::{
    ADOBE_TICKS_PER_SECOND, BlendMode, Clip, ClipSourceKind, ConversionMessage, ConversionReport,
    MotionTransform, PointKeyframe, ScalarKeyframe, Severity, TitleData, TitleKind, TrackKind,
};

impl<'a> PrprojBuilder<'a> {
    pub(super) fn emit_audio_component_chain(
        &mut self,
        clip: &Clip,
        channels: u32,
        audio_layout: &str,
        in_ticks: i64,
        speed_factor: f64,
        clip_dur_sec: f64,
    ) -> u64 {
        let has_volume = clip.volume_db.abs() > 0.05 || clip.volume_keyframes.len() > 1;
        let has_pan = clip.pan.abs() > 1e-3 || clip.pan_keyframes.len() > 1;
        let has_pitch = clip.pitch_semitones.is_finite() && clip.pitch_semitones.abs() > 1e-4;
        if !has_volume && !has_pan && !has_pitch {
            let chain_id = self.alloc_id();
            self.push(format!(
                "\t<AudioComponentChain ObjectID=\"{chain_id}\" ClassID=\"3cb131d1-d3c0-47ae-a19a-bdf75ea11674\" Version=\"4\">\n\
                 \t\t<DefaultVol>true</DefaultVol>\n\
                 \t\t<DefaultVolumeComponentID>1</DefaultVolumeComponentID>\n\
                 \t\t<ComponentChain Version=\"3\">\n\
                 \t\t\t<Node Version=\"1\">\n\
                 \t\t\t\t<Properties Version=\"1\">\n\
                 \t\t\t\t\t<MZ.ComponentChain.ActiveComponentID>1</MZ.ComponentChain.ActiveComponentID>\n\
                 \t\t\t\t\t<MZ.ComponentChain.ActiveComponentParamIndex>4294967295</MZ.ComponentChain.ActiveComponentParamIndex>\n\
                 \t\t\t\t</Properties>\n\
                 \t\t\t</Node>\n\
                 \t\t</ComponentChain>\n\
                 \t</AudioComponentChain>"
            ));
            return chain_id;
        }

        // Verified against live Premiere Pro 2026 (`Keyframe_Test.prproj`):
        // Clip Volume uses `AudioFilterComponent` (`d77a90a0-6c9e-44bf-9b20-de8c21168fe1`, v4)
        // with `<FilterMatchName>Internal Volume Stereo|Mono</FilterMatchName>`,
        // Param[0] = `Mute` (`32657501-3aa4-445f-a49b-d09ecb9fa1ae`),
        // Param[1] = `Level` (`a714635e-a628-4b27-9d59-77eba47dbc1a`),
        // where `0 dB = 10^(-15/20) ≈ 0.177827941` and `+15 dB = 1.0`.
        let mute_param_id = self.alloc_id();
        self.push(format!(
            "\t<AudioComponentParam ObjectID=\"{mute_param_id}\" ClassID=\"32657501-3aa4-445f-a49b-d09ecb9fa1ae\" Version=\"10\">\n\
             \t\t<IsTimeVarying>false</IsTimeVarying>\n\
             \t\t<Name>Mute</Name>\n\
             \t\t<RangeLocked>false</RangeLocked>\n\
             \t</AudioComponentParam>"
        ));

        let level_param_id = self.alloc_id();
        let valid_vol_kfs: Vec<&ScalarKeyframe> = clip
            .volume_keyframes
            .iter()
            .filter(|kf| kf.time_sec.is_finite() && kf.value.is_finite())
            .collect();
        if valid_vol_kfs.len() > 1 {
            let mut kfs_str = String::new();
            for kf in &valid_vol_kfs {
                let t = in_ticks.saturating_add(
                    (kf.time_sec.clamp(0.0, clip_dur_sec)
                        * speed_factor.max(1e-4)
                        * ADOBE_TICKS_PER_SECOND as f64)
                        .round() as i64,
                );
                let amp = finite_or(db_to_premiere_clip_level(kf.value), 1.0);
                let suffix = premiere_scalar_kf_suffix(kf.interpolation);
                kfs_str.push_str(&format!("{t},{amp:.12},{suffix};"));
            }
            let cur_amp = finite_or(db_to_premiere_clip_level(valid_vol_kfs[0].value), 1.0);
            self.push(format!(
                "\t<AudioComponentParam ObjectID=\"{level_param_id}\" ClassID=\"a714635e-a628-4b27-9d59-77eba47dbc1a\" Version=\"10\">\n\
                 \t\t<CurrentValue>{cur_amp:.12}</CurrentValue>\n\
                 \t\t<IsTimeVarying>true</IsTimeVarying>\n\
                 \t\t<Keyframes>{kfs_str}</Keyframes>\n\
                 \t\t<Name>Level</Name>\n\
                 \t\t<UnitsString>dB</UnitsString>\n\
                 \t</AudioComponentParam>"
            ));
        } else {
            let amp = finite_or(
                db_to_premiere_clip_level(if has_volume {
                    finite_or(clip.volume_db, 0.0)
                } else {
                    0.0
                }),
                1.0,
            );
            self.push(format!(
                "\t<AudioComponentParam ObjectID=\"{level_param_id}\" ClassID=\"a714635e-a628-4b27-9d59-77eba47dbc1a\" Version=\"10\">\n\
                 \t\t<StartKeyframe>{START_KF_SENTINEL},{amp:.12},0,0,0,0,0,0</StartKeyframe>\n\
                 \t\t<CurrentValue>{amp:.12}</CurrentValue>\n\
                 \t\t<IsTimeVarying>false</IsTimeVarying>\n\
                 \t\t<Name>Level</Name>\n\
                 \t\t<UnitsString>dB</UnitsString>\n\
                 \t</AudioComponentParam>"
            ));
        }

        let (channel_type, filter_match_name, channel_config) = match channels {
            6 => (
                2,
                "Internal Volume 5.1",
                r#"{"in":[{"layout":[100,101,102,103,104,105],"name":"5.1 In","type":0}],"out":[{"layout":[100,101,102,103,104,105],"name":"5.1 Out","type":0}]}"#,
            ),
            2.. => (
                1,
                "Internal Volume Stereo",
                r#"{"in":[{"layout":[100,101],"name":"Stereo In","type":0}],"out":[{"layout":[100,101],"name":"Stereo Out","type":0}]}"#,
            ),
            _ => (
                0,
                "Internal Volume Mono",
                r#"{"in":[{"layout":[0],"name":"Mono In","type":0}],"out":[{"layout":[0],"name":"Mono Out","type":0}]}"#,
            ),
        };

        let mut audio_comp_ids: Vec<u64> = Vec::new();
        let vol_comp_id = self.alloc_id();
        self.push(format!(
            "\t<AudioFilterComponent ObjectID=\"{vol_comp_id}\" ClassID=\"d77a90a0-6c9e-44bf-9b20-de8c21168fe1\" Version=\"4\">\n\
             \t\t<AudioComponent Version=\"3\">\n\
             \t\t\t<Component Version=\"7\">\n\
             \t\t\t\t<Params Version=\"1\">\n\
             \t\t\t\t\t<Param Index=\"0\" ObjectRef=\"{mute_param_id}\" />\n\
             \t\t\t\t\t<Param Index=\"1\" ObjectRef=\"{level_param_id}\" />\n\
             \t\t\t\t</Params>\n\
             \t\t\t\t<ID>1</ID>\n\
             \t\t\t\t<Intrinsic>true</Intrinsic>\n\
             \t\t\t</Component>\n\
             \t\t\t<AudioChannelLayout>{audio_layout}</AudioChannelLayout>\n\
             \t\t\t<AudioComponentType>0</AudioComponentType>\n\
             \t\t\t<FrameRate>{TICKS_PER_48KHZ_SAMPLE}</FrameRate>\n\
             \t\t\t<ChannelType>{channel_type}</ChannelType>\n\
             \t\t</AudioComponent>\n\
             \t\t<FilterPreset>0</FilterPreset>\n\
             \t\t<ChannelConfigData>{channel_config}</ChannelConfigData>\n\
             \t\t<FilterMatchName>{filter_match_name}</FilterMatchName>\n\
             \t\t<FilterIndex>-1</FilterIndex>\n\
             \t</AudioFilterComponent>"
        ));
        audio_comp_ids.push(vol_comp_id);

        let mut next_audio_comp_id = 3u32;
        if has_pan {
            let pan_param_id = self.alloc_id();
            let valid_pan_kfs: Vec<&ScalarKeyframe> = clip
                .pan_keyframes
                .iter()
                .filter(|kf| kf.time_sec.is_finite() && kf.value.is_finite())
                .collect();
            if valid_pan_kfs.len() > 1 {
                let mut kfs_str = String::new();
                for kf in &valid_pan_kfs {
                    let t = in_ticks.saturating_add(
                        (kf.time_sec.clamp(0.0, clip_dur_sec)
                            * speed_factor.max(1e-4)
                            * ADOBE_TICKS_PER_SECOND as f64)
                            .round() as i64,
                    );
                    let v = kf.value.clamp(-100.0, 100.0);
                    let suffix = premiere_scalar_kf_suffix(kf.interpolation);
                    kfs_str.push_str(&format!("{t},{v:.6},{suffix};"));
                }
                let cur_v = valid_pan_kfs[0].value.clamp(-100.0, 100.0);
                self.push(format!(
                    "\t<AudioComponentParam ObjectID=\"{pan_param_id}\" ClassID=\"a714635e-a628-4b27-9d59-77eba47dbc1a\" Version=\"10\">\n\
                     \t\t<CurrentValue>{cur_v:.6}</CurrentValue>\n\
                     \t\t<IsTimeVarying>true</IsTimeVarying>\n\
                     \t\t<Keyframes>{kfs_str}</Keyframes>\n\
                     \t\t<Name>Balance</Name>\n\
                     \t\t<ParameterID>1</ParameterID>\n\
                     \t\t<UnitsString>%</UnitsString>\n\
                     \t\t<LowerBound>-100</LowerBound>\n\
                     \t\t<UpperBound>100</UpperBound>\n\
                     \t</AudioComponentParam>"
                ));
            } else {
                let v = finite_or(clip.pan, 0.0).clamp(-100.0, 100.0);
                self.push(format!(
                    "\t<AudioComponentParam ObjectID=\"{pan_param_id}\" ClassID=\"a714635e-a628-4b27-9d59-77eba47dbc1a\" Version=\"10\">\n\
                     \t\t<StartKeyframe>{START_KF_SENTINEL},{v:.6},0,0,0,0,0,0</StartKeyframe>\n\
                     \t\t<CurrentValue>{v:.6}</CurrentValue>\n\
                     \t\t<IsTimeVarying>false</IsTimeVarying>\n\
                     \t\t<Name>Balance</Name>\n\
                     \t\t<ParameterID>1</ParameterID>\n\
                     \t\t<UnitsString>%</UnitsString>\n\
                     \t\t<LowerBound>-100</LowerBound>\n\
                     \t\t<UpperBound>100</UpperBound>\n\
                     \t</AudioComponentParam>"
                ));
            }
            let pan_comp_id = self.alloc_id();
            self.push(format!(
                "\t<AudioFilterComponent ObjectID=\"{pan_comp_id}\" ClassID=\"d77a90a0-6c9e-44bf-9b20-de8c21168fe1\" Version=\"4\">\n\
                 \t\t<AudioComponent Version=\"3\">\n\
                 \t\t\t<Component Version=\"7\">\n\
                 \t\t\t\t<Params Version=\"1\">\n\
                 \t\t\t\t\t<Param Index=\"0\" ObjectRef=\"{pan_param_id}\" />\n\
                 \t\t\t\t</Params>\n\
                 \t\t\t\t<ID>{next_audio_comp_id}</ID>\n\
                 \t\t\t\t<DisplayName>Panner</DisplayName>\n\
                 \t\t\t\t<Intrinsic>true</Intrinsic>\n\
                 \t\t\t</Component>\n\
                 \t\t\t<AudioChannelLayout>{audio_layout}</AudioChannelLayout>\n\
                 \t\t\t<AudioComponentType>0</AudioComponentType>\n\
                 \t\t\t<FrameRate>{TICKS_PER_48KHZ_SAMPLE}</FrameRate>\n\
                 \t\t\t<ChannelType>{channel_type}</ChannelType>\n\
                 \t\t</AudioComponent>\n\
                 \t\t<FilterPreset>0</FilterPreset>\n\
                 \t\t<ChannelConfigData>{channel_config}</ChannelConfigData>\n\
                 \t\t<FilterMatchName>AE.ADBE Panner</FilterMatchName>\n\
                 \t\t<FilterIndex>-1</FilterIndex>\n\
                 \t</AudioFilterComponent>"
            ));
            audio_comp_ids.push(pan_comp_id);
            next_audio_comp_id += 1;
        }

        if has_pitch {
            let clamped = finite_or(clip.pitch_semitones, 0.0).clamp(-24.0, 24.0);
            let semi = clamped.trunc();
            let cents = (clamped - semi) * 100.0;
            let semi_param_id = self.alloc_id();
            self.push(format!(
                "\t<AudioComponentParam ObjectID=\"{semi_param_id}\" ClassID=\"a714635e-a628-4b27-9d59-77eba47dbc1a\" Version=\"10\">\n\
                 \t\t<StartKeyframe>{START_KF_SENTINEL},{semi:.6},0,0,0,0,0,0</StartKeyframe>\n\
                 \t\t<CurrentValue>{semi:.6}</CurrentValue>\n\
                 \t\t<IsTimeVarying>false</IsTimeVarying>\n\
                 \t\t<Name>Semi-tones</Name>\n\
                 \t\t<ParameterID>1</ParameterID>\n\
                 \t\t<LowerBound>-24</LowerBound>\n\
                 \t\t<UpperBound>24</UpperBound>\n\
                 \t</AudioComponentParam>"
            ));
            let cents_param_id = self.alloc_id();
            self.push(format!(
                "\t<AudioComponentParam ObjectID=\"{cents_param_id}\" ClassID=\"a714635e-a628-4b27-9d59-77eba47dbc1a\" Version=\"10\">\n\
                 \t\t<StartKeyframe>{START_KF_SENTINEL},{cents:.6},0,0,0,0,0,0</StartKeyframe>\n\
                 \t\t<CurrentValue>{cents:.6}</CurrentValue>\n\
                 \t\t<IsTimeVarying>false</IsTimeVarying>\n\
                 \t\t<Name>Cents</Name>\n\
                 \t\t<ParameterID>2</ParameterID>\n\
                 \t\t<LowerBound>-100</LowerBound>\n\
                 \t\t<UpperBound>100</UpperBound>\n\
                 \t</AudioComponentParam>"
            ));
            let pitch_comp_id = self.alloc_id();
            self.push(format!(
                "\t<AudioFilterComponent ObjectID=\"{pitch_comp_id}\" ClassID=\"d77a90a0-6c9e-44bf-9b20-de8c21168fe1\" Version=\"4\">\n\
                 \t\t<AudioComponent Version=\"3\">\n\
                 \t\t\t<Component Version=\"7\">\n\
                 \t\t\t\t<Params Version=\"1\">\n\
                 \t\t\t\t\t<Param Index=\"0\" ObjectRef=\"{semi_param_id}\" />\n\
                 \t\t\t\t\t<Param Index=\"1\" ObjectRef=\"{cents_param_id}\" />\n\
                 \t\t\t\t</Params>\n\
                 \t\t\t\t<ID>{next_audio_comp_id}</ID>\n\
                 \t\t\t\t<DisplayName>Pitch Shifter</DisplayName>\n\
                 \t\t\t</Component>\n\
                 \t\t\t<AudioChannelLayout>{audio_layout}</AudioChannelLayout>\n\
                 \t\t\t<AudioComponentType>0</AudioComponentType>\n\
                 \t\t\t<FrameRate>{TICKS_PER_48KHZ_SAMPLE}</FrameRate>\n\
                 \t\t\t<ChannelType>{channel_type}</ChannelType>\n\
                 \t\t</AudioComponent>\n\
                 \t\t<FilterPreset>0</FilterPreset>\n\
                 \t\t<ChannelConfigData>{channel_config}</ChannelConfigData>\n\
                 \t\t<FilterMatchName>AE.ADBE PitchShifter</FilterMatchName>\n\
                 \t\t<FilterIndex>-1</FilterIndex>\n\
                 \t</AudioFilterComponent>"
            ));
            audio_comp_ids.push(pitch_comp_id);
        }

        let mut comps_xml = String::new();
        for (i, cid) in audio_comp_ids.iter().enumerate() {
            comps_xml.push_str(&format!(
                "\t\t\t\t<Component Index=\"{i}\" ObjectRef=\"{cid}\" />\n"
            ));
        }

        let chain_id = self.alloc_id();
        self.push(format!(
            "\t<AudioComponentChain ObjectID=\"{chain_id}\" ClassID=\"3cb131d1-d3c0-47ae-a19a-bdf75ea11674\" Version=\"4\">\n\
             \t\t<DefaultChannelVolumeComponentID>2</DefaultChannelVolumeComponentID>\n\
             \t\t<ComponentChain Version=\"3\">\n\
             \t\t\t<Node Version=\"1\">\n\
             \t\t\t\t<Properties Version=\"1\">\n\
             \t\t\t\t\t<MZ.ComponentChain.ActiveComponentID>1</MZ.ComponentChain.ActiveComponentID>\n\
             \t\t\t\t\t<MZ.ComponentChain.ActiveComponentParamIndex>4294967295</MZ.ComponentChain.ActiveComponentParamIndex>\n\
             \t\t\t\t</Properties>\n\
             \t\t\t</Node>\n\
             \t\t\t<Components Version=\"1\">\n\
             {comps_xml}\
             \t\t\t</Components>\n\
             \t\t</ComponentChain>\n\
             \t\t<AudioChannelLayout>{audio_layout}</AudioChannelLayout>\n\
             \t\t<ChannelType>{channel_type}</ChannelType>\n\
             \t</AudioComponentChain>"
        ));
        chain_id
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn emit_video_component_chain(
        &mut self,
        clip: &Clip,
        in_ticks: i64,
        speed_factor: f64,
        clip_dur_sec: f64,
        seq_w: u32,
        seq_h: u32,
        report: &mut ConversionReport,
    ) -> u64 {
        let mut comp_ids: Vec<u64> = Vec::new();
        let opacity_masks: Vec<nle_core::MaskLayer> = clip
            .effects
            .iter()
            .filter(|e| {
                e.enabled
                    && e.media_kind == TrackKind::Video
                    && e.match_name.to_ascii_lowercase().contains("adbe opacity")
            })
            .flat_map(|e| e.masks.iter().cloned())
            .collect();
        let has_custom_opacity = (clip.opacity - 100.0).abs() > 1e-3
            || !clip.blend_mode.is_normal()
            || clip.opacity_keyframes.len() > 1
            || !opacity_masks.is_empty();
        let m = &clip.motion;
        let has_custom_motion = (m.scale - 100.0).abs() >= 1e-6
            || m.scale_y.is_some()
            || m.position_x.abs() >= 1e-6
            || m.position_y.abs() >= 1e-6
            || m.rotation.abs() >= 1e-6
            || m.anchor_x.abs() >= 1e-6
            || m.anchor_y.abs() >= 1e-6
            || m.crop_left.abs() >= 1e-6
            || m.crop_right.abs() >= 1e-6
            || m.crop_top.abs() >= 1e-6
            || m.crop_bottom.abs() >= 1e-6
            || m.has_any_keyframes();

        // On Premiere Pro Adjustment Layers, intrinsic `AE.ADBE Motion` only transforms the
        // empty layer itself and does NOT affect clips underneath. Route Adjustment Layer
        // spatial transforms to the applied `AE.ADBE Geometry2` (Distort -> Transform) effect.
        let use_transform_effect =
            clip.source_kind == ClipSourceKind::AdjustmentLayer && has_custom_motion;
        let emit_intrinsic_motion = has_custom_motion && !use_transform_effect;

        if emit_intrinsic_motion {
            comp_ids.push(self.emit_motion_component(
                &clip.motion,
                in_ticks,
                speed_factor,
                clip_dur_sec,
            ));
        }
        if has_custom_opacity {
            comp_ids.push(self.emit_opacity_component(
                clip.opacity,
                &clip.opacity_keyframes,
                clip.blend_mode,
                &opacity_masks,
                in_ticks,
                speed_factor,
                clip_dur_sec,
                seq_w.max(1) as f64,
                seq_h.max(1) as f64,
            ));
        }
        let mut next_comp_id = 4u32;
        let has_crop = m.crop_left.abs() >= 1e-6
            || m.crop_right.abs() >= 1e-6
            || m.crop_top.abs() >= 1e-6
            || m.crop_bottom.abs() >= 1e-6
            || m.crop_softness.abs() >= 1e-6
            || m.crop_left_keyframes.len() > 1
            || m.crop_right_keyframes.len() > 1
            || m.crop_top_keyframes.len() > 1
            || m.crop_bottom_keyframes.len() > 1;
        if use_transform_effect {
            comp_ids.push(self.emit_transform_effect_component(
                &clip.motion,
                next_comp_id,
                in_ticks,
                speed_factor,
                clip_dur_sec,
            ));
            next_comp_id += 1;
            if has_crop {
                comp_ids.push(self.emit_crop_effect_component(
                    &clip.motion,
                    next_comp_id,
                    in_ticks,
                    speed_factor,
                    clip_dur_sec,
                ));
                next_comp_id += 1;
            }
        }
        if clip.source_kind == ClipSourceKind::Title {
            let td = clip.title_data.clone().unwrap_or_else(|| TitleData {
                text: clip.name.clone(),
                kind: TitleKind::EssentialGraphic,
                style: Default::default(),
            });
            comp_ids.push(self.emit_text_component(&td, next_comp_id, seq_w, seq_h));
            next_comp_id += 1;
        }
        if clip.motion.flip_h {
            comp_ids.push(self.emit_generic_video_filter_component(
                "Horizontal Flip",
                "AE.ADBE Horizontal Flip",
                next_comp_id,
            ));
            next_comp_id += 1;
        }
        if clip.motion.flip_v {
            comp_ids.push(self.emit_generic_video_filter_component(
                "Vertical Flip",
                "AE.ADBE Vertical Flip",
                next_comp_id,
            ));
            next_comp_id += 1;
        }
        if self.options.include_lumetri_grades {
            for lum in &clip.lumetri_effects {
                comp_ids.push(self.emit_lumetri_component(
                    lum,
                    next_comp_id,
                    in_ticks,
                    speed_factor,
                    seq_w.max(1) as f64,
                    seq_h.max(1) as f64,
                ));
                next_comp_id += 1;
                report.grades_attached += 1;

                let mut approx_parts: Vec<&str> = Vec::new();
                if lum.hue.is_some_and(|h| h.abs() > 1e-4) {
                    approx_parts.push("Primary Hue Rotation");
                }
                if lum.color_slice.as_ref().is_some_and(|cs| !cs.is_empty()) {
                    approx_parts.push("ColorSlice");
                }
                if !approx_parts.is_empty() {
                    report.messages.push(ConversionMessage {
                        severity: Severity::Warning,
                        code: "COLOR_GRADE_PARTIAL".into(),
                        sequence: None,
                        clip: Some(clip.name.clone()),
                        message: format!(
                            "Lumetri Color attached for '{}', but Resolve-specific {} adjustments do not have a 1:1 Premiere parameter and may need manual refinement.",
                            lum.display_name,
                            approx_parts.join(", ")
                        ),
                    });
                }
            }
        }
        let has_stabilization = clip.effects.iter().any(|e| {
            if !e.enabled {
                return false;
            }
            let lower = e.match_name.to_ascii_lowercase();
            lower.contains("subspacestabilizer")
                || lower == "premiere.warp_stabilizer"
                || (!lower.starts_with("ae.")
                    && (e.category == nle_core::EffectCategory::Stabilization
                        || lower.contains("stabiliz")))
        });
        if has_stabilization {
            comp_ids.push(self.emit_warp_stabilizer_component(next_comp_id));
            next_comp_id += 1;
        }
        // Attach native censoring effects (Gaussian Blur / Mosaic) and matched third-party
        // Adobe/MediaCore video filter plugins (e.g. `AE.AGDL Multi-Layer Anonymizer`), along with
        // any attached `AE.ADBE AEMask2` shapes & tracking keyframes.
        for eff in &clip.effects {
            if !eff.enabled || eff.is_intrinsic || eff.media_kind != TrackKind::Video {
                continue;
            }
            let lower = eff.match_name.to_ascii_lowercase();
            let dlower = eff.display_name.to_ascii_lowercase();
            if lower.contains("adbe motion")
                || lower.contains("adbe opacity")
                || (use_transform_effect && lower.contains("adbe geometry2"))
                || lower.contains("lumetri")
                || lower.contains("subspacestabilizer")
                || lower.contains("time remapping")
                || lower.contains("horizontal flip")
                || lower.contains("vertical flip")
            {
                continue;
            }

            let is_blur = lower.contains("impact_blur_fx")
                || lower.contains("resolvefx.gaussianblur")
                || lower == "premiere.gaussian_blur"
                || lower.ends_with("gaussian.moef")
                || dlower == "gaussian blur"
                || dlower == "gaussian";
            let is_mosaic = lower.contains("impact_mosaic_fx")
                || lower.contains("resolvefx.mosaicblur")
                || lower == "premiere.mosaic"
                || lower.ends_with("pixellate.moef")
                || dlower == "mosaic"
                || dlower == "mosaic blur"
                || dlower == "pixellate";

            if is_blur {
                comp_ids.push(self.emit_impact_blur_component(
                    eff,
                    next_comp_id,
                    in_ticks,
                    speed_factor,
                    seq_w.max(1) as f64,
                    seq_h.max(1) as f64,
                ));
                next_comp_id += 1;
                continue;
            }
            if is_mosaic {
                comp_ids.push(self.emit_impact_mosaic_component(
                    eff,
                    next_comp_id,
                    in_ticks,
                    speed_factor,
                    seq_w.max(1) as f64,
                    seq_h.max(1) as f64,
                ));
                next_comp_id += 1;
                continue;
            }

            if !eff.match_name.starts_with("AE.") {
                continue;
            }
            comp_ids.push(self.emit_generic_video_filter_with_masks(
                &eff.display_name,
                &eff.match_name,
                eff,
                next_comp_id,
                in_ticks,
                speed_factor,
                seq_w.max(1) as f64,
                seq_h.max(1) as f64,
            ));
            next_comp_id += 1;
        }

        let chain_id = self.alloc_id();
        let mut comp_xml = String::new();
        if !comp_ids.is_empty() {
            comp_xml.push_str("\t\t\t<Components Version=\"1\">\n");
            for (i, cid) in comp_ids.iter().enumerate() {
                comp_xml.push_str(&format!(
                    "\t\t\t\t<Component Index=\"{i}\" ObjectRef=\"{cid}\" />\n"
                ));
            }
            comp_xml.push_str("\t\t\t</Components>\n");
        }
        let default_motion_xml = if !emit_intrinsic_motion {
            "\t\t<DefaultMotion>true</DefaultMotion>\n\t\t<DefaultMotionComponentID>1</DefaultMotionComponentID>\n"
        } else {
            ""
        };
        let default_opacity = if has_custom_opacity { "false" } else { "true" };
        self.push(format!(
            "\t<VideoComponentChain ObjectID=\"{chain_id}\" ClassID=\"0970e08a-f58f-4108-b29a-1a717b8e12e2\" Version=\"3\">\n\
             {default_motion_xml}\
             \t\t<DefaultOpacity>{default_opacity}</DefaultOpacity>\n\
             \t\t<DefaultOpacityComponentID>2</DefaultOpacityComponentID>\n\
             \t\t<ComponentChain Version=\"3\">\n\
             {comp_xml}\
             \t\t</ComponentChain>\n\
             \t</VideoComponentChain>"
        ));
        chain_id
    }

    /// Emit Premiere Pro's Distort -> Transform effect (`AE.ADBE Geometry2`), used on Adjustment
    /// Layers so spatial transforms affect all video tracks underneath.
    ///
    /// Verified against live Adobe Premiere Pro 2026 (`AE.ADBE Geometry2`):
    /// Premiere matches parameters strictly by `ParameterID`, and `Uniform Scale` (added in v2)
    /// sits at `Param Index="2"` with `ParameterID=11` while `Scale/Scale Height`..`Shutter Angle`
    /// occupy `ParameterID=3..10` and `Sampling` is `ParameterID=12`.
    pub(super) fn emit_transform_effect_component(
        &mut self,
        m: &MotionTransform,
        comp_id_num: u32,
        in_ticks: i64,
        speed_factor: f64,
        clip_dur_sec: f64,
    ) -> u64 {
        let px = 0.5 + m.position_x;
        let py = 0.5 - m.position_y;
        let ax = 0.5 + m.anchor_x;
        let ay = 0.5 + m.anchor_y;
        let uniform = m.scale_y_keyframes.len() <= 1
            && m.scale_y
                .map(|sy| {
                    (sy - m.scale).abs() < 1e-4
                        && m.scale_keyframes.iter().all(|k| (k.value - sy).abs() < 1e-4)
                })
                .unwrap_or(true);
        let scale_h = m.scale_y.unwrap_or(m.scale);
        let scale_w = m.scale;

        let pos_kfs: Vec<PointKeyframe> = m
            .position_keyframes
            .iter()
            .map(|kf| PointKeyframe {
                time_sec: kf.time_sec,
                x: 0.5 + kf.x,
                y: 0.5 - kf.y,
                interpolation: kf.interpolation,
            })
            .collect();
        let anchor_kfs: Vec<PointKeyframe> = m
            .anchor_keyframes
            .iter()
            .map(|kf| PointKeyframe {
                time_sec: kf.time_sec,
                x: 0.5 + kf.x,
                y: 0.5 + kf.y,
                interpolation: kf.interpolation,
            })
            .collect();
        let scale_h_kfs: &[ScalarKeyframe] = if !uniform && m.scale_y_keyframes.len() > 1 {
            &m.scale_y_keyframes
        } else if uniform {
            &m.scale_keyframes
        } else {
            &[]
        };
        let scale_w_kfs: &[ScalarKeyframe] = if !uniform { &m.scale_keyframes } else { &[] };

        let p_anchor = self.emit_point_param_kf(
            "Anchor Point",
            1,
            ax,
            ay,
            &anchor_kfs,
            in_ticks,
            speed_factor,
            clip_dur_sec,
        );
        let p_pos = self.emit_point_param_kf(
            "Position",
            2,
            px,
            py,
            &pos_kfs,
            in_ticks,
            speed_factor,
            clip_dur_sec,
        );
        let p_unif = self.emit_bool_param("Uniform Scale", 11, uniform);
        let p_scale_h = self.emit_float_param_kf_ui(
            if uniform { "Scale" } else { "Scale Height" },
            3,
            scale_h,
            -30000.0,
            30000.0,
            Some(-200.0),
            Some(200.0),
            None,
            scale_h_kfs,
            in_ticks,
            speed_factor,
            clip_dur_sec,
        );
        let p_scale_w = self.emit_float_param_kf_ui(
            if uniform { " " } else { "Scale Width" },
            4,
            scale_w,
            -30000.0,
            30000.0,
            Some(-200.0),
            Some(200.0),
            None,
            scale_w_kfs,
            in_ticks,
            speed_factor,
            clip_dur_sec,
        );
        let p_skew = self.emit_float_param("Skew", 5, 0.0, -70.0, 70.0, None, None);
        let p_skew_axis = self.emit_float_param_kf(
            "Skew Axis",
            6,
            0.0,
            -32768.0,
            32767.0,
            None,
            Some(3),
            &[],
            in_ticks,
            speed_factor,
            clip_dur_sec,
        );
        let p_rot = self.emit_float_param_kf(
            "Rotation",
            7,
            m.rotation,
            -32768.0,
            32767.0,
            None,
            Some(3),
            &m.rotation_keyframes,
            in_ticks,
            speed_factor,
            clip_dur_sec,
        );
        let p_opacity = self.emit_float_param("Opacity", 8, 100.0, 0.0, 100.0, None, None);
        let p_use_shutter = self.emit_bool_param("Use Composition's Shutter Angle", 9, true);
        let p_shutter = self.emit_float_param("Shutter Angle", 10, 0.0, 0.0, 360.0, None, None);
        let p_sampling = self.emit_enum_param("Sampling", 12, 0, 0, 1, None);

        let params = [
            p_anchor,
            p_pos,
            p_unif,
            p_scale_h,
            p_scale_w,
            p_skew,
            p_skew_axis,
            p_rot,
            p_opacity,
            p_use_shutter,
            p_shutter,
            p_sampling,
        ];
        let mut params_xml = String::new();
        for (i, pid) in params.iter().enumerate() {
            params_xml.push_str(&format!(
                "\t\t\t\t<Param Index=\"{i}\" ObjectRef=\"{pid}\" />\n"
            ));
        }

        let cid = self.alloc_id();
        self.push(format!(
            "\t<VideoFilterComponent ObjectID=\"{cid}\" ClassID=\"d10da199-beea-4dd1-b941-ed3a78766d50\" Version=\"9\">\n\
             \t\t<Component Version=\"7\">\n\
             \t\t\t<Params Version=\"1\">\n\
             {params_xml}\
             \t\t\t</Params>\n\
             \t\t\t<ID>{comp_id_num}</ID>\n\
             \t\t\t<DisplayName>Transform</DisplayName>\n\
             \t\t</Component>\n\
             \t\t<VideoFilterType>2</VideoFilterType>\n\
             \t\t<MatchName>AE.ADBE Geometry2</MatchName>\n\
             \t</VideoFilterComponent>"
        ));
        cid
    }

    pub(super) fn emit_crop_effect_component(
        &mut self,
        m: &MotionTransform,
        comp_id_num: u32,
        in_ticks: i64,
        speed_factor: f64,
        clip_dur_sec: f64,
    ) -> u64 {
        let p_left = self.emit_float_param_kf(
            "Left",
            1,
            finite_or(m.crop_left, 0.0).clamp(0.0, 100.0),
            0.0,
            100.0,
            None,
            None,
            &m.crop_left_keyframes,
            in_ticks,
            speed_factor,
            clip_dur_sec,
        );
        let p_top = self.emit_float_param_kf(
            "Top",
            2,
            finite_or(m.crop_top, 0.0).clamp(0.0, 100.0),
            0.0,
            100.0,
            None,
            None,
            &m.crop_top_keyframes,
            in_ticks,
            speed_factor,
            clip_dur_sec,
        );
        let p_right = self.emit_float_param_kf(
            "Right",
            3,
            finite_or(m.crop_right, 0.0).clamp(0.0, 100.0),
            0.0,
            100.0,
            None,
            None,
            &m.crop_right_keyframes,
            in_ticks,
            speed_factor,
            clip_dur_sec,
        );
        let p_bottom = self.emit_float_param_kf(
            "Bottom",
            4,
            finite_or(m.crop_bottom, 0.0).clamp(0.0, 100.0),
            0.0,
            100.0,
            None,
            None,
            &m.crop_bottom_keyframes,
            in_ticks,
            speed_factor,
            clip_dur_sec,
        );
        let p_zoom = self.emit_bool_param("Zoom", 5, false);
        let p_feather = self.emit_float_param(
            "Edge Feather",
            6,
            finite_or(m.crop_softness, 0.0).abs().clamp(0.0, 100.0),
            0.0,
            100.0,
            None,
            None,
        );
        let params = [p_left, p_top, p_right, p_bottom, p_zoom, p_feather];
        let mut params_xml = String::new();
        for (i, pid) in params.iter().enumerate() {
            params_xml.push_str(&format!(
                "\t\t\t\t<Param Index=\"{i}\" ObjectRef=\"{pid}\" />\n"
            ));
        }
        let cid = self.alloc_id();
        self.push(format!(
            "\t<VideoFilterComponent ObjectID=\"{cid}\" ClassID=\"d10da199-beea-4dd1-b941-ed3a78766d50\" Version=\"9\">\n\
             \t\t<Component Version=\"7\">\n\
             \t\t\t<Params Version=\"1\">\n\
             {params_xml}\
             \t\t\t</Params>\n\
             \t\t\t<ID>{comp_id_num}</ID>\n\
             \t\t\t<DisplayName>Crop</DisplayName>\n\
             \t\t</Component>\n\
             \t\t<VideoFilterType>2</VideoFilterType>\n\
             \t\t<MatchName>AE.ADBE AECrop</MatchName>\n\
             \t</VideoFilterComponent>"
        ));
        cid
    }

    pub(super) fn emit_motion_component(
        &mut self,
        m: &MotionTransform,
        in_ticks: i64,
        speed_factor: f64,
        clip_dur_sec: f64,
    ) -> u64 {
        let px = 0.5 + m.position_x;
        let py = 0.5 - m.position_y;
        let ax = 0.5 + m.anchor_x;
        let ay = 0.5 + m.anchor_y;
        let uniform = m.scale_y_keyframes.len() <= 1
            && m.scale_y
                .map(|sy| {
                    (sy - m.scale).abs() < 1e-4
                        && m.scale_keyframes.iter().all(|k| (k.value - sy).abs() < 1e-4)
                })
                .unwrap_or(true);
        let scale_h = m.scale_y.unwrap_or(m.scale);
        let scale_w = m.scale;

        let pos_kfs: Vec<PointKeyframe> = m
            .position_keyframes
            .iter()
            .map(|kf| PointKeyframe {
                time_sec: kf.time_sec,
                x: 0.5 + kf.x,
                y: 0.5 - kf.y,
                interpolation: kf.interpolation,
            })
            .collect();
        let anchor_kfs: Vec<PointKeyframe> = m
            .anchor_keyframes
            .iter()
            .map(|kf| PointKeyframe {
                time_sec: kf.time_sec,
                x: 0.5 + kf.x,
                y: 0.5 + kf.y,
                interpolation: kf.interpolation,
            })
            .collect();
        let scale_h_kfs: &[ScalarKeyframe] = if !uniform && m.scale_y_keyframes.len() > 1 {
            &m.scale_y_keyframes
        } else if uniform {
            &m.scale_keyframes
        } else {
            &[]
        };
        let scale_w_kfs: &[ScalarKeyframe] = if !uniform { &m.scale_keyframes } else { &[] };

        let p_pos = self.emit_point_param_kf(
            "Position",
            1,
            px,
            py,
            &pos_kfs,
            in_ticks,
            speed_factor,
            clip_dur_sec,
        );
        let p_scale = self.emit_float_param_kf(
            "Scale",
            2,
            scale_h,
            0.0,
            10000.0,
            Some(200.0),
            None,
            scale_h_kfs,
            in_ticks,
            speed_factor,
            clip_dur_sec,
        );
        let p_scale_w = self.emit_float_param_kf(
            "Scale Width",
            3,
            scale_w,
            0.0,
            10000.0,
            Some(200.0),
            None,
            scale_w_kfs,
            in_ticks,
            speed_factor,
            clip_dur_sec,
        );
        let p_unif = self.emit_bool_param(" ", 4, uniform);
        let p_rot = self.emit_float_param_kf(
            "Rotation",
            5,
            m.rotation,
            -32768.0,
            32767.0,
            None,
            Some(3),
            &m.rotation_keyframes,
            in_ticks,
            speed_factor,
            clip_dur_sec,
        );
        let p_anchor = self.emit_point_param_kf(
            "Anchor Point",
            6,
            ax,
            ay,
            &anchor_kfs,
            in_ticks,
            speed_factor,
            clip_dur_sec,
        );
        let p_af = self.emit_double_param("Anti-flicker Filter", 7, 0.0, 0.0, 1.0);
        let p_cl = self.emit_float_param_kf(
            "Crop Left",
            8,
            m.crop_left,
            0.0,
            100.0,
            None,
            None,
            &m.crop_left_keyframes,
            in_ticks,
            speed_factor,
            clip_dur_sec,
        );
        let p_ct = self.emit_float_param_kf(
            "Crop Top",
            9,
            m.crop_top,
            0.0,
            100.0,
            None,
            None,
            &m.crop_top_keyframes,
            in_ticks,
            speed_factor,
            clip_dur_sec,
        );
        let p_cr = self.emit_float_param_kf(
            "Crop Right",
            10,
            m.crop_right,
            0.0,
            100.0,
            None,
            None,
            &m.crop_right_keyframes,
            in_ticks,
            speed_factor,
            clip_dur_sec,
        );
        let p_cb = self.emit_float_param_kf(
            "Crop Bottom",
            11,
            m.crop_bottom,
            0.0,
            100.0,
            None,
            None,
            &m.crop_bottom_keyframes,
            in_ticks,
            speed_factor,
            clip_dur_sec,
        );

        let params = [
            p_pos, p_scale, p_scale_w, p_unif, p_rot, p_anchor, p_af, p_cl, p_ct, p_cr, p_cb,
        ];
        let mut params_xml = String::new();
        for (i, pid) in params.iter().enumerate() {
            params_xml.push_str(&format!(
                "\t\t\t\t<Param Index=\"{i}\" ObjectRef=\"{pid}\" />\n"
            ));
        }

        let cid = self.alloc_id();
        let priv_hash = premiere_binary_hash(&[0x01, 0x12]);
        self.push(format!(
            "\t<VideoFilterComponent ObjectID=\"{cid}\" ClassID=\"d10da199-beea-4dd1-b941-ed3a78766d50\" Version=\"9\">\n\
             \t\t<Component Version=\"7\">\n\
             \t\t\t<Params Version=\"1\">\n\
             {params_xml}\
             \t\t\t</Params>\n\
             \t\t\t<ID>1</ID>\n\
             \t\t\t<Intrinsic>true</Intrinsic>\n\
             \t\t\t<DisplayName>Motion</DisplayName>\n\
             \t\t</Component>\n\
             \t\t<PremiereFilterPrivateData Encoding=\"base64\" BinaryHash=\"{priv_hash}\">ARI=</PremiereFilterPrivateData>\n\
             \t\t<VideoFilterType>2</VideoFilterType>\n\
             \t\t<MatchName>AE.ADBE Motion</MatchName>\n\
             \t</VideoFilterComponent>"
        ));
        cid
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn emit_opacity_component(
        &mut self,
        opacity: f64,
        opacity_keyframes: &[ScalarKeyframe],
        blend_mode: BlendMode,
        masks: &[nle_core::MaskLayer],
        in_ticks: i64,
        speed_factor: f64,
        clip_dur_sec: f64,
        frame_w: f64,
        frame_h: f64,
    ) -> u64 {
        let clamped = if opacity.is_finite() { opacity } else { 100.0 }.clamp(0.0, 100.0);
        let (bm_param2, bm_param3) = blend_mode.to_premiere_params();
        let clamped_kfs: Vec<ScalarKeyframe> = opacity_keyframes
            .iter()
            .filter(|kf| kf.time_sec.is_finite() && kf.value.is_finite())
            .map(|kf| ScalarKeyframe {
                time_sec: kf.time_sec,
                value: kf.value.clamp(0.0, 100.0),
                interpolation: kf.interpolation,
            })
            .collect();
        let p_op = self.emit_float_param_kf(
            "Opacity",
            1,
            clamped,
            0.0,
            100.0,
            None,
            None,
            &clamped_kfs,
            in_ticks,
            speed_factor,
            clip_dur_sec,
        );
        let p_bm1 = self.emit_enum_param("Blend Mode", 2, bm_param2 as i32, 0, 27, Some(10));
        let p_bm2 = self.emit_enum_param("Blend Mode", 3, bm_param3 as i32, 0, 31, None);
        let (sub_xml, mask_count) =
            self.emit_mask_subcomponents(masks, in_ticks, speed_factor, frame_w, frame_h);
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
             \t\t\t\t<Param Index=\"0\" ObjectRef=\"{p_op}\" />\n\
             \t\t\t\t<Param Index=\"1\" ObjectRef=\"{p_bm1}\" />\n\
             \t\t\t\t<Param Index=\"2\" ObjectRef=\"{p_bm2}\" />\n\
             \t\t\t</Params>\n\
             \t\t\t<ID>2</ID>\n\
             \t\t\t<Intrinsic>true</Intrinsic>\n\
             \t\t\t<DisplayName>Opacity</DisplayName>\n\
             \t\t</Component>\n\
             {sub_xml}\
             \t\t<VideoFilterType>2</VideoFilterType>\n\
             \t\t<MatchName>AE.ADBE Opacity</MatchName>\n\
             \t</VideoFilterComponent>"
        ));
        cid
    }
}

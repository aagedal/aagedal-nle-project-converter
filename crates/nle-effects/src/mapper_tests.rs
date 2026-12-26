use super::*;
use crate::catalog::find_catalog_rule_for_source_and_kind;
use nle_core::*;

#[test]
fn analyzes_and_maps_app_exclusive_effects() {
    let mut project = Project::default();
    project.sequences.push(Sequence {
        id: "seq-1".into(),
        name: "Main Edit".into(),
        kind: SequenceKind::Timeline,
        width: 1920,
        height: 1080,
        frame_rate: Rational::FPS_25,
        duration_frames: 250,
        start_tc_frame: 0,
        mark_in: None,
        mark_out: None,
        video_tracks: vec![Track {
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
            clips: vec![Clip {
                id: "c1".into(),
                name: "A001.mov".into(),
                media_id: "m1".into(),
                media_path: "/media/A001.mov".into(),
                media_kind: MediaKind::Video,
                source_kind: ClipSourceKind::Media,
                active_angle: None,
                start_frame: 0,
                end_frame: 100,
                source_in_frame: 0,
                source_out_frame: 100,
                start_ticks: None,
                end_ticks: None,
                source_in_ticks: None,
                source_out_ticks: None,
                source_fps: Rational::FPS_25,
                source_width: 1920,
                source_height: 1080,
                speed_percent: 100.0,
                reversed: false,
                speed_keyframes: vec![],
                retime_interpolation: nle_core::RetimeInterpolation::Default,
                enabled: true,
                audio_channel: 1,
                link_group_id: None,
                label_name: None,
                label_preset_index: None,
                motion: MotionTransform::default(),
                opacity: 100.0,
                blend_mode: BlendMode::Normal,
                lumetri_effects: vec![LumetriData {
                    order: 0,
                    display_name: "Lumetri Color".into(),
                    exposure: Some(0.5),
                    ..Default::default()
                }],
                effects: vec![EffectInstance {
                    id: "fx1".into(),
                    match_name: "AE.ADBE SubspaceStabilizer".into(),
                    display_name: "Warp Stabilizer".into(),
                    category: EffectCategory::Stabilization,
                    media_kind: TrackKind::Video,
                    enabled: true,
                    is_intrinsic: false,
                    is_animated: false,
                    parameters: vec![EffectParameter {
                        id: "1".into(),
                        name: "Smoothness".into(),
                        value: "50".into(),
                        is_animated: false,
                    }],
                    masks: Vec::new(),
                }],
                markers: vec![],
                ..Default::default()
            }],
            transitions: vec![],
            markers: vec![],
        }],
        audio_tracks: vec![],
        subtitle_tracks: Vec::new(),
        audio_buses: vec![],
        markers: vec![],
        metadata: BTreeMap::new(),
    });

    let plan = analyze_project_effects(&project, &[], NleFormat::DaVinciResolve);
    assert_eq!(plan.native_auto_count, 1);
    assert_eq!(plan.needs_user_review_count, 1);
    assert_eq!(plan.effects[0].display_name, "Warp Stabilizer");

    let summary =
        apply_effect_decisions(&mut project, &plan, &UserEffectDecisions::default(), true);
    assert_eq!(summary.markers_injected, 1);
    assert_eq!(project.sequences[0].markers.len(), 1);
    assert!(
        project.sequences[0].markers[0]
            .name
            .contains("Stabilization")
    );
}

#[test]
fn parses_both_preset_and_raw_decisions_and_honors_motion_disable() {
    let preset = EffectMappingPreset {
        name: "Studio".into(),
        source_format: NleFormat::PremierePro,
        target_format: NleFormat::DaVinciResolve,
        decisions: UserEffectDecisions {
            actions: BTreeMap::from([(
                "ae.adbe motion".into(),
                MappingAction::PlaceMarkerOnly,
            )]),
        },
    };
    let preset_json = serde_json::to_string(&preset).unwrap();
    let parsed_from_preset = UserEffectDecisions::from_json_str(&preset_json).unwrap();
    assert_eq!(
        parsed_from_preset.actions.get("ae.adbe motion"),
        Some(&MappingAction::PlaceMarkerOnly)
    );

    let raw_json = serde_json::to_string(&preset.decisions).unwrap();
    let parsed_from_raw = UserEffectDecisions::from_json_str(&raw_json).unwrap();
    assert_eq!(
        parsed_from_raw.actions.get("ae.adbe motion"),
        Some(&MappingAction::PlaceMarkerOnly)
    );

    let mut project = Project::default();
    project.sequences.push(Sequence {
        id: "s1".into(),
        name: "Seq".into(),
        kind: SequenceKind::Timeline,
        width: 1920,
        height: 1080,
        frame_rate: Rational::FPS_25,
        duration_frames: 100,
        start_tc_frame: 0,
        mark_in: None,
        mark_out: None,
        video_tracks: vec![Track {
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
            clips: vec![Clip {
                id: "c1".into(),
                name: "Shot.mov".into(),
                media_id: "m1".into(),
                media_path: "/Media/Shot.mov".into(),
                media_kind: MediaKind::Video,
                source_kind: ClipSourceKind::Media,
                active_angle: None,
                start_frame: 0,
                end_frame: 50,
                source_in_frame: 0,
                source_out_frame: 50,
                start_ticks: None,
                end_ticks: None,
                source_in_ticks: None,
                source_out_ticks: None,
                source_fps: Rational::FPS_25,
                source_width: 1920,
                source_height: 1080,
                speed_percent: 100.0,
                reversed: false,
                speed_keyframes: vec![],
                retime_interpolation: RetimeInterpolation::Default,
                enabled: true,
                audio_channel: 0,
                link_group_id: None,
                label_name: None,
                label_preset_index: None,
                motion: MotionTransform {
                    scale: 120.0,
                    ..Default::default()
                },
                opacity: 100.0,
                blend_mode: BlendMode::Normal,
                lumetri_effects: vec![],
                effects: vec![],
                markers: vec![],
                ..Default::default()
            }],
            transitions: vec![],
            markers: vec![],
        }],
        audio_tracks: vec![],
        subtitle_tracks: Vec::new(),
        audio_buses: vec![],
        markers: vec![],
        metadata: BTreeMap::new(),
    });

    let plan = analyze_project_effects(&project, &[], NleFormat::DaVinciResolve);
    let summary = apply_effect_decisions(&mut project, &plan, &parsed_from_preset, true);
    assert!(summary.disable_motion_native);
    assert!(
        project.sequences[0].video_tracks[0].clips[0]
            .motion
            .is_identity()
    );
    assert_eq!(summary.markers_injected, 1);
    assert!(project.sequences[0].markers[0].name.contains("Motion"));
}

#[test]
fn scopes_effect_decisions_to_selected_sequences_removes_skipped_transitions_and_tightens_catalog()
 {
    let mut project = Project::default();
    project.sequences.push(Sequence {
        id: "seq-selected".into(),
        name: "Selected".into(),
        kind: SequenceKind::Timeline,
        width: 1920,
        height: 1080,
        frame_rate: Rational::FPS_25,
        duration_frames: 100,
        start_tc_frame: 0,
        mark_in: None,
        mark_out: None,
        video_tracks: vec![Track {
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
            clips: vec![Clip {
                id: "c1".into(),
                name: "A.mov".into(),
                start_frame: 0,
                end_frame: 100,
                lumetri_effects: vec![LumetriData {
                    order: 0,
                    display_name: "Lumetri Color".into(),
                    exposure: Some(0.75),
                    contrast: Some(12.0),
                    ..Default::default()
                }],
                effects: vec![EffectInstance {
                    id: "e1".into(),
                    match_name: "AE.ADBE Equalize".into(),
                    display_name: "Equalize".into(),
                    category: EffectCategory::Color,
                    media_kind: TrackKind::Video,
                    enabled: true,
                    is_intrinsic: false,
                    is_animated: false,
                    parameters: vec![],
                    masks: Vec::new(),
                }],
                ..Default::default()
            }],
            transitions: vec![Transition {
                name: "Film Impact Whip".into(),
                effect_id: "AE.Impact_Whip".into(),
                start_frame: 40,
                end_frame: 60,
                alignment: "center".into(),
                ..Default::default()
            }],
            markers: vec![],
        }],
        audio_tracks: vec![Track {
            index: 1,
            kind: TrackKind::Audio,
            name: "A1".into(),
            enabled: true,
            locked: false,
            muted: false,
            solo: false,
            audio_channels: 2,
            output_bus_id: None,
            extra_output_bus_ids: Vec::new(),
            send_bus_ids: Vec::new(),
            volume_db: 0.0,
            pan: 0.0,
            clips: vec![Clip {
                id: "a1".into(),
                name: "A.mov".into(),
                media_kind: MediaKind::Audio,
                start_frame: 0,
                end_frame: 100,
                effects: vec![EffectInstance {
                    id: "aeq".into(),
                    match_name: "AE.ADBE Graphic Equalizer (10 Bands)".into(),
                    display_name: "Graphic Equalizer (10 Bands)".into(),
                    category: EffectCategory::Audio,
                    media_kind: TrackKind::Audio,
                    enabled: true,
                    is_intrinsic: false,
                    is_animated: false,
                    parameters: vec![],
                    masks: Vec::new(),
                }],
                ..Default::default()
            }],
            transitions: vec![],
            markers: vec![],
        }],
        subtitle_tracks: Vec::new(),
        audio_buses: vec![],
        markers: vec![],
        metadata: BTreeMap::new(),
    });
    project.sequences.push(Sequence {
        id: "seq-unselected".into(),
        name: "Unselected".into(),
        kind: SequenceKind::Timeline,
        width: 1920,
        height: 1080,
        frame_rate: Rational::FPS_25,
        duration_frames: 100,
        start_tc_frame: 0,
        mark_in: None,
        mark_out: None,
        video_tracks: vec![Track {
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
            clips: vec![Clip {
                id: "c2".into(),
                name: "B.mov".into(),
                start_frame: 0,
                end_frame: 100,
                effects: vec![EffectInstance {
                    id: "e2".into(),
                    match_name: "AE.CustomUnselectedFX".into(),
                    display_name: "Unselected FX".into(),
                    category: EffectCategory::Other,
                    media_kind: TrackKind::Video,
                    enabled: true,
                    is_intrinsic: false,
                    is_animated: false,
                    parameters: vec![],
                    masks: Vec::new(),
                }],
                ..Default::default()
            }],
            transitions: vec![],
            markers: vec![],
        }],
        audio_tracks: vec![],
        subtitle_tracks: Vec::new(),
        audio_buses: vec![],
        markers: vec![],
        metadata: BTreeMap::new(),
    });

    let selected = vec!["seq-selected".to_string()];
    let plan = analyze_project_effects(&project, &selected, NleFormat::FinalCutPro);

    // Video "Equalize" must NOT match audio Parametric EQ
    let eq_vid = plan
        .effects
        .iter()
        .find(|e| e.key == "ae.adbe equalize")
        .expect("video equalize");
    assert_eq!(eq_vid.category, EffectCategory::Color);
    assert_eq!(eq_vid.fidelity, MappingFidelity::Unmapped);

    // Audio "Graphic Equalizer (10 Bands)" must match Audio Parametric EQ, NOT Video Essential Graphics Title!
    let geq = plan
        .effects
        .iter()
        .find(|e| e.key == "ae.adbe graphic equalizer (10 bands)")
        .expect("audio graphic eq");
    assert_eq!(geq.category, EffectCategory::Audio);

    // Skip the non-standard transition; leave Lumetri on default MapToEquivalent -> FCP Color Wheels
    let mut decisions = UserEffectDecisions::default();
    decisions
        .actions
        .insert("ae.impact_whip".into(), MappingAction::Skip);
    let summary = apply_effect_decisions(&mut project, &plan, &decisions, true);

    // Unselected sequence must remain completely untouched (0 markers, 0 messages)
    assert!(project.sequences[1].markers.is_empty());
    assert!(
        !summary
            .messages
            .iter()
            .any(|m| m.sequence.as_deref() == Some("Unselected"))
    );

    // Skipped non-standard transition must actually be removed from the track
    assert!(project.sequences[0].video_tracks[0].transitions.is_empty());

    // Lumetri -> FCP now converts natively to FCP Color Adjustments / Color Curves / Hue/Sat Curves
    let lum_eff = plan
        .effects
        .iter()
        .find(|e| e.key.contains("lumetri"))
        .expect("lumetri effect in plan");
    assert_eq!(lum_eff.default_action, MappingAction::NativeConvert);
    assert_eq!(
        project.sequences[0].video_tracks[0].clips[0]
            .lumetri_effects
            .len(),
        1
    );
}

#[test]
fn fcp_third_party_fxplug_detection_and_strict_catalog_patterns() {
    assert!(is_likely_third_party_effect("fcp.BCC Gaussian Blur:FxPlug:1234-5678"));
    assert!(is_likely_third_party_effect("fcp.CustomBlur:~/Effects.localized/MyBlur.moef"));
    assert!(!is_likely_third_party_effect("fcp.Gaussian"));

    let catalog = crate::builtin_effect_catalog_ref();
    // Generic "chroma" / "gaussian" must NOT hijack unrelated effects
    assert!(
        find_catalog_rule_for_source_and_kind(
            catalog,
            NleFormat::PremierePro,
            TrackKind::Video,
            "AE.Chromatic Aberration",
            "Chromatic Aberration",
        )
        .is_none()
    );
    assert!(
        find_catalog_rule_for_source_and_kind(
            catalog,
            NleFormat::PremierePro,
            TrackKind::Video,
            "AE.Gaussian Sharpen",
            "Gaussian Sharpen",
        )
        .is_none()
    );
    // Non-Avid "Color Correction" must NOT match Avid's NativeAutomatic rule
    let non_avid_cc = find_catalog_rule_for_source_and_kind(
        catalog,
        NleFormat::PremierePro,
        TrackKind::Video,
        "AE.ThirdParty.ColorCorrection",
        "Color Correction",
    );
    assert!(
        non_avid_cc.is_none_or(|r| r.fidelity != MappingFidelity::NativeAutomatic)
    );
}

#[test]
fn kdenlive_target_preserves_motion_transform_natively() {
    let mut clip = Clip {
        id: "c1".into(),
        name: "A001.mov".into(),
        start_frame: 0,
        end_frame: 100,
        ..Default::default()
    };
    clip.motion.scale = 135.0;
    clip.motion.position_x = 0.42;
    clip.motion.rotation = 12.5;
    clip.motion.flip_h = true;
    clip.effects.push(EffectInstance {
        id: "e-motion".into(),
        match_name: "AE.ADBE Motion".into(),
        display_name: "Motion".into(),
        category: EffectCategory::Transform,
        media_kind: TrackKind::Video,
        enabled: true,
        is_intrinsic: false,
        is_animated: false,
        parameters: Vec::new(),
        masks: Vec::new(),
    });

    let mut project = Project {
        name: "KdenliveMotion".into(),
        source_format: NleFormat::PremierePro,
        sequences: vec![Sequence {
            id: "s1".into(),
            name: "Main".into(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 100,
            start_tc_frame: 0,
            mark_in: None,
            mark_out: None,
            video_tracks: vec![Track {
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
                clips: vec![clip],
                transitions: Vec::new(),
                markers: Vec::new(),
            }],
            audio_tracks: Vec::new(),
            subtitle_tracks: Vec::new(),
            audio_buses: Vec::new(),
            markers: Vec::new(),
            metadata: BTreeMap::new(),
        }],
        ..Default::default()
    };

    let plan = analyze_project_effects(&project, &[], NleFormat::Kdenlive);
    let motion_group = plan
        .effects
        .iter()
        .find(|g| g.key == "ae.adbe motion")
        .expect("motion group present");
    assert_eq!(motion_group.fidelity, MappingFidelity::NativeAutomatic);
    assert_eq!(motion_group.default_action, MappingAction::NativeConvert);

    let summary = apply_effect_decisions(
        &mut project,
        &plan,
        &UserEffectDecisions::default(),
        true,
    );
    assert!(!summary.disable_motion_native);
    let out_motion = &project.sequences[0].video_tracks[0].clips[0].motion;
    assert!((out_motion.scale - 135.0).abs() < 1e-6);
    assert!((out_motion.position_x - 0.42).abs() < 1e-6);
    assert!((out_motion.rotation - 12.5).abs() < 1e-6);
    assert!(out_motion.flip_h);
}

#[test]
fn map_to_equivalent_preserves_disabled_bypass_state() {
    let clip = Clip {
        id: "c1".into(),
        name: "A001.mov".into(),
        start_frame: 0,
        end_frame: 100,
        effects: vec![
            EffectInstance {
                id: "e1".into(),
                match_name: "AE.ADBE Gaussian Blur 2".into(),
                display_name: "Gaussian Blur".into(),
                category: EffectCategory::Blur,
                media_kind: TrackKind::Video,
                enabled: false,
                is_intrinsic: false,
                is_animated: false,
                parameters: Vec::new(),
                masks: Vec::new(),
            },
            EffectInstance {
                id: "e2".into(),
                match_name: "AE.Vendor.CustomFx".into(),
                display_name: "CustomFx".into(),
                category: EffectCategory::Other,
                media_kind: TrackKind::Video,
                enabled: false,
                is_intrinsic: false,
                is_animated: false,
                parameters: Vec::new(),
                masks: Vec::new(),
            },
        ],
        ..Default::default()
    };

    let mut project = Project {
        name: "BypassPreserve".into(),
        source_format: NleFormat::PremierePro,
        sequences: vec![Sequence {
            id: "s1".into(),
            name: "Main".into(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 100,
            start_tc_frame: 0,
            mark_in: None,
            mark_out: None,
            video_tracks: vec![Track {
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
                clips: vec![clip],
                transitions: Vec::new(),
                markers: Vec::new(),
            }],
            audio_tracks: Vec::new(),
            subtitle_tracks: Vec::new(),
            audio_buses: Vec::new(),
            markers: Vec::new(),
            metadata: BTreeMap::new(),
        }],
        ..Default::default()
    };

    let plan = analyze_project_effects(&project, &[], NleFormat::DaVinciResolve);
    let mut decisions = UserEffectDecisions::default();
    decisions.actions.insert(
        "ae.vendor.customfx".into(),
        MappingAction::MapToEquivalent {
            target_effect_id: "plugin.resolve.ofx:com.vendor.CustomFx".into(),
            target_display_name: "CustomFx OFX".into(),
            add_review_marker: false,
        },
    );
    apply_effect_decisions(&mut project, &plan, &decisions, true);

    let effects = &project.sequences[0].video_tracks[0].clips[0].effects;
    assert_eq!(effects.len(), 2);
    assert_eq!(
        effects[0].match_name,
        "com.blackmagicdesign.resolvefx.gaussianblur"
    );
    assert!(
        !effects[0].enabled,
        "builtin mapped effect must stay bypassed"
    );
    assert_eq!(effects[1].match_name, "com.vendor.CustomFx");
    assert!(
        !effects[1].enabled,
        "plugin mapped effect must stay bypassed"
    );
}

#[test]
fn apply_effect_decisions_matches_mixed_case_user_keys() {
    let mut project = Project {
        sequences: vec![Sequence {
            id: "s-case".into(),
            name: "CaseSeq".into(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 50,
            start_tc_frame: 0,
            mark_in: None,
            mark_out: None,
            video_tracks: vec![Track {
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
                clips: vec![Clip {
                    id: "c1".into(),
                    name: "Shot.mov".into(),
                    start_frame: 0,
                    end_frame: 50,
                    effects: vec![EffectInstance {
                        id: "e1".into(),
                        match_name: "AE.Vendor.MixedCaseFX".into(),
                        display_name: "MixedCaseFX".into(),
                        category: EffectCategory::Other,
                        media_kind: TrackKind::Video,
                        enabled: true,
                        is_intrinsic: false,
                        is_animated: false,
                        parameters: Vec::new(),
                        masks: Vec::new(),
                    }],
                    ..Default::default()
                }],
                transitions: Vec::new(),
                markers: Vec::new(),
            }],
            audio_tracks: Vec::new(),
            subtitle_tracks: Vec::new(),
            audio_buses: Vec::new(),
            markers: Vec::new(),
            metadata: BTreeMap::new(),
        }],
        ..Default::default()
    };

    let plan = analyze_project_effects(&project, &[], NleFormat::DaVinciResolve);
    let mut decisions = UserEffectDecisions::default();
    // Deliberately mixed-case key in user decisions map
    decisions
        .actions
        .insert("AE.Vendor.MixedCaseFX".into(), MappingAction::Skip);
    let summary = apply_effect_decisions(&mut project, &plan, &decisions, true);
    assert_eq!(summary.markers_injected, 0);
    assert!(
        summary.messages.iter().any(|m| m.code == "FX_SKIPPED"),
        "expected FX_SKIPPED for mixed-case decision key, got: {:?}",
        summary.messages
    );
    assert!(
        project.sequences[0].video_tracks[0].clips[0]
            .effects
            .is_empty(),
        "skipped effect should be removed from clip.effects so downstream writers don't emit it"
    );
}

#[test]
fn third_party_detection_and_cross_nle_premiere_fallback_work() {
    // Built-in FCP .moef is NOT third-party; user Motion template IS third-party
    assert!(!is_likely_third_party_effect(
        "fcp..../Effects.localized/Blur.localized/Gaussian.localized/Gaussian.moef"
    ));
    assert!(is_likely_third_party_effect(
        "fcp.../Users/me/Movies/Motion Templates.localized/Effects.localized/Custom/Custom.moef"
    ));
    // Resolve reverse-DNS third-party OFX IS third-party; built-in Blackmagic OFX is NOT
    assert!(is_likely_third_party_effect("com.borisfx.BCCGaussianBlur"));
    assert!(is_likely_third_party_effect(
        "me.aagedal.ofx.MultiLayerAnonymizer"
    ));
    assert!(!is_likely_third_party_effect(
        "com.blackmagicdesign.resolvefx.gaussianblur"
    ));

    // OTIO Gaussian Blur targeting Premiere Pro should map to premiere.gaussian_blur (not Unmapped)
    let catalog = builtin_effect_catalog_ref();
    let rule = find_catalog_rule_for_conversion(
        catalog,
        NleFormat::OpenTimelineIo,
        NleFormat::PremierePro,
        TrackKind::Video,
        false,
        "Gaussian Blur",
        "Gaussian Blur",
    )
    .expect("fallback rule");
    assert!(rule.targets.iter().any(|t| {
        t.target_nle == NleFormat::PremierePro && t.id == "premiere.gaussian_blur"
    }));
}

#[test]
fn custom_mapping_rule_maps_premiere_whip_to_resolve_push_and_rewrites_transition() {
    let mut project = Project {
        source_format: NleFormat::PremierePro,
        ..Default::default()
    };
    project.sequences.push(Sequence {
        id: "s1".into(),
        name: "Edit".into(),
        kind: SequenceKind::Timeline,
        width: 1920,
        height: 1080,
        frame_rate: Rational::FPS_25,
        duration_frames: 200,
        start_tc_frame: 0,
        mark_in: None,
        mark_out: None,
        video_tracks: vec![Track {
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
            clips: vec![],
            transitions: vec![Transition {
                name: "Whip".into(),
                effect_id: "AE.Impact_Whip".into(),
                start_frame: 90,
                end_frame: 110,
                alignment: "center".into(),
                ..Default::default()
            }],
            markers: vec![],
        }],
        audio_tracks: vec![],
        subtitle_tracks: vec![],
        audio_buses: vec![],
        markers: vec![],
        metadata: BTreeMap::new(),
    });

    let mut plan = analyze_project_effects(&project, &[], NleFormat::DaVinciResolve);
    assert_eq!(plan.unmapped_count, 1);

    let rules = vec![CustomMappingRule {
        id: "r1".into(),
        source_nle: NleFormat::PremierePro,
        target_nle: NleFormat::DaVinciResolve,
        is_transition: true,
        source_pattern: "Whip".into(),
        action: MappingAction::MapToEquivalent {
            target_effect_id: "Push".into(),
            target_display_name: "Push (Enable Motion Blur)".into(),
            add_review_marker: true,
        },
        note: "Enable Motion Blur in Resolve Inspector".into(),
    }];

    let matched = apply_custom_mapping_rules(&mut plan, &rules);
    assert!(matched.contains("ae.impact_whip"));
    assert_eq!(plan.unmapped_count, 0);
    assert_eq!(plan.needs_user_review_count, 1);

    let summary =
        apply_effect_decisions(&mut project, &plan, &UserEffectDecisions::default(), true);
    let tr = &project.sequences[0].video_tracks[0].transitions[0];
    assert_eq!(tr.effect_id, "Push");
    assert_eq!(tr.name, "Push (Enable Motion Blur)");
    assert_eq!(summary.markers_injected, 1);
    assert!(summary.messages.iter().any(|m| m.code == "TR_MAPPED"));
}

#[test]
fn clip_blur_effects_are_not_reclassified_as_transitions() {
    let mut pr_project = Project {
        source_format: NleFormat::PremierePro,
        ..Default::default()
    };
    pr_project.sequences.push(Sequence {
        id: "s-pr".into(),
        name: "Edit".into(),
        kind: SequenceKind::Timeline,
        width: 1920,
        height: 1080,
        frame_rate: Rational::FPS_25,
        duration_frames: 100,
        start_tc_frame: 0,
        mark_in: None,
        mark_out: None,
        video_tracks: vec![Track {
            index: 1,
            kind: TrackKind::Video,
            name: "V1".into(),
            clips: vec![Clip {
                id: "c1".into(),
                name: "Shot.mov".into(),
                start_frame: 0,
                end_frame: 100,
                effects: vec![EffectInstance {
                    id: "e1".into(),
                    match_name: "AE.ADBE Camera Lens Blur".into(),
                    display_name: "Camera Lens Blur".into(),
                    category: EffectCategory::Blur,
                    media_kind: TrackKind::Video,
                    enabled: true,
                    is_intrinsic: false,
                    is_animated: false,
                    parameters: vec![],
                    masks: vec![],
                }],
                ..Default::default()
            }],
            ..Default::default()
        }],
        audio_tracks: vec![],
        subtitle_tracks: vec![],
        audio_buses: vec![],
        markers: vec![],
        metadata: BTreeMap::new(),
    });

    let pr_plan = analyze_project_effects(&pr_project, &[], NleFormat::DaVinciResolve);
    let clb = pr_plan
        .effects
        .iter()
        .find(|e| e.key == "ae.adbe camera lens blur")
        .expect("Camera Lens Blur group");
    assert_ne!(clb.category, EffectCategory::Transition);
    assert_eq!(clb.category, EffectCategory::Blur);

    let mut dr_project = Project {
        source_format: NleFormat::DaVinciResolve,
        ..Default::default()
    };
    dr_project.sequences.push(Sequence {
        id: "s-dr".into(),
        name: "Edit".into(),
        kind: SequenceKind::Timeline,
        width: 1920,
        height: 1080,
        frame_rate: Rational::FPS_25,
        duration_frames: 100,
        start_tc_frame: 0,
        mark_in: None,
        mark_out: None,
        video_tracks: vec![Track {
            index: 1,
            kind: TrackKind::Video,
            name: "V1".into(),
            clips: vec![Clip {
                id: "c1".into(),
                name: "Shot.mov".into(),
                start_frame: 0,
                end_frame: 100,
                effects: vec![
                    EffectInstance {
                        id: "e1".into(),
                        match_name: "com.blackmagicdesign.resolvefx.lensblur".into(),
                        display_name: "Lens Blur".into(),
                        category: EffectCategory::Blur,
                        media_kind: TrackKind::Video,
                        enabled: true,
                        is_intrinsic: false,
                        is_animated: false,
                        parameters: vec![],
                        masks: vec![],
                    },
                    EffectInstance {
                        id: "e2".into(),
                        match_name: "com.blackmagicdesign.resolvefx.zoomblur".into(),
                        display_name: "Zoom Blur".into(),
                        category: EffectCategory::Blur,
                        media_kind: TrackKind::Video,
                        enabled: true,
                        is_intrinsic: false,
                        is_animated: false,
                        parameters: vec![],
                        masks: vec![],
                    },
                ],
                ..Default::default()
            }],
            ..Default::default()
        }],
        audio_tracks: vec![],
        subtitle_tracks: vec![],
        audio_buses: vec![],
        markers: vec![],
        metadata: BTreeMap::new(),
    });

    let dr_plan = analyze_project_effects(&dr_project, &[], NleFormat::PremierePro);
    for key in [
        "com.blackmagicdesign.resolvefx.lensblur",
        "com.blackmagicdesign.resolvefx.zoomblur",
    ] {
        let fx = dr_plan
            .effects
            .iter()
            .find(|e| e.key == key)
            .unwrap_or_else(|| panic!("expected group {key}"));
        assert_ne!(fx.category, EffectCategory::Transition);
        assert_eq!(fx.category, EffectCategory::Blur);
    }
}

#[test]
fn standard_native_transition_filter_is_narrow_and_overridable() {
    // Known standard native transitions
    assert!(is_standard_native_transition("AE.ADBE Cross Dissolve", "Cross Dissolve"));
    assert!(is_standard_native_transition("AE.AE_Impact_Dissolve", "Cross Dissolve"));
    assert!(is_standard_native_transition("AE.AE_Impact_Linear_Wipe", "Linear Wipe"));
    assert!(is_standard_native_transition("AE.AE_Impact_Push", "Push"));
    assert!(is_standard_native_transition("AE.ADBE Slide", "Slide"));
    assert!(is_standard_native_transition("Edge Wipe", "Edge Wipe"));
    assert!(is_standard_native_transition("Dip to Black", "Dip to Black"));
    assert!(is_standard_native_transition("Constant Power", "Constant Power"));
    assert!(is_standard_native_transition("Exponential Fade", "Exponential Fade"));
    assert!(is_standard_native_transition("Cross Zoom", "Cross Zoom"));
    assert!(is_standard_native_transition(
        "Cross Dissolve (FFVideoTransition:FFCrossDissolve)",
        "Cross Dissolve"
    ));

    // Non-standard / third-party / Fusion transitions must NOT be swallowed
    assert!(!is_standard_native_transition("AE.Impact_Radial_Wipe", "Radial Wipe"));
    assert!(!is_standard_native_transition("AE.Impact_Radial_Wipe", "Wipe"));
    assert!(!is_standard_native_transition("Clock Wipe", "Clock Wipe"));
    assert!(!is_standard_native_transition("Star Wipe", "Star Wipe"));
    assert!(!is_standard_native_transition("BCC Swish Push", "BCC Swish Push"));
    assert!(!is_standard_native_transition("Whip Push", "Whip Push"));
    assert!(!is_standard_native_transition(
        "Templates/Edit/Transitions/Slide Right",
        "Slide Right"
    ));
    assert!(!is_standard_native_transition("AE.Impact_Whip", "Whip"));
    assert!(!is_standard_native_transition("AE.AE_Impact_Zoom_Blur", "Zoom Blur"));
    assert!(!is_standard_native_transition("AE.AE_Impact_Lens_Blur", "Lens Blur"));

    // Custom rule overriding a standard native transition ("Cross Dissolve")
    let mut project = Project {
        source_format: NleFormat::PremierePro,
        ..Default::default()
    };
    project.sequences.push(Sequence {
        id: "s1".into(),
        name: "Edit".into(),
        kind: SequenceKind::Timeline,
        width: 1920,
        height: 1080,
        frame_rate: Rational::FPS_25,
        duration_frames: 200,
        start_tc_frame: 0,
        mark_in: None,
        mark_out: None,
        video_tracks: vec![Track {
            index: 1,
            kind: TrackKind::Video,
            name: "V1".into(),
            transitions: vec![
                Transition {
                    name: "Cross Dissolve".into(),
                    effect_id: "AE.ADBE Cross Dissolve".into(),
                    start_frame: 40,
                    end_frame: 60,
                    alignment: "center".into(),
                    ..Default::default()
                },
                Transition {
                    name: "Push".into(),
                    effect_id: "AE.AE_Impact_Push".into(),
                    start_frame: 90,
                    end_frame: 110,
                    alignment: "center".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        }],
        audio_tracks: vec![],
        subtitle_tracks: vec![],
        audio_buses: vec![],
        markers: vec![],
        metadata: BTreeMap::new(),
    });

    let mut plan = analyze_project_effects(&project, &[], NleFormat::DaVinciResolve);
    assert!(plan.effects.is_empty());

    let rules = vec![CustomMappingRule {
        id: "r-cd".into(),
        source_nle: NleFormat::PremierePro,
        target_nle: NleFormat::DaVinciResolve,
        is_transition: true,
        source_pattern: "Cross Dissolve".into(),
        action: MappingAction::MapToEquivalent {
            target_effect_id: "Dip To Color Dissolve".into(),
            target_display_name: "Video Transitions → Dip To Color Dissolve".into(),
            add_review_marker: true,
        },
        note: "Use Dip instead of Cross Dissolve".into(),
    }];
    let matched = apply_custom_mapping_rules(&mut plan, &rules);
    assert!(matched.contains("cross dissolve"));
    assert_eq!(plan.needs_user_review_count, 1);

    // Also override "Push" directly via explicit UserEffectDecisions
    let mut decisions = UserEffectDecisions::default();
    decisions
        .actions
        .insert("ae.ae_impact_push".into(), MappingAction::Skip);

    apply_effect_decisions(&mut project, &plan, &decisions, true);
    let trs = &project.sequences[0].video_tracks[0].transitions;
    assert_eq!(trs.len(), 1, "Push should have been skipped by explicit decision");
    assert_eq!(trs[0].effect_id, "Dip To Color Dissolve");
    assert_eq!(trs[0].name, "Dip To Color Dissolve");
    assert!(!trs[0].name.contains('→'));
}

#[test]
fn transition_mapping_translates_synthetic_ids_and_strips_breadcrumbs() {
    let mut project = Project {
        source_format: NleFormat::PremierePro,
        ..Default::default()
    };
    project.sequences.push(Sequence {
        id: "s1".into(),
        name: "Edit".into(),
        kind: SequenceKind::Timeline,
        width: 1920,
        height: 1080,
        frame_rate: Rational::FPS_25,
        duration_frames: 300,
        start_tc_frame: 0,
        mark_in: None,
        mark_out: None,
        video_tracks: vec![Track {
            index: 1,
            kind: TrackKind::Video,
            name: "V1".into(),
            transitions: vec![
                Transition {
                    name: "Zoom Blur".into(),
                    effect_id: "AE.AE_Impact_Zoom_Blur".into(),
                    start_frame: 40,
                    end_frame: 60,
                    alignment: "center".into(),
                    ..Default::default()
                },
                Transition {
                    name: "Lens Blur".into(),
                    effect_id: "AE.AE_Impact_Lens_Blur".into(),
                    start_frame: 100,
                    end_frame: 120,
                    alignment: "center".into(),
                    ..Default::default()
                },
                Transition {
                    name: "Morph Cut".into(),
                    effect_id: "AE.ADBE Morph Cut".into(),
                    start_frame: 160,
                    end_frame: 180,
                    alignment: "center".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        }],
        audio_tracks: vec![],
        subtitle_tracks: vec![],
        audio_buses: vec![],
        markers: vec![],
        metadata: BTreeMap::new(),
    });

    let plan = analyze_project_effects(&project, &[], NleFormat::DaVinciResolve);
    apply_effect_decisions(&mut project, &plan, &UserEffectDecisions::default(), true);
    let trs = &project.sequences[0].video_tracks[0].transitions;
    assert_eq!(trs[0].name, "Zoom Blur");
    assert_eq!(trs[0].effect_id, "Templates/Edit/Transitions/Zoom Blur");
    assert_eq!(trs[1].name, "Blur Dissolve");
    assert_eq!(trs[1].effect_id, "Blur Dissolve");
    assert_eq!(trs[2].name, "Smooth Cut");
    assert_eq!(trs[2].effect_id, "Smooth Cut");
    for tr in trs {
        assert!(!tr.name.contains('→'), "breadcrumb leaked into tr.name: {}", tr.name);
    }
}

#[test]
fn custom_rule_boundary_matching_premiere_2026_allowlist_and_fidelity_sync() {
    // Premiere 2026 built-ins are NOT third-party plugins
    for builtin_id in [
        "AE.ADBE_Noise_FX",
        "AE.Impact_Vignette_FX",
        "AE.AE_Impact_Zoom_Blur",
        "AE.AE_Impact_Lens_Blur",
        "AE.Impact_Blur_FX",
        "AE.Impact_Mosaic_FX",
    ] {
        assert!(
            !is_likely_third_party_effect(builtin_id),
            "{builtin_id} should be recognized as a Premiere 2026 built-in"
        );
    }

    // Tight boundary matching: "noise" must NOT match Noise Reduction / VR De-Noise / DeNoise
    let noise_rule = CustomMappingRule {
        id: "r-noise".into(),
        source_nle: NleFormat::PremierePro,
        target_nle: NleFormat::DaVinciResolve,
        is_transition: false,
        source_pattern: "noise".into(),
        action: MappingAction::Skip,
        note: String::new(),
    };
    assert!(noise_rule.matches_group("ae.adbe_noise_fx", "AE.ADBE_Noise_FX", "Noise"));
    assert!(!noise_rule.matches_group(
        "fcp.noise reduction:henoisereduction",
        "fcp.Noise Reduction:HENoiseReduction",
        "Noise Reduction"
    ));
    assert!(!noise_rule.matches_group(
        "ae.adbe vr de-noise",
        "AE.ADBE VR De-Noise",
        "VR De-Noise"
    ));
    assert!(!noise_rule.matches_group("ae.adbe denoise", "AE.ADBE DeNoise", "DeNoise"));

    // Real patterns still match cleanly
    let whip_rule = CustomMappingRule {
        id: "r-whip".into(),
        source_nle: NleFormat::PremierePro,
        target_nle: NleFormat::DaVinciResolve,
        is_transition: true,
        source_pattern: "whip".into(),
        action: MappingAction::Skip,
        note: String::new(),
    };
    assert!(whip_rule.matches_group("ae.impact_whip", "AE.Impact_Whip", "Film Impact Whip"));
    assert!(!whip_rule.matches_group("whip push", "Whip Push", "Whip Push"));

    let gblur_rule = CustomMappingRule {
        id: "r-gb".into(),
        source_nle: NleFormat::PremierePro,
        target_nle: NleFormat::DaVinciResolve,
        is_transition: false,
        source_pattern: "gaussian blur".into(),
        action: MappingAction::Skip,
        note: String::new(),
    };
    assert!(gblur_rule.matches_group(
        "ae.adbe gaussian blur 2",
        "AE.ADBE Gaussian Blur 2",
        "Gaussian Blur"
    ));

    // Fidelity & counter sync across all MappingAction variants in apply_custom_mapping_rules
    let mut plan = EffectMappingPlan {
        source_format: NleFormat::PremierePro,
        target_format: NleFormat::DaVinciResolve,
        selected_sequence_ids: vec![],
        effects: vec![
            DetectedEffectGroup {
                key: "ae.vendor.fx_native".into(),
                match_name: "AE.Vendor.FxNative".into(),
                display_name: "FxNative".into(),
                category: EffectCategory::Other,
                media_kind: TrackKind::Video,
                clip_count: 1,
                sample_clips: vec![],
                has_keyframes: false,
                fidelity: MappingFidelity::Unmapped,
                notes: String::new(),
                available_targets: vec![],
                default_action: MappingAction::PlaceMarkerOnly,
            },
            DetectedEffectGroup {
                key: "ae.vendor.fx_skip".into(),
                match_name: "AE.Vendor.FxSkip".into(),
                display_name: "FxSkip".into(),
                category: EffectCategory::Other,
                media_kind: TrackKind::Video,
                clip_count: 1,
                sample_clips: vec![],
                has_keyframes: false,
                fidelity: MappingFidelity::Unmapped,
                notes: String::new(),
                available_targets: vec![],
                default_action: MappingAction::PlaceMarkerOnly,
            },
            DetectedEffectGroup {
                key: "ae.vendor.fx_marker_empty".into(),
                match_name: "AE.Vendor.FxMarkerEmpty".into(),
                display_name: "FxMarkerEmpty".into(),
                category: EffectCategory::Other,
                media_kind: TrackKind::Video,
                clip_count: 1,
                sample_clips: vec![],
                has_keyframes: false,
                fidelity: MappingFidelity::AskUserSuggested,
                notes: String::new(),
                available_targets: vec![],
                default_action: MappingAction::Skip,
            },
            DetectedEffectGroup {
                key: "ae.vendor.fx_marker_targets".into(),
                match_name: "AE.Vendor.FxMarkerTargets".into(),
                display_name: "FxMarkerTargets".into(),
                category: EffectCategory::Other,
                media_kind: TrackKind::Video,
                clip_count: 1,
                sample_clips: vec![],
                has_keyframes: false,
                fidelity: MappingFidelity::NativeAutomatic,
                notes: String::new(),
                available_targets: vec![TargetEffectOption {
                    id: "resolve.ofx.gaussian_blur".into(),
                    display_name: "Gaussian Blur".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Blur,
                    studio_only: false,
                    notes: String::new(),
                }],
                default_action: MappingAction::NativeConvert,
            },
        ],
        native_auto_count: 1,
        needs_user_review_count: 1,
        unmapped_count: 2,
    };

    let rules = vec![
        CustomMappingRule {
            id: "r1".into(),
            source_nle: NleFormat::PremierePro,
            target_nle: NleFormat::DaVinciResolve,
            is_transition: false,
            source_pattern: "AE.Vendor.FxNative".into(),
            action: MappingAction::NativeConvert,
            note: String::new(),
        },
        CustomMappingRule {
            id: "r2".into(),
            source_nle: NleFormat::PremierePro,
            target_nle: NleFormat::DaVinciResolve,
            is_transition: false,
            source_pattern: "AE.Vendor.FxSkip".into(),
            action: MappingAction::Skip,
            note: String::new(),
        },
        CustomMappingRule {
            id: "r3".into(),
            source_nle: NleFormat::PremierePro,
            target_nle: NleFormat::DaVinciResolve,
            is_transition: false,
            source_pattern: "AE.Vendor.FxMarkerEmpty".into(),
            action: MappingAction::PlaceMarkerOnly,
            note: String::new(),
        },
        CustomMappingRule {
            id: "r4".into(),
            source_nle: NleFormat::PremierePro,
            target_nle: NleFormat::DaVinciResolve,
            is_transition: false,
            source_pattern: "AE.Vendor.FxMarkerTargets".into(),
            action: MappingAction::PlaceMarkerOnly,
            note: String::new(),
        },
    ];

    apply_custom_mapping_rules(&mut plan, &rules);
    assert_eq!(plan.effects[0].fidelity, MappingFidelity::NativeAutomatic);
    assert_eq!(plan.effects[1].fidelity, MappingFidelity::AskUserSuggested);
    assert_eq!(plan.effects[2].fidelity, MappingFidelity::Unmapped);
    assert_eq!(plan.effects[3].fidelity, MappingFidelity::AskUserSuggested);
    assert_eq!(plan.native_auto_count, 1);
    assert_eq!(plan.needs_user_review_count, 2);
    assert_eq!(plan.unmapped_count, 1);
}

#[test]
fn clip_effects_and_transitions_with_same_key_stay_isolated() {
    let mut proj = Project {
        name: "CollisionTest".into(),
        source_format: NleFormat::CapCut,
        sequences: vec![Sequence {
            id: "s1".into(),
            name: "Main".into(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 100,
            start_tc_frame: 0,
            mark_in: None,
            mark_out: None,
            video_tracks: vec![Track {
                index: 1,
                name: "V1".into(),
                kind: TrackKind::Video,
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
                clips: vec![Clip {
                    id: "c1".into(),
                    name: "Shot1".into(),
                    start_frame: 0,
                    end_frame: 100,
                    effects: vec![EffectInstance {
                        id: "fx1".into(),
                        display_name: "Zoom Blur".into(),
                        match_name: "Zoom Blur".into(),
                        category: EffectCategory::Blur,
                        media_kind: TrackKind::Video,
                        enabled: true,
                        is_intrinsic: false,
                        is_animated: false,
                        parameters: Vec::new(),
                        masks: Vec::new(),
                    }],
                    ..Default::default()
                }],
                transitions: vec![Transition {
                    name: "Zoom Blur".into(),
                    effect_id: "Zoom Blur".into(),
                    start_frame: 40,
                    end_frame: 60,
                    alignment: "center".into(),
                    parameters: BTreeMap::new(),
                }],
                markers: Vec::new(),
            }],
            audio_tracks: Vec::new(),
            subtitle_tracks: Vec::new(),
            audio_buses: Vec::new(),
            markers: Vec::new(),
            metadata: Default::default(),
        }],
        ..Default::default()
    };

    let plan = analyze_project_effects(&proj, &[], NleFormat::DaVinciResolve);
    let fx_group = plan
        .effects
        .iter()
        .find(|g| g.category != EffectCategory::Transition && g.match_name == "Zoom Blur")
        .expect("clip effect group must exist");
    let tr_group = plan
        .effects
        .iter()
        .find(|g| g.category == EffectCategory::Transition && g.match_name == "Zoom Blur")
        .expect("transition group must exist separately from clip effect");
    assert_ne!(fx_group.key, tr_group.key);

    let mut decisions = UserEffectDecisions::default();
    decisions
        .actions
        .insert(fx_group.key.clone(), MappingAction::Skip);
    decisions
        .actions
        .insert(tr_group.key.clone(), MappingAction::NativeConvert);

    apply_effect_decisions(&mut proj, &plan, &decisions, false);
    assert!(proj.sequences[0].video_tracks[0].clips[0].effects.is_empty());
    assert_eq!(proj.sequences[0].video_tracks[0].transitions.len(), 1);
}

#[test]
fn synthesized_standard_transition_rule_disambiguates_clip_effect_key_and_extreme_bounds() {
    let mut proj = Project {
        source_format: NleFormat::PremierePro,
        sequences: vec![Sequence {
            id: "s1".into(),
            name: "Seq".into(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 100,
            start_tc_frame: 0,
            mark_in: None,
            mark_out: None,
            video_tracks: vec![Track {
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
                clips: vec![Clip {
                    name: "ClipA".into(),
                    start_frame: 0,
                    end_frame: 100,
                    effects: vec![EffectInstance {
                        id: "fx1".into(),
                        display_name: "Push".into(),
                        match_name: "Push".into(),
                        category: EffectCategory::Distort,
                        media_kind: TrackKind::Video,
                        enabled: true,
                        is_intrinsic: false,
                        is_animated: false,
                        parameters: Vec::new(),
                        masks: Vec::new(),
                    }],
                    ..Default::default()
                }],
                transitions: vec![Transition {
                    name: "Push".into(),
                    effect_id: "Push".into(),
                    start_frame: i64::MIN,
                    end_frame: 10,
                    alignment: "center".into(),
                    parameters: BTreeMap::new(),
                }],
                markers: Vec::new(),
            }],
            audio_tracks: Vec::new(),
            subtitle_tracks: Vec::new(),
            audio_buses: Vec::new(),
            markers: Vec::new(),
            metadata: Default::default(),
        }],
        ..Default::default()
    };

    let mut plan = analyze_project_effects(&proj, &[], NleFormat::DaVinciResolve);
    let rules = vec![CustomMappingRule {
        id: "r1".into(),
        source_nle: NleFormat::PremierePro,
        target_nle: NleFormat::DaVinciResolve,
        is_transition: true,
        source_pattern: "Push".into(),
        action: MappingAction::PlaceMarkerOnly,
        note: String::new(),
    }];
    apply_custom_mapping_rules(&mut plan, &rules);

    let fx_group = plan
        .effects
        .iter()
        .find(|g| g.category != EffectCategory::Transition && g.match_name == "Push")
        .expect("clip effect group must exist");
    let tr_group = plan
        .effects
        .iter()
        .find(|g| g.category == EffectCategory::Transition && g.match_name == "Push")
        .expect("synthesized transition group must exist");
    assert_ne!(fx_group.key, tr_group.key);
    assert_eq!(tr_group.key, "transition:push");

    let mut decisions = UserEffectDecisions::default();
    decisions
        .actions
        .insert(fx_group.key.clone(), MappingAction::Skip);
    decisions
        .actions
        .insert(tr_group.key.clone(), tr_group.default_action.clone());
    // Must not panic on i64::MIN..10 transition duration subtraction
    apply_effect_decisions(&mut proj, &plan, &decisions, true);
    assert!(proj.sequences[0].video_tracks[0].clips[0].effects.is_empty());
    assert_eq!(proj.sequences[0].markers.len(), 1);
    assert_eq!(proj.sequences[0].markers[0].duration_frames, i64::MAX);
}

#[test]
fn premiere_and_filmcraft_sharpen_map_to_openshot_sharpen() {
    for (source_nle, match_name) in [
        (NleFormat::PremierePro, "AE.ADBE Sharpen"),
        (NleFormat::PremierePro, "AE.ADBE Unsharp Mask"),
        (NleFormat::FilmCraft, "fc.sharpen"),
    ] {
        let proj = Project {
            name: "SharpenTest".into(),
            source_format: source_nle,
            sequences: vec![Sequence {
                id: "s1".into(),
                name: "Main".into(),
                kind: SequenceKind::Timeline,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                duration_frames: 50,
                start_tc_frame: 0,
                mark_in: None,
                mark_out: None,
                video_tracks: vec![Track {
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
                    clips: vec![Clip {
                        id: "c1".into(),
                        name: "Clip".into(),
                        start_frame: 0,
                        end_frame: 50,
                        source_in_frame: 0,
                        source_out_frame: 50,
                        source_fps: Rational::FPS_25,
                        enabled: true,
                        effects: vec![EffectInstance {
                            id: "fx1".into(),
                            display_name: "Sharpen".into(),
                            match_name: match_name.into(),
                            category: EffectCategory::Stylize,
                            media_kind: TrackKind::Video,
                            enabled: true,
                            is_intrinsic: false,
                            is_animated: false,
                            parameters: Vec::new(),
                            masks: Vec::new(),
                        }],
                        ..Default::default()
                    }],
                    transitions: Vec::new(),
                    markers: Vec::new(),
                }],
                audio_tracks: Vec::new(),
                subtitle_tracks: Vec::new(),
                audio_buses: Vec::new(),
                markers: Vec::new(),
                metadata: Default::default(),
            }],
            ..Default::default()
        };
        let plan = analyze_project_effects(&proj, &[], NleFormat::OpenShot);
        assert_eq!(plan.effects.len(), 1, "source={source_nle:?} match={match_name}");
        assert!(
            plan.effects[0]
                .available_targets
                .iter()
                .any(|t| t.id == "openshot.Sharpen"),
            "expected openshot.Sharpen target for {source_nle:?} / {match_name}"
        );
    }
}

#[test]
fn apply_effect_decisions_rewrites_ultra_key_and_filmcraft_native_match_names() {
    let make_proj = |source_nle: NleFormat, match_name: &str, display_name: &str| Project {
        name: "NativeTargets".into(),
        source_format: source_nle,
        sequences: vec![Sequence {
            id: "s1".into(),
            name: "Seq".into(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 50,
            start_tc_frame: 0,
            mark_in: None,
            mark_out: None,
            video_tracks: vec![Track {
                index: 1,
                name: "V1".into(),
                kind: TrackKind::Video,
                clips: vec![Clip {
                    id: "c1".into(),
                    name: "Clip".into(),
                    start_frame: 0,
                    end_frame: 50,
                    source_in_frame: 0,
                    source_out_frame: 50,
                    source_fps: Rational::FPS_25,
                    enabled: true,
                    effects: vec![EffectInstance {
                        id: "fx1".into(),
                        display_name: display_name.into(),
                        match_name: match_name.into(),
                        category: EffectCategory::Keying,
                        media_kind: TrackKind::Video,
                        enabled: true,
                        is_intrinsic: false,
                        is_animated: false,
                        parameters: Vec::new(),
                        masks: Vec::new(),
                    }],
                    ..Default::default()
                }],
                ..Default::default()
            }],
            audio_tracks: Vec::new(),
            subtitle_tracks: Vec::new(),
            audio_buses: Vec::new(),
            markers: Vec::new(),
            metadata: Default::default(),
        }],
        ..Default::default()
    };

    // Resolve 3D Keyer -> Premiere Ultra Key must rewrite match_name to AE.ADBE Ultra Key
    let mut to_pr = make_proj(
        NleFormat::DaVinciResolve,
        "com.blackmagicdesign.resolvefx.3dkeyer",
        "3D Keyer",
    );
    let plan_pr = analyze_project_effects(&to_pr, &[], NleFormat::PremierePro);
    apply_effect_decisions(&mut to_pr, &plan_pr, &UserEffectDecisions::default(), true);
    assert_eq!(
        to_pr.sequences[0].video_tracks[0].clips[0].effects[0].match_name,
        "AE.ADBE Ultra Key"
    );

    // Resolve 3D Keyer -> FilmCraft Ultra Key must rewrite match_name to fc.ultra_key
    let mut to_fc = make_proj(
        NleFormat::DaVinciResolve,
        "com.blackmagicdesign.resolvefx.3dkeyer",
        "3D Keyer",
    );
    let plan_fc = analyze_project_effects(&to_fc, &[], NleFormat::FilmCraft);
    let decisions_fc = UserEffectDecisions {
        actions: std::collections::BTreeMap::from([(
            plan_fc.effects[0].key.clone(),
            MappingAction::MapToEquivalent {
                target_effect_id: "fc.ultra_key".into(),
                target_display_name: "FilmCraft Ultra Key".into(),
                add_review_marker: false,
            },
        )]),
    };
    apply_effect_decisions(&mut to_fc, &plan_fc, &decisions_fc, false);
    assert_eq!(
        to_fc.sequences[0].video_tracks[0].clips[0].effects[0].match_name,
        "fc.ultra_key"
    );
}

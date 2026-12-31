use super::guard::{count_customized_decisions, unsaved_work_message};
use super::helpers::{
    compact_color_space_label, ensure_file_extension, find_matching_effect_action_index,
    format_capcut_duration_us, format_capcut_modified_us, format_timeline_spec,
    resolve_reanalyzed_effect_decisions,
};
use super::state::{SequenceSortOrder, non_empty_sequence_ids, visible_sequence_indices};
use super::widgets::effect_action_items;
use crate::settings::DefaultEffectPolicy;
use nle_core::{
    EffectCategory, NleFormat, Rational, Sequence, SequenceKind, SequenceSummary, TrackKind,
};
use nle_effects::{
    DetectedEffectGroup, EffectMappingPlan, MappingAction, MappingFidelity, TargetEffectOption,
};
use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;

#[test]
fn capcut_duration_and_date_formatters() {
    assert_eq!(format_capcut_duration_us(0), "");
    assert_eq!(format_capcut_duration_us(423_433_333), "07:03");
    assert_eq!(format_capcut_duration_us(3_661_000_000), "01:01:01");
    assert_eq!(format_capcut_modified_us(0), "");
    assert_eq!(
        format_capcut_modified_us(1_700_000_000_000_000),
        "2023-11-14"
    );
}

#[test]
fn ensure_file_extension_appends_to_dotted_filenames() {
    assert_eq!(
        ensure_file_extension(PathBuf::from("/tmp/Episode_v1.2"), &["drp", "drt"], "drp"),
        PathBuf::from("/tmp/Episode_v1.2.drp")
    );
    assert_eq!(
        ensure_file_extension(
            PathBuf::from("/tmp/Episode_v1.2.DRP"),
            &["drp", "drt"],
            "drp"
        ),
        PathBuf::from("/tmp/Episode_v1.2.DRP")
    );
    assert_eq!(
        ensure_file_extension(PathBuf::from("/tmp/Preset_v2.1"), &["json"], "json"),
        PathBuf::from("/tmp/Preset_v2.1.json")
    );
}

#[test]
fn timeline_spec_formats_resolution_fps_scan_and_color_space() {
    let base_seq = SequenceSummary {
        id: "s1".into(),
        name: "Main Cut".into(),
        kind: SequenceKind::Timeline,
        width: 1920,
        height: 1080,
        fps_label: "50".into(),
        interlaced: false,
        duration_tc: "00:01:00:00".into(),
        duration_frames: 3000,
        video_track_count: 2,
        audio_track_count: 2,
        video_clip_count: 10,
        audio_clip_count: 10,
        marker_count: 0,
        effect_count: 0,
        transition_count: 0,
        retimed_clip_count: 0,
        speed_ramp_clip_count: 0,
        nested_clip_count: 0,
        audio_bus_count: 0,
        subtitle_track_count: 0,
        subtitle_cue_count: 0,
        title_clip_count: 0,
        adjustment_layer_count: 0,
        color_space: Some("BT.709,8-bit,Display-Referred".into()),
    };
    assert_eq!(format_timeline_spec(&base_seq), "1920x1080@50p – Rec.709");

    let interlaced_seq = SequenceSummary {
        fps_label: "25".into(),
        interlaced: true,
        color_space: Some("1-1-1 (Rec. 709)".into()),
        ..base_seq.clone()
    };
    assert_eq!(
        format_timeline_spec(&interlaced_seq),
        "1920x1080@25i – Rec.709"
    );

    let hdr_seq = SequenceSummary {
        width: 3840,
        height: 2160,
        fps_label: "23.976".into(),
        interlaced: false,
        color_space: Some("BT.2100 HLG,10-bit,Display-Referred".into()),
        ..base_seq.clone()
    };
    assert_eq!(
        format_timeline_spec(&hdr_seq),
        "3840x2160@23.976p – Rec.2100 HLG"
    );

    let no_cs_seq = SequenceSummary {
        color_space: None,
        ..base_seq
    };
    assert_eq!(format_timeline_spec(&no_cs_seq), "1920x1080@50p");

    assert_eq!(
        compact_color_space_label("9-16-9 (Rec. 2020 PQ)"),
        "Rec.2020 PQ"
    );
    assert_eq!(compact_color_space_label("ACEScct"), "ACEScct");
}

fn sample_effect_group(
    key: &str,
    default_action: MappingAction,
    targets: Vec<TargetEffectOption>,
) -> DetectedEffectGroup {
    DetectedEffectGroup {
        key: key.to_string(),
        match_name: key.to_string(),
        display_name: key.to_string(),
        category: EffectCategory::Transition,
        media_kind: TrackKind::Video,
        clip_count: 1,
        sample_clips: Vec::new(),
        has_keyframes: false,
        fidelity: MappingFidelity::AskUserSuggested,
        notes: String::new(),
        available_targets: targets,
        default_action,
    }
}

#[test]
fn effect_action_items_inherits_add_review_marker_false_from_default_action() {
    let custom_action = MappingAction::MapToEquivalent {
        target_effect_id: "Push Right (Motion Blur)".into(),
        target_display_name: "Push Right (Motion Blur)".into(),
        add_review_marker: false,
    };
    let fx = sample_effect_group(
        "AE.Impact_Whip",
        custom_action.clone(),
        vec![TargetEffectOption {
            id: "Push Right (Motion Blur)".into(),
            display_name: "Push Right (Motion Blur)".into(),
            target_nle: NleFormat::DaVinciResolve,
            category: EffectCategory::Transition,
            studio_only: false,
            notes: String::new(),
        }],
    );
    let items = effect_action_items(&fx);
    assert_eq!(items[0].action, custom_action);
    assert_eq!(
        find_matching_effect_action_index(&items, &custom_action),
        Some(0)
    );

    // Even if queried with add_review_marker: true, matching by (id, display_name) finds index 0.
    let marker_true = MappingAction::MapToEquivalent {
        target_effect_id: "Push Right (Motion Blur)".into(),
        target_display_name: "Push Right (Motion Blur)".into(),
        add_review_marker: true,
    };
    assert_eq!(
        find_matching_effect_action_index(&items, &marker_true),
        Some(0)
    );
}

#[test]
fn reanalyzed_decisions_adopt_added_and_removed_custom_rules_but_keep_manual_overrides() {
    let builtin_action = MappingAction::MapToEquivalent {
        target_effect_id: "resolve.ofx.gaussian_blur".into(),
        target_display_name: "Resolve FX Blur → Gaussian Blur".into(),
        add_review_marker: true,
    };
    let custom_action = MappingAction::MapToEquivalent {
        target_effect_id: "resolve.ofx.lens_blur".into(),
        target_display_name: "Resolve FX Blur → Lens Blur".into(),
        add_review_marker: false,
    };
    let targets = vec![
        TargetEffectOption {
            id: "resolve.ofx.lens_blur".into(),
            display_name: "Resolve FX Blur → Lens Blur".into(),
            target_nle: NleFormat::DaVinciResolve,
            category: EffectCategory::Blur,
            studio_only: false,
            notes: String::new(),
        },
        TargetEffectOption {
            id: "resolve.ofx.gaussian_blur".into(),
            display_name: "Resolve FX Blur → Gaussian Blur".into(),
            target_nle: NleFormat::DaVinciResolve,
            category: EffectCategory::Blur,
            studio_only: false,
            notes: String::new(),
        },
    ];

    // 1. Custom rule overrides an untouched built-in equivalent default
    let plan_with_custom = EffectMappingPlan {
        source_format: NleFormat::PremierePro,
        target_format: NleFormat::DaVinciResolve,
        selected_sequence_ids: vec!["s1".into()],
        effects: vec![sample_effect_group(
            "blur",
            custom_action.clone(),
            targets.clone(),
        )],
        native_auto_count: 0,
        needs_user_review_count: 1,
        unmapped_count: 0,
    };
    let mut prev_decisions = BTreeMap::from([("blur".to_string(), builtin_action.clone())]);
    let mut prev_defaults = BTreeMap::from([("blur".to_string(), builtin_action.clone())]);
    let mut custom_matched = HashSet::from(["blur".to_string()]);
    let (next_actions, next_defaults) = resolve_reanalyzed_effect_decisions(
        &plan_with_custom,
        &custom_matched,
        DefaultEffectPolicy::Recommended,
        &prev_decisions,
        &prev_defaults,
        &HashSet::new(),
        true,
    );
    assert_eq!(next_actions.get("blur"), Some(&custom_action));
    assert_eq!(next_defaults.get("blur"), Some(&custom_action));

    // 2. Custom rule overrides an untouched SkipAll policy default
    let skip_prev = BTreeMap::from([("blur".to_string(), MappingAction::Skip)]);
    let (next_skip_actions, _) = resolve_reanalyzed_effect_decisions(
        &plan_with_custom,
        &custom_matched,
        DefaultEffectPolicy::SkipAll,
        &skip_prev,
        &skip_prev,
        &HashSet::new(),
        true,
    );
    assert_eq!(next_skip_actions.get("blur"), Some(&custom_action));

    // 3. Deleting the custom rule resets an untouched custom decision back to built-in default
    let plan_without_custom = EffectMappingPlan {
        source_format: NleFormat::PremierePro,
        target_format: NleFormat::DaVinciResolve,
        selected_sequence_ids: vec!["s1".into()],
        effects: vec![sample_effect_group("blur", builtin_action.clone(), targets)],
        native_auto_count: 0,
        needs_user_review_count: 1,
        unmapped_count: 0,
    };
    prev_decisions = next_actions;
    prev_defaults = next_defaults;
    let (after_delete, _) = resolve_reanalyzed_effect_decisions(
        &plan_without_custom,
        &HashSet::new(),
        DefaultEffectPolicy::Recommended,
        &prev_decisions,
        &prev_defaults,
        &custom_matched,
        true,
    );
    assert_eq!(after_delete.get("blur"), Some(&builtin_action));

    // 4. Manual user override (Skip while default was custom_action) is preserved
    let manual_decisions = BTreeMap::from([("blur".to_string(), MappingAction::Skip)]);
    let (after_manual, _) = resolve_reanalyzed_effect_decisions(
        &plan_with_custom,
        &custom_matched,
        DefaultEffectPolicy::Recommended,
        &manual_decisions,
        &prev_defaults,
        &custom_matched,
        true,
    );
    assert_eq!(after_manual.get("blur"), Some(&MappingAction::Skip));
    custom_matched.clear();
    let (after_manual_delete, _) = resolve_reanalyzed_effect_decisions(
        &plan_without_custom,
        &custom_matched,
        DefaultEffectPolicy::Recommended,
        &manual_decisions,
        &prev_defaults,
        &HashSet::from(["blur".to_string()]),
        true,
    );
    assert_eq!(after_manual_delete.get("blur"), Some(&MappingAction::Skip));

    // 4b. Temporarily deselecting all sequences (empty plan, same target) preserves manual decisions
    let empty_plan = EffectMappingPlan {
        source_format: NleFormat::PremierePro,
        target_format: NleFormat::DaVinciResolve,
        selected_sequence_ids: Vec::new(),
        effects: Vec::new(),
        native_auto_count: 0,
        needs_user_review_count: 0,
        unmapped_count: 0,
    };
    let (after_deselect_all, after_deselect_defaults) = resolve_reanalyzed_effect_decisions(
        &empty_plan,
        &HashSet::new(),
        DefaultEffectPolicy::Recommended,
        &manual_decisions,
        &prev_defaults,
        &HashSet::new(),
        true,
    );
    assert_eq!(after_deselect_all.get("blur"), Some(&MappingAction::Skip));
    let (after_reselect, _) = resolve_reanalyzed_effect_decisions(
        &plan_without_custom,
        &HashSet::new(),
        DefaultEffectPolicy::Recommended,
        &after_deselect_all,
        &after_deselect_defaults,
        &HashSet::new(),
        true,
    );
    assert_eq!(after_reselect.get("blur"), Some(&MappingAction::Skip));

    // 5. Switching target format from EDL (PlaceMarkerOnly default) back to Resolve
    //    must adopt NativeConvert for untouched Motion/Lumetri effects instead of sticking on PlaceMarkerOnly,
    //    and drop stale off-plan keys from the previous target format.
    let mut motion_native =
        sample_effect_group("ae.adbe motion", MappingAction::NativeConvert, Vec::new());
    motion_native.fidelity = MappingFidelity::NativeAutomatic;
    let resolve_plan = EffectMappingPlan {
        source_format: NleFormat::PremierePro,
        target_format: NleFormat::DaVinciResolve,
        selected_sequence_ids: vec!["s1".into()],
        effects: vec![motion_native],
        native_auto_count: 1,
        needs_user_review_count: 0,
        unmapped_count: 0,
    };
    let edl_defaults = BTreeMap::from([
        ("ae.adbe motion".to_string(), MappingAction::PlaceMarkerOnly),
        ("stale.edl.fx".to_string(), MappingAction::Skip),
    ]);
    let (back_to_resolve, _) = resolve_reanalyzed_effect_decisions(
        &resolve_plan,
        &HashSet::new(),
        DefaultEffectPolicy::Recommended,
        &edl_defaults,
        &edl_defaults,
        &HashSet::new(),
        false,
    );
    assert_eq!(
        back_to_resolve.get("ae.adbe motion"),
        Some(&MappingAction::NativeConvert)
    );
    assert!(!back_to_resolve.contains_key("stale.edl.fx"));
}

fn sample_sequence_summary(
    id: &str,
    name: &str,
    fps_label: &str,
    duration_frames: i64,
) -> SequenceSummary {
    SequenceSummary {
        id: id.into(),
        name: name.into(),
        kind: SequenceKind::Timeline,
        width: 1920,
        height: 1080,
        fps_label: fps_label.into(),
        interlaced: false,
        duration_tc: "00:00:00:00".into(),
        duration_frames,
        video_track_count: 1,
        audio_track_count: 1,
        video_clip_count: if duration_frames > 0 { 1 } else { 0 },
        audio_clip_count: 0,
        marker_count: 0,
        effect_count: 0,
        transition_count: 0,
        retimed_clip_count: 0,
        speed_ramp_clip_count: 0,
        nested_clip_count: 0,
        audio_bus_count: 0,
        subtitle_track_count: 0,
        subtitle_cue_count: 0,
        title_clip_count: 0,
        adjustment_layer_count: 0,
        color_space: None,
    }
}

#[test]
fn non_empty_sequence_ids_selects_only_positive_duration_sequences() {
    let seqs = vec![
        sample_sequence_summary("empty-a", "Empty Scratch", "25", 0),
        sample_sequence_summary("short", "Sting", "25", 12),
        sample_sequence_summary("empty-b", "Unused Template", "24", 0),
        sample_sequence_summary("main", "Main Edit", "24", 2400),
    ];
    assert_eq!(
        non_empty_sequence_ids(&seqs),
        HashSet::from(["short".to_string(), "main".to_string()])
    );

    let all_empty = vec![
        sample_sequence_summary("e1", "Empty 1", "25", 0),
        sample_sequence_summary("e2", "Empty 2", "25", 0),
    ];
    assert!(non_empty_sequence_ids(&all_empty).is_empty());
}

#[test]
fn sequence_sort_order_cycles_and_sorts_by_true_duration_across_frame_rates() {
    assert_eq!(
        SequenceSortOrder::ProjectOrder.next(),
        SequenceSortOrder::DurationDesc
    );
    assert_eq!(
        SequenceSortOrder::DurationDesc.next(),
        SequenceSortOrder::DurationAsc
    );
    assert_eq!(
        SequenceSortOrder::DurationAsc.next(),
        SequenceSortOrder::ProjectOrder
    );

    // 0: 0s @ 25fps
    // 1: 100s @ 24fps (2400 frames — fewer frames than #2, but LONGER in seconds!)
    // 2: 60s @ 50fps (3000 frames)
    // 3: 0s @ 25fps (ties with #0, must keep project order 0 before 3)
    // 4: 60s @ 25fps (1500 frames — ties with #2 at 60s, must keep project order 2 before 4)
    let summaries = vec![
        sample_sequence_summary("s0", "Empty First", "25", 0),
        sample_sequence_summary("s1", "Master Cut", "24", 2400),
        sample_sequence_summary("s2", "Reel 50p", "50", 3000),
        sample_sequence_summary("s3", "Empty Second", "25", 0),
        sample_sequence_summary("s4", "Reel 25p", "25", 1500),
    ];
    let sample_seq = |id: &str, name: &str, frame_rate: Rational| Sequence {
        id: id.into(),
        name: name.into(),
        kind: SequenceKind::Timeline,
        width: 1920,
        height: 1080,
        frame_rate,
        duration_frames: 0,
        start_tc_frame: 0,
        mark_in: None,
        mark_out: None,
        video_tracks: Vec::new(),
        audio_tracks: Vec::new(),
        subtitle_tracks: Vec::new(),
        audio_buses: Vec::new(),
        markers: Vec::new(),
        metadata: BTreeMap::new(),
    };
    let project_seqs = vec![
        sample_seq("s0", "Empty First", Rational::FPS_25),
        sample_seq("s1", "Master Cut", Rational::FPS_24),
        sample_seq("s2", "Reel 50p", Rational::FPS_50),
        sample_seq("s3", "Empty Second", Rational::FPS_25),
        sample_seq("s4", "Reel 25p", Rational::FPS_25),
    ];

    assert_eq!(
        visible_sequence_indices(
            &summaries,
            &project_seqs,
            "",
            SequenceSortOrder::ProjectOrder
        ),
        vec![0, 1, 2, 3, 4]
    );
    assert_eq!(
        visible_sequence_indices(
            &summaries,
            &project_seqs,
            "",
            SequenceSortOrder::DurationDesc
        ),
        vec![1, 2, 4, 0, 3]
    );
    assert_eq!(
        visible_sequence_indices(
            &summaries,
            &project_seqs,
            "",
            SequenceSortOrder::DurationAsc
        ),
        vec![0, 3, 2, 4, 1]
    );

    // Search filter combines cleanly with duration sorting and fps_label fallback
    assert_eq!(
        visible_sequence_indices(&summaries, &[], "reel", SequenceSortOrder::DurationDesc),
        vec![2, 4]
    );
    assert_eq!(
        visible_sequence_indices(&summaries, &[], "empty", SequenceSortOrder::DurationAsc),
        vec![0, 3]
    );
}

#[test]
fn unsaved_work_counts_only_customized_decisions_and_phrases_prompt() {
    let defaults = BTreeMap::from([
        ("a".to_string(), MappingAction::PlaceMarkerOnly),
        ("b".to_string(), MappingAction::Skip),
    ]);
    assert_eq!(count_customized_decisions(&defaults.clone(), &defaults), 0);
    let mut decisions = defaults.clone();
    decisions.insert("a".to_string(), MappingAction::Skip);
    decisions.insert("new".to_string(), MappingAction::Skip);
    assert_eq!(count_customized_decisions(&decisions, &defaults), 2);

    assert_eq!(unsaved_work_message(0, 0), None);
    assert_eq!(
        unsaved_work_message(1, 0).as_deref(),
        Some(
            "This discards 1 customized effect mapping not yet used for a conversion or saved as a preset."
        )
    );
    assert_eq!(
        unsaved_work_message(2, 3).as_deref(),
        Some(
            "This discards 2 customized effect mappings and 3 media relink rules not yet used for a conversion or saved as a preset."
        )
    );
}

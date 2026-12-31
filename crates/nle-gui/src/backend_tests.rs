use super::*;
use nle_effects::MappingAction;

#[test]
fn effective_target_avoids_same_format() {
    assert_eq!(
        effective_target_for(NleFormat::PremierePro, NleFormat::PremierePro),
        NleFormat::DaVinciResolve
    );
    assert_eq!(
        effective_target_for(NleFormat::DaVinciResolve, NleFormat::DaVinciResolve),
        NleFormat::PremierePro
    );
    assert_eq!(
        effective_target_for(NleFormat::PremierePro, NleFormat::OpenTimelineIo),
        NleFormat::OpenTimelineIo
    );
}

#[test]
fn demo_load_convert_and_preset_roundtrip() {
    let loaded = load_demo_project(NleFormat::DaVinciResolve).expect("load demo project");
    assert_eq!(loaded.inspection.sequences.len(), 1);
    assert!(!loaded.effect_plan.effects.is_empty());

    let dir = std::env::temp_dir().join("aagedal_nle_gui_backend_test");
    let _ = std::fs::create_dir_all(&dir);

    let drp_path = dir.join("gui_demo.drp");
    let opts = ConversionOptions {
        target_format: NleFormat::DaVinciResolve,
        project_name: Some(loaded.inspection.name.clone()),
        selected_sequence_ids: loaded
            .inspection
            .sequences
            .iter()
            .map(|s| s.id.clone())
            .collect(),
        ..Default::default()
    };
    let mut decisions = UserEffectDecisions::default();
    for fx in &loaded.effect_plan.effects {
        decisions
            .actions
            .insert(fx.key.clone(), fx.default_action.clone());
    }
    let report =
        run_conversion(&loaded.project, &drp_path, opts, &decisions).expect("convert to drp");
    assert_eq!(report.sequences_converted, 1);
    assert!(drp_path.exists());

    // Reload the written .drp through the same disk loader
    let reloaded =
        load_and_inspect_project(&drp_path, NleFormat::DaVinciResolve).expect("reload written drp");
    assert_eq!(reloaded.inspection.source_format, NleFormat::DaVinciResolve);
    assert_eq!(reloaded.effect_plan.target_format, NleFormat::PremierePro);

    // Save and reload an effect mapping preset
    let preset_path = dir.join("preset.json");
    let mut preset_decisions = UserEffectDecisions::default();
    preset_decisions
        .actions
        .insert("ae.adbe subspacestabilizer".into(), MappingAction::Skip);
    let preset = EffectMappingPreset {
        name: "Studio Preset".into(),
        source_format: NleFormat::PremierePro,
        target_format: NleFormat::DaVinciResolve,
        decisions: preset_decisions,
    };
    save_effect_preset(&preset_path, &preset).expect("save preset");
    let loaded_preset = load_effect_preset(&preset_path).expect("load preset");
    assert_eq!(loaded_preset.name, "Studio Preset");
    assert_eq!(
        loaded_preset
            .decisions
            .actions
            .get("ae.adbe subspacestabilizer"),
        Some(&MappingAction::Skip)
    );

    // Also verify raw UserEffectDecisions JSON loads cleanly and relink prefix matching works
    let raw_path = dir.join("raw_decisions.json");
    std::fs::write(
        &raw_path,
        serde_json::to_string_pretty(&loaded_preset.decisions).unwrap(),
    )
    .expect("write raw decisions");
    let loaded_raw = load_effect_preset(&raw_path).expect("load raw decisions");
    assert_eq!(
        loaded_raw
            .decisions
            .actions
            .get("ae.adbe subspacestabilizer"),
        Some(&MappingAction::Skip)
    );

    let (matched, total) = count_matching_relink_rules(
        &loaded.project,
        &[nle_core::PathRelinkRule::new("/Media", "/Volumes/RAID")],
    );
    assert!(total > 0);
    assert!(matched > 0);
    let (zero_matched, _) = count_matching_relink_rules(
        &loaded.project,
        &[nle_core::PathRelinkRule::new(
            "/NonExistentDrive",
            "/Volumes/RAID",
        )],
    );
    assert_eq!(zero_matched, 0);

    let multi_rules = vec![
        nle_core::PathRelinkRule::new("/NonExistentDrive", "/Volumes/A"),
        nle_core::PathRelinkRule::new("/Media", "/Volumes/B"),
    ];
    let (multi_matched, multi_total) = count_matching_relink_rules(&loaded.project, &multi_rules);
    assert_eq!(multi_total, total);
    assert_eq!(multi_matched, matched);

    let suggested_prefix = detect_common_media_prefix(&loaded.project);
    assert_eq!(suggested_prefix.as_deref(), Some("/Media"));

    // Export to OTIO and FCP7 XML, then reload both through load_and_inspect_project!
    let otio_path = dir.join("gui_demo.otio");
    let otio_opts = ConversionOptions {
        target_format: NleFormat::OpenTimelineIo,
        ..Default::default()
    };
    run_conversion(&loaded.project, &otio_path, otio_opts, &decisions).expect("convert to otio");
    let reloaded_otio = load_and_inspect_project(&otio_path, NleFormat::OpenTimelineIo)
        .expect("reload written otio");
    assert_eq!(
        reloaded_otio.inspection.source_format,
        NleFormat::OpenTimelineIo
    );
    assert_eq!(
        reloaded_otio.effect_plan.target_format,
        NleFormat::DaVinciResolve
    );
    assert_eq!(reloaded_otio.inspection.sequences.len(), 1);

    let fcp7_path = dir.join("gui_demo.xml");
    let fcp7_opts = ConversionOptions {
        target_format: NleFormat::Fcp7Xml,
        ..Default::default()
    };
    run_conversion(&loaded.project, &fcp7_path, fcp7_opts, &decisions)
        .expect("convert to fcp7 xml");
    let reloaded_fcp7 =
        load_and_inspect_project(&fcp7_path, NleFormat::Fcp7Xml).expect("reload written fcp7 xml");
    assert_eq!(reloaded_fcp7.inspection.source_format, NleFormat::Fcp7Xml);
    assert_eq!(
        reloaded_fcp7.effect_plan.target_format,
        NleFormat::DaVinciResolve
    );
    assert_eq!(reloaded_fcp7.inspection.sequences.len(), 1);

    let edl_path = dir.join("gui_demo.edl");
    let edl_opts = ConversionOptions {
        target_format: NleFormat::Edl,
        ..Default::default()
    };
    run_conversion(&loaded.project, &edl_path, edl_opts, &decisions).expect("convert to edl");
    let reloaded_edl =
        load_and_inspect_project(&edl_path, NleFormat::Edl).expect("reload written edl");
    assert_eq!(reloaded_edl.inspection.source_format, NleFormat::Edl);
    assert_eq!(reloaded_edl.inspection.sequences.len(), 1);

    let aaf_path = dir.join("gui_demo.aaf");
    let aaf_opts = ConversionOptions {
        target_format: NleFormat::Aaf,
        ..Default::default()
    };
    run_conversion(&loaded.project, &aaf_path, aaf_opts, &decisions).expect("convert to aaf");
    let reloaded_aaf =
        load_and_inspect_project(&aaf_path, NleFormat::Aaf).expect("reload written aaf");
    assert_eq!(reloaded_aaf.inspection.source_format, NleFormat::Aaf);
    assert_eq!(reloaded_aaf.inspection.sequences.len(), 1);

    let kdenlive_path = dir.join("gui_demo.kdenlive");
    let kdenlive_opts = ConversionOptions {
        target_format: NleFormat::Kdenlive,
        ..Default::default()
    };
    run_conversion(&loaded.project, &kdenlive_path, kdenlive_opts, &decisions)
        .expect("convert to kdenlive");
    let reloaded_kdenlive = load_and_inspect_project(&kdenlive_path, NleFormat::Kdenlive)
        .expect("reload written kdenlive");
    assert_eq!(
        reloaded_kdenlive.inspection.source_format,
        NleFormat::Kdenlive
    );
    assert_eq!(reloaded_kdenlive.inspection.sequences.len(), 1);

    let osp_path = dir.join("gui_demo.osp");
    let osp_opts = ConversionOptions {
        target_format: NleFormat::OpenShot,
        ..Default::default()
    };
    run_conversion(&loaded.project, &osp_path, osp_opts, &decisions).expect("convert to openshot");
    let reloaded_osp =
        load_and_inspect_project(&osp_path, NleFormat::OpenShot).expect("reload written openshot");
    assert_eq!(reloaded_osp.inspection.source_format, NleFormat::OpenShot);
    assert_eq!(reloaded_osp.inspection.sequences.len(), 1);

    // Verify direct Premiere Pro .prproj & Production downgrade helpers
    let demo_pr = dir.join("gui_demo_2026.prproj");
    nle_pipeline::write_demo_project(&demo_pr).expect("write demo prproj");
    let loaded_pr = match load_and_inspect_input(&demo_pr, NleFormat::DaVinciResolve)
        .expect("load demo prproj")
    {
        LoadedInput::Project(p) => p,
        LoadedInput::PremiereProduction(_) => panic!("expected Project"),
    };
    assert_eq!(loaded_pr.premiere_source_version, Some(45));
    let preview_pr =
        preview_premiere_downgrade_path(&demo_pr, 27).expect("preview downgrade prproj");
    assert!(preview_pr.loss_count >= 1);
    let ir_preview = preview_project_premiere_compatibility(&loaded_pr.project, 27);
    assert!(ir_preview.loss_count >= 1);
    let dg_pr = dir.join("gui_demo_2025.prproj");
    let dg_rep =
        run_direct_premiere_downgrade(&demo_pr, &dg_pr, 43, true, Some(&loaded_pr.inspection))
            .expect("direct downgrade prproj");
    assert_eq!(dg_rep.target_format, NleFormat::PremierePro);
    assert_eq!(
        nle_pipeline::inspect_premiere_version(&dg_pr)
            .unwrap()
            .project_version,
        43
    );

    let prod_dir = dir.join("GuiProd");
    let prod_out = dir.join("GuiProd_2025");
    let _ = std::fs::remove_dir_all(&prod_dir);
    let _ = std::fs::remove_dir_all(&prod_out);
    std::fs::create_dir_all(&prod_dir).unwrap();
    std::fs::write(
        prod_dir.join("GuiProd.prodset"),
        r#"{"mMinCompatibleProjectVersion":45,"mProjectVersion":45}"#,
    )
    .unwrap();
    std::fs::copy(&demo_pr, prod_dir.join("Cut.prproj")).unwrap();
    let loaded_prod = match load_and_inspect_input(&prod_dir, NleFormat::DaVinciResolve)
        .expect("load premiere production")
    {
        LoadedInput::PremiereProduction(p) => p,
        LoadedInput::Project(_) => panic!("expected PremiereProduction"),
    };
    assert!(loaded_prod.is_folder);
    assert_eq!(loaded_prod.prproj_count, 1);
    assert_eq!(loaded_prod.version_info.project_version, 45);
    let prod_rep = run_direct_premiere_downgrade(&prod_dir, &prod_out, 43, false, None)
        .expect("downgrade production");
    assert!(
        Path::new(&prod_rep.output_path)
            .join("GuiProd_2025.prodset")
            .exists()
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn infer_relink_rule_extracts_folder_prefix_and_falls_back_to_exact_file() {
    let r1 = infer_relink_rule(
        "/Volumes/OldRAID/ShootA/Day1/A001C001.MXF",
        "/Users/editor/Media/Day1/A001C001.MXF",
    );
    assert_eq!(r1.from_prefix, "/Volumes/OldRAID/ShootA");
    assert_eq!(r1.to_prefix, "/Users/editor/Media");

    let r2 = infer_relink_rule(
        r"D:\Footage\Interview\Clip01.mov",
        "/Volumes/SSD/Interview/Clip01.mov",
    );
    assert_eq!(r2.from_prefix, "D:/Footage");
    assert_eq!(r2.to_prefix, "/Volumes/SSD");

    let r3 = infer_relink_rule("/Volumes/Old/Clip01.mov", "/Volumes/New/Clip01_renamed.mov");
    assert_eq!(r3.from_prefix, "/Volumes/Old/Clip01.mov");
    assert_eq!(r3.to_prefix, "/Volumes/New/Clip01_renamed.mov");
}

#[test]
fn sequence_media_index_maps_demo_project_timelines() {
    let loaded = load_demo_project(NleFormat::DaVinciResolve).expect("load demo");
    assert!(!loaded.inspection.sequences.is_empty());
    let first_seq = &loaded.inspection.sequences[0];
    let used = loaded
        .sequence_media_ids
        .get(&first_seq.id)
        .expect("sequence entry exists");
    assert!(!used.is_empty());
    for mid in used {
        let names = loaded
            .media_sequence_names
            .get(mid)
            .expect("reverse mapping exists");
        assert!(names.contains(&first_seq.name));
    }
}

#[test]
fn folder_search_finds_moved_reorganized_and_disambiguated_media() {
    let root =
        std::env::temp_dir().join(format!("aagedal_nle_folder_search_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let cam_a = root.join("CamA");
    let cam_b = root.join("CamB");
    let scattered = root.join("Extras");
    std::fs::create_dir_all(&cam_a).unwrap();
    std::fs::create_dir_all(&cam_b).unwrap();
    std::fs::create_dir_all(&scattered).unwrap();

    let file_a1 = cam_a.join("A001.mov");
    let file_a2 = cam_a.join("A002.mov");
    let file_b1 = cam_b.join("A001.mov"); // duplicate filename in different parent folder
    let file_extra = scattered.join("Audio01.wav");
    let apple_double = cam_a.join("._A001.mov");
    for p in [&file_a1, &file_a2, &file_b1, &file_extra, &apple_double] {
        std::fs::write(p, b"test").unwrap();
    }

    let missing = vec![
        ("m1".to_string(), r"D:\OldProject\CamA\A001.mov".to_string()),
        ("m2".to_string(), r"D:\OldProject\CamA\A002.mov".to_string()),
        ("m3".to_string(), r"D:\OldProject\CamB\A001.mov".to_string()),
        (
            "m4".to_string(),
            "/Volumes/OldDrive/Sound/Audio01.wav".to_string(),
        ),
        (
            "m5".to_string(),
            "/Volumes/OldDrive/Missing/NeverFound.mov".to_string(),
        ),
    ];

    let res = search_folder_for_missing_media(&root, &missing, &[], RelinkTarget::HiRes);
    assert_eq!(res.searched_missing_count, 5);
    assert_eq!(res.matched_count, 4);
    assert_eq!(res.unmatched_count, 1);
    assert!(
        res.inferred_rules
            .iter()
            .all(|r| r.target == RelinkTarget::HiRes)
    );
    // CamA/A001, CamA/A002, CamB/A001 all collapse into a single root prefix rule + 1 rule for Audio01.wav
    assert!(
        res.inferred_rules.len() <= 2,
        "expected compacted rules (<=2), got {:?}",
        res.inferred_rules
    );

    let items: Vec<(String, String, bool)> = missing
        .iter()
        .map(|(id, p)| (id.clone(), p.clone(), false))
        .collect();
    let row_rules: Vec<Option<nle_core::PathRelinkRule>> =
        res.inferred_rules.iter().cloned().map(Some).collect();
    let verified = verify_relinked_media_paths_detailed(&items, &row_rules);

    // Verify duplicate filename A001.mov disambiguated to CamA vs CamB accurately
    // Relinked paths use forward slashes on every OS; compare separator-agnostically.
    let slashes = |p: &str| p.replace('\\', "/");
    let (p1, ok1) = verified.media_status.get("m1").unwrap();
    assert!(*ok1);
    assert_eq!(
        p1.as_deref().map(slashes),
        Some(slashes(&file_a1.to_string_lossy()))
    );
    let (p3, ok3) = verified.media_status.get("m3").unwrap();
    assert!(*ok3);
    assert_eq!(
        p3.as_deref().map(slashes),
        Some(slashes(&file_b1.to_string_lossy()))
    );
    let (p4, ok4) = verified.media_status.get("m4").unwrap();
    assert!(*ok4);
    assert_eq!(
        p4.as_deref().map(slashes),
        Some(slashes(&file_extra.to_string_lossy()))
    );
    let (p5, ok5) = verified.media_status.get("m5").unwrap();
    assert!(!*ok5);
    assert!(p5.is_none());

    // Per-row stats sum to the 4 verified matches
    let total_verified: usize = verified.row_stats.iter().map(|s| s.verified_on_disk).sum();
    assert_eq!(total_verified, 4);

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn detailed_relink_verification_distinguishes_matched_vs_not_found_on_disk() {
    let items = vec![
        ("m1".to_string(), "/Old/Shoot/A.mov".to_string(), false),
        ("m2".to_string(), "/Other/B.mov".to_string(), false),
    ];
    let row_rules = vec![
        Some(nle_core::PathRelinkRule::new(
            "/Old/Shoot",
            "/DefinitelyDoesNotExist_XYZ",
        )),
        Some(nle_core::PathRelinkRule::new("/NoPrefixMatch", "/Target")),
    ];
    let res = verify_relinked_media_paths_detailed(&items, &row_rules);
    assert_eq!(
        res.row_stats[0],
        RelinkRuleStats {
            matched_paths: 1,
            verified_on_disk: 0,
            hires_matched: 1,
            hires_verified: 0,
            proxy_matched: 0,
            proxy_verified: 0,
        }
    );
    assert_eq!(res.row_stats[1], RelinkRuleStats::default());
    assert_eq!(
        res.media_status.get("m1"),
        Some(&(Some("/DefinitelyDoesNotExist_XYZ/A.mov".to_string()), false))
    );
}

#[test]
fn proxy_only_relink_verification_does_not_touch_hires_media() {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "aagedal_nle_gui_proxy_relink_{}_{}",
        std::process::id(),
        nanos
    ));
    let proxy_dir = root.join("LocalProxies");
    std::fs::create_dir_all(&proxy_dir).unwrap();
    let proxy_file = proxy_dir.join("Clip01.mp4");
    std::fs::write(&proxy_file, b"proxy").unwrap();

    let hires_items = vec![(
        "m1".to_string(),
        "/Volumes/NAS/Media/Clip01.mp4".to_string(),
        false,
    )];
    let proxy_items = vec![(
        "m1".to_string(),
        "/Volumes/NAS/Media/Clip01.mp4".to_string(),
        false,
    )];
    let proxy_rule = nle_core::PathRelinkRule::with_target(
        "/Volumes/NAS/Media",
        proxy_dir.to_string_lossy().as_ref(),
        RelinkTarget::Proxy,
    );
    let res =
        verify_relinked_media_paths_with_proxies(&hires_items, &proxy_items, &[Some(proxy_rule)]);

    // HiRes remains untouched & missing; Proxy is relinked & verified on disk
    assert_eq!(res.media_status.get("m1"), Some(&(None, false)));
    assert_eq!(
        res.proxy_status.get("m1"),
        Some(&(Some(proxy_file.to_string_lossy().into_owned()), true))
    );
    assert_eq!(
        res.row_stats[0],
        RelinkRuleStats {
            matched_paths: 1,
            verified_on_disk: 1,
            hires_matched: 0,
            hires_verified: 0,
            proxy_matched: 1,
            proxy_verified: 1,
        }
    );

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn compact_inferred_rules_never_emits_duplicate_from_prefix_for_split_destinations() {
    let pairs = vec![
        (
            "/Old/Shoot/A001.mov".to_string(),
            "/New/Disk1/A001.mov".to_string(),
        ),
        (
            "/Old/Shoot/A002.mov".to_string(),
            "/New/Disk2/A002.mov".to_string(),
        ),
    ];
    let rules = compact_inferred_rules(&pairs, &[]);
    // Every pair must resolve to its exact destination, and no two rules may share the same from_prefix
    let mut froms = std::collections::HashSet::new();
    for r in &rules {
        assert!(
            froms.insert(r.from_prefix.to_ascii_lowercase()),
            "duplicate from_prefix emitted: {rules:?}"
        );
    }
    for (old, expected) in &pairs {
        assert_eq!(
            nle_core::preview_relink_path(old, &rules).as_deref(),
            Some(expected.as_str())
        );
    }
}

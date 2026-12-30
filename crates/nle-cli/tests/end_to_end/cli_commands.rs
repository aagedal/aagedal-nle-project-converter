#[test]
fn cli_binary_inspect_convert_no_markers_and_validation() {
    use std::process::Command;

    let bin = env!("CARGO_BIN_EXE_nle-convert");
    let dir = std::env::temp_dir().join("aagedal_nle_cli_binary_e2e");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let pr_path = dir.join("demo.prproj");
    let drp_path = dir.join("out.drp");
    let drp_no_src_markers = dir.join("out_no_src_markers.drp");

    // 1. `demo` subcommand
    let out = Command::new(bin)
        .args(["demo", pr_path.to_str().unwrap()])
        .output()
        .expect("run nle-convert demo");
    assert!(
        out.status.success(),
        "demo failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(pr_path.exists());

    // 2. `inspect --json` defaults to Resolve target for .prproj and emits valid JSON
    let inspect_out = Command::new(bin)
        .args(["inspect", pr_path.to_str().unwrap(), "--json"])
        .output()
        .expect("run nle-convert inspect");
    assert!(inspect_out.status.success());
    let inspect_json: serde_json::Value =
        serde_json::from_slice(&inspect_out.stdout).expect("valid inspect json");
    assert_eq!(
        inspect_json["effect_plan"]["target_format"],
        "da_vinci_resolve"
    );

    // 3. `convert --no-markers` strips source timeline markers while STILL writing effect review markers!
    let conv_out = Command::new(bin)
        .args([
            "convert",
            pr_path.to_str().unwrap(),
            "-o",
            drp_no_src_markers.to_str().unwrap(),
            "--no-markers",
            "--json",
        ])
        .output()
        .expect("run nle-convert convert --no-markers");
    assert!(
        conv_out.status.success(),
        "convert failed: {}",
        String::from_utf8_lossy(&conv_out.stderr)
    );
    let report_json: serde_json::Value =
        serde_json::from_slice(&conv_out.stdout).expect("valid convert json");
    let fx_injected = report_json["effect_markers_injected"].as_u64().unwrap();
    let markers_written = report_json["markers_written"].as_u64().unwrap();
    assert!(fx_injected > 0, "expected effect review markers injected");
    assert_eq!(
        markers_written, fx_injected,
        "--no-markers must omit source markers while preserving injected effect review markers"
    );

    // 4. `convert --effect-policy skip` skips all effects without injecting review markers
    let skip_out = Command::new(bin)
        .args([
            "convert",
            pr_path.to_str().unwrap(),
            "-o",
            drp_path.to_str().unwrap(),
            "--effect-policy",
            "skip",
            "--json",
        ])
        .output()
        .expect("run nle-convert convert --effect-policy skip");
    assert!(skip_out.status.success());
    let skip_json: serde_json::Value =
        serde_json::from_slice(&skip_out.stdout).expect("valid skip json");
    assert_eq!(skip_json["effect_markers_injected"].as_u64().unwrap(), 0);

    // 5. `inspect` on a .drp defaults automatically to Premiere Pro (not DaVinci Resolve)
    let drp_inspect = Command::new(bin)
        .args(["inspect", drp_path.to_str().unwrap(), "--json"])
        .output()
        .expect("run nle-convert inspect on drp");
    assert!(drp_inspect.status.success());
    let drp_inspect_json: serde_json::Value =
        serde_json::from_slice(&drp_inspect.stdout).expect("valid drp inspect json");
    assert_eq!(
        drp_inspect_json["effect_plan"]["target_format"],
        "premiere_pro"
    );

    // 6. Strict validation: malformed --relink, unknown --sequence, and non-writable .fcpbundle output fail cleanly
    let bad_relink = Command::new(bin)
        .args([
            "convert",
            pr_path.to_str().unwrap(),
            "-o",
            dir.join("bad.drp").to_str().unwrap(),
            "--relink",
            "missing_equals_sign",
        ])
        .output()
        .expect("run bad relink");
    assert!(!bad_relink.status.success());

    let bad_seq = Command::new(bin)
        .args([
            "convert",
            pr_path.to_str().unwrap(),
            "-o",
            dir.join("bad2.drp").to_str().unwrap(),
            "--sequence",
            "DoesNotExist",
        ])
        .output()
        .expect("run bad sequence");
    assert!(!bad_seq.status.success());

    let bad_ext = Command::new(bin)
        .args([
            "convert",
            pr_path.to_str().unwrap(),
            "-o",
            dir.join("bad.fcpbundle").to_str().unwrap(),
        ])
        .output()
        .expect("run bad output ext");
    assert!(!bad_ext.status.success());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cli_convert_refuses_in_place_clobber_without_flag() {
    let dir = std::env::temp_dir().join(format!(
        "aagedal_cli_in_place_guard_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let prproj = dir.join("demo.prproj");
    nle_premiere::write_sample_prproj(&prproj).expect("write demo");
    let orig_bytes = std::fs::read(&prproj).unwrap();

    let bin = env!("CARGO_BIN_EXE_nle-convert");
    let out = std::process::Command::new(bin)
        .args([
            "convert",
            prproj.to_str().unwrap(),
            "-o",
            prproj.to_str().unwrap(),
        ])
        .output()
        .expect("run nle-convert");
    assert!(
        !out.status.success(),
        "in-place convert must fail without --in-place"
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("Refusing to overwrite input project"),
        "unexpected stderr: {stderr}"
    );
    assert_eq!(
        std::fs::read(&prproj).unwrap(),
        orig_bytes,
        "original file must be untouched"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cli_convert_refuses_existing_output_without_overwrite() {
    let dir = std::env::temp_dir().join(format!(
        "aagedal_cli_overwrite_guard_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let prproj = dir.join("demo.prproj");
    nle_premiere::write_sample_prproj(&prproj).expect("write demo");
    let existing = dir.join("existing.drp");
    std::fs::write(&existing, b"earlier output").unwrap();

    let bin = env!("CARGO_BIN_EXE_nle-convert");
    let run = |extra: &[&str]| {
        std::process::Command::new(bin)
            .args(["convert", prproj.to_str().unwrap(), "-o", existing.to_str().unwrap()])
            .args(extra)
            .output()
            .expect("run nle-convert")
    };

    let out = run(&[]);
    assert!(!out.status.success(), "convert must refuse an existing output");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("Refusing to overwrite existing output") && stderr.contains("--overwrite"),
        "unexpected stderr: {stderr}"
    );
    assert_eq!(std::fs::read(&existing).unwrap(), b"earlier output");

    let out = run(&["--overwrite"]);
    assert!(
        out.status.success(),
        "convert --overwrite failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_ne!(std::fs::read(&existing).unwrap(), b"earlier output");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cli_downgrade_prproj_production_and_convert_premiere_version() {
    let dir = std::env::temp_dir().join(format!(
        "aagedal_cli_premiere_downgrade_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let bin = env!("CARGO_BIN_EXE_nle-convert");

    // 1. --list-versions --json lists Premiere Pro 2026 (v45) and 2025 (v43)
    let list_out = std::process::Command::new(bin)
        .args(["downgrade", "--list-versions", "--json"])
        .output()
        .expect("run downgrade --list-versions");
    assert!(list_out.status.success());
    let releases: serde_json::Value =
        serde_json::from_slice(&list_out.stdout).expect("parse releases JSON");
    assert!(releases.as_array().unwrap().iter().any(|r| r["project_version"] == 45));
    assert!(releases.as_array().unwrap().iter().any(|r| r["project_version"] == 43));

    // 2. Downgrade a sparse v45 .prproj to Premiere Pro 2025 (v43)
    let sparse_prproj = dir.join("Edit_2026.prproj");
    let sparse_xml = r#"<?xml version="1.0" encoding="UTF-8" ?>
<PremiereData Version="3">
	<Project ObjectRef="1"/>
	<Project ObjectID="1" ClassID="62ad66dd-0dcd-42da-a660-6d8fbde94876" Version="45">
		<Node Version="1"/>
	</Project>
	<VideoComponentParam ObjectID="10" ClassID="fe47129e-6c94-4fc0-95d5-c056a517aaf3" Version="9">
		<Node Version="1"/>
		<Name>Scale</Name>
	</VideoComponentParam>
	<VideoFilterComponent ObjectID="20">
		<MatchName>AE.Impact_Blur_FX</MatchName>
		<DisplayName>Gaussian Blur</DisplayName>
	</VideoFilterComponent>
</PremiereData>
"#;
    std::fs::write(&sparse_prproj, sparse_xml).unwrap();

    // 2a. --dry-run compatibility preview does not write output and flags Impact Blur + sparse bounds
    let dry = std::process::Command::new(bin)
        .args([
            "downgrade",
            sparse_prproj.to_str().unwrap(),
            "--to",
            "2025",
            "--dry-run",
            "--json",
        ])
        .output()
        .expect("run downgrade --dry-run");
    assert!(
        dry.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&dry.stderr)
    );
    let preview: serde_json::Value =
        serde_json::from_slice(&dry.stdout).expect("parse preview JSON");
    assert_eq!(preview["loss_count"], 1);
    assert_eq!(preview["auto_handled_count"], 1);
    assert!(
        preview["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["code"] == "film_impact_fx")
    );

    // Refuse in-place without --in-place
    let clobber = std::process::Command::new(bin)
        .args([
            "downgrade",
            sparse_prproj.to_str().unwrap(),
            "-o",
            sparse_prproj.to_str().unwrap(),
            "--to",
            "2025",
        ])
        .output()
        .expect("run in-place downgrade");
    assert!(!clobber.status.success());

    let out_2025 = dir.join("Edit_2025.prproj");
    let dg = std::process::Command::new(bin)
        .args([
            "downgrade",
            sparse_prproj.to_str().unwrap(),
            "-o",
            out_2025.to_str().unwrap(),
            "--to",
            "2025",
            "--json",
        ])
        .output()
        .expect("run downgrade");
    assert!(
        dg.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&dg.stderr)
    );
    let rep: serde_json::Value = serde_json::from_slice(&dg.stdout).expect("parse downgrade JSON");
    assert_eq!(rep["kind"], "project");
    assert_eq!(rep["source_version"], 45);
    assert_eq!(rep["target_version"], 43);
    assert_eq!(rep["sparse_reconstruction_applied"], true);
    assert_eq!(
        nle_premiere::detect_prproj_version_file(&out_2025).unwrap(),
        43
    );

    // 3. Downgrade a Premiere Production folder
    let prod_src = dir.join("DocuSeries");
    let prod_dst = dir.join("DocuSeries_2025");
    std::fs::create_dir_all(&prod_src).unwrap();
    std::fs::write(
        prod_src.join("DocuSeries.prodset"),
        r#"{"mMinCompatibleProjectVersion":45,"mProjectVersion":45}"#,
    )
    .unwrap();
    std::fs::write(prod_src.join("Ep1.prproj"), sparse_xml).unwrap();
    let prod_dg = std::process::Command::new(bin)
        .args([
            "downgrade",
            prod_src.to_str().unwrap(),
            "-o",
            prod_dst.to_str().unwrap(),
            "--to",
            "2025",
            "--json",
        ])
        .output()
        .expect("run production downgrade");
    assert!(
        prod_dg.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&prod_dg.stderr)
    );
    let prod_rep: serde_json::Value = serde_json::from_slice(&prod_dg.stdout).unwrap();
    assert_eq!(prod_rep["kind"], "production");
    assert_eq!(prod_rep["projects_downgraded"], 1);
    assert!(prod_dst.join("DocuSeries_2025.prodset").exists());
    assert_eq!(
        nle_premiere::detect_prproj_version_file(&prod_dst.join("Ep1.prproj")).unwrap(),
        43
    );

    // 4. Cross-NLE convert directly to older Premiere Pro 2024 (v42) via --premiere-version
    let demo_pr = dir.join("demo.prproj");
    nle_premiere::write_sample_prproj(&demo_pr).unwrap();
    let drp = dir.join("demo.drp");
    let to_drp = std::process::Command::new(bin)
        .args(["convert", demo_pr.to_str().unwrap(), "-o", drp.to_str().unwrap()])
        .output()
        .expect("convert demo to drp");
    assert!(to_drp.status.success());

    let pr_2024 = dir.join("from_resolve_2024.prproj");
    let to_pr24 = std::process::Command::new(bin)
        .args([
            "convert",
            drp.to_str().unwrap(),
            "-o",
            pr_2024.to_str().unwrap(),
            "--premiere-version",
            "2024",
        ])
        .output()
        .expect("convert drp to premiere 2024");
    assert!(
        to_pr24.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&to_pr24.stderr)
    );
    assert_eq!(
        nle_premiere::detect_prproj_version_file(&pr_2024).unwrap(),
        42
    );

    let _ = std::fs::remove_dir_all(&dir);
}

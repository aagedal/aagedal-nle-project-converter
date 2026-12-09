use nle_core::{ConversionOptions, NleFormat, ProjectInspection};
use nle_effects::{
    MappingAction, UserEffectDecisions, analyze_project_effects, apply_effect_decisions,
};

#[test]
fn full_premiere_to_resolve_and_interchange_pipeline() {
    let dir = std::env::temp_dir().join("aagedal_nle_e2e");
    let _ = std::fs::create_dir_all(&dir);

    let prproj_path = dir.join("demo_studio.prproj");
    let drp_path = dir.join("demo_studio.drp");
    let fcpxml_path = dir.join("demo_studio.fcpxml");
    let otio_path = dir.join("demo_studio.otio");
    let fcp7_path = dir.join("demo_studio.xml");

    // 1. Generate a real gzipped .prproj file and read it directly
    nle_premiere::write_sample_prproj(&prproj_path).expect("write demo .prproj");
    let mut project = nle_premiere::read_prproj_file(&prproj_path).expect("read demo .prproj");

    // Attach standard file metadata + custom third-party project metadata to verify
    // Premiere <-> Resolve transfer AND verify custom metadata does NOT leak into other NLE formats.
    project
        .custom_metadata_schema
        .insert("External.Item.Id".into(), "External Item ID".into());
    project
        .custom_metadata_schema
        .insert("External.Artifact".into(), "External Artifact".into());
    if let Some(asset) = project.media_assets.first_mut() {
        asset
            .metadata
            .insert("Description".into(), "Studio interview A-cam".into());
        asset
            .custom_metadata
            .insert("External.Item.Id".into(), "ext-item-12345".into());
        asset
            .custom_metadata
            .insert("External.Artifact".into(), r#"{"id":"art-99"}"#.into());
    }

    let inspection = ProjectInspection::from_project(&project);
    assert_eq!(inspection.sequences.len(), 1);
    assert_eq!(inspection.bin_count, 2);

    // 2. Analyze effects for DaVinci Resolve target
    let plan = analyze_project_effects(&project, &[], NleFormat::DaVinciResolve);
    // Motion + Lumetri are NativeAutomatic; Warp Stabilizer, Gaussian Blur, Ultra Key, DeNoise are AskUserSuggested; FilmConvert is Unmapped
    assert_eq!(plan.native_auto_count, 2);
    assert_eq!(plan.needs_user_review_count, 4);
    assert_eq!(plan.unmapped_count, 1);

    // 3. Apply user decisions (override Warp Stabilizer to Fusion Planar Tracker, skip FilmConvert)
    let mut decisions = UserEffectDecisions::default();
    decisions.actions.insert(
        "ae.adbe subspacestabilizer".into(),
        MappingAction::MapToEquivalent {
            target_effect_id: "resolve.fusion.planar_tracker".into(),
            target_display_name: "Fusion → Planar Tracker / Camera Lock".into(),
            add_review_marker: true,
        },
    );
    decisions.actions.insert(
        "ae.rubbermonkey.filmconvertnitrate".into(),
        MappingAction::Skip,
    );

    let fx_summary = apply_effect_decisions(&mut project, &plan, &decisions, true);
    // 4 effects mapped with markers (Ultra Key, Warp Stabilizer, Gaussian Blur, DeNoise); FilmConvert skipped
    assert_eq!(fx_summary.markers_injected, 4);

    // 4. Write native DaVinci Resolve .drp
    let opts = ConversionOptions::default();
    let drp_report = nle_resolve::write_drp_file(&project, &drp_path, &opts).expect("write .drp");
    assert_eq!(drp_report.sequences_converted, 1);
    assert_eq!(drp_report.video_clips_converted, 2);
    assert_eq!(drp_report.audio_clips_converted, 1);
    assert_eq!(drp_report.grades_attached, 1);
    assert_eq!(drp_report.bins_created, 2);
    // 1 original Premiere marker + 4 injected effect review markers = 5 markers
    assert_eq!(drp_report.markers_written, 5);

    // 5. Read the generated .drp back (bidirectional proof!) and export to FCPXML, OTIO, and FCP7 XML
    let resolve_project = nle_resolve::read_drp_file(&drp_path).expect("re-read generated .drp");
    assert_eq!(resolve_project.source_format, NleFormat::DaVinciResolve);
    assert_eq!(resolve_project.sequences.len(), 1);
    assert_eq!(resolve_project.sequences[0].video_tracks[0].clips.len(), 2);
    // Verify Lumetri Basic Correction survived Premiere -> Resolve DRX -> Readback
    let clip0_grades = &resolve_project.sequences[0].video_tracks[0].clips[0].lumetri_effects;
    assert_eq!(
        clip0_grades.len(),
        1,
        "expected 1 decoded Resolve primary grade node on clip 1"
    );
    assert!((clip0_grades[0].exposure.unwrap() - 0.45).abs() < 0.01);
    assert!((clip0_grades[0].contrast.unwrap() - 18.0).abs() < 0.05);
    assert!((clip0_grades[0].saturation.unwrap() - 112.0).abs() < 0.05);

    // Verify Premiere Warp Stabilizer activated Resolve Inspector Stabilization on clip 2
    assert!(
        resolve_project.sequences[0].video_tracks[0].clips[1]
            .effects
            .iter()
            .any(|e| e.match_name == "resolve.inspector.stabilization"),
        "expected activated Resolve Inspector Stabilization on clip 2"
    );
    // Verify standard + custom/third-party metadata survived Premiere -> Resolve
    assert!(
        resolve_project.media_assets.iter().any(|a| {
            a.metadata.get("Description").map(String::as_str) == Some("Studio interview A-cam")
                && a.custom_metadata
                    .get("External.Item.Id")
                    .map(String::as_str)
                    == Some("ext-item-12345")
                && a.custom_metadata
                    .get("External.Artifact")
                    .map(String::as_str)
                    == Some(r#"{"id":"art-99"}"#)
        }),
        "expected standard & custom metadata on Resolve media asset"
    );

    let fcp_rep = nle_interchange::write_fcpxml_file(&resolve_project, &fcpxml_path, &opts)
        .expect("write .fcpxml from .drp");
    assert_eq!(fcp_rep.video_clips_converted, 2);

    let otio_rep = nle_interchange::write_otio_file(&resolve_project, &otio_path, &opts)
        .expect("write .otio from .drp");
    assert_eq!(otio_rep.video_clips_converted, 2);

    let xmeml_rep = nle_interchange::write_fcp7_xml_file(&resolve_project, &fcp7_path, &opts)
        .expect("write FCP7 .xml from .drp");
    assert_eq!(xmeml_rep.video_clips_converted, 2);

    // Verify custom/third-party MAM metadata does NOT leak into non-Resolve/Premiere formats
    for other_path in [&fcpxml_path, &otio_path, &fcp7_path] {
        let content = std::fs::read_to_string(other_path).expect("read interchange output");
        assert!(
            !content.contains("External.Item.Id") && !content.contains("ext-item-12345"),
            "custom metadata must not leak into {:?}",
            other_path
        );
    }

    // 6. Native Resolve .drp -> Adobe Premiere Pro .prproj conversion + re-read!
    let back_prproj_path = dir.join("from_resolve.prproj");
    let prproj_opts = ConversionOptions {
        target_format: NleFormat::PremierePro,
        ..Default::default()
    };
    let prproj_rep =
        nle_premiere::write_prproj_file(&resolve_project, &back_prproj_path, &prproj_opts)
            .expect("write native .prproj from .drp");
    assert_eq!(prproj_rep.sequences_converted, 1);
    assert_eq!(prproj_rep.video_clips_converted, 2);
    assert_eq!(prproj_rep.audio_clips_converted, 1);
    assert!(prproj_rep.markers_written >= 1);

    let reread_prproj = nle_premiere::read_prproj_file(&back_prproj_path)
        .expect("read back native .prproj generated from .drp");
    assert_eq!(reread_prproj.sequences.len(), 1);
    assert_eq!(reread_prproj.sequences[0].video_tracks[0].clips.len(), 2);
    assert!(!reread_prproj.sequences[0].markers.is_empty());
    // Verify Resolve Inspector Stabilization round-tripped back to Premiere Warp Stabilizer on clip 2
    assert!(
        reread_prproj.sequences[0].video_tracks[0].clips[1]
            .effects
            .iter()
            .any(|e| e.match_name == "AE.ADBE SubspaceStabilizer"),
        "expected Warp Stabilizer attached on round-tripped Premiere clip 2"
    );
    assert!(
        reread_prproj.media_assets.iter().any(|a| {
            a.metadata.get("Description").map(String::as_str) == Some("Studio interview A-cam")
                && a.custom_metadata
                    .get("External.Item.Id")
                    .map(String::as_str)
                    == Some("ext-item-12345")
                && a.custom_metadata
                    .get("External.Artifact")
                    .map(String::as_str)
                    == Some(r#"{"id":"art-99"}"#)
        }),
        "expected standard & custom metadata on round-tripped Premiere media asset"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn fcpxml_bundle_to_resolve_and_premiere_pipeline() {
    let dir = std::env::temp_dir().join("aagedal_nle_fcp_e2e");
    let _ = std::fs::remove_dir_all(&dir);
    let fcpxmld = dir.join("SampleEdit.fcpxmld");
    std::fs::create_dir_all(&fcpxmld).expect("create fcpxmld dir");

    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE fcpxml>
<fcpxml version="1.15">
  <resources>
    <format id="r1" name="FFVideoFormat1080p25" frameDuration="100/2500s" width="1920" height="1080" colorSpace="1-1-1 (Rec. 709)"/>
    <asset id="r2" name="Interview_A" uid="UID-A" start="3600s" duration="500/25s" hasVideo="1" format="r1" hasAudio="1" audioSources="1" audioChannels="2" audioRate="48000">
      <media-rep kind="original-media" src="file:///Media/Interview_A.mov"/>
    </asset>
    <asset id="r3" name="Broll_Overlay" uid="UID-B" start="0s" duration="250/25s" hasVideo="1" format="r1" hasAudio="1" audioSources="1" audioChannels="2" audioRate="48000">
      <media-rep kind="original-media" src="file:///Media/Broll_Overlay.mov"/>
    </asset>
    <effect id="r4" name="Gaussian" uid="FxPlug:Gaussian"/>
  </resources>
  <library>
    <event name="Shoot Day 1">
      <project name="FinalCut_Edit">
        <sequence format="r1" duration="200/25s" tcStart="3600s" tcFormat="NDF" audioLayout="stereo" audioRate="48k">
          <spine>
            <asset-clip ref="r2" offset="3600s" name="Interview_A" start="3601s" duration="200/25s">
              <adjust-transform scale="1.1 1.1" rotation="-5"/>
              <adjust-stabilization type="automatic"/>
              <asset-clip ref="r3" lane="1" offset="3603s" name="Broll_Overlay" start="0s" duration="75/25s">
                <adjust-blend amount="0.8"/>
                <filter-video ref="r4" name="Gaussian"/>
              </asset-clip>
              <marker start="3602s" duration="1/25s" value="Key Quote" note="Great delivery"/>
            </asset-clip>
          </spine>
        </sequence>
      </project>
    </event>
  </library>
</fcpxml>"#;
    std::fs::write(fcpxmld.join("Info.fcpxml"), xml).expect("write Info.fcpxml");

    // 1. Read .fcpxmld bundle
    let fcp_proj = nle_interchange::read_fcpxml_file(&fcpxmld).expect("read .fcpxmld");
    assert_eq!(fcp_proj.source_format, NleFormat::FinalCutPro);
    assert_eq!(fcp_proj.sequences.len(), 1);
    assert_eq!(fcp_proj.sequences[0].video_tracks.len(), 2);

    // 2. Analyze effects for Resolve target
    let mut for_resolve = fcp_proj.clone();
    let plan_drp = analyze_project_effects(&for_resolve, &[], NleFormat::DaVinciResolve);
    assert!(plan_drp.needs_user_review_count >= 2); // Stabilization + Gaussian Blur
    assert!(plan_drp.native_auto_count >= 1); // Motion (Transform)
    let fx_res = apply_effect_decisions(
        &mut for_resolve,
        &plan_drp,
        &UserEffectDecisions::default(),
        true,
    );
    assert!(fx_res.markers_injected >= 2);

    // 3. Convert FCP -> Resolve .drp & re-read
    let drp_path = dir.join("from_fcp.drp");
    let drp_rep =
        nle_resolve::write_drp_file(&for_resolve, &drp_path, &ConversionOptions::default())
            .expect("write .drp from FCP");
    assert_eq!(drp_rep.sequences_converted, 1);
    assert_eq!(drp_rep.video_clips_converted, 2);
    assert_eq!(drp_rep.audio_clips_converted, 2);

    let reread_drp = nle_resolve::read_drp_file(&drp_path).expect("re-read .drp");
    assert_eq!(reread_drp.sequences[0].video_tracks.len(), 2);
    assert!(
        reread_drp.sequences[0].video_tracks[0].clips[0]
            .effects
            .iter()
            .any(|e| e.match_name == "resolve.inspector.stabilization")
    );

    // 4. Convert FCP -> Premiere .prproj & re-read
    let mut for_pr = fcp_proj.clone();
    let plan_pr = analyze_project_effects(&for_pr, &[], NleFormat::PremierePro);
    apply_effect_decisions(&mut for_pr, &plan_pr, &UserEffectDecisions::default(), true);
    let pr_path = dir.join("from_fcp.prproj");
    let pr_opts = ConversionOptions {
        target_format: NleFormat::PremierePro,
        ..Default::default()
    };
    let pr_rep = nle_premiere::write_prproj_file(&for_pr, &pr_path, &pr_opts)
        .expect("write .prproj from FCP");
    assert_eq!(pr_rep.sequences_converted, 1);
    assert_eq!(pr_rep.video_clips_converted, 2);

    let reread_pr = nle_premiere::read_prproj_file(&pr_path).expect("re-read .prproj");
    assert_eq!(reread_pr.sequences[0].video_tracks.len(), 2);
    assert!(
        reread_pr.sequences[0].video_tracks[0].clips[0]
            .effects
            .iter()
            .any(|e| e.match_name == "AE.ADBE SubspaceStabilizer")
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn flatten_multicam_and_speed_ramp_across_formats() {
    let dir = std::env::temp_dir().join("aagedal_nle_flatten_ramp_e2e");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");

    let fcpxml = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE fcpxml>
<fcpxml version="1.11">
  <resources>
    <format id="r1" name="FFVideoFormat1080p25" frameDuration="1/25s" width="1920" height="1080"/>
    <asset id="r2" name="CamA_ProRes422HQ.mov" uid="UID-A" start="0s" duration="250/25s" hasVideo="1" format="r1" hasAudio="1" audioSources="1" audioChannels="2" audioRate="48000">
      <media-rep kind="original-media" src="file:///Media/CamA_ProRes422HQ.mov"/>
    </asset>
    <asset id="r3" name="CamB_MXF.mxf" uid="UID-B" start="0s" duration="250/25s" hasVideo="1" format="r1" hasAudio="1" audioSources="1" audioChannels="2" audioRate="48000">
      <media-rep kind="original-media" src="file:///Media/CamB_MXF.mxf"/>
    </asset>
    <media id="r4" name="Studio_MC">
      <multicam format="r1" tcStart="0s" tcFormat="NDF">
        <mc-angle name="Camera 1" angleID="ang-1">
          <asset-clip ref="r2" offset="0s" name="CamA_ProRes422HQ.mov" start="0s" duration="200/25s"/>
        </mc-angle>
        <mc-angle name="Camera 2" angleID="ang-2">
          <asset-clip ref="r3" offset="0s" name="CamB_MXF.mxf" start="0s" duration="200/25s"/>
        </mc-angle>
      </multicam>
    </media>
  </resources>
  <library>
    <event name="Session">
      <project name="MC_And_Ramp">
        <sequence format="r1" duration="200/25s" tcStart="0s" tcFormat="NDF" audioLayout="stereo" audioRate="48k">
          <spine>
            <mc-clip ref="r4" offset="0s" name="Studio_MC" start="0s" duration="50/25s">
              <mc-source angleID="ang-1" srcEnable="all"/>
            </mc-clip>
            <mc-clip ref="r4" offset="50/25s" name="Studio_MC" start="50/25s" duration="50/25s">
              <mc-source angleID="ang-2" srcEnable="all"/>
            </mc-clip>
            <asset-clip ref="r2" offset="100/25s" name="SpeedRampShot" start="0s" duration="100/25s">
              <timeMap>
                <timept time="0s" value="0s" interp="smooth2"/>
                <timept time="50/25s" value="25/25s" interp="smooth2"/>
                <timept time="100/25s" value="125/25s" interp="smooth2"/>
              </timeMap>
            </asset-clip>
          </spine>
        </sequence>
      </project>
    </event>
  </library>
</fcpxml>"#;
    let fcpxml_in = dir.join("input.fcpxml");
    std::fs::write(&fcpxml_in, fcpxml).expect("write fcpxml");

    let proj = nle_interchange::read_fcpxml_file(&fcpxml_in).expect("read fcpxml");
    // Verify multi-point speed ramp was parsed from FCPXML <timeMap>
    let main_seq = proj
        .sequences
        .iter()
        .find(|s| s.kind == nle_core::SequenceKind::Timeline)
        .expect("main timeline");
    assert_eq!(main_seq.video_tracks[0].clips[2].speed_keyframes.len(), 3);

    // 1. Export to Resolve .drp WITH flatten_nested_and_multicam = true
    let drp_flat = dir.join("flattened.drp");
    let flat_opts = ConversionOptions {
        target_format: nle_core::NleFormat::DaVinciResolve,
        flatten_nested_and_multicam: true,
        ..Default::default()
    };
    let drp_rep =
        nle_resolve::write_drp_file(&proj, &drp_flat, &flat_opts).expect("write flat drp");
    assert_eq!(drp_rep.sequences_converted, 1);

    let reread_drp = nle_resolve::read_drp_file(&drp_flat).expect("read flat drp");
    assert_eq!(reread_drp.sequences.len(), 1);
    let clips = &reread_drp.sequences[0].video_tracks[0].clips;
    assert_eq!(clips.len(), 3);
    assert_eq!(clips[0].source_kind, nle_core::ClipSourceKind::Media);
    assert_eq!(clips[0].media_path, "/Media/CamA_ProRes422HQ.mov");
    assert_eq!(clips[1].source_kind, nle_core::ClipSourceKind::Media);
    assert_eq!(clips[1].media_path, "/Media/CamB_MXF.mxf");
    // Speed ramp survived FCPXML -> Resolve .drp -> readback!
    assert_eq!(clips[2].speed_keyframes.len(), 3);

    // Codec metadata in Resolve Media Pool reflects ProRes & MXF (no stale avc1)
    let mxf_asset = reread_drp
        .media_assets
        .iter()
        .find(|a| a.path.ends_with(".mxf"))
        .expect("mxf asset");
    assert_eq!(mxf_asset.video_codec, None);
    assert_eq!(mxf_asset.audio_codec.as_deref(), Some("Linear PCM"));

    // 2. Export original unflattened project directly to OTIO and FCP7 XML -> auto-flattens to real paths!
    let otio_out = dir.join("auto_flat.otio");
    let fcp7_out = dir.join("auto_flat.xml");
    nle_interchange::write_otio_file(&proj, &otio_out, &ConversionOptions::default())
        .expect("write otio");
    nle_interchange::write_fcp7_xml_file(&proj, &fcp7_out, &ConversionOptions::default())
        .expect("write fcp7");
    let otio_txt = std::fs::read_to_string(&otio_out).unwrap();
    let fcp7_txt = std::fs::read_to_string(&fcp7_out).unwrap();
    assert!(otio_txt.contains("CamA_ProRes422HQ.mov") && otio_txt.contains("CamB_MXF.mxf"));
    assert!(fcp7_txt.contains("CamA_ProRes422HQ.mov") && fcp7_txt.contains("CamB_MXF.mxf"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cross_nle_third_party_plugin_matches_and_attaches_natively() {
    use nle_effects::{
        InstalledPlugin, InstalledPluginRegistry, MappingFidelity, PluginFormat,
        analyze_project_effects_with_plugins,
    };

    let dir = std::env::temp_dir().join("aagedal_nle_cross_plugin_e2e");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");

    // Deterministic registry mirroring Redact Anonymizer installed in Premiere, Resolve, and FCP
    let registry = InstalledPluginRegistry::from_plugins(vec![
        InstalledPlugin {
            name: "Redact Anonymizer".into(),
            normalized_name: "redact anonymizer".into(),
            target_nle: NleFormat::PremierePro,
            format: PluginFormat::PremiereMediaCore,
            media_kind: nle_core::TrackKind::Video,
            native_id: "AE.AGDL Multi-Layer Anonymizer".into(),
            bundle_id: Some("me.aagedal.premiere.anonymizer".into()),
            category: Some("Aagedal".into()),
            version: Some("2.0.0".into()),
            path: "/Library/Application Support/Adobe/Common/Plug-ins/7.0/MediaCore/Anonymizer.plugin".into(),
            match_aliases: vec![
                "agdl multi layer anonymizer".into(),
                "anonymizer".into(),
                "multilayeranonymizer".into(),
                "redact anonymizer".into(),
            ],
        },
        InstalledPlugin {
            name: "Redact Anonymizer".into(),
            normalized_name: "redact anonymizer".into(),
            target_nle: NleFormat::DaVinciResolve,
            format: PluginFormat::OpenFx,
            media_kind: nle_core::TrackKind::Video,
            native_id: "me.aagedal.ofx.MultiLayerAnonymizer".into(),
            bundle_id: Some("me.aagedal.ofx.MultiLayerAnonymizer".into()),
            category: None,
            version: Some("2.0.0".into()),
            path: "/Library/OFX/Plugins/Anonymizer.ofx.bundle".into(),
            match_aliases: vec![
                "anonymizer".into(),
                "me.aagedal.ofx.multilayeranonymizer".into(),
                "multilayeranonymizer".into(),
                "redact anonymizer".into(),
            ],
        },
        InstalledPlugin {
            name: "Redact Anonymizer".into(),
            normalized_name: "redact anonymizer".into(),
            target_nle: NleFormat::FinalCutPro,
            format: PluginFormat::FxPlug,
            media_kind: nle_core::TrackKind::Video,
            native_id: "FxPlug:211035B9-C3CF-42E6-B8CB-F9C28DC3B98A".into(),
            bundle_id: Some("me.aagedal.fxplug.anonymizer.service".into()),
            category: Some("Aagedal".into()),
            version: Some("2.0.0".into()),
            path: "/Applications/Redact Anonymizer.app/Contents/PlugIns/Redact Anonymizer XPC Service.pluginkit".into(),
            match_aliases: vec![
                "anonymizerfxplugin".into(),
                "redact anonymizer".into(),
            ],
        },
    ]);

    // 1. Start from a Final Cut Pro project containing Redact Anonymizer Motion Effect template
    let fcpxml = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE fcpxml>
<fcpxml version="1.15">
  <resources>
    <format id="r1" name="FFVideoFormat1080p25" frameDuration="1/25s" width="1920" height="1080"/>
    <asset id="r2" name="Interview.mov" uid="UID-1" start="0s" duration="100/25s" hasVideo="1" format="r1">
      <media-rep kind="original-media" src="file:///Media/Interview.mov"/>
    </asset>
    <effect id="r3" name="Redact Anonymizer" uid="~/Effects.localized/Aagedal/Redact Anonymizer/Redact Anonymizer.moef"/>
  </resources>
  <library>
    <event name="News">
      <project name="Anonymized_Interview">
        <sequence format="r1" duration="100/25s" tcStart="0s" tcFormat="NDF">
          <spine>
            <asset-clip ref="r2" offset="0s" name="Interview.mov" start="0s" duration="100/25s">
              <filter-video ref="r3" name="Redact Anonymizer"/>
            </asset-clip>
          </spine>
        </sequence>
      </project>
    </event>
  </library>
</fcpxml>"#;
    let fcp_proj = nle_interchange::parse_fcpxml_str(fcpxml, "Anonymized_Interview").unwrap();

    // 2. FCP -> Premiere Pro: Redact Anonymizer matches installed Premiere plugin & attaches natively!
    let mut to_pr = fcp_proj.clone();
    let plan_pr =
        analyze_project_effects_with_plugins(&to_pr, &[], NleFormat::PremierePro, &registry);
    assert_eq!(plan_pr.unmapped_count, 0);
    assert_eq!(plan_pr.needs_user_review_count, 1);
    assert_eq!(
        plan_pr.effects[0].fidelity,
        MappingFidelity::AskUserSuggested
    );
    assert_eq!(
        plan_pr.effects[0].available_targets[0].id,
        "plugin.premiere:AE.AGDL Multi-Layer Anonymizer"
    );

    let fx_pr = apply_effect_decisions(&mut to_pr, &plan_pr, &UserEffectDecisions::default(), true);
    assert_eq!(fx_pr.markers_injected, 1);
    let pr_out = dir.join("with_redact.prproj");
    nle_premiere::write_prproj_file(
        &to_pr,
        &pr_out,
        &ConversionOptions {
            target_format: NleFormat::PremierePro,
            ..Default::default()
        },
    )
    .expect("write prproj with Redact Anonymizer");

    // Re-read the written .prproj -> verify Redact Anonymizer is natively attached!
    let pr_reread = nle_premiere::read_prproj_file(&pr_out).expect("re-read prproj");
    let pr_clip = &pr_reread.sequences[0].video_tracks[0].clips[0];
    assert!(
        pr_clip
            .effects
            .iter()
            .any(|e| e.match_name == "AE.AGDL Multi-Layer Anonymizer"),
        "expected native Premiere plugin AE.AGDL Multi-Layer Anonymizer on clip, got: {:?}",
        pr_clip.effects
    );

    // 3. Premiere Pro -> Final Cut Pro: Redact Anonymizer matches installed FxPlug & attaches natively!
    let mut to_fcp = pr_reread.clone();
    let plan_fcp =
        analyze_project_effects_with_plugins(&to_fcp, &[], NleFormat::FinalCutPro, &registry);
    assert_eq!(
        plan_fcp.effects[0].available_targets[0].id,
        "plugin.fcp:FxPlug:211035B9-C3CF-42E6-B8CB-F9C28DC3B98A"
    );
    apply_effect_decisions(
        &mut to_fcp,
        &plan_fcp,
        &UserEffectDecisions::default(),
        true,
    );
    let fcp_out = dir.join("back_to_fcp.fcpxml");
    nle_interchange::write_fcpxml_file(
        &to_fcp,
        &fcp_out,
        &ConversionOptions {
            target_format: NleFormat::FinalCutPro,
            ..Default::default()
        },
    )
    .expect("write fcpxml with FxPlug");
    let fcp_text = std::fs::read_to_string(&fcp_out).unwrap();
    assert!(fcp_text.contains("FxPlug:211035B9-C3CF-42E6-B8CB-F9C28DC3B98A"));
    assert!(fcp_text.contains("<filter-video"));
    let fcp_reread = nle_interchange::read_fcpxml_file(&fcp_out).expect("re-read fcpxml");
    assert!(
        fcp_reread.sequences[0].video_tracks[0].clips[0]
            .effects
            .iter()
            .any(|e| e
                .match_name
                .contains("FxPlug:211035B9-C3CF-42E6-B8CB-F9C28DC3B98A"))
    );

    // 4. Premiere Pro -> DaVinci Resolve: matches installed Resolve OFX ID
    let plan_drp =
        analyze_project_effects_with_plugins(&pr_reread, &[], NleFormat::DaVinciResolve, &registry);
    assert_eq!(
        plan_drp.effects[0].available_targets[0].id,
        "plugin.resolve.ofx:me.aagedal.ofx.MultiLayerAnonymizer"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn roundtrips_fades_transitions_opacity_and_blend_modes_across_all_three_nles() {
    use nle_core::*;
    use std::collections::BTreeMap;

    let dir = std::env::temp_dir().join("aagedal_nle_fades_blend_e2e");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");

    let mk_clip = |id: &str,
                   name: &str,
                   start: i64,
                   end: i64,
                   opacity: f64,
                   blend: BlendMode,
                   media_kind: MediaKind| Clip {
        id: id.into(),
        name: name.into(),
        media_id: "m1".into(),
        media_path: "/Media/SceneA.mov".into(),
        media_kind,
        source_kind: ClipSourceKind::Media,
        active_angle: None,
        start_frame: start,
        end_frame: end,
        source_in_frame: start,
        source_out_frame: end,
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
        audio_channel: if media_kind == MediaKind::Audio { 1 } else { 0 },
        link_group_id: None,
        label_name: None,
        label_preset_index: None,
        motion: MotionTransform::default(),
        opacity,
        blend_mode: blend,
        lumetri_effects: vec![],
        effects: vec![],
        markers: vec![],
        ..Default::default()
    };

    let project = Project {
        name: "FadesAndBlends".into(),
        source_format: NleFormat::PremierePro,
        media_assets: vec![MediaAsset {
            id: "m1".into(),
            name: "SceneA.mov".into(),
            path: "/Media/SceneA.mov".into(),
            proxy_path: None,
            audio_stream_channels: Vec::new(),
            audio_track_mappings: Vec::new(),
            media_kind: MediaKind::Video,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 400,
            source_tc_frame: 0,
            source_tc_string: "00:00:00:00".into(),
            audio_channels: 2,
            audio_sample_rate: 48_000,
            color_space: None,
            video_codec: None,
            audio_codec: None,
            alpha_mode: AlphaMode::Default,
            data_levels: DataLevels::Auto,
            pixel_aspect_ratio: None,
            rotation_deg: None,
            label_name: None,
            label_preset_index: None,
            mark_in: None,
            mark_out: None,
            markers: Vec::new(),
            metadata: BTreeMap::new(),
            custom_metadata: BTreeMap::new(),
        }],
        sequences: vec![Sequence {
            id: "seq-1".into(),
            name: "Fades_Blend_Edit".into(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 200,
            start_tc_frame: 0,
            mark_in: None,
            mark_out: None,
            video_tracks: vec![
                Track {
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
                    clips: vec![
                        mk_clip(
                            "v1",
                            "Shot1",
                            0,
                            100,
                            100.0,
                            BlendMode::Normal,
                            MediaKind::Video,
                        ),
                        mk_clip(
                            "v2",
                            "Shot2",
                            100,
                            200,
                            100.0,
                            BlendMode::Normal,
                            MediaKind::Video,
                        ),
                    ],
                    transitions: vec![
                        // Head fade-in
                        Transition {
                            name: "Cross Dissolve".into(),
                            effect_id: "AE.ADBE Cross Dissolve".into(),
                            start_frame: 0,
                            end_frame: 20,
                            alignment: "start".into(),
                            ..Default::default()
                        },
                        // Mid-cut Dip to Black
                        Transition {
                            name: "Dip to Black".into(),
                            effect_id: "AE.ADBE Dip to Black".into(),
                            start_frame: 90,
                            end_frame: 110,
                            alignment: "center".into(),
                            ..Default::default()
                        },
                        // Tail fade-out
                        Transition {
                            name: "Cross Dissolve".into(),
                            effect_id: "AE.ADBE Cross Dissolve".into(),
                            start_frame: 180,
                            end_frame: 200,
                            alignment: "end".into(),
                            ..Default::default()
                        },
                    ],
                    markers: vec![],
                },
                Track {
                    index: 2,
                    kind: TrackKind::Video,
                    name: "V2".into(),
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
                    clips: vec![
                        mk_clip(
                            "v3",
                            "OverlayFlare",
                            25,
                            125,
                            72.5,
                            BlendMode::Screen,
                            MediaKind::Video,
                        ),
                        mk_clip(
                            "v4",
                            "MultiplyTex",
                            125,
                            175,
                            60.0,
                            BlendMode::Multiply,
                            MediaKind::Video,
                        ),
                    ],
                    transitions: vec![],
                    markers: vec![],
                },
            ],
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
                clips: vec![
                    mk_clip(
                        "a1",
                        "Audio1",
                        0,
                        100,
                        100.0,
                        BlendMode::Normal,
                        MediaKind::Audio,
                    ),
                    mk_clip(
                        "a2",
                        "Audio2",
                        100,
                        200,
                        100.0,
                        BlendMode::Normal,
                        MediaKind::Audio,
                    ),
                ],
                transitions: vec![
                    Transition {
                        name: "Constant Power".into(),
                        effect_id: "Constant Power".into(),
                        start_frame: 0,
                        end_frame: 15,
                        alignment: "start".into(),
                        ..Default::default()
                    },
                    Transition {
                        name: "Exponential Fade".into(),
                        effect_id: "Exponential Fade".into(),
                        start_frame: 185,
                        end_frame: 200,
                        alignment: "end".into(),
                        ..Default::default()
                    },
                ],
                markers: vec![],
            }],
            subtitle_tracks: Vec::new(),
            audio_buses: vec![],
            markers: vec![],
            metadata: BTreeMap::new(),
        }],
        ..Default::default()
    };

    // 1. Premiere IR -> Resolve .drp -> read back
    let drp_path = dir.join("fades_blends.drp");
    nle_resolve::write_drp_file(&project, &drp_path, &ConversionOptions::default()).unwrap();
    let from_drp = nle_resolve::read_drp_file(&drp_path).unwrap();
    let drp_seq = &from_drp.sequences[0];
    assert_eq!(drp_seq.video_tracks[0].transitions.len(), 3);
    assert_eq!(drp_seq.video_tracks[0].transitions[0].alignment, "start");
    assert_eq!(
        drp_seq.video_tracks[0].transitions[1].name,
        "Dip To Color Dissolve"
    );
    assert_eq!(drp_seq.video_tracks[0].transitions[2].alignment, "end");
    assert_eq!(drp_seq.audio_tracks[0].transitions.len(), 2);
    assert_eq!(
        drp_seq.audio_tracks[0].transitions[0].name,
        "Cross Fade +3DB"
    );
    assert_eq!(
        drp_seq.audio_tracks[0].transitions[1].name,
        "Cross Fade -3DB"
    );
    assert!((drp_seq.video_tracks[1].clips[0].opacity - 72.5).abs() < 1e-3);
    assert_eq!(
        drp_seq.video_tracks[1].clips[0].blend_mode,
        BlendMode::Screen
    );
    assert!((drp_seq.video_tracks[1].clips[1].opacity - 60.0).abs() < 1e-3);
    assert_eq!(
        drp_seq.video_tracks[1].clips[1].blend_mode,
        BlendMode::Multiply
    );

    // 2. Resolve -> Premiere .prproj -> read back
    let pr_path = dir.join("fades_blends.prproj");
    nle_premiere::write_prproj_file(
        &from_drp,
        &pr_path,
        &ConversionOptions {
            target_format: NleFormat::PremierePro,
            ..Default::default()
        },
    )
    .unwrap();
    let from_pr = nle_premiere::read_prproj_file(&pr_path).unwrap();
    let pr_seq = &from_pr.sequences[0];
    assert_eq!(pr_seq.video_tracks[0].transitions.len(), 3);
    assert_eq!(pr_seq.video_tracks[0].transitions[0].alignment, "start");
    assert_eq!(
        pr_seq.video_tracks[0].transitions[1].effect_id,
        "AE.ADBE Dip to Black"
    );
    assert_eq!(pr_seq.video_tracks[0].transitions[2].alignment, "end");
    assert_eq!(pr_seq.audio_tracks[0].transitions.len(), 2);
    assert_eq!(pr_seq.audio_tracks[0].transitions[0].alignment, "start");
    assert_eq!(
        pr_seq.audio_tracks[0].transitions[1].effect_id,
        "Exponential Fade"
    );
    assert_eq!(pr_seq.audio_tracks[0].transitions[1].alignment, "end");
    assert!((pr_seq.video_tracks[1].clips[0].opacity - 72.5).abs() < 1e-3);
    assert_eq!(
        pr_seq.video_tracks[1].clips[0].blend_mode,
        BlendMode::Screen
    );
    assert!((pr_seq.video_tracks[1].clips[1].opacity - 60.0).abs() < 1e-3);
    assert_eq!(
        pr_seq.video_tracks[1].clips[1].blend_mode,
        BlendMode::Multiply
    );

    // 3. Premiere -> Final Cut Pro .fcpxml -> read back
    let fcp_path = dir.join("fades_blends.fcpxml");
    nle_interchange::write_fcpxml_file(
        &from_pr,
        &fcp_path,
        &ConversionOptions {
            target_format: NleFormat::FinalCutPro,
            ..Default::default()
        },
    )
    .unwrap();
    let from_fcp = nle_interchange::read_fcpxml_file(&fcp_path).unwrap();
    let fcp_seq = &from_fcp.sequences[0];
    assert_eq!(fcp_seq.video_tracks[0].transitions.len(), 3);
    assert_eq!(fcp_seq.video_tracks[0].transitions[0].alignment, "start");
    assert_eq!(fcp_seq.video_tracks[0].transitions[1].alignment, "center");
    assert_eq!(fcp_seq.video_tracks[0].transitions[2].alignment, "end");
    assert_eq!(fcp_seq.audio_tracks[0].transitions.len(), 2);
    assert_eq!(fcp_seq.audio_tracks[0].transitions[0].alignment, "start");
    assert_eq!(fcp_seq.audio_tracks[0].transitions[1].alignment, "end");
    assert!((fcp_seq.video_tracks[1].clips[0].opacity - 72.5).abs() < 1e-1);
    assert_eq!(
        fcp_seq.video_tracks[1].clips[0].blend_mode,
        BlendMode::Screen
    );
    assert!((fcp_seq.video_tracks[1].clips[1].opacity - 60.0).abs() < 1e-1);
    assert_eq!(
        fcp_seq.video_tracks[1].clips[1].blend_mode,
        BlendMode::Multiply
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn otio_and_fcp7_xml_read_and_convert_to_resolve_and_premiere() {
    use nle_core::{BlendMode, ClipSourceKind};

    let dir = std::env::temp_dir().join("aagedal_nle_otio_fcp7_read_e2e");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");

    // 1. Read OpenTimelineIO (.otio) with media_references, Gap, Transition, LinearTimeWarp, Marker, Effect
    let otio_in = dir.join("editorial.otio");
    let otio_json = r#"{
      "OTIO_SCHEMA": "Timeline.1",
      "name": "OTIO_Edit",
      "global_start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 25.0, "value": 90000.0 },
      "metadata": { "aagedal_nle_converter": { "width": 1920, "height": 1080 } },
      "tracks": {
        "OTIO_SCHEMA": "Stack.1",
        "name": "tracks",
        "markers": [
          {
            "OTIO_SCHEMA": "Marker.2",
            "name": "VFX Note",
            "color": "CYAN",
            "comment": "Check wire removal",
            "marked_range": {
              "OTIO_SCHEMA": "TimeRange.1",
              "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 25.0, "value": 50.0 },
              "duration": { "OTIO_SCHEMA": "RationalTime.1", "rate": 25.0, "value": 5.0 }
            }
          }
        ],
        "children": [
          {
            "OTIO_SCHEMA": "Track.1",
            "name": "V1",
            "kind": "Video",
            "children": [
              {
                "OTIO_SCHEMA": "Clip.2",
                "name": "Hero_A.mov",
                "active_media_reference_key": "DEFAULT_MEDIA",
                "media_references": {
                  "DEFAULT_MEDIA": {
                    "OTIO_SCHEMA": "ExternalReference.1",
                    "target_url": "file:///Media/Hero_A.mov",
                    "available_range": {
                      "OTIO_SCHEMA": "TimeRange.1",
                      "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 25.0, "value": 90000.0 },
                      "duration": { "OTIO_SCHEMA": "RationalTime.1", "rate": 25.0, "value": 500.0 }
                    }
                  }
                },
                "source_range": {
                  "OTIO_SCHEMA": "TimeRange.1",
                  "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 25.0, "value": 90025.0 },
                  "duration": { "OTIO_SCHEMA": "RationalTime.1", "rate": 25.0, "value": 100.0 }
                },
                "effects": [
                  {
                    "OTIO_SCHEMA": "LinearTimeWarp.1",
                    "name": "LinearTimeWarp",
                    "effect_name": "LinearTimeWarp",
                    "time_scalar": 0.5
                  },
                  {
                    "OTIO_SCHEMA": "Effect.1",
                    "name": "Gaussian Blur",
                    "effect_name": "Gaussian Blur",
                    "metadata": { "radius": 12 }
                  }
                ]
              },
              {
                "OTIO_SCHEMA": "Transition.1",
                "name": "Cross Dissolve",
                "transition_type": "SMPTE_Dissolve",
                "in_offset": { "OTIO_SCHEMA": "RationalTime.1", "rate": 25.0, "value": 10.0 },
                "out_offset": { "OTIO_SCHEMA": "RationalTime.1", "rate": 25.0, "value": 10.0 }
              },
              {
                "OTIO_SCHEMA": "Clip.2",
                "name": "Hero_B.mov",
                "media_reference": {
                  "OTIO_SCHEMA": "ExternalReference.1",
                  "target_url": "file:///Media/Hero_B.mov"
                },
                "source_range": {
                  "OTIO_SCHEMA": "TimeRange.1",
                  "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 25.0, "value": 0.0 },
                  "duration": { "OTIO_SCHEMA": "RationalTime.1", "rate": 25.0, "value": 75.0 }
                },
                "effects": [
                  {
                    "OTIO_SCHEMA": "LinearTimeWarp.1",
                    "name": "LinearTimeWarp",
                    "effect_name": "LinearTimeWarp",
                    "time_scalar": -1.0
                  }
                ]
              }
            ]
          }
        ]
      }
    }"#;
    std::fs::write(&otio_in, otio_json).expect("write otio input");

    let mut otio_proj = nle_interchange::read_otio_file(&otio_in).expect("read .otio");
    assert_eq!(otio_proj.source_format, NleFormat::OpenTimelineIo);
    let otio_plan = analyze_project_effects(&otio_proj, &[], NleFormat::DaVinciResolve);
    // Gaussian Blur should be detected with a Resolve equivalent, while SMPTE_Dissolve is standard native!
    assert_eq!(otio_plan.needs_user_review_count, 1);
    assert_eq!(otio_plan.unmapped_count, 0);
    apply_effect_decisions(
        &mut otio_proj,
        &otio_plan,
        &UserEffectDecisions::default(),
        true,
    );

    // Convert OTIO -> Resolve .drp and re-read
    let drp_from_otio = dir.join("from_otio.drp");
    let drp_rep =
        nle_resolve::write_drp_file(&otio_proj, &drp_from_otio, &ConversionOptions::default())
            .expect("OTIO -> .drp");
    assert_eq!(drp_rep.sequences_converted, 1);
    assert_eq!(drp_rep.video_clips_converted, 2);

    let drp_reread = nle_resolve::read_drp_file(&drp_from_otio).expect("re-read .drp");
    let dseq = &drp_reread.sequences[0];
    assert_eq!(dseq.start_tc_frame, 90_000);
    assert_eq!(dseq.video_tracks[0].clips.len(), 2);
    assert!((dseq.video_tracks[0].clips[0].speed_percent - 50.0).abs() < 0.5);
    assert!(dseq.video_tracks[0].clips[1].reversed);
    assert_eq!(dseq.video_tracks[0].transitions.len(), 1);
    assert!(dseq.markers.iter().any(|m| m.name == "VFX Note"));

    // Convert OTIO -> Premiere .prproj and re-read
    let pr_from_otio = dir.join("from_otio.prproj");
    nle_premiere::write_prproj_file(
        &otio_proj,
        &pr_from_otio,
        &ConversionOptions {
            target_format: NleFormat::PremierePro,
            ..Default::default()
        },
    )
    .expect("OTIO -> .prproj");
    let pr_reread = nle_premiere::read_prproj_file(&pr_from_otio).expect("re-read .prproj");
    assert_eq!(pr_reread.sequences[0].video_tracks[0].clips.len(), 2);
    assert_eq!(pr_reread.sequences[0].video_tracks[0].transitions.len(), 1);

    // 2. Read FCP7 XML (.xml) with bins, -1 transition boundaries, Motion/Opacity/BlendMode, links, and nested seq
    let fcp7_in = dir.join("premiere_export.xml");
    let fcp7_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE xmeml>
<xmeml version="5">
  <project>
    <name>Fcp7_E2E</name>
    <children>
      <bin>
        <name>Footage</name>
        <children>
          <clip id="m-clip-1">
            <name>ShotA.mov</name>
            <file id="file-a">
              <name>ShotA.mov</name>
              <pathurl>file://localhost/Media/ShotA.mov</pathurl>
              <rate><timebase>25</timebase><ntsc>FALSE</ntsc></rate>
              <duration>400</duration>
              <timecode>
                <rate><timebase>25</timebase><ntsc>FALSE</ntsc></rate>
                <string>01:00:00:00</string>
                <frame>90000</frame>
              </timecode>
              <media>
                <video><samplecharacteristics><width>1920</width><height>1080</height></samplecharacteristics></video>
                <audio><samplecharacteristics><samplerate>48000</samplerate></samplecharacteristics><channelcount>2</channelcount></audio>
              </media>
            </file>
          </clip>
        </children>
      </bin>
      <sequence id="seq-main">
        <name>FCP7_Main</name>
        <duration>150</duration>
        <rate><timebase>25</timebase><ntsc>FALSE</ntsc></rate>
        <media>
          <video>
            <format><samplecharacteristics><width>1920</width><height>1080</height></samplecharacteristics></format>
            <track>
              <clipitem id="v-1">
                <name>ShotA.mov</name>
                <start>0</start><end>-1</end><in>10</in><out>85</out>
                <compositemode>screen</compositemode>
                <file id="file-a"/>
                <link><linkclipref>v-1</linkclipref><mediatype>video</mediatype></link>
                <link><linkclipref>a-1</linkclipref><mediatype>audio</mediatype></link>
                <filter><effect><name>Basic Motion</name><effectid>basic</effectid><parameter><parameterid>scale</parameterid><value>115</value></parameter></effect></filter>
                <filter><effect><name>Opacity</name><effectid>opacity</effectid><parameter><parameterid>opacity</parameterid><value>80</value></parameter></effect></filter>
              </clipitem>
              <transitionitem>
                <start>65</start><end>85</end><alignment>center</alignment>
                <effect><name>Cross Dissolve</name><effectid>Cross Dissolve</effectid></effect>
              </transitionitem>
              <clipitem id="v-2">
                <name>ShotA_Part2</name>
                <start>-1</start><end>150</end><in>85</in><out>160</out>
                <file id="file-a"/>
              </clipitem>
            </track>
          </video>
          <audio>
            <track>
              <clipitem id="a-1">
                <name>ShotA.mov</name>
                <start>0</start><end>75</end><in>10</in><out>85</out>
                <file id="file-a"/>
                <sourcetrack><mediatype>audio</mediatype><trackindex>1</trackindex></sourcetrack>
                <link><linkclipref>v-1</linkclipref><mediatype>video</mediatype></link>
                <link><linkclipref>a-1</linkclipref><mediatype>audio</mediatype></link>
              </clipitem>
            </track>
          </audio>
        </media>
      </sequence>
    </children>
  </project>
</xmeml>"#;
    std::fs::write(&fcp7_in, fcp7_xml).expect("write fcp7 xml");

    let fcp7_proj = nle_interchange::read_xml_interchange_file(&fcp7_in).expect("read FCP7 .xml");
    assert_eq!(fcp7_proj.source_format, NleFormat::Fcp7Xml);
    assert_eq!(fcp7_proj.bins.len(), 1);
    assert_eq!(
        fcp7_proj.sequences[0].video_tracks[0].clips[0].end_frame,
        75
    );
    assert_eq!(
        fcp7_proj.sequences[0].video_tracks[0].clips[1].start_frame,
        75
    );
    assert_eq!(
        fcp7_proj.sequences[0].video_tracks[0].clips[0].source_kind,
        ClipSourceKind::Media
    );

    // Convert FCP7 XML -> Resolve .drp & re-read
    let drp_from_fcp7 = dir.join("from_fcp7.drp");
    let rep_drp =
        nle_resolve::write_drp_file(&fcp7_proj, &drp_from_fcp7, &ConversionOptions::default())
            .expect("FCP7 XML -> .drp");
    assert_eq!(rep_drp.bins_created, 1);
    assert_eq!(rep_drp.video_clips_converted, 2);
    assert_eq!(rep_drp.audio_clips_converted, 1);

    let reread_drp_fcp7 =
        nle_resolve::read_drp_file(&drp_from_fcp7).expect("re-read .drp from fcp7");
    let v0 = &reread_drp_fcp7.sequences[0].video_tracks[0].clips[0];
    assert!((v0.motion.scale - 115.0).abs() < 0.2);
    assert!((v0.opacity - 80.0).abs() < 0.2);
    assert_eq!(v0.blend_mode, BlendMode::Screen);
    assert_eq!(
        reread_drp_fcp7.sequences[0].video_tracks[0]
            .transitions
            .len(),
        1
    );

    // Convert FCP7 XML -> Premiere .prproj & re-read
    let pr_from_fcp7 = dir.join("from_fcp7.prproj");
    nle_premiere::write_prproj_file(
        &fcp7_proj,
        &pr_from_fcp7,
        &ConversionOptions {
            target_format: NleFormat::PremierePro,
            ..Default::default()
        },
    )
    .expect("FCP7 XML -> .prproj");
    let reread_pr_fcp7 =
        nle_premiere::read_prproj_file(&pr_from_fcp7).expect("re-read .prproj from fcp7");
    let pv0 = &reread_pr_fcp7.sequences[0].video_tracks[0].clips[0];
    assert!((pv0.motion.scale - 115.0).abs() < 0.2);
    assert!((pv0.opacity - 80.0).abs() < 0.2);
    assert_eq!(pv0.blend_mode, BlendMode::Screen);
    assert!(pv0.link_group_id.is_some());
    assert_eq!(
        pv0.link_group_id,
        reread_pr_fcp7.sequences[0].audio_tracks[0].clips[0].link_group_id
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn final_cut_pro_to_and_from_edl_and_aaf_pipeline() {
    let dir = std::env::temp_dir().join("aagedal_nle_fcp_edl_aaf_e2e");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");

    let fcpxml = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE fcpxml>
<fcpxml version="1.15">
  <resources>
    <format id="r1" name="FFVideoFormat1080p25" frameDuration="1/25s" width="1920" height="1080"/>
    <asset id="r2" name="A001_Scene1.mov" uid="UID-1" start="3600s" duration="500/25s" hasVideo="1" format="r1" hasAudio="1" audioSources="1" audioChannels="2" audioRate="48000">
      <media-rep kind="original-media" src="file:///Volumes/RAID/A001_Scene1.mov"/>
    </asset>
    <asset id="r3" name="B002_Scene2.mov" uid="UID-2" start="0s" duration="400/25s" hasVideo="1" format="r1" hasAudio="1" audioSources="1" audioChannels="2" audioRate="48000">
      <media-rep kind="original-media" src="file:///Volumes/RAID/B002_Scene2.mov"/>
    </asset>
    <asset id="r4" name="Score.wav" uid="UID-3" start="0s" duration="400/25s" hasAudio="1" audioSources="1" audioChannels="2" audioRate="48000">
      <media-rep kind="original-media" src="file:///Volumes/RAID/Score.wav"/>
    </asset>
  </resources>
  <library>
    <event name="Reel 1">
      <project name="FCP_Handoff">
        <sequence format="r1" duration="200/25s" tcStart="3600s" tcFormat="NDF" audioLayout="stereo" audioRate="48k">
          <spine>
            <asset-clip ref="r2" offset="3600s" name="A001_Scene1.mov" start="3601s" duration="100/25s">
              <marker start="3602s" duration="1/25s" value="Audio Check" note="Boom shadow"/>
            </asset-clip>
            <transition name="Cross Dissolve" offset="3603.6s" duration="20/25s"/>
            <asset-clip ref="r3" offset="3604s" name="B002_Scene2.mov" start="0s" duration="100/25s">
              <asset-clip ref="r4" lane="-1" offset="0s" name="Score.wav" start="0s" duration="100/25s"/>
            </asset-clip>
          </spine>
        </sequence>
      </project>
    </event>
  </library>
</fcpxml>"#;

    let fcp_in = dir.join("fcp_handoff.fcpxml");
    std::fs::write(&fcp_in, fcpxml).expect("write fcpxml");
    let fcp_proj = nle_interchange::read_fcpxml_file(&fcp_in).expect("read fcpxml");

    // 1. Final Cut Pro -> CMX 3600 EDL -> Final Cut Pro (.fcpxml)
    let edl_out = dir.join("handoff.edl");
    let edl_rep = nle_interchange::write_edl_file(
        &fcp_proj,
        &edl_out,
        &ConversionOptions {
            target_format: NleFormat::Edl,
            ..Default::default()
        },
    )
    .expect("FCP -> .edl");
    assert_eq!(edl_rep.sequences_converted, 1);
    assert_eq!(edl_rep.video_clips_converted, 2);

    let from_edl = nle_interchange::read_edl_file(&edl_out).expect("read .edl");
    assert_eq!(from_edl.source_format, NleFormat::Edl);
    assert_eq!(from_edl.sequences[0].video_tracks[0].clips.len(), 2);
    assert_eq!(from_edl.sequences[0].video_tracks[0].transitions.len(), 1);
    assert_eq!(from_edl.sequences[0].markers.len(), 1);

    let fcp_from_edl = dir.join("from_edl.fcpxml");
    nle_interchange::write_fcpxml_file(
        &from_edl,
        &fcp_from_edl,
        &ConversionOptions {
            target_format: NleFormat::FinalCutPro,
            ..Default::default()
        },
    )
    .expect("EDL -> .fcpxml");
    let reread_fcp_edl = nle_interchange::read_fcpxml_file(&fcp_from_edl).expect("re-read .fcpxml");
    assert_eq!(reread_fcp_edl.sequences[0].video_tracks[0].clips.len(), 2);
    assert_eq!(
        reread_fcp_edl.sequences[0].video_tracks[0].clips[0].media_path,
        "/Volumes/RAID/A001_Scene1.mov"
    );

    // 2. Final Cut Pro -> AAF (.aaf) -> Final Cut Pro (.fcpxml) + Resolve (.drp)
    let aaf_out = dir.join("handoff.aaf");
    let aaf_rep = nle_interchange::write_aaf_file(
        &fcp_proj,
        &aaf_out,
        &ConversionOptions {
            target_format: NleFormat::Aaf,
            ..Default::default()
        },
    )
    .expect("FCP -> .aaf");
    assert_eq!(aaf_rep.sequences_converted, 1);
    assert_eq!(aaf_rep.video_clips_converted, 2);
    assert!(aaf_rep.audio_clips_converted >= 1);

    let from_aaf = nle_interchange::read_aaf_file(&aaf_out).expect("read .aaf");
    assert_eq!(from_aaf.source_format, NleFormat::Aaf);
    assert_eq!(from_aaf.sequences[0].start_tc_frame, 90_000);
    assert_eq!(from_aaf.sequences[0].video_tracks[0].clips.len(), 2);
    assert_eq!(from_aaf.sequences[0].video_tracks[0].transitions.len(), 1);
    assert_eq!(from_aaf.sequences[0].markers.len(), 1);

    let fcp_from_aaf = dir.join("from_aaf.fcpxml");
    nle_interchange::write_fcpxml_file(
        &from_aaf,
        &fcp_from_aaf,
        &ConversionOptions {
            target_format: NleFormat::FinalCutPro,
            ..Default::default()
        },
    )
    .expect("AAF -> .fcpxml");
    let reread_fcp_aaf = nle_interchange::read_fcpxml_file(&fcp_from_aaf).expect("re-read .fcpxml");
    assert_eq!(reread_fcp_aaf.sequences[0].video_tracks[0].clips.len(), 2);

    let drp_from_aaf = dir.join("from_aaf.drp");
    nle_resolve::write_drp_file(&from_aaf, &drp_from_aaf, &ConversionOptions::default())
        .expect("AAF -> .drp");
    let reread_drp_aaf = nle_resolve::read_drp_file(&drp_from_aaf).expect("re-read .drp");
    assert_eq!(reread_drp_aaf.sequences[0].video_tracks[0].clips.len(), 2);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn roundtrips_keyframes_volume_and_fade_handles_across_formats() {
    use nle_core::*;
    use std::collections::BTreeMap;

    let dir = std::env::temp_dir().join("aagedal_nle_keyframes_vol_fades_e2e");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");

    let project = Project {
        name: "KeyframesPipeline".into(),
        source_format: NleFormat::FinalCutPro,
        media_assets: vec![MediaAsset {
            id: "m1".into(),
            name: "ShotA.mov".into(),
            path: "/Media/ShotA.mov".into(),
            proxy_path: None,
            audio_stream_channels: Vec::new(),
            audio_track_mappings: Vec::new(),
            media_kind: MediaKind::Video,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 200,
            source_tc_frame: 0,
            source_tc_string: "00:00:00:00".into(),
            audio_channels: 2,
            audio_sample_rate: 48_000,
            color_space: None,
            video_codec: None,
            audio_codec: None,
            alpha_mode: AlphaMode::Default,
            data_levels: DataLevels::Auto,
            pixel_aspect_ratio: None,
            rotation_deg: None,
            label_name: None,
            label_preset_index: None,
            mark_in: None,
            mark_out: None,
            markers: Vec::new(),
            metadata: BTreeMap::new(),
            custom_metadata: BTreeMap::new(),
        }],
        sequences: vec![Sequence {
            id: "seq-1".into(),
            name: "Animated_Edit".into(),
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
                    id: "v1".into(),
                    name: "ShotA.mov".into(),
                    media_id: "m1".into(),
                    media_path: "/Media/ShotA.mov".into(),
                    media_kind: MediaKind::Video,
                    start_frame: 0,
                    end_frame: 100,
                    source_in_frame: 0,
                    source_out_frame: 100,
                    source_fps: Rational::FPS_25,
                    source_width: 1920,
                    source_height: 1080,
                    link_group_id: Some("lg-1".into()),
                    motion: MotionTransform {
                        position_x: -0.1,
                        position_y: 0.05,
                        scale: 100.0,
                        rotation: 0.0,
                        has_keyframes: true,
                        position_keyframes: vec![
                            PointKeyframe {
                                time_sec: 0.0,
                                x: -0.1,
                                y: 0.05,
                                interpolation: Default::default(),
                            },
                            PointKeyframe {
                                time_sec: 4.0,
                                x: 0.1,
                                y: -0.05,
                                interpolation: Default::default(),
                            },
                        ],
                        scale_keyframes: vec![
                            ScalarKeyframe {
                                time_sec: 0.0,
                                value: 100.0,
                                interpolation: Default::default(),
                            },
                            ScalarKeyframe {
                                time_sec: 4.0,
                                value: 120.0,
                                interpolation: Default::default(),
                            },
                        ],
                        rotation_keyframes: vec![
                            ScalarKeyframe {
                                time_sec: 0.0,
                                value: 0.0,
                                interpolation: Default::default(),
                            },
                            ScalarKeyframe {
                                time_sec: 4.0,
                                value: 15.0,
                                interpolation: Default::default(),
                            },
                        ],
                        crop_left: 10.0,
                        crop_bottom: 5.0,
                        crop_left_keyframes: vec![
                            ScalarKeyframe {
                                time_sec: 0.0,
                                value: 10.0,
                                interpolation: Default::default(),
                            },
                            ScalarKeyframe {
                                time_sec: 4.0,
                                value: 25.0,
                                interpolation: Default::default(),
                            },
                        ],
                        crop_bottom_keyframes: vec![
                            ScalarKeyframe {
                                time_sec: 0.0,
                                value: 5.0,
                                interpolation: Default::default(),
                            },
                            ScalarKeyframe {
                                time_sec: 4.0,
                                value: 18.0,
                                interpolation: Default::default(),
                            },
                        ],
                        ..Default::default()
                    },
                    opacity: 20.0,
                    opacity_keyframes: vec![
                        ScalarKeyframe {
                            time_sec: 0.0,
                            value: 20.0,
                            interpolation: Default::default(),
                        },
                        ScalarKeyframe {
                            time_sec: 2.0,
                            value: 100.0,
                            interpolation: Default::default(),
                        },
                    ],
                    fade_in_frames: 10,
                    fade_out_frames: 12,
                    ..Default::default()
                }],
                transitions: vec![],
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
                    name: "ShotA.mov".into(),
                    media_id: "m1".into(),
                    media_path: "/Media/ShotA.mov".into(),
                    media_kind: MediaKind::Audio,
                    start_frame: 0,
                    end_frame: 100,
                    source_in_frame: 0,
                    source_out_frame: 100,
                    source_fps: Rational::FPS_25,
                    audio_channel: 1,
                    link_group_id: Some("lg-1".into()),
                    volume_db: -6.0,
                    volume_keyframes: vec![
                        ScalarKeyframe {
                            time_sec: 0.0,
                            value: -6.0,
                            interpolation: Default::default(),
                        },
                        ScalarKeyframe {
                            time_sec: 2.0,
                            value: 0.0,
                            interpolation: Default::default(),
                        },
                        ScalarKeyframe {
                            time_sec: 4.0,
                            value: -12.0,
                            interpolation: Default::default(),
                        },
                    ],
                    fade_in_frames: 15,
                    fade_out_frames: 20,
                    ..Default::default()
                }],
                transitions: vec![],
                markers: vec![],
            }],
            subtitle_tracks: Vec::new(),
            audio_buses: vec![],
            markers: vec![],
            metadata: BTreeMap::new(),
        }],
        ..Default::default()
    };

    // 1. FCPXML round-trip: position, scale, rotation, opacity, volume keyframes + video/audio fade handles!
    let fcp_path = dir.join("animated.fcpxml");
    nle_interchange::write_fcpxml_file(
        &project,
        &fcp_path,
        &ConversionOptions {
            target_format: NleFormat::FinalCutPro,
            ..Default::default()
        },
    )
    .expect("write fcpxml");
    let from_fcp = nle_interchange::read_fcpxml_file(&fcp_path).expect("read fcpxml");
    let fcp_v = &from_fcp.sequences[0].video_tracks[0].clips[0];
    let fcp_a = &from_fcp.sequences[0].audio_tracks[0].clips[0];
    assert_eq!(fcp_v.motion.position_keyframes.len(), 2);
    assert!((fcp_v.motion.position_keyframes[1].x - 0.1).abs() < 1e-3);
    assert_eq!(fcp_v.motion.rotation_keyframes.len(), 2);
    assert!((fcp_v.motion.rotation_keyframes[1].value - 15.0).abs() < 1e-2);
    assert_eq!(fcp_v.motion.crop_left_keyframes.len(), 2);
    assert!((fcp_v.motion.crop_left_keyframes[1].value - 25.0).abs() < 1e-2);
    assert_eq!(fcp_v.motion.crop_bottom_keyframes.len(), 2);
    assert!((fcp_v.motion.crop_bottom_keyframes[1].value - 18.0).abs() < 1e-2);
    assert_eq!(fcp_v.opacity_keyframes.len(), 2);
    assert!((fcp_v.opacity_keyframes[0].value - 20.0).abs() < 1e-1);
    assert_eq!(fcp_v.fade_in_frames, 10);
    assert_eq!(fcp_v.fade_out_frames, 12);
    assert!((fcp_a.volume_db - (-6.0)).abs() < 0.05);
    assert_eq!(fcp_a.volume_keyframes.len(), 3);
    assert!((fcp_a.volume_keyframes[2].value - (-12.0)).abs() < 0.05);
    assert_eq!(fcp_a.fade_in_frames, 15);
    assert_eq!(fcp_a.fade_out_frames, 20);

    // 2. FCP7 XML round-trip: position, scale, rotation, opacity, audio levels keyframes + fade transitions!
    let fcp7_path = dir.join("animated_fcp7.xml");
    nle_interchange::write_fcp7_xml_file(
        &from_fcp,
        &fcp7_path,
        &ConversionOptions {
            target_format: NleFormat::Fcp7Xml,
            ..Default::default()
        },
    )
    .expect("write fcp7");
    let from_fcp7 = nle_interchange::read_fcp7_xml_file(&fcp7_path).expect("read fcp7");
    let x_v = &from_fcp7.sequences[0].video_tracks[0].clips[0];
    let x_a = &from_fcp7.sequences[0].audio_tracks[0].clips[0];
    assert_eq!(x_v.motion.position_keyframes.len(), 2);
    assert_eq!(x_v.motion.rotation_keyframes.len(), 2);
    assert_eq!(x_v.motion.crop_left_keyframes.len(), 2);
    assert!((x_v.motion.crop_left_keyframes[1].value - 25.0).abs() < 1e-2);
    assert_eq!(x_v.motion.crop_bottom_keyframes.len(), 2);
    assert!((x_v.motion.crop_bottom_keyframes[1].value - 18.0).abs() < 1e-2);
    assert_eq!(x_v.opacity_keyframes.len(), 2);
    assert_eq!(x_a.volume_keyframes.len(), 3);
    assert!((x_a.volume_keyframes[2].value - (-12.0)).abs() < 0.1);
    assert_eq!(from_fcp7.sequences[0].audio_tracks[0].transitions.len(), 2);

    // 3. OTIO round-trip preserves all keyframe curves, volume, and fade handles!
    let otio_path = dir.join("animated.otio");
    nle_interchange::write_otio_file(
        &from_fcp,
        &otio_path,
        &ConversionOptions {
            target_format: NleFormat::OpenTimelineIo,
            ..Default::default()
        },
    )
    .expect("write otio");
    let from_otio = nle_interchange::read_otio_file(&otio_path).expect("read otio");
    assert_eq!(
        from_otio.sequences[0].video_tracks[0].clips[0]
            .opacity_keyframes
            .len(),
        2
    );
    assert_eq!(
        from_otio.sequences[0].video_tracks[0].clips[0]
            .motion
            .crop_left_keyframes
            .len(),
        2
    );
    assert_eq!(
        from_otio.sequences[0].audio_tracks[0].clips[0]
            .volume_keyframes
            .len(),
        3
    );
    assert_eq!(
        from_otio.sequences[0].audio_tracks[0].clips[0].fade_in_frames,
        15
    );

    // 4. FCPXML -> Resolve .drp preserves ALL keyframe curves (Position, Scale, Rotation, Opacity, Volume)
    //    AND native Filter 72 / Filter 124 video & audio fade handles!
    let drp_path = dir.join("from_fcp.drp");
    nle_resolve::write_drp_file(&from_fcp, &drp_path, &ConversionOptions::default())
        .expect("write drp");
    let from_drp = nle_resolve::read_drp_file(&drp_path).expect("read drp");
    let drp_v = &from_drp.sequences[0].video_tracks[0].clips[0];
    let drp_a = &from_drp.sequences[0].audio_tracks[0].clips[0];
    assert_eq!(drp_v.motion.position_keyframes.len(), 2);
    assert!((drp_v.motion.position_keyframes[1].x - 0.1).abs() < 1e-3);
    assert_eq!(drp_v.motion.rotation_keyframes.len(), 2);
    assert!((drp_v.motion.rotation_keyframes[1].value - 15.0).abs() < 1e-2);
    assert_eq!(drp_v.motion.crop_left_keyframes.len(), 2);
    assert!((drp_v.motion.crop_left_keyframes[1].value - 25.0).abs() < 1e-2);
    assert_eq!(drp_v.motion.crop_bottom_keyframes.len(), 2);
    assert!((drp_v.motion.crop_bottom_keyframes[1].value - 18.0).abs() < 1e-2);
    assert_eq!(drp_v.opacity_keyframes.len(), 2);
    assert!((drp_v.opacity_keyframes[0].value - 20.0).abs() < 1e-1);
    assert_eq!(drp_v.fade_in_frames, 10);
    assert_eq!(drp_v.fade_out_frames, 12);
    assert!((drp_a.volume_db - (-6.0)).abs() < 0.05);
    assert_eq!(drp_a.volume_keyframes.len(), 3);
    assert!((drp_a.volume_keyframes[2].value - (-12.0)).abs() < 0.05);
    assert_eq!(drp_a.fade_in_frames, 15);
    assert_eq!(drp_a.fade_out_frames, 20);

    // 5. Resolve .drp -> Premiere .prproj -> readback preserves ALL keyframe curves including
    //    native Internal Volume Stereo audio keyframes AND head/tail fade transitions!
    let pr_path = dir.join("from_drp.prproj");
    let pr_report = nle_premiere::write_prproj_file(
        &from_drp,
        &pr_path,
        &ConversionOptions {
            target_format: NleFormat::PremierePro,
            ..Default::default()
        },
    )
    .expect("write prproj");
    assert!(
        !pr_report
            .messages
            .iter()
            .any(|m| m.code == "CLIP_VOLUME_NOT_WRITTEN"),
        "Premiere should write clip volume natively without warning"
    );
    let from_pr = nle_premiere::read_prproj_file(&pr_path).expect("read prproj");
    let pr_v = &from_pr.sequences[0].video_tracks[0].clips[0];
    let pr_a = &from_pr.sequences[0].audio_tracks[0].clips[0];
    assert_eq!(pr_v.motion.position_keyframes.len(), 2);
    assert!((pr_v.motion.position_keyframes[1].x - 0.1).abs() < 1e-3);
    assert_eq!(pr_v.motion.rotation_keyframes.len(), 2);
    assert!((pr_v.motion.rotation_keyframes[1].value - 15.0).abs() < 1e-2);
    assert_eq!(pr_v.motion.crop_left_keyframes.len(), 2);
    assert!((pr_v.motion.crop_left_keyframes[1].value - 25.0).abs() < 1e-2);
    assert_eq!(pr_v.motion.crop_bottom_keyframes.len(), 2);
    assert!((pr_v.motion.crop_bottom_keyframes[1].value - 18.0).abs() < 1e-2);
    assert_eq!(pr_v.opacity_keyframes.len(), 2);
    assert!((pr_v.opacity_keyframes[0].value - 20.0).abs() < 1e-1);
    assert!((pr_a.volume_db - (-6.0)).abs() < 0.05);
    assert_eq!(pr_a.volume_keyframes.len(), 3);
    assert!((pr_a.volume_keyframes[2].value - (-12.0)).abs() < 0.05);
    assert_eq!(from_pr.sequences[0].video_tracks[0].transitions.len(), 2);
    assert_eq!(from_pr.sequences[0].audio_tracks[0].transitions.len(), 2);

    let _ = std::fs::remove_dir_all(&dir);
}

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
fn bidirectional_premiere_resolve_time_remapping_flip_pan_and_pitch() {
    use nle_core::{
        AlphaMode, Clip, ConversionOptions, DataLevels, MediaAsset, MediaKind, MotionTransform,
        NleFormat, Project, Rational, ScalarKeyframe, Sequence, SequenceKind, SpeedKeyframe, Track,
        TrackKind,
    };
    use std::collections::BTreeMap;

    let dir = std::env::temp_dir().join("aagedal_nle_pr_drp_ramp_flip_pan_pitch");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");

    let source_project = Project {
        name: "BiDirPremiereResolve".into(),
        source_format: NleFormat::PremierePro,
        media_assets: vec![MediaAsset {
            id: "m1".into(),
            name: "Hero.mov".into(),
            path: "/Media/Hero.mov".into(),
            proxy_path: None,
            audio_stream_channels: Vec::new(),
            audio_track_mappings: Vec::new(),
            media_kind: MediaKind::Video,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 500,
            source_tc_frame: 0,
            source_tc_string: "00:00:00:00".into(),
            audio_channels: 2,
            audio_sample_rate: 48_000,
            color_space: None,
            video_codec: None,
            audio_codec: None,
            alpha_mode: AlphaMode::Default,
            data_levels: DataLevels::Auto,
            pixel_aspect_ratio: None,
            rotation_deg: None,
            label_name: None,
            label_preset_index: None,
            mark_in: None,
            mark_out: None,
            markers: Vec::new(),
            metadata: BTreeMap::new(),
            custom_metadata: BTreeMap::new(),
        }],
        sequences: vec![Sequence {
            id: "s1".into(),
            name: "MainEdit".into(),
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
                clips: vec![
                    Clip {
                        id: "v1".into(),
                        name: "RampedFlipH.mov".into(),
                        media_id: "m1".into(),
                        media_path: "/Media/Hero.mov".into(),
                        media_kind: MediaKind::Video,
                        start_frame: 0,
                        end_frame: 100,
                        source_in_frame: 25,
                        source_out_frame: 150,
                        source_fps: Rational::FPS_25,
                        source_width: 1920,
                        source_height: 1080,
                        speed_percent: 125.0,
                        speed_keyframes: vec![
                            SpeedKeyframe::linear(0.0, 1.0),
                            SpeedKeyframe::linear(2.0, 2.0),
                            SpeedKeyframe::linear(4.0, 6.0),
                        ],
                        motion: MotionTransform {
                            flip_h: true,
                            ..Default::default()
                        },
                        ..Default::default()
                    },
                    Clip {
                        id: "v2".into(),
                        name: "FlipV.mov".into(),
                        media_id: "m1".into(),
                        media_path: "/Media/Hero.mov".into(),
                        media_kind: MediaKind::Video,
                        start_frame: 100,
                        end_frame: 150,
                        source_in_frame: 0,
                        source_out_frame: 50,
                        source_fps: Rational::FPS_25,
                        source_width: 1920,
                        source_height: 1080,
                        motion: MotionTransform {
                            flip_v: true,
                            ..Default::default()
                        },
                        ..Default::default()
                    },
                ],
                transitions: vec![],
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
                clips: vec![
                    Clip {
                        id: "a1".into(),
                        name: "Dialogue.mov".into(),
                        media_id: "m1".into(),
                        media_path: "/Media/Hero.mov".into(),
                        media_kind: MediaKind::Audio,
                        start_frame: 0,
                        end_frame: 50,
                        source_in_frame: 0,
                        source_out_frame: 50,
                        source_fps: Rational::FPS_25,
                        audio_channel: 1,
                        volume_db: -3.5,
                        pan: -35.0,
                        pitch_semitones: 2.0,
                        ..Default::default()
                    },
                    Clip {
                        id: "a2".into(),
                        name: "Whoosh.mov".into(),
                        media_id: "m1".into(),
                        media_path: "/Media/Hero.mov".into(),
                        media_kind: MediaKind::Audio,
                        start_frame: 50,
                        end_frame: 150,
                        source_in_frame: 25,
                        source_out_frame: 125,
                        source_fps: Rational::FPS_25,
                        audio_channel: 1,
                        pan: -80.0,
                        pan_keyframes: vec![
                            ScalarKeyframe {
                                time_sec: 0.0,
                                value: -80.0,
                                interpolation: Default::default(),
                            },
                            ScalarKeyframe {
                                time_sec: 2.0,
                                value: 0.0,
                                interpolation: Default::default(),
                            },
                            ScalarKeyframe {
                                time_sec: 4.0,
                                value: 80.0,
                                interpolation: Default::default(),
                            },
                        ],
                        pitch_semitones: -3.5,
                        ..Default::default()
                    },
                ],
                transitions: vec![],
                markers: vec![],
            }],
            subtitle_tracks: Vec::new(),
            audio_buses: vec![],
            markers: vec![],
            metadata: BTreeMap::new(),
        }],
        ..Default::default()
    };

    // 1. Write initial Premiere Pro .prproj
    let pr1_path = dir.join("step1.prproj");
    nle_premiere::write_prproj_file(
        &source_project,
        &pr1_path,
        &ConversionOptions {
            target_format: NleFormat::PremierePro,
            ..Default::default()
        },
    )
    .expect("write initial .prproj");

    // 2. Read Premiere .prproj -> write DaVinci Resolve .drp
    let parsed_pr1 = nle_premiere::read_prproj_file(&pr1_path).expect("read initial .prproj");
    let drp_path = dir.join("step2.drp");
    nle_resolve::write_drp_file(
        &parsed_pr1,
        &drp_path,
        &ConversionOptions {
            target_format: NleFormat::DaVinciResolve,
            ..Default::default()
        },
    )
    .expect("write .drp from .prproj");

    // 3. Read Resolve .drp -> verify all attributes survived PR -> DRP
    let parsed_drp = nle_resolve::read_drp_file(&drp_path).expect("read .drp");
    let drp_seq = &parsed_drp.sequences[0];
    let drp_v1 = &drp_seq.video_tracks[0].clips[0];
    assert!(drp_v1.motion.flip_h && !drp_v1.motion.flip_v);
    assert_eq!(drp_v1.speed_keyframes.len(), 3);
    assert!((drp_v1.speed_keyframes[0].source_sec - 1.0).abs() < 1e-3);
    assert!((drp_v1.speed_keyframes[1].source_sec - 2.0).abs() < 1e-3);
    assert!((drp_v1.speed_keyframes[2].source_sec - 6.0).abs() < 1e-3);
    let drp_v2 = &drp_seq.video_tracks[0].clips[1];
    assert!(!drp_v2.motion.flip_h && drp_v2.motion.flip_v);
    let drp_a1 = &drp_seq.audio_tracks[0].clips[0];
    assert!((drp_a1.pan - (-35.0)).abs() < 1e-3);
    assert!((drp_a1.pitch_semitones - 2.0).abs() < 1e-3);
    let drp_a2 = &drp_seq.audio_tracks[0].clips[1];
    assert_eq!(drp_a2.pan_keyframes.len(), 3);
    assert!((drp_a2.pan_keyframes[0].value - (-80.0)).abs() < 1e-3);
    assert!((drp_a2.pan_keyframes[2].value - 80.0).abs() < 1e-3);
    assert!((drp_a2.pitch_semitones - (-3.5)).abs() < 1e-3);

    // 4. Write back to Premiere Pro .prproj -> re-read and verify DRP -> PR parity!
    let pr2_path = dir.join("step3_back.prproj");
    nle_premiere::write_prproj_file(
        &parsed_drp,
        &pr2_path,
        &ConversionOptions {
            target_format: NleFormat::PremierePro,
            ..Default::default()
        },
    )
    .expect("write .prproj from .drp");

    let parsed_pr2 = nle_premiere::read_prproj_file(&pr2_path).expect("read round-tripped .prproj");
    let pr2_seq = &parsed_pr2.sequences[0];
    let pr2_v1 = &pr2_seq.video_tracks[0].clips[0];
    assert!(pr2_v1.motion.flip_h && !pr2_v1.motion.flip_v);
    assert!(pr2_v1.effects.is_empty());
    assert_eq!(pr2_v1.speed_keyframes.len(), 3);
    assert!((pr2_v1.speed_keyframes[0].source_sec - 1.0).abs() < 1e-3);
    assert!((pr2_v1.speed_keyframes[1].source_sec - 2.0).abs() < 1e-3);
    assert!((pr2_v1.speed_keyframes[2].source_sec - 6.0).abs() < 1e-3);
    let pr2_v2 = &pr2_seq.video_tracks[0].clips[1];
    assert!(!pr2_v2.motion.flip_h && pr2_v2.motion.flip_v);
    let pr2_a1 = &pr2_seq.audio_tracks[0].clips[0];
    assert!(pr2_a1.effects.is_empty());
    assert!((pr2_a1.volume_db - (-3.5)).abs() < 0.05);
    assert!((pr2_a1.pan - (-35.0)).abs() < 1e-3);
    assert!((pr2_a1.pitch_semitones - 2.0).abs() < 1e-3);
    let pr2_a2 = &pr2_seq.audio_tracks[0].clips[1];
    assert!(pr2_a2.effects.is_empty());
    assert_eq!(pr2_a2.pan_keyframes.len(), 3);
    assert!((pr2_a2.pan_keyframes[0].value - (-80.0)).abs() < 1e-3);
    assert!((pr2_a2.pan_keyframes[1].value - 0.0).abs() < 1e-3);
    assert!((pr2_a2.pan_keyframes[2].value - 80.0).abs() < 1e-3);
    assert!((pr2_a2.pitch_semitones - (-3.5)).abs() < 1e-3);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn roundtrips_tracked_masks_negative_wall_masks_censoring_fx_and_ofx_across_all_nles() {
    use nle_core::{
        AiMaskKind, AiMaskPrompt, AlphaMode, Clip, DataLevels, EffectCategory, EffectInstance,
        EffectParameter, MaskBlendMode, MaskGeometry, MaskKeyframe, MaskLayer, MediaAsset,
        MediaKind, Project, Rational, Sequence, SequenceKind, Track, TrackKind,
    };
    use std::collections::BTreeMap;

    let dir = std::env::temp_dir().join("aagedal_nle_masks_e2e_test");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");

    // Build a project with:
    // - Clip 1: Gaussian Blur with a manually-keyframed Ellipse face mask (Add)
    //           + a 4-corner perspective Quad wall mask (Subtract via Intersect+Inverted)
    // - Clip 2: Mosaic with a 3×3 homography-tracked Ellipse mask + AI Object Mask
    // - Clip 3: Third-party Redact Anonymizer (OFX) with parameters + Subtract wall mask
    let homography_t1 = [1.05, 0.02, 0.08, -0.01, 0.98, -0.04, 0.0, 0.0, 1.0];
    let project = Project {
        name: "Masks_And_Tracking_E2E".into(),
        source_format: NleFormat::PremierePro,
        media_assets: vec![MediaAsset {
            id: "m1".into(),
            name: "FaceTrack_Sample.MOV".into(),
            path: "/Media/FaceTrack_Sample.MOV".into(),
            proxy_path: None,
            audio_stream_channels: Vec::new(),
            audio_track_mappings: Vec::new(),
            media_kind: MediaKind::Video,
            width: 3840,
            height: 2160,
            frame_rate: Rational::FPS_50,
            duration_frames: 2000,
            source_tc_frame: 0,
            source_tc_string: "00:00:00:00".into(),
            audio_channels: 2,
            audio_sample_rate: 48_000,
            color_space: None,
            video_codec: Some("hvc1".into()),
            audio_codec: Some("Linear PCM".into()),
            alpha_mode: AlphaMode::Default,
            data_levels: DataLevels::Auto,
            pixel_aspect_ratio: None,
            rotation_deg: None,
            label_name: None,
            label_preset_index: None,
            mark_in: None,
            mark_out: None,
            markers: Vec::new(),
            metadata: BTreeMap::new(),
            custom_metadata: BTreeMap::new(),
        }],
        sequences: vec![Sequence {
            id: "seq-mask".into(),
            name: "MaskSeq".into(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_50,
            duration_frames: 600,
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
                clips: vec![
                    Clip {
                        id: "c-blur".into(),
                        name: "FaceTrack_Sample.MOV".into(),
                        media_id: "m1".into(),
                        media_path: "/Media/FaceTrack_Sample.MOV".into(),
                        media_kind: MediaKind::Video,
                        start_frame: 0,
                        end_frame: 200,
                        source_in_frame: 100,
                        source_out_frame: 300,
                        source_fps: Rational::FPS_50,
                        source_width: 3840,
                        source_height: 2160,
                        effects: vec![EffectInstance {
                            id: "fx-blur".into(),
                            match_name: "AE.Impact_Blur_FX".into(),
                            display_name: "Gaussian Blur".into(),
                            category: EffectCategory::Blur,
                            media_kind: TrackKind::Video,
                            enabled: true,
                            is_intrinsic: false,
                            is_animated: true,
                            parameters: vec![EffectParameter {
                                id: "3".into(),
                                name: "Amount".into(),
                                value: "24".into(),
                                is_animated: false,
                            }],
                            masks: vec![
                                MaskLayer {
                                    name: "Face".into(),
                                    blend_mode: MaskBlendMode::Add,
                                    inverted: false,
                                    enabled: true,
                                    opacity: 100.0,
                                    feather: 0.01,
                                    expansion: 0.0,
                                    geometry: MaskGeometry::Ellipse {
                                        center_x: 0.35,
                                        center_y: 0.30,
                                        radius_x: 0.06,
                                        radius_y: 0.12,
                                        rotation_deg: -3.0,
                                    },
                                    keyframes: vec![
                                        MaskKeyframe {
                                            time_sec: 0.0,
                                            center_x: 0.35,
                                            center_y: 0.30,
                                            radius_x: 0.06,
                                            radius_y: 0.12,
                                            rotation_deg: -3.0,
                                            feather: Some(0.01),
                                            homography: None,
                                        },
                                        MaskKeyframe {
                                            time_sec: 2.0,
                                            center_x: 0.62,
                                            center_y: 0.34,
                                            radius_x: 0.08,
                                            radius_y: 0.15,
                                            rotation_deg: 5.0,
                                            feather: Some(0.01),
                                            homography: None,
                                        },
                                    ],
                                },
                                MaskLayer {
                                    name: "Wall".into(),
                                    blend_mode: MaskBlendMode::Intersect,
                                    inverted: true, // Equivalent to Subtract!
                                    enabled: true,
                                    opacity: 100.0,
                                    feather: 0.005,
                                    expansion: 0.0,
                                    geometry: MaskGeometry::Quad {
                                        corners: [
                                            (0.52, 0.22),
                                            (0.84, 0.17),
                                            (0.83, 0.78),
                                            (0.50, 0.77),
                                        ],
                                    },
                                    keyframes: Vec::new(),
                                },
                            ],
                        }],
                        ..Default::default()
                    },
                    Clip {
                        id: "c-mosaic".into(),
                        name: "FaceTrack_Sample.MOV".into(),
                        media_id: "m1".into(),
                        media_path: "/Media/FaceTrack_Sample.MOV".into(),
                        media_kind: MediaKind::Video,
                        start_frame: 200,
                        end_frame: 400,
                        source_in_frame: 100,
                        source_out_frame: 300,
                        source_fps: Rational::FPS_50,
                        source_width: 3840,
                        source_height: 2160,
                        effects: vec![EffectInstance {
                            id: "fx-mos".into(),
                            match_name: "AE.Impact_Mosaic_FX".into(),
                            display_name: "Mosaic".into(),
                            category: EffectCategory::Stylize,
                            media_kind: TrackKind::Video,
                            enabled: true,
                            is_intrinsic: false,
                            is_animated: true,
                            parameters: vec![EffectParameter {
                                id: "4".into(),
                                name: "Num. Tiles".into(),
                                value: "48".into(),
                                is_animated: false,
                            }],
                            masks: vec![
                                MaskLayer {
                                    name: "HomographyFace".into(),
                                    blend_mode: MaskBlendMode::Add,
                                    inverted: false,
                                    enabled: true,
                                    opacity: 100.0,
                                    feather: 0.008,
                                    expansion: 0.0,
                                    geometry: MaskGeometry::Ellipse {
                                        center_x: 0.40,
                                        center_y: 0.35,
                                        radius_x: 0.07,
                                        radius_y: 0.11,
                                        rotation_deg: 0.0,
                                    },
                                    keyframes: vec![
                                        MaskKeyframe {
                                            time_sec: 0.0,
                                            center_x: 0.40,
                                            center_y: 0.35,
                                            radius_x: 0.07,
                                            radius_y: 0.11,
                                            rotation_deg: 0.0,
                                            feather: Some(0.008),
                                            homography: Some([
                                                1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0,
                                            ]),
                                        },
                                        MaskKeyframe {
                                            time_sec: 1.0,
                                            center_x: 0.48,
                                            center_y: 0.31,
                                            radius_x: 0.073,
                                            radius_y: 0.108,
                                            rotation_deg: -1.0,
                                            feather: Some(0.008),
                                            homography: Some(homography_t1),
                                        },
                                    ],
                                },
                                MaskLayer {
                                    name: "Object Mask".into(),
                                    blend_mode: MaskBlendMode::Add,
                                    inverted: false,
                                    enabled: true,
                                    opacity: 100.0,
                                    feather: 0.0,
                                    expansion: 0.0,
                                    geometry: MaskGeometry::AiMask {
                                        ai_kind: AiMaskKind::ObjectMask,
                                        prompts: vec![AiMaskPrompt {
                                            time_sec: 0.5,
                                            x: 0.28,
                                            y: 0.57,
                                            positive: true,
                                        }],
                                        subject_hint: None,
                                    },
                                    keyframes: Vec::new(),
                                },
                            ],
                        }],
                        ..Default::default()
                    },
                    Clip {
                        id: "c-redact".into(),
                        name: "FaceTrack_Sample.MOV".into(),
                        media_id: "m1".into(),
                        media_path: "/Media/FaceTrack_Sample.MOV".into(),
                        media_kind: MediaKind::Video,
                        start_frame: 400,
                        end_frame: 600,
                        source_in_frame: 100,
                        source_out_frame: 300,
                        source_fps: Rational::FPS_50,
                        source_width: 3840,
                        source_height: 2160,
                        effects: vec![EffectInstance {
                            id: "fx-redact".into(),
                            match_name: "me.aagedal.ofx.MultiLayerAnonymizer".into(),
                            display_name: "Redact Anonymizer".into(),
                            category: EffectCategory::Plugin,
                            media_kind: TrackKind::Video,
                            enabled: true,
                            is_intrinsic: false,
                            is_animated: false,
                            parameters: vec![
                                EffectParameter {
                                    id: "blurRadius".into(),
                                    name: "Blur Radius".into(),
                                    value: "35".into(),
                                    is_animated: false,
                                },
                                EffectParameter {
                                    id: "frostedGlass".into(),
                                    name: "Frosted Glass".into(),
                                    value: "true".into(),
                                    is_animated: false,
                                },
                            ],
                            masks: vec![MaskLayer {
                                name: "WallMask".into(),
                                blend_mode: MaskBlendMode::Subtract,
                                inverted: false,
                                enabled: true,
                                opacity: 100.0,
                                feather: 0.0,
                                expansion: 0.0,
                                geometry: MaskGeometry::Quad {
                                    corners: [
                                        (0.55, 0.25),
                                        (0.85, 0.25),
                                        (0.85, 0.75),
                                        (0.55, 0.75),
                                    ],
                                },
                                keyframes: Vec::new(),
                            }],
                        }],
                        ..Default::default()
                    },
                ],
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

    // 1. Apply effect decisions -> verify AI Mask triggers a review marker while Blur/Mosaic stay enabled!
    let mut mapped_for_drp = project.clone();
    let plan = analyze_project_effects(&mapped_for_drp, &[], NleFormat::DaVinciResolve);
    let summary = apply_effect_decisions(
        &mut mapped_for_drp,
        &plan,
        &UserEffectDecisions::default(),
        true,
    );
    assert!(summary.markers_injected >= 1);
    assert!(
        mapped_for_drp.sequences[0]
            .markers
            .iter()
            .any(|m| m.name.contains("AI Mask") && m.comment.contains("0.28,0.57"))
    );

    // 2. Write DaVinci Resolve .drp & re-read -> verify Power Windows, Subtract flag, tracking, homography, & third-party OFX!
    let drp_path = dir.join("masks.drp");
    nle_resolve::write_drp_file(&project, &drp_path, &ConversionOptions::default())
        .expect("write masks.drp");
    let from_drp = nle_resolve::read_drp_file(&drp_path).expect("read masks.drp");
    let drp_clips = &from_drp.sequences[0].video_tracks[0].clips;
    assert_eq!(drp_clips.len(), 3);

    // Clip 1: Gaussian Blur + tracked Circle (Add) + Quad wall mask (Subtract!)
    let blur_fx = &drp_clips[0].effects[0];
    assert_eq!(
        blur_fx.match_name,
        "com.blackmagicdesign.resolvefx.gaussianblur"
    );
    assert_eq!(blur_fx.masks.len(), 2);
    assert_eq!(blur_fx.masks[0].blend_mode, MaskBlendMode::Add);
    assert_eq!(blur_fx.masks[0].keyframes.len(), 2);
    assert!((blur_fx.masks[0].keyframes[0].center_x - 0.35).abs() < 0.01);
    assert!((blur_fx.masks[0].keyframes[1].center_x - 0.62).abs() < 0.01);
    assert_eq!(blur_fx.masks[1].blend_mode, MaskBlendMode::Subtract);
    assert!(!blur_fx.masks[1].inverted);
    assert!(matches!(
        blur_fx.masks[1].geometry,
        MaskGeometry::Quad { .. }
    ));

    // Clip 2: Mosaic Blur + Cloud-Tracker 3×3 homography keyframes!
    let mos_fx = &drp_clips[1].effects[0];
    assert_eq!(
        mos_fx.match_name,
        "com.blackmagicdesign.resolvefx.mosaicblur"
    );
    assert_eq!(mos_fx.masks.len(), 1);
    assert_eq!(mos_fx.masks[0].keyframes.len(), 2);
    assert!(mos_fx.masks[0].keyframes[1].homography.is_some());
    assert!((mos_fx.masks[0].keyframes[1].center_x - 0.50).abs() < 0.05);

    // Clip 3: Third-party Redact Anonymizer OFX (lowercased ID) + translated params + Subtract Quad!
    let red_fx = &drp_clips[2].effects[0];
    assert_eq!(red_fx.match_name, "me.aagedal.ofx.multilayeranonymizer");
    assert!(red_fx.parameters.iter().any(|p| p.name == "blurRadius"));
    assert!(
        red_fx
            .parameters
            .iter()
            .any(|p| p.name == "frostedGlass" && p.value == "true")
    );
    assert_eq!(red_fx.masks.len(), 1);
    assert_eq!(red_fx.masks[0].blend_mode, MaskBlendMode::Subtract);

    // 3. Write Premiere .prproj from Resolve IR & re-read -> verify AEMask2 Path, Tracker, BlendMode=Subtract, Impact Blur/Mosaic!
    let pr_path = dir.join("from_drp.prproj");
    nle_premiere::write_prproj_file(
        &from_drp,
        &pr_path,
        &ConversionOptions {
            target_format: NleFormat::PremierePro,
            ..Default::default()
        },
    )
    .expect("write from_drp.prproj");
    let from_pr = nle_premiere::read_prproj_file(&pr_path).expect("read from_drp.prproj");
    let pr_clips = &from_pr.sequences[0].video_tracks[0].clips;
    let pr_blur = &pr_clips[0].effects[0];
    assert_eq!(pr_blur.match_name, "AE.Impact_Blur_FX");
    assert_eq!(pr_blur.masks.len(), 2);
    assert_eq!(pr_blur.masks[0].blend_mode, MaskBlendMode::Add);
    assert_eq!(pr_blur.masks[0].keyframes.len(), 2);
    assert!((pr_blur.masks[0].keyframes[1].center_x - 0.62).abs() < 0.02);
    assert_eq!(pr_blur.masks[1].blend_mode, MaskBlendMode::Subtract);
    let pr_mos = &pr_clips[1].effects[0];
    assert_eq!(pr_mos.match_name, "AE.Impact_Mosaic_FX");
    assert_eq!(pr_mos.masks.len(), 1);
    assert_eq!(pr_mos.masks[0].keyframes.len(), 2);
    assert!(pr_mos.masks[0].keyframes[1].homography.is_some());

    // 4. Write FCPXML .fcpxml & re-read -> verify <filter-video-mask>, blendMode="subtract", & tracked keyframes!
    let fcpxml_path = dir.join("from_pr.fcpxml");
    nle_interchange::write_fcpxml_file(
        &from_pr,
        &fcpxml_path,
        &ConversionOptions {
            target_format: NleFormat::FinalCutPro,
            ..Default::default()
        },
    )
    .expect("write from_pr.fcpxml");
    let from_fcp = nle_interchange::read_fcpxml_file(&fcpxml_path).expect("read from_pr.fcpxml");
    let fcp_blur = &from_fcp.sequences[0].video_tracks[0].clips[0].effects[0];
    assert_eq!(fcp_blur.masks.len(), 2);
    assert_eq!(fcp_blur.masks[0].blend_mode, MaskBlendMode::Add);
    assert_eq!(fcp_blur.masks[0].keyframes.len(), 2);
    assert!((fcp_blur.masks[0].keyframes[1].center_x - 0.62).abs() < 0.02);
    assert_eq!(fcp_blur.masks[1].blend_mode, MaskBlendMode::Subtract);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn roundtrips_titles_subtitles_and_adjustment_layers_across_resolve_premiere_and_fcpxml() {
    use nle_core::{
        Clip, ClipSourceKind, ConversionOptions, LumetriData, MediaAsset, MediaKind, NleFormat,
        Project, Rational, Sequence, SequenceKind, SubtitleCue, SubtitleTrack, TextAlignment,
        TextStyle, TitleData, TitleKind, Track, TrackKind,
    };
    use std::collections::BTreeMap;

    let dir = std::env::temp_dir().join("aagedal_titles_subs_adj_e2e");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let project = Project {
        name: "TitlesSubsAdj".into(),
        source_format: NleFormat::DaVinciResolve,
        source_path: None,
        color_config: Default::default(),
        scale_to_frame_size: true,
        bins: Vec::new(),
        media_assets: vec![MediaAsset {
            id: "m1".into(),
            name: "Interview.mxf".into(),
            path: "/Media/Interview.mxf".into(),
            proxy_path: None,
            audio_stream_channels: Vec::new(),
            audio_track_mappings: Vec::new(),
            media_kind: MediaKind::Video,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_50,
            duration_frames: 2000,
            source_tc_frame: 0,
            source_tc_string: "00:00:00:00".into(),
            audio_channels: 2,
            audio_sample_rate: 48_000,
            color_space: None,
            video_codec: Some("avc1".into()),
            audio_codec: Some("Linear PCM".into()),
            alpha_mode: Default::default(),
            data_levels: Default::default(),
            pixel_aspect_ratio: None,
            rotation_deg: None,
            label_name: None,
            label_preset_index: None,
            mark_in: None,
            mark_out: None,
            markers: Vec::new(),
            metadata: BTreeMap::new(),
            custom_metadata: BTreeMap::new(),
        }],
        sequences: vec![Sequence {
            id: "seq-1".into(),
            name: "Main_Timeline".into(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_50,
            duration_frames: 600,
            start_tc_frame: 180_000,
            mark_in: None,
            mark_out: None,
            video_tracks: vec![
                Track {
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
                        name: "Interview.mxf".into(),
                        media_id: "m1".into(),
                        media_path: "/Media/Interview.mxf".into(),
                        media_kind: MediaKind::Video,
                        start_frame: 0,
                        end_frame: 600,
                        source_in_frame: 0,
                        source_out_frame: 600,
                        source_fps: Rational::FPS_50,
                        source_width: 1920,
                        source_height: 1080,
                        ..Default::default()
                    }],
                    transitions: Vec::new(),
                    markers: Vec::new(),
                },
                Track {
                    index: 2,
                    kind: TrackKind::Video,
                    name: "Adjustment Layer".into(),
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
                        id: "adj-1".into(),
                        name: "Adjustment Clip".into(),
                        source_kind: ClipSourceKind::AdjustmentLayer,
                        start_frame: 100,
                        end_frame: 400,
                        source_in_frame: 0,
                        source_out_frame: 300,
                        source_fps: Rational::FPS_50,
                        source_width: 1920,
                        source_height: 1080,
                        opacity: 65.0,
                        lumetri_effects: vec![LumetriData {
                            order: 0,
                            display_name: "Lumetri Color".into(),
                            contrast: Some(25.0),
                            saturation: Some(120.0),
                            ..Default::default()
                        }],
                        ..Default::default()
                    }],
                    transitions: Vec::new(),
                    markers: Vec::new(),
                },
                Track {
                    index: 3,
                    kind: TrackKind::Video,
                    name: "Titles".into(),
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
                    clips: vec![
                        Clip {
                            id: "t-basic".into(),
                            name: "Basic Title Text".into(),
                            source_kind: ClipSourceKind::Title,
                            start_frame: 0,
                            end_frame: 200,
                            source_in_frame: 0,
                            source_out_frame: 200,
                            source_fps: Rational::FPS_50,
                            source_width: 1920,
                            source_height: 1080,
                            title_data: Some(TitleData {
                                text: "Basic Title Text".into(),
                                kind: TitleKind::Basic,
                                style: TextStyle {
                                    font_family: Some("Open Sans".into()),
                                    font_style: Some("Semibold".into()),
                                    font_size: Some(96.0),
                                    color_rgb: Some([255, 255, 255]),
                                    ..Default::default()
                                },
                            }),
                            ..Default::default()
                        },
                        Clip {
                            id: "t-fusion".into(),
                            name: "Text+ Title".into(),
                            source_kind: ClipSourceKind::Title,
                            start_frame: 250,
                            end_frame: 500,
                            source_in_frame: 0,
                            source_out_frame: 250,
                            source_fps: Rational::FPS_50,
                            source_width: 1920,
                            source_height: 1080,
                            title_data: Some(TitleData {
                                text: "Fusion Title\nLine Two æøå".into(),
                                kind: TitleKind::FusionTextPlus,
                                style: TextStyle {
                                    font_family: Some("Open Sans".into()),
                                    font_style: Some("Bold".into()),
                                    font_size: Some(72.0),
                                    color_rgb: Some([255, 255, 64]),
                                    alignment: TextAlignment::Left,
                                    position_x: Some(0.5),
                                    position_y: Some(0.25),
                                    shadow_enabled: true,
                                    ..Default::default()
                                },
                            }),
                            ..Default::default()
                        },
                    ],
                    transitions: Vec::new(),
                    markers: Vec::new(),
                },
            ],
            audio_tracks: Vec::new(),
            subtitle_tracks: vec![SubtitleTrack {
                index: 1,
                name: "ST1".into(),
                language: Some("nb-no".into()),
                enabled: true,
                locked: false,
                style: TextStyle {
                    font_family: Some("Open Sans".into()),
                    font_style: Some("Bold".into()),
                    font_size: Some(48.0),
                    color_rgb: Some([255, 255, 64]),
                    alignment: TextAlignment::Center,
                    position_x: Some(0.5),
                    position_y: Some(0.89),
                    shadow_enabled: true,
                    template_name: Some("Yellow with Solid Shadow".into()),
                    ..Default::default()
                },
                cues: vec![
                    SubtitleCue {
                        id: "sub-1".into(),
                        start_frame: 46,
                        end_frame: 94,
                        text: "Kjører på med sitt.".into(),
                        enabled: true,
                        style_override: None,
                    },
                    SubtitleCue {
                        id: "sub-2".into(),
                        start_frame: 100,
                        end_frame: 220,
                        text: "Ingen tør å stille\nkritiske spørsmål.".into(),
                        enabled: true,
                        style_override: None,
                    },
                ],
            }],
            audio_buses: Vec::new(),
            markers: Vec::new(),
            metadata: BTreeMap::new(),
        }],
        metadata: BTreeMap::new(),
        custom_metadata_schema: BTreeMap::new(),
        custom_metadata_types: BTreeMap::new(),
    };

    // 1. Write & re-read Resolve .drp
    let drp_path = dir.join("test.drp");
    nle_resolve::write_drp_file(
        &project,
        &drp_path,
        &ConversionOptions {
            target_format: NleFormat::DaVinciResolve,
            ..Default::default()
        },
    )
    .expect("write .drp");
    let from_drp = nle_resolve::read_drp_file(&drp_path).expect("read .drp");
    let dseq = &from_drp.sequences[0];
    assert_eq!(dseq.video_tracks[1].clips[0].source_kind, ClipSourceKind::AdjustmentLayer);
    assert!((dseq.video_tracks[1].clips[0].opacity - 65.0).abs() < 0.5);
    assert!(!dseq.video_tracks[1].clips[0].lumetri_effects.is_empty());
    assert_eq!(dseq.video_tracks[2].clips.len(), 2);
    assert_eq!(dseq.video_tracks[2].clips[0].source_kind, ClipSourceKind::Title);
    assert_eq!(
        dseq.video_tracks[2].clips[0]
            .title_data
            .as_ref()
            .map(|t| t.text.as_str()),
        Some("Basic Title Text")
    );
    assert_eq!(
        dseq.video_tracks[2].clips[1]
            .title_data
            .as_ref()
            .map(|t| t.text.as_str()),
        Some("Fusion Title\nLine Two æøå")
    );
    assert_eq!(dseq.subtitle_tracks.len(), 1);
    assert_eq!(dseq.subtitle_tracks[0].cues.len(), 2);
    assert_eq!(dseq.subtitle_tracks[0].cues[0].text, "Kjører på med sitt.");
    assert_eq!(
        dseq.subtitle_tracks[0].cues[1].text,
        "Ingen tør å stille\nkritiske spørsmål."
    );
    assert_eq!(
        dseq.subtitle_tracks[0].style.color_rgb,
        Some([255, 255, 64])
    );

    // 2. Convert Resolve IR -> Premiere Pro .prproj & re-read
    let pr_path = dir.join("from_drp.prproj");
    nle_premiere::write_prproj_file(
        &from_drp,
        &pr_path,
        &ConversionOptions {
            target_format: NleFormat::PremierePro,
            ..Default::default()
        },
    )
    .expect("write .prproj");
    let from_pr = nle_premiere::read_prproj_file(&pr_path).expect("read .prproj");
    let pseq = &from_pr.sequences[0];
    // Synthetic clips should NOT pollute media_assets
    assert_eq!(from_pr.media_assets.len(), 1);
    assert_eq!(pseq.video_tracks[1].clips[0].source_kind, ClipSourceKind::AdjustmentLayer);
    assert!(!pseq.video_tracks[1].clips[0].lumetri_effects.is_empty());
    assert_eq!(pseq.video_tracks[2].clips[0].source_kind, ClipSourceKind::Title);
    assert_eq!(
        pseq.video_tracks[2].clips[0]
            .title_data
            .as_ref()
            .map(|t| t.text.as_str()),
        Some("Basic Title Text")
    );
    assert_eq!(
        pseq.video_tracks[2].clips[1]
            .title_data
            .as_ref()
            .map(|t| t.text.as_str()),
        Some("Fusion Title\nLine Two æøå")
    );
    assert_eq!(pseq.subtitle_tracks.len(), 1);
    assert_eq!(pseq.subtitle_tracks[0].cues.len(), 2);
    assert_eq!(pseq.subtitle_tracks[0].cues[0].text, "Kjører på med sitt.");
    assert_eq!(
        pseq.subtitle_tracks[0].cues[1].text,
        "Ingen tør å stille\nkritiske spørsmål."
    );
    assert_eq!(
        pseq.subtitle_tracks[0].style.color_rgb,
        Some([255, 255, 64])
    );

    // 3. Convert Premiere IR -> FCPXML .fcpxml & re-read
    let fcp_path = dir.join("from_pr.fcpxml");
    nle_interchange::write_fcpxml_file(
        &from_pr,
        &fcp_path,
        &ConversionOptions {
            target_format: NleFormat::FinalCutPro,
            ..Default::default()
        },
    )
    .expect("write .fcpxml");
    let from_fcp = nle_interchange::read_fcpxml_file(&fcp_path).expect("read .fcpxml");
    let fseq = &from_fcp.sequences[0];
    assert_eq!(fseq.video_tracks[1].clips[0].source_kind, ClipSourceKind::AdjustmentLayer);
    assert_eq!(fseq.video_tracks[2].clips[0].source_kind, ClipSourceKind::Title);
    assert_eq!(
        fseq.video_tracks[2].clips[0]
            .title_data
            .as_ref()
            .map(|t| t.text.as_str()),
        Some("Basic Title Text")
    );
    assert_eq!(fseq.subtitle_tracks.len(), 1);
    assert_eq!(fseq.subtitle_tracks[0].cues.len(), 2);
    assert_eq!(fseq.subtitle_tracks[0].cues[0].text, "Kjører på med sitt.");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn kdenlive_to_resolve_premiere_fcpxml_and_roundtrip_pipeline() {
    use nle_core::{ClipSourceKind, Rational};

    let dir = std::env::temp_dir().join("aagedal_nle_e2e_kdenlive");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    // Create a realistic Kdenlive 26.x project + companion .ass subtitle sidecar
    let kdenlive_path = dir.join("Edit.kdenlive");
    let ass_path = dir.join("Edit.kdenlive.ass");
    std::fs::write(
        &ass_path,
        "[Script Info]\nPlayResX: 1920\nPlayResY: 1080\nScriptType: v4.00+\n\n\
         [V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
         Style: Default,Arial,60.00,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100.00,100.00,0.00,0.00,1,1.00,0.00,2,40,40,40,1\n\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Dialogue: 0,00:00:02.00,00:00:06.00,Default,,0,0,0,,Subtitle One\n\
         Dialogue: 0,00:00:08.00,00:00:12.00,Default,,0,0,0,,Subtitle Two\n",
    )
    .unwrap();

    let kdenlive_xml = r#"<?xml version='1.0' encoding='utf-8'?>
<mlt LC_NUMERIC="en_US.UTF-8" producer="main_bin" root="/tmp" version="7.43.0">
 <profile colorspace="709" description="HD 1080p 25 fps" display_aspect_den="9" display_aspect_num="16" frame_rate_den="1" frame_rate_num="25" height="1080" progressive="1" sample_aspect_den="1" sample_aspect_num="1" width="1920"/>
 <producer id="producer0" in="00:00:00.000" out="00:05:00.000">
  <property name="length">2147483647</property>
  <property name="resource">black</property>
  <property name="mlt_service">color</property>
  <property name="kdenlive:playlistid">black_track</property>
 </producer>
 <chain id="chain_a1" out="00:00:20.000">
  <property name="length">501</property>
  <property name="resource">/Media/Interview.mxf</property>
  <property name="mlt_service">avformat-novalidate</property>
  <property name="audio_index">1</property>
  <property name="astream">0</property>
  <property name="kdenlive:id">4</property>
  <property name="meta.media.nb_streams">2</property>
  <property name="meta.media.0.stream.type">video</property>
  <property name="meta.media.1.stream.type">audio</property>
  <property name="meta.media.1.codec.channels">1</property>
  <property name="meta.media.1.codec.sample_rate">48000</property>
  <property name="meta.media.frame_rate_num">25</property>
  <property name="meta.media.frame_rate_den">1</property>
 </chain>
 <playlist id="pl_a1_0">
  <property name="kdenlive:audio_track">1</property>
  <entry in="00:00:01.000" out="00:00:08.960" producer="chain_a1">
   <property name="kdenlive:id">4</property>
   <filter id="f_fadein" in="00:00:01.000" out="00:00:01.960">
    <property name="mlt_service">volume</property>
    <property name="kdenlive_id">fadein</property>
   </filter>
   <filter id="f_vol">
    <property name="level">00:00:01.000=0;00:00:05.000=-6</property>
    <property name="mlt_service">volume</property>
    <property name="kdenlive_id">volume</property>
   </filter>
  </entry>
 </playlist>
 <playlist id="pl_a1_1"/>
 <tractor id="tr_a1" in="00:00:00.000" out="00:00:07.960">
  <property name="kdenlive:audio_track">1</property>
  <track hide="video" producer="pl_a1_0"/>
  <track hide="video" producer="pl_a1_1"/>
 </tractor>
 <chain id="chain_v1" out="00:00:20.000">
  <property name="length">501</property>
  <property name="resource">/Media/Interview.mxf</property>
  <property name="mlt_service">avformat-novalidate</property>
  <property name="kdenlive:id">4</property>
  <property name="meta.media.width">1920</property>
  <property name="meta.media.height">1080</property>
  <property name="meta.media.frame_rate_num">25</property>
  <property name="meta.media.frame_rate_den">1</property>
 </chain>
 <chain id="chain_v2" out="00:00:12.000">
  <property name="length">301</property>
  <property name="resource">/Media/BRoll.mxf</property>
  <property name="mlt_service">avformat</property>
  <property name="kdenlive:id">5</property>
  <property name="meta.media.width">1920</property>
  <property name="meta.media.height">1080</property>
  <property name="meta.media.frame_rate_num">25</property>
  <property name="meta.media.frame_rate_den">1</property>
  <link id="link0">
   <property name="mlt_service">timeremap</property>
   <property name="pitch">0</property>
   <property name="image_mode">nearest</property>
   <property name="time_map">00:00:00.000=0;00:00:02.000=4.0;00:00:06.000=6.0</property>
  </link>
 </chain>
 <playlist id="pl_v1_0">
  <entry in="00:00:01.000" out="00:00:08.960" producer="chain_v1">
   <property name="kdenlive:id">4</property>
   <filter id="f_blur">
    <property name="mlt_service">avfilter.gblur</property>
    <property name="kdenlive_id">avfilter.gblur</property>
    <property name="av.sigma">00:00:01.000=20</property>
   </filter>
  </entry>
  <entry in="00:00:00.000" out="00:00:05.960" producer="chain_v2">
   <property name="kdenlive:id">5</property>
  </entry>
 </playlist>
 <playlist id="pl_v1_1"/>
 <tractor id="tr_v1" in="00:00:00.000" out="00:00:13.960">
  <track hide="audio" producer="pl_v1_0"/>
  <track hide="audio" producer="pl_v1_1"/>
 </tractor>
 <producer id="title1" in="00:00:00.000" out="00:00:04.960">
  <property name="length">125</property>
  <property name="mlt_service">kdenlivetitle</property>
  <property name="kdenlive:clipname">Opening Title</property>
  <property name="xmldata">&lt;kdenlivetitle duration="125" height="1080" out="124" width="1920">&lt;item type="QGraphicsTextItem">&lt;position x="500" y="400"/>&lt;content alignment="4" font="Arial" font-color="255,255,255,255" font-pixel-size="72" font-weight="700">Opening Title&lt;/content>&lt;/item>&lt;background color="0,0,0,0"/>&lt;/kdenlivetitle></property>
 </producer>
 <playlist id="pl_v2_0">
  <blank length="00:00:01.000"/>
  <entry in="00:00:00.000" out="00:00:04.960" producer="title1"/>
 </playlist>
 <playlist id="pl_v2_1"/>
 <tractor id="tr_v2" in="00:00:00.000" out="00:00:05.960">
  <track hide="audio" producer="pl_v2_0"/>
  <track hide="audio" producer="pl_v2_1"/>
 </tractor>
 <tractor id="{seq-1}" in="00:00:00.000" out="00:00:13.960">
  <property name="kdenlive:uuid">{seq-1}</property>
  <property name="kdenlive:clipname">Main Timeline</property>
  <property name="kdenlive:producer_type">17</property>
  <property name="kdenlive:maxduration">350</property>
  <property name="kdenlive:sequenceproperties.groups">[{"children":[{"data":"1:0:-1","leaf":"clip","type":"Leaf"},{"data":"0:0:-1","leaf":"clip","type":"Leaf"}],"type":"AVSplit"}]</property>
  <property name="kdenlive:sequenceproperties.guides">[{"comment":"Cut Point","pos":200,"type":3}]</property>
  <property name="kdenlive:sequenceproperties.subtitlesList">[{"file":"/stale/path/old.ass","id":0,"name":"Subtitles"}]</property>
  <track producer="producer0"/>
  <track producer="tr_a1"/>
  <track producer="tr_v1"/>
  <track producer="tr_v2"/>
  <transition id="trans_dissolve" in="00:00:07.520" out="00:00:08.480">
   <property name="a_track">0</property>
   <property name="b_track">2</property>
   <property name="mlt_service">luma</property>
   <property name="kdenlive_id">dissolve</property>
  </transition>
  <filter id="f_sub">
   <property name="mlt_service">avfilter.subtitles</property>
   <property name="internal_added">237</property>
   <property name="av.filename">Edit.kdenlive.ass</property>
  </filter>
 </tractor>
 <playlist id="main_bin">
  <property name="kdenlive:docproperties.activetimeline">{seq-1}</property>
  <entry in="00:00:00.000" out="00:00:00.000" producer="{seq-1}"/>
 </playlist>
 <tractor id="project_tr" in="00:00:00.000" out="00:00:13.960">
  <property name="kdenlive:projectTractor">1</property>
  <track in="00:00:00.000" out="00:00:13.960" producer="{seq-1}"/>
 </tractor>
</mlt>"#;
    std::fs::write(&kdenlive_path, kdenlive_xml).unwrap();

    let src_proj = nle_interchange::read_kdenlive_file(&kdenlive_path).expect("read .kdenlive");
    assert_eq!(src_proj.source_format, NleFormat::Kdenlive);
    assert_eq!(src_proj.sequences.len(), 1);
    let seq = &src_proj.sequences[0];
    assert_eq!(seq.frame_rate, Rational::FPS_25);
    assert_eq!(seq.computed_duration_frames(), 350);
    assert_eq!(seq.subtitle_tracks.len(), 1);
    assert_eq!(seq.subtitle_tracks[0].cues.len(), 2);
    assert_eq!(seq.video_tracks[1].clips[0].source_kind, ClipSourceKind::Title);

    // 1. Kdenlive -> Resolve (.drp) with recommended effect mapping
    let mut for_drp = src_proj.clone();
    let drp_plan = analyze_project_effects(&for_drp, &[], NleFormat::DaVinciResolve);
    assert!(
        drp_plan
            .effects
            .iter()
            .any(|e| e.match_name == "avfilter.gblur"
                && !e.available_targets.is_empty()),
        "expected Kdenlive avfilter.gblur rule to suggest Resolve Gaussian Blur"
    );
    apply_effect_decisions(&mut for_drp, &drp_plan, &UserEffectDecisions::default(), true);
    let drp_path = dir.join("from_kdenlive.drp");
    nle_resolve::write_drp_file(&for_drp, &drp_path, &ConversionOptions::default())
        .expect("write .drp from kdenlive");
    let from_drp = nle_resolve::read_drp_file(&drp_path).expect("re-read .drp");
    assert_eq!(from_drp.sequences[0].video_tracks[0].clips.len(), 2);
    assert_eq!(from_drp.sequences[0].video_tracks[1].clips[0].source_kind, ClipSourceKind::Title);
    assert_eq!(from_drp.sequences[0].subtitle_tracks[0].cues.len(), 2);

    // 2. Kdenlive -> Premiere (.prproj)
    let mut for_pr = src_proj.clone();
    let pr_plan = analyze_project_effects(&for_pr, &[], NleFormat::PremierePro);
    apply_effect_decisions(&mut for_pr, &pr_plan, &UserEffectDecisions::default(), true);
    let pr_path = dir.join("from_kdenlive.prproj");
    nle_premiere::write_prproj_file(
        &for_pr,
        &pr_path,
        &ConversionOptions {
            target_format: NleFormat::PremierePro,
            ..Default::default()
        },
    )
    .expect("write .prproj from kdenlive");
    let from_pr = nle_premiere::read_prproj_file(&pr_path).expect("re-read .prproj");
    assert_eq!(from_pr.sequences[0].video_tracks[0].clips.len(), 2);
    assert_eq!(from_pr.sequences[0].video_tracks[1].clips[0].source_kind, ClipSourceKind::Title);
    assert_eq!(from_pr.sequences[0].subtitle_tracks[0].cues.len(), 2);

    // 3. Premiere -> Kdenlive (.kdenlive) round-trip
    let kdenlive_out = dir.join("from_pr.kdenlive");
    nle_interchange::write_kdenlive_file(
        &from_pr,
        &kdenlive_out,
        &ConversionOptions {
            target_format: NleFormat::Kdenlive,
            ..Default::default()
        },
    )
    .expect("write .kdenlive from premiere");
    let reread_kd = nle_interchange::read_kdenlive_file(&kdenlive_out).expect("re-read .kdenlive");
    assert_eq!(reread_kd.source_format, NleFormat::Kdenlive);
    assert_eq!(reread_kd.sequences[0].video_tracks[0].clips.len(), 2);
    assert_eq!(
        reread_kd.sequences[0].video_tracks[1].clips[0].source_kind,
        ClipSourceKind::Title
    );
    assert_eq!(reread_kd.sequences[0].subtitle_tracks[0].cues.len(), 2);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn avid_media_composer_project_folder_converts_to_resolve_premiere_and_fcpxml() {
    use nle_core::{
        Clip, ClipSourceKind, ConversionOptions, EffectCategory, EffectInstance, EffectParameter,
        LumetriData, MaskBlendMode, MaskGeometry, MaskKeyframe, MaskLayer, MediaAsset, MediaKind,
        NleFormat, Project, ProjectBin, Rational, ScalarKeyframe, Sequence, SequenceKind,
        TextAlignment, TextStyle, TitleData, TitleKind, Track, TrackKind, Transition,
    };
    use nle_effects::{
        UserEffectDecisions, analyze_project_effects, apply_effect_decisions,
    };
    use std::collections::BTreeMap;

    // Verify Avid effect catalog mapping + full cross-NLE conversion pipeline for Avid projects
    // (Titles, tracked Blur Mask, Color Correction, individual mono audio track trims + volume
    // keyframes + pan, and video/audio transitions).
    let dir = std::env::temp_dir().join("aagedal_nle_avid_e2e_test");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let avid_proj = Project {
        name: "Interlaced50i_Test".into(),
        source_format: NleFormat::AvidMediaComposer,
        source_path: Some(dir.to_string_lossy().into_owned()),
        bins: vec![ProjectBin {
            id: "avid-bin-1".into(),
            name: "Main Bin".into(),
            parent_id: None,
            media_paths: vec!["/Media/732_1758.MXF".into()],
            sequence_ids: vec!["avid-seq-1".into()],
            label_name: None,
            label_preset_index: None,
            metadata: BTreeMap::new(),
            custom_metadata: BTreeMap::new(),
        }],
        media_assets: vec![MediaAsset {
            id: "avid-mob-1".into(),
            name: "732_1758".into(),
            path: "/Media/732_1758.MXF".into(),
            proxy_path: None,
            audio_stream_channels: Vec::new(),
            audio_track_mappings: Vec::new(),
            media_kind: MediaKind::Video,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 505,
            source_tc_frame: 0,
            source_tc_string: "00:00:00:00".into(),
            audio_channels: 2,
            audio_sample_rate: 48_000,
            color_space: None,
            video_codec: Some("DNxHD / AVHD".into()),
            audio_codec: Some("Linear PCM".into()),
            alpha_mode: nle_core::AlphaMode::Default,
            data_levels: nle_core::DataLevels::Auto,
            pixel_aspect_ratio: None,
            rotation_deg: None,
            label_name: None,
            label_preset_index: None,
            mark_in: None,
            mark_out: None,
            markers: Vec::new(),
            metadata: BTreeMap::new(),
            custom_metadata: BTreeMap::new(),
        }],
        sequences: vec![Sequence {
            id: "avid-seq-1".into(),
            name: "Avid Cut".into(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 160,
            start_tc_frame: 0,
            mark_in: None,
            mark_out: None,
            video_tracks: vec![
                Track {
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
                    clips: vec![
                        Clip {
                            id: "avid-v1".into(),
                            name: "732_1758".into(),
                            media_id: "avid-mob-1".into(),
                            media_path: "/Media/732_1758.MXF".into(),
                            media_kind: MediaKind::Video,
                            source_kind: ClipSourceKind::Media,
                            start_frame: 0,
                            end_frame: 80,
                            source_in_frame: 90,
                            source_out_frame: 170,
                            source_fps: Rational::FPS_25,
                            source_width: 1920,
                            source_height: 1080,
                            lumetri_effects: vec![LumetriData {
                                order: 0,
                                display_name: "Avid Color Correction".into(),
                                exposure: Some(-0.21),
                                ..Default::default()
                            }],
                            ..Default::default()
                        },
                        Clip {
                            id: "avid-v2".into(),
                            name: "732_1758".into(),
                            media_id: "avid-mob-1".into(),
                            media_path: "/Media/732_1758.MXF".into(),
                            media_kind: MediaKind::Video,
                            source_kind: ClipSourceKind::Media,
                            start_frame: 80,
                            end_frame: 160,
                            source_in_frame: 240,
                            source_out_frame: 320,
                            source_fps: Rational::FPS_25,
                            source_width: 1920,
                            source_height: 1080,
                            effects: vec![EffectInstance {
                                id: "avid-fx-1".into(),
                                match_name: "EFF_PAINT_BLUR".into(),
                                display_name: "Blur Effect".into(),
                                category: EffectCategory::Blur,
                                media_kind: TrackKind::Video,
                                enabled: true,
                                is_intrinsic: false,
                                is_animated: true,
                                parameters: vec![EffectParameter {
                                    id: "blurriness".into(),
                                    name: "Blurriness".into(),
                                    value: "20.00".into(),
                                    is_animated: false,
                                }],
                                masks: vec![MaskLayer {
                                    name: "Avid Blur Mask (Point A)".into(),
                                    blend_mode: MaskBlendMode::Add,
                                    inverted: false,
                                    enabled: true,
                                    opacity: 100.0,
                                    feather: 0.0,
                                    expansion: 0.0,
                                    geometry: MaskGeometry::Ellipse {
                                        center_x: 0.55,
                                        center_y: 0.50,
                                        radius_x: 0.12,
                                        radius_y: 0.08,
                                        rotation_deg: 0.0,
                                    },
                                    keyframes: vec![
                                        MaskKeyframe {
                                            time_sec: 0.0,
                                            center_x: 0.55,
                                            center_y: 0.50,
                                            radius_x: 0.12,
                                            radius_y: 0.08,
                                            rotation_deg: 0.0,
                                            feather: None,
                                            homography: Some([
                                                1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0,
                                            ]),
                                        },
                                        MaskKeyframe {
                                            time_sec: 1.0,
                                            center_x: 0.65,
                                            center_y: 0.45,
                                            radius_x: 0.12,
                                            radius_y: 0.08,
                                            rotation_deg: 0.0,
                                            feather: None,
                                            homography: Some([
                                                1.0, 0.0, 0.10, 0.0, 1.0, -0.05, 0.0, 0.0, 1.0,
                                            ]),
                                        },
                                    ],
                                }],
                            }],
                            ..Default::default()
                        },
                    ],
                    transitions: vec![Transition {
                        name: "Cross Dissolve".into(),
                        effect_id: "AE.ADBE Cross Dissolve".into(),
                        start_frame: 70,
                        end_frame: 90,
                        alignment: "center".into(),
                        ..Default::default()
                    }],
                    markers: vec![],
                },
                Track {
                    index: 2,
                    kind: TrackKind::Video,
                    name: "V2".into(),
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
                        id: "avid-title-1".into(),
                        name: "Hello World æøå".into(),
                        media_kind: MediaKind::Video,
                        source_kind: ClipSourceKind::Title,
                        start_frame: 25,
                        end_frame: 100,
                        source_in_frame: 0,
                        source_out_frame: 75,
                        source_fps: Rational::FPS_25,
                        source_width: 1920,
                        source_height: 1080,
                        title_data: Some(TitleData {
                            text: "Hello World æøå".into(),
                            kind: TitleKind::Basic,
                            style: TextStyle {
                                font_family: Some("Open Sans".into()),
                                font_size: Some(90.0),
                                alignment: TextAlignment::Center,
                                shadow_enabled: true,
                                ..Default::default()
                            },
                        }),
                        ..Default::default()
                    }],
                    transitions: vec![],
                    markers: vec![],
                },
            ],
            audio_tracks: vec![
                Track {
                    index: 1,
                    kind: TrackKind::Audio,
                    name: "A1".into(),
                    enabled: true,
                    locked: false,
                    muted: false,
                    solo: false,
                    audio_channels: 1,
                    output_bus_id: None,
                    extra_output_bus_ids: Vec::new(),
                    send_bus_ids: Vec::new(),
                    volume_db: 0.0,
                    pan: 0.0,
                    clips: vec![Clip {
                        id: "avid-a1".into(),
                        name: "732_1758".into(),
                        media_id: "avid-mob-1".into(),
                        media_path: "/Media/732_1758.MXF".into(),
                        media_kind: MediaKind::Audio,
                        source_kind: ClipSourceKind::Media,
                        start_frame: 0,
                        end_frame: 85,
                        source_in_frame: 90,
                        source_out_frame: 175,
                        source_fps: Rational::FPS_25,
                        audio_channel: 0,
                        volume_db: -3.68,
                        volume_keyframes: vec![
                            ScalarKeyframe {
                                time_sec: 0.4,
                                value: -11.6,
                                interpolation: Default::default(),
                            },
                            ScalarKeyframe {
                                time_sec: 2.0,
                                value: -3.68,
                                interpolation: Default::default(),
                            },
                        ],
                        ..Default::default()
                    }],
                    transitions: vec![],
                    markers: vec![],
                },
                Track {
                    index: 2,
                    kind: TrackKind::Audio,
                    name: "A2".into(),
                    enabled: true,
                    locked: false,
                    muted: false,
                    solo: false,
                    audio_channels: 1,
                    output_bus_id: None,
                    extra_output_bus_ids: Vec::new(),
                    send_bus_ids: Vec::new(),
                    volume_db: 0.0,
                    pan: 0.0,
                    clips: vec![Clip {
                        id: "avid-a2".into(),
                        name: "732_1758".into(),
                        media_id: "avid-mob-1".into(),
                        media_path: "/Media/732_1758.MXF".into(),
                        media_kind: MediaKind::Audio,
                        source_kind: ClipSourceKind::Media,
                        start_frame: 12,
                        end_frame: 80,
                        source_in_frame: 102,
                        source_out_frame: 170,
                        source_fps: Rational::FPS_25,
                        audio_channel: 1,
                        pan: 11.5,
                        ..Default::default()
                    }],
                    transitions: vec![],
                    markers: vec![],
                },
            ],
            subtitle_tracks: vec![],
            audio_buses: vec![],
            markers: vec![],
            metadata: BTreeMap::new(),
        }],
        ..Default::default()
    };

    // 1. Avid -> DaVinci Resolve (.drp)
    let mut for_drp = avid_proj.clone();
    let drp_plan = analyze_project_effects(&for_drp, &[], NleFormat::DaVinciResolve);
    assert!(
        drp_plan
            .effects
            .iter()
            .any(|e| e.match_name == "EFF_PAINT_BLUR" && !e.available_targets.is_empty()),
        "expected Avid EFF_PAINT_BLUR rule to suggest Resolve Gaussian Blur"
    );
    apply_effect_decisions(&mut for_drp, &drp_plan, &UserEffectDecisions::default(), true);
    let drp_path = dir.join("from_avid.drp");
    nle_resolve::write_drp_file(&for_drp, &drp_path, &ConversionOptions::default())
        .expect("write .drp from avid");
    let from_drp = nle_resolve::read_drp_file(&drp_path).expect("re-read .drp");
    assert_eq!(from_drp.sequences[0].video_tracks[0].clips.len(), 2);
    assert_eq!(from_drp.sequences[0].video_tracks[0].transitions.len(), 1);
    assert_eq!(
        from_drp.sequences[0].video_tracks[1].clips[0].source_kind,
        ClipSourceKind::Title
    );
    assert_eq!(
        from_drp.sequences[0].video_tracks[1].clips[0]
            .title_data
            .as_ref()
            .unwrap()
            .text,
        "Hello World æøå"
    );
    assert!(
        !from_drp.sequences[0].video_tracks[0].clips[1].effects[0]
            .masks
            .is_empty(),
        "Resolve .drp should preserve Avid tracked blur Power Window"
    );
    assert!(
        !from_drp.sequences[0].video_tracks[0].clips[0]
            .lumetri_effects
            .is_empty(),
        "Resolve .drp should preserve Avid Color Correction grade"
    );

    // 2. Avid -> Premiere Pro (.prproj)
    let mut for_pr = avid_proj.clone();
    let pr_plan = analyze_project_effects(&for_pr, &[], NleFormat::PremierePro);
    apply_effect_decisions(&mut for_pr, &pr_plan, &UserEffectDecisions::default(), true);
    let pr_path = dir.join("from_avid.prproj");
    nle_premiere::write_prproj_file(
        &for_pr,
        &pr_path,
        &ConversionOptions {
            target_format: NleFormat::PremierePro,
            ..Default::default()
        },
    )
    .expect("write .prproj from avid");
    let from_pr = nle_premiere::read_prproj_file(&pr_path).expect("re-read .prproj");
    assert_eq!(from_pr.sequences[0].video_tracks[0].clips.len(), 2);
    assert_eq!(
        from_pr.sequences[0].video_tracks[1].clips[0].source_kind,
        ClipSourceKind::Title
    );
    assert!(
        !from_pr.sequences[0].video_tracks[0].clips[1].effects[0]
            .masks
            .is_empty(),
        "Premiere .prproj should preserve Avid tracked blur AE.ADBE AEMask2"
    );
    assert_eq!(
        from_pr.sequences[0].audio_tracks[0].clips[0]
            .volume_keyframes
            .len(),
        2
    );

    // 3. Avid -> FCPXML (.fcpxml)
    let mut for_fcp = avid_proj;
    let fcp_plan = analyze_project_effects(&for_fcp, &[], NleFormat::FinalCutPro);
    apply_effect_decisions(&mut for_fcp, &fcp_plan, &UserEffectDecisions::default(), true);
    let fcp_path = dir.join("from_avid.fcpxml");
    nle_interchange::write_fcpxml_file(
        &for_fcp,
        &fcp_path,
        &ConversionOptions {
            target_format: NleFormat::FinalCutPro,
            ..Default::default()
        },
    )
    .expect("write .fcpxml from avid");
    let fcp_xml = std::fs::read_to_string(&fcp_path).unwrap();
    assert!(fcp_xml.contains("Hello World æøå"));
    assert!(fcp_xml.contains("<filter-video-mask>"));
    assert!(fcp_xml.contains("Cross Dissolve"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn roundtrips_color_grade_power_windows_and_lumetri_effect_masks_across_resolve_and_premiere() {
    use nle_core::{
        AiMaskKind, AiMaskPrompt, Clip, ConversionOptions, LumetriData, MaskBlendMode,
        MaskGeometry, MaskKeyframe, MaskLayer, MediaAsset, MediaKind, NleFormat, Project, Rational,
        Sequence, SequenceKind, Track, TrackKind,
    };
    use nle_effects::{UserEffectDecisions, analyze_project_effects, apply_effect_decisions};
    use std::collections::BTreeMap;

    let dir = std::env::temp_dir().join("aagedal_color_power_windows_lumetri_masks_e2e");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    // Homography translating the subject mask +0.15 in X and -0.05 in Y across 2 seconds.
    let h_identity = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
    let h_shifted = [1.0, 0.0, 0.15, 0.0, 1.0, -0.05, 0.0, 0.0, 1.0];

    let project = Project {
        name: "PowerWindowLumetriMasks".into(),
        source_format: NleFormat::DaVinciResolve,
        media_assets: vec![MediaAsset {
            id: "m1".into(),
            name: "Interview.mov".into(),
            path: "/Media/Interview.mov".into(),
            proxy_path: None,
            audio_stream_channels: Vec::new(),
            audio_track_mappings: Vec::new(),
            media_kind: MediaKind::Video,
            width: 1920,
            height: 1080,
            frame_rate: Rational::new(25, 1),
            duration_frames: 500,
            source_tc_frame: 0,
            source_tc_string: "00:00:00:00".into(),
            audio_channels: 2,
            audio_sample_rate: 48_000,
            color_space: None,
            video_codec: Some("avc1".into()),
            audio_codec: Some("Linear PCM".into()),
            alpha_mode: Default::default(),
            data_levels: Default::default(),
            pixel_aspect_ratio: None,
            rotation_deg: None,
            label_name: None,
            label_preset_index: None,
            mark_in: None,
            mark_out: None,
            markers: Vec::new(),
            metadata: BTreeMap::new(),
            custom_metadata: BTreeMap::new(),
        }],
        sequences: vec![Sequence {
            id: "seq1".into(),
            name: "ColorMaskSeq".into(),
            kind: SequenceKind::Timeline,
            frame_rate: Rational::new(25, 1),
            width: 1920,
            height: 1080,
            duration_frames: 200,
            start_tc_frame: 90_000,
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
                clips: vec![
                    // Clip 1: Primary grade + manually keyframed Circle Power Window + Subtract Linear Window
                    Clip {
                        id: "c1".into(),
                        name: "Interview.mov".into(),
                        media_id: "m1".into(),
                        media_path: "/Media/Interview.mov".into(),
                        media_kind: MediaKind::Video,
                        start_frame: 0,
                        end_frame: 100,
                        source_in_frame: 25,
                        source_out_frame: 125,
                        source_width: 1920,
                        source_height: 1080,
                        lumetri_effects: vec![LumetriData {
                            order: 0,
                            display_name: "Subject Pop".into(),
                            exposure: Some(0.55),
                            contrast: Some(18.0),
                            saturation: Some(112.0),
                            masks: vec![
                                MaskLayer {
                                    name: "Face Window".into(),
                                    blend_mode: MaskBlendMode::Add,
                                    inverted: false,
                                    enabled: true,
                                    opacity: 100.0,
                                    feather: 0.03,
                                    expansion: 0.0,
                                    geometry: MaskGeometry::Ellipse {
                                        center_x: 0.36,
                                        center_y: 0.42,
                                        radius_x: 0.12,
                                        radius_y: 0.20,
                                        rotation_deg: 0.0,
                                    },
                                    keyframes: vec![
                                        MaskKeyframe {
                                            time_sec: 0.0,
                                            center_x: 0.36,
                                            center_y: 0.42,
                                            radius_x: 0.12,
                                            radius_y: 0.20,
                                            rotation_deg: 0.0,
                                            feather: Some(0.03),
                                            homography: None,
                                        },
                                        MaskKeyframe {
                                            time_sec: 2.0,
                                            center_x: 0.60,
                                            center_y: 0.48,
                                            radius_x: 0.14,
                                            radius_y: 0.22,
                                            rotation_deg: 0.0,
                                            feather: Some(0.03),
                                            homography: None,
                                        },
                                    ],
                                },
                                MaskLayer {
                                    name: "Foreground Cutout".into(),
                                    blend_mode: MaskBlendMode::Subtract,
                                    inverted: false,
                                    enabled: true,
                                    opacity: 100.0,
                                    feather: 0.01,
                                    expansion: 0.0,
                                    geometry: MaskGeometry::Quad {
                                        corners: [
                                            (0.65, 0.15),
                                            (0.90, 0.15),
                                            (0.90, 0.85),
                                            (0.65, 0.85),
                                        ],
                                    },
                                    keyframes: Vec::new(),
                                },
                                // Also include a cache-backed AI mask to verify review-marker injection.
                                MaskLayer {
                                    name: "Magic Mask".into(),
                                    blend_mode: MaskBlendMode::Add,
                                    inverted: false,
                                    enabled: true,
                                    opacity: 100.0,
                                    feather: 0.0,
                                    expansion: 0.0,
                                    geometry: MaskGeometry::AiMask {
                                        ai_kind: AiMaskKind::MagicMask,
                                        prompts: vec![AiMaskPrompt {
                                            time_sec: 0.5,
                                            x: 0.40,
                                            y: 0.50,
                                            positive: true,
                                        }],
                                        subject_hint: None,
                                    },
                                    keyframes: Vec::new(),
                                },
                            ],
                            is_animated: true,
                            ..Default::default()
                        }],
                        ..Default::default()
                    },
                    // Clip 2: Primary grade + 3×3 homography Cloud-Tracked Power Window
                    Clip {
                        id: "c2".into(),
                        name: "Interview.mov".into(),
                        media_id: "m1".into(),
                        media_path: "/Media/Interview.mov".into(),
                        media_kind: MediaKind::Video,
                        start_frame: 100,
                        end_frame: 200,
                        source_in_frame: 0,
                        source_out_frame: 100,
                        source_width: 1920,
                        source_height: 1080,
                        lumetri_effects: vec![LumetriData {
                            order: 0,
                            display_name: "Tracked Sky".into(),
                            temperature: Some(-12.0),
                            masks: vec![MaskLayer {
                                name: "Tracked Circle".into(),
                                blend_mode: MaskBlendMode::Add,
                                inverted: false,
                                enabled: true,
                                opacity: 100.0,
                                feather: 0.02,
                                expansion: 0.0,
                                geometry: MaskGeometry::Ellipse {
                                    center_x: 0.35,
                                    center_y: 0.50,
                                    radius_x: 0.10,
                                    radius_y: 0.15,
                                    rotation_deg: 0.0,
                                },
                                keyframes: vec![
                                    MaskKeyframe {
                                        time_sec: 0.0,
                                        center_x: 0.35,
                                        center_y: 0.50,
                                        radius_x: 0.10,
                                        radius_y: 0.15,
                                        rotation_deg: 0.0,
                                        feather: Some(0.02),
                                        homography: Some(h_identity),
                                    },
                                    MaskKeyframe {
                                        time_sec: 2.0,
                                        center_x: 0.50,
                                        center_y: 0.45,
                                        radius_x: 0.10,
                                        radius_y: 0.15,
                                        rotation_deg: 0.0,
                                        feather: Some(0.02),
                                        homography: Some(h_shifted),
                                    },
                                ],
                            }],
                            is_animated: true,
                            ..Default::default()
                        }],
                        ..Default::default()
                    },
                ],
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

    // 0. Effect planner flags the AI Magic Mask on the color grade node with a review marker.
    let mut mapped = project.clone();
    let plan = analyze_project_effects(&mapped, &[], NleFormat::PremierePro);
    let summary = apply_effect_decisions(&mut mapped, &plan, &UserEffectDecisions::default(), true);
    assert!(summary.markers_injected >= 1);
    assert!(mapped.sequences[0].markers.iter().any(|m| {
        m.name.contains("AI Mask")
            && m.comment.contains("Subject Pop")
            && m.comment.contains("0.40,0.50")
    }));

    // 1. Write DaVinci Resolve .drp & re-read -> Power Windows attach to lumetri_effects (no duplicate standalone effect).
    let drp_path = dir.join("color_windows.drp");
    nle_resolve::write_drp_file(&project, &drp_path, &ConversionOptions::default())
        .expect("write color_windows.drp");
    let from_drp = nle_resolve::read_drp_file(&drp_path).expect("read color_windows.drp");
    let drp_clips = &from_drp.sequences[0].video_tracks[0].clips;
    assert_eq!(drp_clips.len(), 2);

    assert!(
        drp_clips[0].effects.is_empty(),
        "graded Power Windows should not emit duplicate resolve.color.power_window"
    );
    let drp_g1 = &drp_clips[0].lumetri_effects[0];
    assert!((drp_g1.exposure.unwrap() - 0.55).abs() < 0.05);
    assert_eq!(drp_g1.masks.len(), 2);
    assert_eq!(drp_g1.masks[0].blend_mode, MaskBlendMode::Add);
    assert_eq!(drp_g1.masks[0].keyframes.len(), 2);
    assert!((drp_g1.masks[0].keyframes[0].center_x - 0.36).abs() < 0.01);
    assert!((drp_g1.masks[0].keyframes[1].center_x - 0.60).abs() < 0.01);
    assert_eq!(drp_g1.masks[1].blend_mode, MaskBlendMode::Subtract);
    assert!(matches!(drp_g1.masks[1].geometry, MaskGeometry::Quad { .. }));

    let drp_g2 = &drp_clips[1].lumetri_effects[0];
    assert_eq!(drp_g2.masks.len(), 1);
    assert_eq!(drp_g2.masks[0].keyframes.len(), 2);
    assert!(drp_g2.masks[0].keyframes[1].homography.is_some());
    assert!((drp_g2.masks[0].keyframes[1].center_x - 0.50).abs() < 0.05);

    // 2. Convert Resolve IR -> Premiere .prproj & re-read -> Lumetri Color carries AE.ADBE AEMask2 effect masks!
    let pr_path = dir.join("color_masks.prproj");
    nle_premiere::write_prproj_file(
        &from_drp,
        &pr_path,
        &ConversionOptions {
            target_format: NleFormat::PremierePro,
            ..Default::default()
        },
    )
    .expect("write color_masks.prproj");
    let from_pr = nle_premiere::read_prproj_file(&pr_path).expect("read color_masks.prproj");
    let pr_clips = &from_pr.sequences[0].video_tracks[0].clips;
    assert_eq!(pr_clips.len(), 2);

    let pr_g1 = &pr_clips[0].lumetri_effects[0];
    assert!((pr_g1.exposure.unwrap() - 0.55).abs() < 0.05);
    assert_eq!(pr_g1.masks.len(), 2);
    assert_eq!(pr_g1.masks[0].blend_mode, MaskBlendMode::Add);
    assert_eq!(pr_g1.masks[0].keyframes.len(), 2);
    assert!((pr_g1.masks[0].keyframes[1].center_x - 0.60).abs() < 0.02);
    assert_eq!(pr_g1.masks[1].blend_mode, MaskBlendMode::Subtract);
    assert!(matches!(pr_g1.masks[1].geometry, MaskGeometry::Quad { .. }));

    let pr_g2 = &pr_clips[1].lumetri_effects[0];
    assert!((pr_g2.temperature.unwrap() - (-12.0)).abs() < 0.5);
    assert_eq!(pr_g2.masks.len(), 1);
    assert_eq!(pr_g2.masks[0].keyframes.len(), 2);
    assert!(pr_g2.masks[0].keyframes[1].homography.is_some());
    assert!((pr_g2.masks[0].keyframes[1].center_x - 0.50).abs() < 0.05);

    // 3. Round-trip Premiere IR -> DaVinci Resolve .drp & re-read -> Power Windows preserved back on the Color nodes!
    let drp_back_path = dir.join("color_windows_back.drp");
    nle_resolve::write_drp_file(&from_pr, &drp_back_path, &ConversionOptions::default())
        .expect("write color_windows_back.drp");
    let drp_back =
        nle_resolve::read_drp_file(&drp_back_path).expect("read color_windows_back.drp");
    let back_clips = &drp_back.sequences[0].video_tracks[0].clips;
    let back_g1 = &back_clips[0].lumetri_effects[0];
    assert_eq!(back_g1.masks.len(), 2);
    assert_eq!(back_g1.masks[0].blend_mode, MaskBlendMode::Add);
    assert_eq!(back_g1.masks[0].keyframes.len(), 2);
    assert!((back_g1.masks[0].keyframes[1].center_x - 0.60).abs() < 0.02);
    assert_eq!(back_g1.masks[1].blend_mode, MaskBlendMode::Subtract);

    let back_g2 = &back_clips[1].lumetri_effects[0];
    assert_eq!(back_g2.masks.len(), 1);
    assert_eq!(back_g2.masks[0].keyframes.len(), 2);
    assert!(back_g2.masks[0].keyframes[1].homography.is_some());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn roundtrips_masked_color_curves_and_hue_sat_across_premiere_fcp_and_resolve() {
    use nle_core::*;
    use std::collections::BTreeMap;

    let dir = std::env::temp_dir().join("aagedal_nle_pr_fcp_drp_curves_e2e");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let fps = Rational::FPS_25;
    let project = Project {
        name: "TriNleColorCurvesSuite".into(),
        source_format: NleFormat::PremierePro,
        media_assets: vec![MediaAsset {
            id: "m1".into(),
            name: "GradeShot.mov".into(),
            path: "/Media/GradeShot.mov".into(),
            proxy_path: None,
            audio_stream_channels: Vec::new(),
            audio_track_mappings: Vec::new(),
            media_kind: MediaKind::Video,
            width: 1920,
            height: 1080,
            frame_rate: fps,
            duration_frames: 250,
            source_tc_frame: 0,
            source_tc_string: "00:00:00:00".into(),
            audio_channels: 0,
            audio_sample_rate: 48_000,
            color_space: None,
            video_codec: None,
            audio_codec: None,
            alpha_mode: AlphaMode::Default,
            data_levels: DataLevels::Auto,
            pixel_aspect_ratio: None,
            rotation_deg: None,
            label_name: None,
            label_preset_index: None,
            mark_in: None,
            mark_out: None,
            markers: Vec::new(),
            metadata: BTreeMap::new(),
            custom_metadata: BTreeMap::new(),
        }],
        sequences: vec![Sequence {
            id: "seq1".into(),
            name: "TriNleCurves".into(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            frame_rate: fps,
            duration_frames: 125,
            start_tc_frame: 0,
            mark_in: None,
            mark_out: None,
            video_tracks: vec![Track {
                index: 0,
                name: "V1".into(),
                kind: TrackKind::Video,
                audio_channels: 0,
                enabled: true,
                locked: false,
                muted: false,
                solo: false,
                output_bus_id: None,
                extra_output_bus_ids: Vec::new(),
                send_bus_ids: Vec::new(),
                volume_db: 0.0,
                pan: 0.0,
                clips: vec![Clip {
                    id: "c1".into(),
                    name: "GradeShot".into(),
                    media_id: "m1".into(),
                    media_path: "/Media/GradeShot.mov".into(),
                    media_kind: MediaKind::Video,
                    source_kind: ClipSourceKind::Media,
                    start_frame: 0,
                    end_frame: 125,
                    source_in_frame: 0,
                    source_out_frame: 125,
                    source_fps: fps,
                    source_width: 1920,
                    source_height: 1080,
                    enabled: true,
                    lumetri_effects: vec![LumetriData {
                        display_name: "Primary + Curves + HSL".into(),
                        exposure: Some(0.6),
                        contrast: Some(18.0),
                        saturation: Some(112.0),
                        curves: Some(ColorCurves {
                            luma: vec![
                                ColorCurvePoint { x: 0.0, y: 0.0 },
                                ColorCurvePoint { x: 0.25, y: 0.16 },
                                ColorCurvePoint { x: 0.75, y: 0.86 },
                                ColorCurvePoint { x: 1.0, y: 1.0 },
                            ],
                            red: vec![
                                ColorCurvePoint { x: 0.0, y: 0.0 },
                                ColorCurvePoint { x: 0.5, y: 0.60 },
                                ColorCurvePoint { x: 1.0, y: 1.0 },
                            ],
                            green: Vec::new(),
                            blue: Vec::new(),
                        }),
                        hue_sat_curves: Some(HueSatCurves {
                            hue_vs_sat: vec![
                                ColorCurvePoint { x: 0.15, y: 0.24 },
                                ColorCurvePoint { x: 0.65, y: -0.18 },
                            ],
                            hue_vs_hue: vec![ColorCurvePoint { x: 0.4, y: 0.10 }],
                            hue_vs_luma: Vec::new(),
                            luma_vs_sat: vec![
                                ColorCurvePoint { x: 0.0, y: 0.0 },
                                ColorCurvePoint { x: 0.5, y: 0.15 },
                                ColorCurvePoint { x: 1.0, y: 0.0 },
                            ],
                            sat_vs_sat: Vec::new(),
                            sat_vs_luma: Vec::new(),
                        }),
                        masks: vec![MaskLayer {
                            name: "Tracked Circle".into(),
                            enabled: true,
                            blend_mode: MaskBlendMode::Add,
                            inverted: false,
                            opacity: 1.0,
                            feather: 0.04,
                            expansion: 0.0,
                            geometry: MaskGeometry::Ellipse {
                                center_x: 0.40,
                                center_y: 0.50,
                                radius_x: 0.16,
                                radius_y: 0.20,
                                rotation_deg: 0.0,
                            },
                            keyframes: vec![
                                MaskKeyframe {
                                    time_sec: 0.0,
                                    center_x: 0.40,
                                    center_y: 0.50,
                                    radius_x: 0.16,
                                    radius_y: 0.20,
                                    rotation_deg: 0.0,
                                    feather: None,
                                    homography: None,
                                },
                                MaskKeyframe {
                                    time_sec: 3.0,
                                    center_x: 0.62,
                                    center_y: 0.46,
                                    radius_x: 0.16,
                                    radius_y: 0.20,
                                    rotation_deg: 0.0,
                                    feather: None,
                                    homography: None,
                                },
                            ],
                        }],
                        is_animated: true,
                        ..Default::default()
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

    // 1. Premiere .prproj write -> read preserves Primary, RGB Curves (PID 39), Hue/Sat Curves (PID 42..112), and tracked AEMask2!
    let pr_path = dir.join("tri.prproj");
    nle_premiere::write_prproj_file(&project, &pr_path, &ConversionOptions::default())
        .expect("write prproj");
    let from_pr = nle_premiere::read_prproj_file(&pr_path).expect("read prproj");
    let pr_lum = &from_pr.sequences[0].video_tracks[0].clips[0].lumetri_effects[0];
    assert!(pr_lum.curves.as_ref().is_some_and(|c| c.luma.len() == 4));
    assert!(
        pr_lum
            .hue_sat_curves
            .as_ref()
            .is_some_and(|h| h.hue_vs_sat.len() == 2 && h.luma_vs_sat.len() == 3)
    );
    assert_eq!(pr_lum.masks[0].keyframes.len(), 2);

    // 2. Premiere IR -> Final Cut Pro .fcpxml -> read preserves Color Adjustments, Color Curves, Hue/Sat Curves, and tracked Shape Mask!
    let fcp_path = dir.join("tri.fcpxml");
    nle_interchange::fcpxml::write_fcpxml_file(&from_pr, &fcp_path, &ConversionOptions::default())
        .expect("write fcpxml");
    let from_fcp = nle_interchange::fcpxml::read_fcpxml_file(&fcp_path).expect("read fcpxml");
    let fcp_lums = &from_fcp.sequences[0].video_tracks[0].clips[0].lumetri_effects;
    assert_eq!(fcp_lums.len(), 3);
    assert!((fcp_lums[0].exposure.unwrap() - 0.6).abs() < 0.05);
    assert_eq!(fcp_lums[0].masks[0].keyframes.len(), 2);
    assert!(
        fcp_lums[1]
            .curves
            .as_ref()
            .is_some_and(|c| c.luma.len() == 4 && (c.luma[1].y - 0.16).abs() < 0.01)
    );
    assert!(
        fcp_lums[2]
            .hue_sat_curves
            .as_ref()
            .is_some_and(|h| h.hue_vs_sat.len() == 2 && (h.hue_vs_sat[0].y - 0.24).abs() < 0.02)
    );

    // 3. FCP IR -> DaVinci Resolve .drp -> read preserves primary + RGB Curves + Hue/Sat/Luma Curves + tracked Power Windows!
    let drp_path = dir.join("tri.drp");
    nle_resolve::write_drp_file(&from_fcp, &drp_path, &ConversionOptions::default())
        .expect("write drp");
    let from_drp = nle_resolve::read_drp_file(&drp_path).expect("read drp");
    let drp_lums = &from_drp.sequences[0].video_tracks[0].clips[0].lumetri_effects;
    assert_eq!(drp_lums.len(), 3);
    assert!(
        drp_lums
            .iter()
            .any(|l| l.exposure.is_some_and(|e| (e - 0.6).abs() < 0.08)
                && l.masks.first().is_some_and(|m| m.keyframes.len() == 2))
    );
    assert!(
        drp_lums
            .iter()
            .any(|l| l.curves.as_ref().is_some_and(|c| c.luma.len() == 4
                && (c.luma[1].y - 0.16).abs() < 0.01))
    );
    assert!(
        drp_lums
            .iter()
            .any(|l| l.hue_sat_curves.as_ref().is_some_and(|h| {
                h.hue_vs_sat.len() == 2
                    && (h.hue_vs_sat[0].y - 0.24).abs() < 0.02
                    && h.luma_vs_sat.len() == 3
                    && (h.luma_vs_sat[1].y - 0.15).abs() < 0.02
            }))
    );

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

#[test]
fn premiere_renamed_clip_name_maps_to_resolve_clip_name_not_file_name() {
    let dir = std::env::temp_dir().join(format!(
        "aagedal_nle_pr_to_resolve_clip_name_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    // Build a Premiere project where the user renamed clips in the Project Panel ("Name")
    // so they no longer match the disk File Name.
    let pr_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<PremiereData Version="3">
  <Project ObjectRef="1"/>
  <Project ObjectID="1" ClassID="62ad66dd-0dcd-42da-a660-6d8fbde94876" Version="45">
    <Node Version="1"/>
  </Project>
  <ClipProjectItem ObjectID="cpi-1">
    <ProjectItem><Name>Interview Host Wide</Name></ProjectItem>
    <MasterClip ObjectURef="mc-1"/>
  </ClipProjectItem>
  <ClipProjectItem ObjectID="cpi-2">
    <ProjectItem><Name>Lav Mic Dialogue</Name></ProjectItem>
    <MasterClip ObjectURef="mc-2"/>
  </ClipProjectItem>
  <VideoStream ObjectID="vs-1"><FrameRect>0,0,1920,1080</FrameRect></VideoStream>
  <Media ObjectUID="media-1">
    <FilePath>/Media/Cards/A001C004.MXF</FilePath>
    <Title>A001C004.MXF</Title>
    <VideoStream ObjectRef="vs-1"/>
  </Media>
  <VideoClipSource ObjectID="src-1">
    <MediaSource><Media ObjectURef="media-1"/></MediaSource>
  </VideoClipSource>
  <VideoClip ObjectID="vc-1">
    <Clip><Source ObjectRef="src-1"/><InPoint>0</InPoint><OutPoint>254016000000</OutPoint></Clip>
  </VideoClip>
  <MasterClip ObjectUID="mc-1">
    <Name>Interview Host Wide</Name>
    <Clips><Clip ObjectRef="vc-1"/></Clips>
  </MasterClip>

  <Media ObjectUID="media-2">
    <FilePath>/Media/Sound/T008.WAV</FilePath>
    <Title>T008.WAV</Title>
  </Media>
  <AudioClipSource ObjectID="src-2">
    <MediaSource><Media ObjectURef="media-2"/></MediaSource>
  </AudioClipSource>
  <AudioClip ObjectID="ac-1">
    <Clip><Source ObjectRef="src-2"/><InPoint>0</InPoint><OutPoint>254016000000</OutPoint></Clip>
  </AudioClip>
  <MasterClip ObjectUID="mc-2">
    <Name>Lav Mic Dialogue</Name>
    <Clips><Clip ObjectRef="ac-1"/></Clips>
  </MasterClip>

  <SubClip ObjectID="sub-1">
    <Name>Interview Host Wide</Name>
    <MasterClip ObjectURef="mc-1"/>
    <Clip ObjectRef="vc-1"/>
  </SubClip>
  <SubClip ObjectID="sub-2">
    <Name>Lav Mic Dialogue</Name>
    <MasterClip ObjectURef="mc-2"/>
    <Clip ObjectRef="ac-1"/>
  </SubClip>
  <VideoClipTrackItem ObjectID="vti-1">
    <TrackItem><Start>0</Start><End>254016000000</End></TrackItem>
    <SubClip ObjectRef="sub-1"/>
  </VideoClipTrackItem>
  <AudioClipTrackItem ObjectID="ati-1">
    <TrackItem><Start>0</Start><End>254016000000</End></TrackItem>
    <SubClip ObjectRef="sub-2"/>
  </AudioClipTrackItem>
  <VideoClipTrack ObjectID="vt-1">
    <ClipTrack><ClipItems><TrackItems><TrackItem ObjectRef="vti-1"/></TrackItems></ClipItems></ClipTrack>
  </VideoClipTrack>
  <AudioClipTrack ObjectID="at-1">
    <ClipTrack><ClipItems><TrackItems><TrackItem ObjectRef="ati-1"/></TrackItems></ClipItems></ClipTrack>
  </AudioClipTrack>
  <VideoTrackGroup ObjectID="vtg-1">
    <FrameRect>0,0,1920,1080</FrameRect>
    <TrackGroup><FrameRate>10160640000</FrameRate><Tracks><Track ObjectRef="vt-1"/></Tracks></TrackGroup>
  </VideoTrackGroup>
  <AudioTrackGroup ObjectID="atg-1">
    <TrackGroup><Tracks><Track ObjectRef="at-1"/></Tracks></TrackGroup>
  </AudioTrackGroup>
  <Sequence ObjectID="seq-1" ObjectUID="seq-uid-1">
    <Name>Renamed Clips Edit</Name>
    <TrackGroups>
      <TrackGroup><Second ObjectRef="vtg-1"/></TrackGroup>
      <TrackGroup><Second ObjectRef="atg-1"/></TrackGroup>
    </TrackGroups>
  </Sequence>
</PremiereData>"#;

    let pr_proj = nle_premiere::parse_prproj_xml(pr_xml, "RenamedTest").expect("parse prproj");
    let drp_path = dir.join("renamed.drp");
    nle_resolve::write_drp_file(&pr_proj, &drp_path, &ConversionOptions::default())
        .expect("write drp");

    let drp_back = nle_resolve::read_drp_file(&drp_path).expect("read drp");
    let vid_asset = drp_back
        .media_assets
        .iter()
        .find(|a| a.path.ends_with("A001C004.MXF"))
        .expect("video asset in resolve");
    assert_eq!(vid_asset.name, "Interview Host Wide");
    assert_eq!(vid_asset.path, "/Media/Cards/A001C004.MXF");

    let aud_asset = drp_back
        .media_assets
        .iter()
        .find(|a| a.path.ends_with("T008.WAV"))
        .expect("audio asset in resolve");
    assert_eq!(aud_asset.name, "Lav Mic Dialogue");
    assert_eq!(aud_asset.path, "/Media/Sound/T008.WAV");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn capcut_project_folder_discovers_and_converts_to_resolve_premiere_and_fcpxml() {
    use nle_core::{ClipSourceKind, ConversionOptions, NleFormat, SequenceKind};
    use nle_effects::analyze_project_effects;

    let dir = std::env::temp_dir().join("aagedal_nle_capcut_e2e_test");
    let _ = std::fs::remove_dir_all(&dir);
    let draft_root = dir.join("com.lveditor.draft");
    let proj_dir = draft_root.join("CapCutSample");
    std::fs::create_dir_all(&proj_dir).unwrap();

    let draft_info = r##"{
      "canvas_config": { "width": 1920, "height": 1080, "ratio": "original" },
      "color_space": 0,
      "duration": 8000000,
      "fps": 30.0,
      "id": "CC-MAIN-SEQ",
      "name": "CapCut E2E",
      "new_version": "195.0.0",
      "platform": { "app_version": "9.9.0", "os": "mac" },
      "time_marks": {
        "id": "TM-1",
        "mark_items": [
          { "color": "#00c1cd", "id": "M1", "time_range": { "start": 1000000, "duration": 0 }, "title": "Intro Cue" }
        ]
      },
      "materials": {
        "videos": [
          {
            "id": "MV1",
            "material_name": "Interview.mov",
            "path": "/Media/Interview.mov",
            "type": "video",
            "width": 1920,
            "height": 1080,
            "duration": 15000000,
            "has_audio": true,
            "has_sound_separated": false
          },
          {
            "id": "MV2",
            "material_name": "Broll.mov",
            "path": "/Media/Broll.mov",
            "type": "video",
            "width": 3840,
            "height": 2160,
            "duration": 10000000,
            "has_audio": true,
            "has_sound_separated": false
          }
        ],
        "speeds": [
          { "id": "SP1", "mode": 0, "speed": 0.5, "curve_speed": null }
        ],
        "transitions": [
          { "id": "TR1", "name": "Mix", "duration": 1000000, "is_overlap": true }
        ],
        "audio_fades": [
          { "id": "AF1", "fade_in_duration": 500000, "fade_out_duration": 0 }
        ],
        "vocal_separations": [
          { "id": "VS1", "choice": 1 }
        ],
        "texts": [
          {
            "id": "TX-SUB",
            "type": "subtitle",
            "language": "en-US",
            "alignment": 1,
            "font_size": 6.0,
            "text_color": "#FFFFFF",
            "content": "{\"text\":\"Welcome to the show\",\"styles\":[{\"size\":6.0}]}"
          },
          {
            "id": "TX-TITLE",
            "type": "text",
            "alignment": 1,
            "font_size": 14.0,
            "text_color": "#FFFFFF",
            "content": "{\"text\":\"Episode 01\",\"styles\":[]}"
          }
        ]
      },
      "tracks": [
        {
          "type": "video",
          "flag": 0,
          "segments": [
            {
              "id": "S1",
              "material_id": "MV1",
              "target_timerange": { "start": 0, "duration": 4000000 },
              "source_timerange": { "start": 1000000, "duration": 4000000 },
              "visible": true,
              "volume": 1.0,
              "clip": { "alpha": 1.0, "rotation": -5.0, "scale": { "x": 1.1, "y": 1.1 }, "transform": { "x": 0.0, "y": 0.0 }, "flip": { "horizontal": false, "vertical": false } },
              "extra_material_refs": ["TR1", "AF1", "VS1"]
            },
            {
              "id": "S2",
              "material_id": "MV2",
              "target_timerange": { "start": 4000000, "duration": 4000000 },
              "source_timerange": { "start": 0, "duration": 2000000 },
              "speed": 0.5,
              "visible": true,
              "volume": 0.8,
              "extra_material_refs": ["SP1"]
            }
          ]
        },
        {
          "type": "text",
          "flag": 1,
          "segments": [
            {
              "id": "SUB1",
              "material_id": "TX-SUB",
              "target_timerange": { "start": 500000, "duration": 2500000 },
              "visible": true,
              "clip": { "transform": { "x": 0.0, "y": -0.78 } }
            }
          ]
        },
        {
          "type": "text",
          "flag": 0,
          "segments": [
            {
              "id": "TIT1",
              "material_id": "TX-TITLE",
              "target_timerange": { "start": 0, "duration": 2000000 },
              "visible": true,
              "clip": { "transform": { "x": 0.0, "y": 0.0 } }
            }
          ]
        }
      ]
    }"##;

    std::fs::write(proj_dir.join("draft_info.json"), draft_info).unwrap();
    std::fs::write(
        proj_dir.join("draft_meta_info.json"),
        r#"{"draft_name":"CapCut E2E","draft_id":"CC-META-1","tm_duration":8000000,"tm_draft_modified":1796388728000000,"draft_materials":[{"type":0,"value":[{"id":"L1","file_Path":"/Media/Interview.mov","extra_info":"Interview.mov","width":1920,"height":1080,"duration":15000000,"metetype":"video"},{"id":"L2","file_Path":"/Media/Unused.mov","extra_info":"Unused.mov","width":1920,"height":1080,"duration":5000000,"metetype":"video"}]}]}"#,
    )
    .unwrap();
    std::fs::write(
        proj_dir.join("draft_virtual_store.json"),
        r#"{"draft_virtual_store":[{"type":0,"value":[{"id":"BIN1","display_name":"Selects"}]},{"type":1,"value":[{"child_id":"L1","parent_id":"BIN1"}]}]}"#,
    )
    .unwrap();

    // 1. Discover local project inside draft root
    let discovered = nle_pipeline::discover_capcut_projects_in_root(&draft_root);
    assert_eq!(discovered.len(), 1);
    assert_eq!(discovered[0].name, "CapCut E2E");
    assert!(!discovered[0].is_encrypted);

    // 2. Load via unified pipeline (both folder and draft_info.json file)
    let loaded = nle_pipeline::load_project(&proj_dir).expect("load CapCut project dir");
    assert_eq!(loaded.source_format, NleFormat::CapCut);
    assert_eq!(loaded.name, "CapCut E2E");
    assert_eq!(loaded.bins.len(), 1);
    assert_eq!(loaded.bins[0].name, "Selects");
    assert_eq!(loaded.media_assets.len(), 3); // Interview, Unused, Broll
    assert_eq!(loaded.sequences[0].kind, SequenceKind::Timeline);
    assert_eq!(loaded.sequences[0].subtitle_tracks.len(), 1);
    assert_eq!(loaded.sequences[0].markers.len(), 1);

    let loaded_via_file =
        nle_pipeline::load_project(&proj_dir.join("draft_info.json")).expect("load draft_info.json");
    assert_eq!(loaded_via_file.name, "CapCut E2E");

    // 3. Effect catalog recommends Resolve Voice Isolation for CapCut.VocalSeparation
    let plan = analyze_project_effects(&loaded, &[], NleFormat::DaVinciResolve);
    assert!(
        plan.effects.iter().any(|e| {
            e.match_name == "CapCut.VocalSeparation"
                && e.available_targets
                    .iter()
                    .any(|t| t.id == "resolve.fairlight.voice_isolation")
        }),
        "expected CapCut.VocalSeparation to suggest Resolve Voice Isolation"
    );

    // 4. Convert CapCut -> DaVinci Resolve (.drp) & verify read-back
    let drp_out = dir.join("capcut_to_resolve.drp");
    nle_resolve::write_drp_file(&loaded, &drp_out, &ConversionOptions::default())
        .expect("write .drp from CapCut");
    let drp_back = nle_resolve::read_drp_file(&drp_out).expect("read .drp back");
    assert_eq!(drp_back.sequences[0].video_tracks[0].clips.len(), 2);
    assert_eq!(drp_back.sequences[0].subtitle_tracks.len(), 1);
    assert_eq!(drp_back.sequences[0].subtitle_tracks[0].cues.len(), 1);

    // 5. Convert CapCut -> Premiere Pro (.prproj) & verify read-back
    let pr_out = dir.join("capcut_to_premiere.prproj");
    nle_premiere::write_prproj_file(
        &loaded,
        &pr_out,
        &ConversionOptions {
            target_format: NleFormat::PremierePro,
            ..Default::default()
        },
    )
    .expect("write .prproj from CapCut");
    let pr_back = nle_premiere::read_prproj_file(&pr_out).expect("read .prproj back");
    assert_eq!(pr_back.sequences[0].video_tracks[0].clips.len(), 2);
    assert_eq!(
        pr_back.sequences[0].video_tracks[1].clips[0].source_kind,
        ClipSourceKind::Title
    );
    assert_eq!(pr_back.sequences[0].subtitle_tracks[0].cues.len(), 1);

    // 6. Convert CapCut -> Final Cut Pro (.fcpxml)
    let fcp_out = dir.join("capcut_to_fcp.fcpxml");
    nle_interchange::write_fcpxml_file(
        &loaded,
        &fcp_out,
        &ConversionOptions {
            target_format: NleFormat::FinalCutPro,
            ..Default::default()
        },
    )
    .expect("write .fcpxml from CapCut");
    assert!(fcp_out.is_file());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn tier1_premiere_resolve_df_interlaced_subframe_solid_morph_keyframes_roundtrip() {
    use nle_core::{
        ADOBE_TICKS_PER_SECOND, AlphaMode, Clip, ClipSourceKind, ConversionOptions, DataLevels,
        KeyframeInterpolation, MediaAsset, MediaKind, MotionTransform, NleFormat, PointKeyframe,
        Project, Rational, ScalarKeyframe, Sequence, SequenceKind, SolidColorData, Track,
        TrackKind, Transition,
    };
    use std::collections::BTreeMap;

    let dir = std::env::temp_dir().join(format!(
        "aagedal_nle_tier1_parity_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");

    let fps_25 = Rational::FPS_25;
    let frame_ticks_25 = fps_25.frames_to_adobe_ticks(1); // 10_160_640_000
    // Sub-frame audio cut: starts at frame 10 + 0.375 frames, ends at frame 60 + 0.625 frames
    let sub_start_ticks = 10 * frame_ticks_25 + (frame_ticks_25 * 3) / 8;
    let sub_end_ticks = 60 * frame_ticks_25 + (frame_ticks_25 * 5) / 8;

    let mut seq_main = Sequence {
        id: "seq-main".into(),
        name: "Main25p".into(),
        kind: SequenceKind::Timeline,
        width: 1920,
        height: 1080,
        frame_rate: fps_25,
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
            clips: vec![
                Clip {
                    id: "v1".into(),
                    name: "ShotA.mov".into(),
                    media_id: "m-vid".into(),
                    media_path: "/Media/ShotA.mov".into(),
                    media_kind: MediaKind::Video,
                    source_kind: ClipSourceKind::Media,
                    start_frame: 0,
                    end_frame: 80,
                    source_in_frame: 0,
                    source_out_frame: 80,
                    source_fps: fps_25,
                    source_width: 1920,
                    source_height: 1080,
                    motion: MotionTransform {
                        scale: 100.0,
                        scale_keyframes: vec![
                            ScalarKeyframe::with_interpolation(
                                0.0,
                                100.0,
                                KeyframeInterpolation::Bezier,
                            ),
                            ScalarKeyframe::with_interpolation(
                                2.0,
                                150.0,
                                KeyframeInterpolation::Bezier,
                            ),
                        ],
                        position_keyframes: vec![
                            PointKeyframe::with_interpolation(
                                0.0,
                                0.0,
                                0.0,
                                KeyframeInterpolation::Hold,
                            ),
                            PointKeyframe::with_interpolation(
                                2.0,
                                0.25,
                                0.0,
                                KeyframeInterpolation::Linear,
                            ),
                        ],
                        has_keyframes: true,
                        ..Default::default()
                    },
                    ..Default::default()
                },
                Clip {
                    id: "v2".into(),
                    name: "Red Matte".into(),
                    source_kind: ClipSourceKind::SolidColor,
                    solid_color: Some(SolidColorData {
                        color_rgb: [0xAD, 0x1A, 0x1A],
                        alpha: 1.0,
                    }),
                    media_kind: MediaKind::Video,
                    start_frame: 80,
                    end_frame: 140,
                    source_in_frame: 0,
                    source_out_frame: 60,
                    source_fps: fps_25,
                    ..Default::default()
                },
            ],
            transitions: vec![Transition {
                name: "Morph Cut".into(),
                effect_id: "AE.ADBE MorphCut".into(),
                start_frame: 70,
                end_frame: 90,
                alignment: "center".into(),
                parameters: BTreeMap::new(),
            }],
            markers: Vec::new(),
        }],
        audio_tracks: vec![Track {
            index: 1,
            kind: TrackKind::Audio,
            name: "A1".into(),
            enabled: true,
            locked: false,
            muted: false,
            solo: false,
            audio_channels: 1,
            output_bus_id: None,
            extra_output_bus_ids: Vec::new(),
            send_bus_ids: Vec::new(),
            volume_db: 0.0,
            pan: -35.0,
            clips: vec![Clip {
                id: "a1".into(),
                name: "Voice.wav".into(),
                media_id: "m-aud".into(),
                media_path: "/Media/Voice.wav".into(),
                media_kind: MediaKind::Audio,
                source_kind: ClipSourceKind::Media,
                start_frame: 10,
                end_frame: 61,
                start_ticks: Some(sub_start_ticks),
                end_ticks: Some(sub_end_ticks),
                source_in_frame: 0,
                source_out_frame: 51,
                source_fps: fps_25,
                audio_channel: 1,
                ..Default::default()
            }],
            transitions: Vec::new(),
            markers: Vec::new(),
        }],
        subtitle_tracks: Vec::new(),
        audio_buses: Vec::new(),
        markers: Vec::new(),
        metadata: BTreeMap::new(),
    };
    seq_main.set_audio_sample_rate(Some(96_000));

    let mut seq_2997_ndf = Sequence {
        id: "seq-2997-ndf".into(),
        name: "NTSC_2997_NDF".into(),
        kind: SequenceKind::Timeline,
        width: 1920,
        height: 1080,
        frame_rate: Rational::FPS_29_97,
        duration_frames: 90,
        start_tc_frame: 107_892,
        mark_in: None,
        mark_out: None,
        video_tracks: Vec::new(),
        audio_tracks: Vec::new(),
        subtitle_tracks: Vec::new(),
        audio_buses: Vec::new(),
        markers: Vec::new(),
        metadata: BTreeMap::new(),
    };
    seq_2997_ndf.set_drop_frame(Some(false));

    let mut seq_5994_i_df = Sequence {
        id: "seq-5994-i-df".into(),
        name: "NTSC_5994i_DF".into(),
        kind: SequenceKind::Timeline,
        width: 1920,
        height: 1080,
        frame_rate: Rational::FPS_59_94,
        duration_frames: 120,
        start_tc_frame: 215_784,
        mark_in: None,
        mark_out: None,
        video_tracks: Vec::new(),
        audio_tracks: Vec::new(),
        subtitle_tracks: Vec::new(),
        audio_buses: Vec::new(),
        markers: Vec::new(),
        metadata: BTreeMap::new(),
    };
    seq_5994_i_df.set_drop_frame(Some(true));
    seq_5994_i_df.set_interlaced(true);

    let proj = Project {
        name: "Tier1Parity".into(),
        source_format: NleFormat::PremierePro,
        media_assets: vec![
            MediaAsset {
                id: "m-vid".into(),
                name: "ShotA.mov".into(),
                path: "/Media/ShotA.mov".into(),
                proxy_path: None,
                audio_stream_channels: Vec::new(),
                audio_track_mappings: Vec::new(),
                media_kind: MediaKind::Video,
                width: 1920,
                height: 1080,
                frame_rate: fps_25,
                duration_frames: 200,
                source_tc_frame: 0,
                source_tc_string: "00:00:00:00".into(),
                audio_channels: 2,
                audio_sample_rate: 48_000,
                color_space: None,
                video_codec: None,
                audio_codec: None,
                alpha_mode: AlphaMode::Default,
                data_levels: DataLevels::Auto,
                pixel_aspect_ratio: None,
                rotation_deg: None,
                label_name: None,
                label_preset_index: None,
                mark_in: None,
                mark_out: None,
                markers: Vec::new(),
                metadata: BTreeMap::new(),
                custom_metadata: BTreeMap::new(),
            },
            MediaAsset {
                id: "m-aud".into(),
                name: "Voice.wav".into(),
                path: "/Media/Voice.wav".into(),
                proxy_path: None,
                audio_stream_channels: vec![1],
                audio_track_mappings: Vec::new(),
                media_kind: MediaKind::Audio,
                width: 0,
                height: 0,
                frame_rate: fps_25,
                duration_frames: 200,
                source_tc_frame: 0,
                source_tc_string: "00:00:00:00".into(),
                audio_channels: 1,
                audio_sample_rate: 96_000,
                color_space: None,
                video_codec: None,
                audio_codec: None,
                alpha_mode: AlphaMode::Default,
                data_levels: DataLevels::Auto,
                pixel_aspect_ratio: None,
                rotation_deg: None,
                label_name: None,
                label_preset_index: None,
                mark_in: None,
                mark_out: None,
                markers: Vec::new(),
                metadata: BTreeMap::new(),
                custom_metadata: BTreeMap::new(),
            },
        ],
        sequences: vec![seq_main, seq_2997_ndf, seq_5994_i_df],
        ..Default::default()
    };

    // 1. Write Premiere (.prproj) -> Read back -> Verify 96kHz, DF/NDF, Interlaced, SolidColor, Mono Pan, Sub-frame ticks, Bezier/Hold, MorphCut
    let pr1 = dir.join("tier1_in.prproj");
    nle_premiere::write_prproj_file(
        &proj,
        &pr1,
        &ConversionOptions {
            target_format: NleFormat::PremierePro,
            ..Default::default()
        },
    )
    .expect("write pr1");
    let p_in = nle_premiere::read_prproj_file(&pr1).expect("read pr1");

    let p_main = p_in.sequences.iter().find(|s| s.name == "Main25p").unwrap();
    assert_eq!(p_main.audio_sample_rate(), Some(96_000));
    assert!((p_main.audio_tracks[0].pan - (-35.0)).abs() < 0.2);
    assert_eq!(p_main.audio_tracks[0].clips[0].start_ticks, Some(sub_start_ticks));
    assert_eq!(p_main.audio_tracks[0].clips[0].end_ticks, Some(sub_end_ticks));
    assert_eq!(p_main.video_tracks[0].clips[1].source_kind, ClipSourceKind::SolidColor);
    assert_eq!(
        p_main.video_tracks[0].clips[1].solid_color.map(|c| c.color_rgb),
        Some([0xAD, 0x1A, 0x1A])
    );
    assert_eq!(p_main.video_tracks[0].transitions[0].effect_id, "AE.ADBE MorphCut");
    assert_eq!(
        p_main.video_tracks[0].clips[0].motion.scale_keyframes[0].interpolation,
        KeyframeInterpolation::Bezier
    );
    assert_eq!(
        p_main.video_tracks[0].clips[0].motion.position_keyframes[0].interpolation,
        KeyframeInterpolation::Hold
    );

    let p_ndf = p_in
        .sequences
        .iter()
        .find(|s| s.name == "NTSC_2997_NDF")
        .unwrap();
    assert_eq!(p_ndf.drop_frame(), Some(false));
    assert!(!p_ndf.is_interlaced());

    let p_idf = p_in
        .sequences
        .iter()
        .find(|s| s.name == "NTSC_5994i_DF")
        .unwrap();
    assert_eq!(p_idf.drop_frame(), Some(true));
    assert!(p_idf.is_interlaced());

    // 2. Convert Premiere -> Resolve (.drp) -> Read back
    let drp_path = dir.join("tier1_mid.drp");
    nle_resolve::write_drp_file(&p_in, &drp_path, &ConversionOptions::default())
        .expect("write drp");
    let d_mid = nle_resolve::read_drp_file(&drp_path).expect("read drp");

    let d_main = d_mid.sequences.iter().find(|s| s.name == "Main25p").unwrap();
    assert_eq!(d_main.video_tracks[0].clips[1].source_kind, ClipSourceKind::SolidColor);
    assert_eq!(
        d_main.video_tracks[0].clips[1].solid_color.map(|c| c.color_rgb),
        Some([0xAD, 0x1A, 0x1A])
    );
    assert_eq!(d_main.video_tracks[0].transitions[0].name, "Smooth Cut");
    assert_eq!(
        d_main.video_tracks[0].clips[0].motion.scale_keyframes[0].interpolation,
        KeyframeInterpolation::Bezier
    );
    // Hold step synthesized at frame 49 (before frame 50)
    assert!(
        d_main.video_tracks[0].clips[0].motion.position_keyframes.len() >= 3,
        "Hold keyframe should emit step hold point before transition in Resolve"
    );
    let d_aud = &d_main.audio_tracks[0].clips[0];
    let d_st = d_aud.start_ticks.expect("Resolve should preserve sub-frame start_ticks");
    let d_en = d_aud.end_ticks.expect("Resolve should preserve sub-frame end_ticks");
    let tol_ticks = ADOBE_TICKS_PER_SECOND / 10_000; // 0.1ms tolerance
    assert!(
        (d_st - sub_start_ticks).abs() < tol_ticks,
        "sub-frame start_ticks drifted: expected {sub_start_ticks}, got {d_st}"
    );
    assert!(
        (d_en - sub_end_ticks).abs() < tol_ticks,
        "sub-frame end_ticks drifted: expected {sub_end_ticks}, got {d_en}"
    );

    let d_ndf = d_mid
        .sequences
        .iter()
        .find(|s| s.name == "NTSC_2997_NDF")
        .unwrap();
    assert_eq!(d_ndf.drop_frame(), Some(false));
    assert!(!d_ndf.is_interlaced());

    let d_idf = d_mid
        .sequences
        .iter()
        .find(|s| s.name == "NTSC_5994i_DF")
        .unwrap();
    assert_eq!(d_idf.drop_frame(), Some(true));
    assert!(d_idf.is_interlaced());

    // 3. Convert Resolve -> Premiere (.prproj) -> Read back
    let pr2 = dir.join("tier1_out.prproj");
    nle_premiere::write_prproj_file(
        &d_mid,
        &pr2,
        &ConversionOptions {
            target_format: NleFormat::PremierePro,
            ..Default::default()
        },
    )
    .expect("write pr2");
    let p_out = nle_premiere::read_prproj_file(&pr2).expect("read pr2");

    let p2_main = p_out.sequences.iter().find(|s| s.name == "Main25p").unwrap();
    assert_eq!(p2_main.video_tracks[0].clips[1].source_kind, ClipSourceKind::SolidColor);
    assert_eq!(
        p2_main.video_tracks[0].clips[1].solid_color.map(|c| c.color_rgb),
        Some([0xAD, 0x1A, 0x1A])
    );
    assert_eq!(p2_main.video_tracks[0].transitions[0].effect_id, "AE.ADBE MorphCut");
    assert_eq!(
        p2_main.video_tracks[0].clips[0].motion.scale_keyframes[0].interpolation,
        KeyframeInterpolation::Bezier
    );
    let p2_st = p2_main.audio_tracks[0].clips[0].start_ticks.expect("sub-frame start_ticks back in Premiere");
    assert!((p2_st - sub_start_ticks).abs() < tol_ticks);

    let p2_ndf = p_out
        .sequences
        .iter()
        .find(|s| s.name == "NTSC_2997_NDF")
        .unwrap();
    assert_eq!(p2_ndf.drop_frame(), Some(false));
    let p2_idf = p_out
        .sequences
        .iter()
        .find(|s| s.name == "NTSC_5994i_DF")
        .unwrap();
    assert_eq!(p2_idf.drop_frame(), Some(true));
    assert!(p2_idf.is_interlaced());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn openshot_e2e_pipeline_to_resolve_and_premiere() {
    let dir = std::env::temp_dir().join("aagedal_nle_openshot_e2e");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");

    // 1. Export demo Premiere project -> OpenShot .osp -> reload via pipeline
    let demo = nle_pipeline::load_demo_project().expect("load demo project");
    let osp_path = dir.join("studio_demo.osp");
    let osp_rep = nle_pipeline::write_project(
        &demo,
        NleFormat::OpenShot,
        &osp_path,
        &ConversionOptions {
            target_format: NleFormat::OpenShot,
            ..Default::default()
        },
    )
    .expect("write studio_demo.osp");
    assert_eq!(osp_rep.target_format, NleFormat::OpenShot);
    assert!(osp_rep.video_clips_converted > 0);

    let loaded_osp = nle_pipeline::load_project(&osp_path).expect("load studio_demo.osp");
    assert_eq!(loaded_osp.source_format, NleFormat::OpenShot);
    assert_eq!(loaded_osp.sequences.len(), 1);
    assert!(!loaded_osp.sequences[0].video_tracks.is_empty());

    // 2. Analyze OpenShot effects & convert OpenShot .osp -> Resolve .drp
    let mut for_resolve = loaded_osp.clone();
    let plan_drp = analyze_project_effects(&for_resolve, &[], NleFormat::DaVinciResolve);
    apply_effect_decisions(
        &mut for_resolve,
        &plan_drp,
        &UserEffectDecisions::default(),
        true,
    );
    let drp_path = dir.join("from_openshot.drp");
    let drp_rep = nle_pipeline::write_project(
        &for_resolve,
        NleFormat::DaVinciResolve,
        &drp_path,
        &ConversionOptions::default(),
    )
    .expect("convert .osp -> .drp");
    assert_eq!(drp_rep.sequences_converted, 1);
    assert!(drp_rep.video_clips_converted > 0);
    let reread_drp = nle_pipeline::load_project(&drp_path).expect("re-read .drp");
    assert!(!reread_drp.sequences[0].video_tracks.is_empty());

    // 3. Convert OpenShot .osp -> Premiere .prproj
    let mut for_pr = loaded_osp.clone();
    let plan_pr = analyze_project_effects(&for_pr, &[], NleFormat::PremierePro);
    apply_effect_decisions(
        &mut for_pr,
        &plan_pr,
        &UserEffectDecisions::default(),
        true,
    );
    let pr_path = dir.join("from_openshot.prproj");
    let pr_rep = nle_pipeline::write_project(
        &for_pr,
        NleFormat::PremierePro,
        &pr_path,
        &ConversionOptions {
            target_format: NleFormat::PremierePro,
            ..Default::default()
        },
    )
    .expect("convert .osp -> .prproj");
    assert_eq!(pr_rep.sequences_converted, 1);
    assert!(pr_rep.video_clips_converted > 0);
    let reread_pr = nle_pipeline::load_project(&pr_path).expect("re-read .prproj");
    assert!(!reread_pr.sequences[0].video_tracks.is_empty());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn tier1_parity_review_regressions_unused_still_working_cs_transparent_video_and_openshot_mapping() {
    use nle_core::{
        Clip, ClipSourceKind, ColorConfig, EffectCategory, EffectInstance, EffectParameter,
        MediaAsset, MediaKind, Project, Rational, Sequence, SequenceKind, SolidColorData, Track,
        TrackKind,
    };

    let dir = std::env::temp_dir().join("aagedal_nle_tier1_review_regressions");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");

    let fps = Rational::FPS_25;
    let proj = Project {
        name: "Tier1ReviewRegressions".into(),
        source_format: NleFormat::DaVinciResolve,
        color_config: ColorConfig {
            working_space: Some("ACEScct".into()),
            ..Default::default()
        },
        media_assets: vec![
            MediaAsset {
                id: "m_unused_still".into(),
                name: "UnusedLogo.png".into(),
                path: "/media/UnusedLogo.png".into(),
                proxy_path: None,
                media_kind: MediaKind::Image,
                width: 1920,
                height: 1080,
                frame_rate: fps,
                duration_frames: 125,
                source_tc_frame: 0,
                source_tc_string: "00:00:00:00".into(),
                audio_channels: 0,
                audio_sample_rate: 0,
                audio_stream_channels: vec![],
                audio_track_mappings: vec![],
                color_space: None,
                video_codec: None,
                audio_codec: None,
                alpha_mode: Default::default(),
                data_levels: Default::default(),
                pixel_aspect_ratio: None,
                rotation_deg: None,
                label_name: None,
                label_preset_index: None,
                mark_in: None,
                mark_out: None,
                markers: vec![],
                metadata: Default::default(),
                custom_metadata: Default::default(),
            },
            MediaAsset {
                id: "m_vid".into(),
                name: "Shot.mov".into(),
                path: "/media/Shot.mov".into(),
                proxy_path: None,
                media_kind: MediaKind::Video,
                width: 1920,
                height: 1080,
                frame_rate: fps,
                duration_frames: 250,
                source_tc_frame: 0,
                source_tc_string: "00:00:00:00".into(),
                audio_channels: 2,
                audio_sample_rate: 48_000,
                audio_stream_channels: vec![2],
                audio_track_mappings: vec![],
                color_space: None,
                video_codec: Some("apcn".into()),
                audio_codec: Some("pcm".into()),
                alpha_mode: Default::default(),
                data_levels: Default::default(),
                pixel_aspect_ratio: None,
                rotation_deg: None,
                label_name: None,
                label_preset_index: None,
                mark_in: None,
                mark_out: None,
                markers: vec![],
                metadata: Default::default(),
                custom_metadata: Default::default(),
            },
        ],
        sequences: vec![Sequence {
            id: "seq_main".into(),
            name: "Main".into(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            frame_rate: fps,
            duration_frames: 100,
            start_tc_frame: 0,
            mark_in: None,
            mark_out: None,
            video_tracks: vec![Track {
                index: 1,
                kind: TrackKind::Video,
                name: "V1".into(),
                clips: vec![
                    Clip {
                        id: "c_vid".into(),
                        name: "Shot.mov".into(),
                        media_id: "m_vid".into(),
                        media_path: "/media/Shot.mov".into(),
                        media_kind: MediaKind::Video,
                        source_kind: ClipSourceKind::Media,
                        start_frame: 0,
                        end_frame: 50,
                        source_in_frame: 0,
                        source_out_frame: 50,
                        source_fps: fps,
                        source_width: 1920,
                        source_height: 1080,
                        enabled: true,
                        effects: vec![EffectInstance {
                            id: "fx_rblur".into(),
                            match_name: "com.blackmagicdesign.resolvefx.gaussianblur".into(),
                            display_name: "Gaussian Blur".into(),
                            category: EffectCategory::Blur,
                            media_kind: TrackKind::Video,
                            enabled: true,
                            is_intrinsic: false,
                            is_animated: false,
                            parameters: vec![EffectParameter {
                                id: "radius".into(),
                                name: "Radius".into(),
                                value: "7.5".into(),
                                is_animated: false,
                            }],
                            masks: vec![],
                        }],
                        ..Default::default()
                    },
                    Clip {
                        id: "c_trnv".into(),
                        name: "Transparent Overlay".into(),
                        media_kind: MediaKind::Image,
                        source_kind: ClipSourceKind::SolidColor,
                        start_frame: 50,
                        end_frame: 100,
                        source_fps: fps,
                        enabled: true,
                        solid_color: Some(SolidColorData {
                            color_rgb: [0, 0, 0],
                            alpha: 0.0,
                        }),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            }],
            audio_tracks: vec![],
            subtitle_tracks: vec![],
            audio_buses: vec![],
            markers: vec![],
            metadata: Default::default(),
        }],
        ..Default::default()
    };

    // 1. Unused still image in .drp must stay MediaKind::Image on round-trip
    let drp_path = dir.join("unused_still.drp");
    nle_resolve::write_drp_file(
        &proj,
        &drp_path,
        &ConversionOptions {
            target_format: NleFormat::DaVinciResolve,
            include_unused_media: true,
            ..Default::default()
        },
    )
    .expect("write drp");
    let drp_rt = nle_resolve::read_drp_file(&drp_path).expect("read drp");
    let unused_still = drp_rt
        .media_assets
        .iter()
        .find(|a| a.name == "UnusedLogo.png")
        .expect("unused still preserved");
    assert_eq!(unused_still.media_kind, MediaKind::Image);

    // 2. Resolve color_config.working_space -> Premiere <WorkingColorSpace>, and Transparent Video alpha == 0.0
    let pr_path = dir.join("from_resolve.prproj");
    nle_premiere::write_prproj_file(
        &proj,
        &pr_path,
        &ConversionOptions {
            target_format: NleFormat::PremierePro,
            ..Default::default()
        },
    )
    .expect("write prproj");
    let pr_rt = nle_premiere::read_prproj_file(&pr_path).expect("read prproj");
    assert_eq!(
        pr_rt.sequences[0]
            .metadata
            .get(nle_core::META_SEQ_COLOR_SPACE)
            .map(String::as_str),
        Some("ACEScct")
    );
    let trnv_rt = &pr_rt.sequences[0].video_tracks[0].clips[1];
    assert_eq!(trnv_rt.source_kind, ClipSourceKind::SolidColor);
    assert!(
        trnv_rt
            .solid_color
            .is_some_and(|s| s.alpha.abs() < 1e-4),
        "Transparent Video should round-trip with alpha == 0.0, got {:?}",
        trnv_rt.solid_color
    );

    // 3. Resolve OFX Gaussian Blur mapped to OpenShot through effect mapper -> OpenShot Blur effect
    let mut for_osp = proj.clone();
    let plan = analyze_project_effects(&for_osp, &[], NleFormat::OpenShot);
    apply_effect_decisions(&mut for_osp, &plan, &UserEffectDecisions::default(), true);
    let osp_path = dir.join("from_resolve.osp");
    nle_pipeline::write_project(
        &for_osp,
        NleFormat::OpenShot,
        &osp_path,
        &ConversionOptions {
            target_format: NleFormat::OpenShot,
            ..Default::default()
        },
    )
    .expect("write osp");
    let osp_rt = nle_pipeline::load_project(&osp_path).expect("read osp");
    assert!(
        osp_rt.sequences[0].video_tracks[0].clips[0]
            .effects
            .iter()
            .any(|e| e.match_name == "openshot.Blur"),
        "Resolve OFX Gaussian Blur should map and write as openshot.Blur"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

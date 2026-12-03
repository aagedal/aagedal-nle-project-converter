use nle_core::{
    ConversionOptions, ConversionReport, NleFormat, Project, ProjectInspection,
    detect_common_media_prefix_from_inspection, preview_relink_path,
};
use nle_effects::{
    EffectMappingPlan, EffectMappingPreset, UserEffectDecisions, analyze_project_effects,
};
use nle_pipeline::{ConversionPipelineParams, EffectPolicy};
use std::path::{Path, PathBuf};

pub const SUPPORTED_TARGETS: &[(NleFormat, &str)] = &[
    (NleFormat::DaVinciResolve, "DaVinci Resolve Native (.drp)"),
    (
        NleFormat::PremierePro,
        "Adobe Premiere Pro Native (.prproj)",
    ),
    (NleFormat::FinalCutPro, "Final Cut Pro (.fcpxml)"),
    (NleFormat::Kdenlive, "Kdenlive (.kdenlive)"),
    (NleFormat::OpenTimelineIo, "OpenTimelineIO (.otio)"),
    (NleFormat::Fcp7Xml, "FCP7 XML (.xml — Premiere / Resolve)"),
    (NleFormat::Edl, "CMX 3600 EDL (.edl)"),
    (NleFormat::Aaf, "AAF (.aaf — Avid / Pro Tools / Resolve)"),
    (NleFormat::NleProject, "Universal NLE Project (.nleproject)"),
];

#[derive(Debug, Clone)]
pub struct LoadedProject {
    pub project: Project,
    pub inspection: ProjectInspection,
    pub effect_plan: EffectMappingPlan,
    /// Cached common media prefix computed off-thread from `inspection` (avoids UI-thread `stat()` calls).
    pub detected_prefix: Option<String>,
    /// Original disk path (when loaded from disk rather than built-in demo), used for `.otioz` media extraction.
    pub source_path_buf: Option<PathBuf>,
    /// Number of embedded media files inside a `.otioz` bundle, if applicable.
    pub otioz_embedded_media_count: usize,
}

pub fn load_project_from_disk(path: &Path) -> Result<Project, String> {
    nle_pipeline::load_project(path)
}

pub fn effective_target_for(source_format: NleFormat, requested_target: NleFormat) -> NleFormat {
    nle_pipeline::effective_target_for(source_format, requested_target)
}

pub fn load_and_inspect_project(
    path: &Path,
    requested_target: NleFormat,
) -> Result<LoadedProject, String> {
    let project = load_project_from_disk(path)?;
    let target = effective_target_for(project.source_format, requested_target);
    let inspection = ProjectInspection::from_project(&project);
    let detected_prefix = detect_common_media_prefix_from_inspection(&inspection);
    let otioz_embedded_media_count = project
        .metadata
        .get("otioz_embedded_media_count")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(0);
    let effect_plan = analyze_project_effects(&project, &[], target);
    Ok(LoadedProject {
        project,
        inspection,
        effect_plan,
        detected_prefix,
        source_path_buf: Some(path.to_path_buf()),
        otioz_embedded_media_count,
    })
}

pub fn load_demo_project(requested_target: NleFormat) -> Result<LoadedProject, String> {
    let project = nle_pipeline::load_demo_project()?;
    let target = effective_target_for(project.source_format, requested_target);
    let inspection = ProjectInspection::from_project(&project);
    let detected_prefix = detect_common_media_prefix_from_inspection(&inspection);
    let effect_plan = analyze_project_effects(&project, &[], target);
    Ok(LoadedProject {
        project,
        inspection,
        effect_plan,
        detected_prefix,
        source_path_buf: None,
        otioz_embedded_media_count: 0,
    })
}

#[cfg(test)]
pub fn run_conversion(
    source_project: &Project,
    output_path: &Path,
    options: ConversionOptions,
    decisions: &UserEffectDecisions,
) -> Result<ConversionReport, String> {
    run_conversion_owned(source_project.clone(), output_path, options, decisions, None, false)
}

pub fn run_conversion_owned(
    project: Project,
    output_path: &Path,
    options: ConversionOptions,
    decisions: &UserEffectDecisions,
    source_archive_path: Option<&Path>,
    extract_bundle_media: bool,
) -> Result<ConversionReport, String> {
    nle_pipeline::convert_project_owned(
        project,
        ConversionPipelineParams {
            output_path,
            options,
            effect_policy: EffectPolicy::Recommended,
            decision_overrides: Some(decisions),
            pre_messages: Vec::new(),
            source_archive_path,
            extract_bundle_media,
        },
    )
}

pub fn save_effect_preset(path: &Path, preset: &EffectMappingPreset) -> Result<(), String> {
    nle_pipeline::save_effect_preset(path, preset)
}

pub fn load_effect_preset(path: &Path) -> Result<EffectMappingPreset, String> {
    nle_pipeline::load_effect_preset(path)
}

/// Count how many media assets in `project` match at least one active relink rule.
pub fn count_matching_relink_rules(
    project: &Project,
    rules: &[nle_core::PathRelinkRule],
) -> (usize, usize) {
    nle_core::count_matching_relink_rules(project, rules)
}

/// Suggest the longest common media directory prefix for relinking missing paths.
#[allow(dead_code)]
pub fn detect_common_media_prefix(project: &Project) -> Option<String> {
    nle_core::detect_common_media_prefix(project)
}

/// Return a sample `(before, after)` path pair showing how the active relink rules rewrite a real media path.
pub fn preview_relink_sample(
    project: &Project,
    rules: &[nle_core::PathRelinkRule],
) -> Option<(String, String)> {
    if rules.is_empty() {
        return None;
    }
    for asset in &project.media_assets {
        if let Some(after) = preview_relink_path(&asset.path, rules) {
            return Some((asset.path.clone(), after));
        }
    }
    None
}

#[cfg(test)]
mod tests {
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
        let reloaded = load_and_inspect_project(&drp_path, NleFormat::DaVinciResolve)
            .expect("reload written drp");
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
            &[nle_core::PathRelinkRule {
                from_prefix: "/Media".into(),
                to_prefix: "/Volumes/RAID".into(),
            }],
        );
        assert!(total > 0);
        assert!(matched > 0);
        let (zero_matched, _) = count_matching_relink_rules(
            &loaded.project,
            &[nle_core::PathRelinkRule {
                from_prefix: "/NonExistentDrive".into(),
                to_prefix: "/Volumes/RAID".into(),
            }],
        );
        assert_eq!(zero_matched, 0);

        let multi_rules = vec![
            nle_core::PathRelinkRule {
                from_prefix: "/NonExistentDrive".into(),
                to_prefix: "/Volumes/A".into(),
            },
            nle_core::PathRelinkRule {
                from_prefix: "/Media".into(),
                to_prefix: "/Volumes/B".into(),
            },
        ];
        let (multi_matched, multi_total) =
            count_matching_relink_rules(&loaded.project, &multi_rules);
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
        run_conversion(&loaded.project, &otio_path, otio_opts, &decisions)
            .expect("convert to otio");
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
        let reloaded_fcp7 = load_and_inspect_project(&fcp7_path, NleFormat::Fcp7Xml)
            .expect("reload written fcp7 xml");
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

        let _ = std::fs::remove_dir_all(&dir);
    }
}

use nle_core::{
    ConversionMessage, ConversionOptions, ConversionReport, NleFormat, Project, ProjectInspection,
    Severity, apply_relink_rules, detect_common_media_prefix_from_inspection,
    flatten_nested_and_multicam_clips, preview_relink_path,
};
use nle_effects::{
    EffectMappingPlan, EffectMappingPreset, UserEffectDecisions, analyze_project_effects,
    apply_effect_decisions,
};
use std::collections::HashMap;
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
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if path.is_dir() && ext.is_empty() && nle_interchange::is_avid_project_dir(path) {
        return nle_interchange::read_avid_project(path).map_err(|e| e.to_string());
    }
    match ext.as_str() {
        "prproj" => nle_premiere::read_prproj_file(path).map_err(|e| e.to_string()),
        "drp" | "drt" => nle_resolve::read_drp_file(path).map_err(|e| e.to_string()),
        "fcpxml" | "fcpxmld" => nle_interchange::read_fcpxml_file(path).map_err(|e| e.to_string()),
        "fcpbundle" => nle_interchange::read_fcpbundle_file(path).map_err(|e| e.to_string()),
        "avp" | "avb" => nle_interchange::read_avid_project(path).map_err(|e| e.to_string()),
        "kdenlive" => nle_interchange::read_kdenlive_file(path).map_err(|e| e.to_string()),
        "otio" | "otiod" | "otioz" => {
            nle_interchange::read_otio_file(path).map_err(|e| e.to_string())
        }
        "xml" => nle_interchange::read_xml_interchange_file(path).map_err(|e| e.to_string()),
        "edl" => nle_interchange::read_edl_file(path).map_err(|e| e.to_string()),
        "aaf" => nle_interchange::read_aaf_file(path).map_err(|e| e.to_string()),
        "nleproject" | "nleprojz" => {
            nle_interchange::read_nleproject_file(path).map_err(|e| e.to_string())
        }
        _ if path.is_dir() && nle_interchange::is_avid_project_dir(path) => {
            nle_interchange::read_avid_project(path).map_err(|e| e.to_string())
        }
        _ => Err(format!(
            "Unsupported project file '.{ext}'. Supported inputs: .prproj (Premiere Pro), .drp/.drt (DaVinci Resolve), .fcpbundle/.fcpxml/.fcpxmld (Final Cut Pro), Avid project folder/.avp/.avb (Avid Media Composer), .kdenlive (Kdenlive), .otio/.otiod/.otioz (OpenTimelineIO), .xml (FCP7 XML), .edl (CMX 3600 EDL), .aaf (AAF)."
        )),
    }
}

pub fn effective_target_for(source_format: NleFormat, requested_target: NleFormat) -> NleFormat {
    if source_format == requested_target {
        match source_format {
            NleFormat::DaVinciResolve => NleFormat::PremierePro,
            _ => NleFormat::DaVinciResolve,
        }
    } else {
        requested_target
    }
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
    let xml = nle_premiere::sample_prproj_xml();
    let mut project = nle_premiere::parse_prproj_xml(&xml, "Studio_Demo_Commercial")
        .map_err(|e| e.to_string())?;
    project.source_path = Some("Built-in Demo (.prproj)".to_string());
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
    mut project: Project,
    output_path: &Path,
    mut options: ConversionOptions,
    decisions: &UserEffectDecisions,
    source_archive_path: Option<&Path>,
    extract_bundle_media: bool,
) -> Result<ConversionReport, String> {
    let mut pre_messages = Vec::new();

    if extract_bundle_media
        && let Some(input_path) = source_archive_path
        && input_path
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("otioz"))
        && project.metadata.contains_key("otioz_embedded_media_count")
    {
        let abs_output = if output_path.is_absolute() {
            output_path.to_path_buf()
        } else {
            std::env::current_dir()
                .map_err(|e| e.to_string())?
                .join(output_path)
        };
        let out_parent = abs_output
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let out_stem = abs_output
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("otioz");
        let media_dest = out_parent.join(format!("{out_stem}_bundle"));
        let extracted = nle_interchange::extract_otioz_media(input_path, &media_dest)
            .map_err(|e| e.to_string())?;
        if !extracted.is_empty() {
            let mut path_remap = HashMap::new();
            for asset in &mut project.media_assets {
                if let Some(entry_key) = asset.metadata.get("otioz_archive_entry")
                    && let Some(new_path) = extracted.get(entry_key)
                {
                    let new_str = new_path.to_string_lossy().into_owned();
                    path_remap.insert(asset.path.clone(), new_str.clone());
                    asset.path = new_str;
                }
            }
            for seq in &mut project.sequences {
                for track in seq
                    .video_tracks
                    .iter_mut()
                    .chain(seq.audio_tracks.iter_mut())
                {
                    for clip in &mut track.clips {
                        if let Some(new_str) = path_remap.get(&clip.media_path) {
                            clip.media_path = new_str.clone();
                        }
                    }
                }
            }
            for bin in &mut project.bins {
                for p in &mut bin.media_paths {
                    if let Some(new_str) = path_remap.get(p) {
                        *p = new_str.clone();
                    }
                }
            }
            pre_messages.push(ConversionMessage {
                severity: Severity::Info,
                code: "OTIOZ_MEDIA_EXTRACTED".into(),
                sequence: None,
                clip: None,
                message: format!(
                    "Extracted {} embedded .otioz media file(s) to {}",
                    extracted.len(),
                    media_dest.display()
                ),
            });
        }
    }

    apply_relink_rules(&mut project, &options.relink_rules);

    if options.flatten_nested_and_multicam {
        let flat = flatten_nested_and_multicam_clips(&mut project);
        pre_messages.extend(flat.messages);
        options.flatten_nested_and_multicam = false;
    }

    // Decouple original project markers (`include_markers`) from effect review markers
    // (`inject_effect_review_markers`) so disabling timeline markers never silently drops review markers.
    let preserve_source_markers = options.include_markers;
    if !preserve_source_markers && options.inject_effect_review_markers {
        for seq in &mut project.sequences {
            seq.markers.clear();
            for tr in seq
                .video_tracks
                .iter_mut()
                .chain(seq.audio_tracks.iter_mut())
            {
                tr.markers.clear();
                for clip in &mut tr.clips {
                    clip.markers.clear();
                }
            }
        }
    }

    let plan = analyze_project_effects(
        &project,
        &options.selected_sequence_ids,
        options.target_format,
    );
    let fx_summary = apply_effect_decisions(
        &mut project,
        &plan,
        decisions,
        options.inject_effect_review_markers,
    );
    if !preserve_source_markers && fx_summary.markers_injected > 0 {
        options.include_markers = true;
    }
    if fx_summary.disable_lumetri_native {
        options.include_lumetri_grades = false;
    }

    let mut report = match options.target_format {
        NleFormat::PremierePro => nle_premiere::write_prproj_file(&project, output_path, &options)
            .map_err(|e| e.to_string())?,
        NleFormat::DaVinciResolve => nle_resolve::write_drp_file(&project, output_path, &options)
            .map_err(|e| e.to_string())?,
        NleFormat::FinalCutPro => {
            nle_interchange::write_fcpxml_file(&project, output_path, &options)
                .map_err(|e| e.to_string())?
        }
        NleFormat::Kdenlive => {
            nle_interchange::write_kdenlive_file(&project, output_path, &options)
                .map_err(|e| e.to_string())?
        }
        NleFormat::OpenTimelineIo => {
            nle_interchange::write_otio_file(&project, output_path, &options)
                .map_err(|e| e.to_string())?
        }
        NleFormat::Fcp7Xml => nle_interchange::write_fcp7_xml_file(&project, output_path, &options)
            .map_err(|e| e.to_string())?,
        NleFormat::Edl => nle_interchange::write_edl_file(&project, output_path, &options)
            .map_err(|e| e.to_string())?,
        NleFormat::Aaf => nle_interchange::write_aaf_file(&project, output_path, &options)
            .map_err(|e| e.to_string())?,
        NleFormat::NleProject => {
            nle_interchange::write_nleproject_file(&project, output_path, &options)
                .map_err(|e| e.to_string())?
        }
        NleFormat::AvidMediaComposer => {
            return Err(
                "Writing native Avid .avp/.avb bins is not supported yet; choose AAF (.aaf) for Avid Media Composer."
                    .to_string(),
            );
        }
    };

    report.effect_markers_injected = fx_summary.markers_injected;
    pre_messages.append(&mut report.messages);
    pre_messages.extend(fx_summary.messages);
    report.messages = pre_messages;
    Ok(report)
}

pub fn save_effect_preset(path: &Path, preset: &EffectMappingPreset) -> Result<(), String> {
    let json = serde_json::to_vec_pretty(preset).map_err(|e| e.to_string())?;
    nle_core::atomic_write_bytes(path, &json).map_err(|e| e.to_string())
}

pub fn load_effect_preset(path: &Path) -> Result<EffectMappingPreset, String> {
    let raw = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    if let Ok(preset) = serde_json::from_str::<EffectMappingPreset>(&raw) {
        return Ok(preset);
    }
    let decisions = UserEffectDecisions::from_json_str(&raw).map_err(|e| e.to_string())?;
    let name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Imported Decisions")
        .to_string();
    Ok(EffectMappingPreset {
        name,
        source_format: NleFormat::PremierePro,
        target_format: NleFormat::DaVinciResolve,
        decisions,
    })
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

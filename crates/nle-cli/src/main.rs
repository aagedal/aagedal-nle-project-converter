use clap::{Parser, Subcommand, ValueEnum};
use nle_core::{
    ConversionMessage, ConversionOptions, NleFormat, Project, ProjectInspection, SequenceKind,
    Severity, flatten_nested_and_multicam_clips,
};
use nle_effects::{
    EffectMappingPreset, InstalledPluginRegistry, MappingAction, UserEffectDecisions,
    analyze_project_effects, apply_effect_decisions,
};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum EffectPolicyArg {
    /// Use recommended native / equivalent mappings (default)
    Recommended,
    /// Convert all non-native effects to timeline review markers only
    Markers,
    /// Skip all non-native effects
    Skip,
}

#[derive(Parser)]
#[command(
    name = "nle-convert",
    version,
    about = "Direct open-source NLE project converter (Premiere Pro ↔ DaVinci Resolve, Final Cut Pro, Avid Media Composer, Kdenlive, OTIO, FCP7 XML, EDL, AAF)"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Inspect a .prproj, .drp/.drt, .fcpxml/.fcpxmld, .fcpbundle, Avid project/.avp/.avb, .kdenlive, .otio/.otiod/.otioz, .xml, .edl, or .aaf project
    Inspect {
        input: PathBuf,
        /// Target format for effect mapping analysis (drp, prproj, fcpxml, kdenlive, otio, xml, edl, aaf; defaults automatically to the opposite NLE)
        #[arg(long)]
        target: Option<String>,
        /// Optional sequence ID or exact name to scope effect inspection / saved preset (repeatable)
        #[arg(long = "sequence")]
        sequences: Vec<String>,
        /// Emit machine-readable JSON inspection and effect plan output
        #[arg(long)]
        json: bool,
        /// List missing media file paths and suggest a --relink prefix
        #[arg(long)]
        missing_media: bool,
        /// Write an editable EffectMappingPreset JSON file with the recommended defaults for this project
        #[arg(long)]
        save_preset: Option<PathBuf>,
    },
    /// Convert a .prproj, .drp/.drt, .fcpxml/.fcpxmld, .fcpbundle, Avid project/.avp/.avb, .kdenlive, .otio/.otiod/.otioz, .xml, .edl, or .aaf directly to .prproj, .drp, .fcpxml, .kdenlive, .otio, .xml, .edl, or .aaf
    Convert {
        input: PathBuf,
        #[arg(short, long)]
        output: PathBuf,
        /// Optional JSON effect mapping decisions or GUI-saved EffectMappingPreset file
        #[arg(long)]
        preset: Option<PathBuf>,
        /// Default policy for detected effects when not overridden by --preset
        #[arg(long, value_enum, default_value_t = EffectPolicyArg::Recommended)]
        effect_policy: EffectPolicyArg,
        /// Optional path relink rule in FROM=TO format (repeatable)
        #[arg(long)]
        relink: Vec<String>,
        /// Optional output project name override
        #[arg(long)]
        project_name: Option<String>,
        /// Optional sequence ID or exact name to convert (repeatable; defaults to all sequences)
        #[arg(long = "sequence")]
        sequences: Vec<String>,
        /// Flatten nested sequences, compound clips, and multicam cuts into source media clips
        #[arg(long)]
        flatten_nested: bool,
        /// Extract embedded media files from a `.otioz` bundle alongside the output project and link to them
        #[arg(long)]
        extract_bundle_media: bool,
        /// Do not recreate project bins / Media Pool folders
        #[arg(long)]
        no_bins: bool,
        /// Do not include unplaced project bin media assets
        #[arg(long)]
        no_unused_media: bool,
        /// Do not preserve original timeline markers
        #[arg(long)]
        no_markers: bool,
        /// Do not preserve clip label colors
        #[arg(long)]
        no_clip_colors: bool,
        /// Do not translate Lumetri / Resolve primary color grades
        #[arg(long)]
        no_grades: bool,
        /// Do not inject review markers for mapped/unmapped effects
        #[arg(long)]
        no_fx_markers: bool,
        /// Emit machine-readable JSON ConversionReport output
        #[arg(long)]
        json: bool,
    },
    /// Generate a sample .prproj file containing bins, Lumetri, Motion, and app-exclusive effects
    Demo { output: PathBuf },
    /// Scan locally installed third-party NLE plugins (Premiere MediaCore, Resolve OFX, FCP FxPlug, AU/VST3)
    Plugins {
        /// Show all installed third-party plugins (by default shows plugins installed in 2+ NLEs)
        #[arg(long)]
        all: bool,
        /// Emit machine-readable JSON output
        #[arg(long)]
        json: bool,
    },
}

fn writable_format_from_ext(ext: &str) -> Option<NleFormat> {
    match ext.trim_start_matches('.').to_ascii_lowercase().as_str() {
        "prproj" => Some(NleFormat::PremierePro),
        "drp" => Some(NleFormat::DaVinciResolve),
        "fcpxml" => Some(NleFormat::FinalCutPro),
        "kdenlive" => Some(NleFormat::Kdenlive),
        "otio" => Some(NleFormat::OpenTimelineIo),
        "xml" => Some(NleFormat::Fcp7Xml),
        "edl" => Some(NleFormat::Edl),
        "aaf" => Some(NleFormat::Aaf),
        _ => None,
    }
}

fn default_target_for_source(source: NleFormat) -> NleFormat {
    match source {
        NleFormat::DaVinciResolve => NleFormat::PremierePro,
        _ => NleFormat::DaVinciResolve,
    }
}

fn resolve_selected_sequences(
    project: &Project,
    selectors: &[String],
) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    if selectors.is_empty() {
        return Ok(Vec::new());
    }
    let mut selected = Vec::new();
    let mut unmatched = Vec::new();
    for q in selectors {
        let mut matched_any = false;
        for s in &project.sequences {
            if q == &s.id || q.eq_ignore_ascii_case(&s.name) {
                if !selected.contains(&s.id) {
                    selected.push(s.id.clone());
                }
                matched_any = true;
            }
        }
        if !matched_any {
            unmatched.push(q.as_str());
        }
    }
    if !unmatched.is_empty() {
        let available: Vec<&str> = project.sequences.iter().map(|s| s.name.as_str()).collect();
        return Err(format!(
            "Sequence(s) not found: {}. Available sequences: {}",
            unmatched.join(", "),
            if available.is_empty() {
                "(none)".to_string()
            } else {
                available.join(", ")
            }
        )
        .into());
    }
    Ok(selected)
}

fn load_project(path: &Path) -> Result<Project, Box<dyn std::error::Error>> {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if path.is_dir() && ext.is_empty() && nle_interchange::is_avid_project_dir(path) {
        return Ok(nle_interchange::read_avid_project(path)?);
    }
    match ext.as_str() {
        "prproj" => Ok(nle_premiere::read_prproj_file(path)?),
        "drp" | "drt" => Ok(nle_resolve::read_drp_file(path)?),
        "fcpxml" | "fcpxmld" => Ok(nle_interchange::read_fcpxml_file(path)?),
        "fcpbundle" => Ok(nle_interchange::read_fcpbundle_file(path)?),
        "avp" | "avb" => Ok(nle_interchange::read_avid_project(path)?),
        "kdenlive" => Ok(nle_interchange::read_kdenlive_file(path)?),
        "otio" | "otiod" | "otioz" => Ok(nle_interchange::read_otio_file(path)?),
        "xml" => Ok(nle_interchange::read_xml_interchange_file(path)?),
        "edl" => Ok(nle_interchange::read_edl_file(path)?),
        "aaf" => Ok(nle_interchange::read_aaf_file(path)?),
        _ if path.is_dir() && nle_interchange::is_avid_project_dir(path) => {
            Ok(nle_interchange::read_avid_project(path)?)
        }
        _ => Err(format!(
            "Unsupported input format '.{ext}'. Supported: .prproj, .drp, .drt, .fcpxml, .fcpxmld, .fcpbundle, Avid project folder/.avp/.avb, .kdenlive, .otio, .otiod, .otioz, .xml, .edl, .aaf"
        )
        .into()),
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::parse();
    match cli.command {
        Commands::Demo { output } => {
            nle_premiere::write_sample_prproj(&output)?;
            println!("Wrote demo Premiere Pro project to {}", output.display());
        }
        Commands::Plugins { all, json } => {
            let reg = InstalledPluginRegistry::scan_system();
            let min_nles = if all { 1 } else { 2 };
            let groups = reg.grouped_plugins(min_nles);
            if json {
                println!("{}", serde_json::to_string_pretty(&groups)?);
                return Ok(());
            }
            if groups.is_empty() {
                if all {
                    println!("No third-party NLE plugins detected in standard system folders.");
                } else {
                    println!(
                        "No cross-NLE third-party plugins (installed in 2+ NLEs) detected. Run with --all to list single-NLE plugins."
                    );
                }
                return Ok(());
            }
            println!(
                "Detected {} {} third-party plugin(s) ({} total installations scanned):",
                groups.len(),
                if all { "installed" } else { "cross-NLE" },
                reg.plugins().len()
            );
            for g in &groups {
                println!("  • {} [{:?}]", g.name, g.media_kind);
                for inst in &g.installations {
                    let ver = inst
                        .version
                        .as_deref()
                        .map(|v| format!(" v{v}"))
                        .unwrap_or_default();
                    println!(
                        "      - {} ({}{ver}): {}",
                        inst.target_nle.short_name(),
                        inst.format.short_label(),
                        inst.native_id
                    );
                }
            }
        }
        Commands::Inspect {
            input,
            target,
            sequences,
            json,
            missing_media,
            save_preset,
        } => {
            let project = load_project(&input)?;
            let inspection = ProjectInspection::from_project(&project);
            let target_fmt = match target {
                Some(t) => writable_format_from_ext(&t).ok_or_else(|| {
                    format!(
                        "Unsupported target format '{t}'. Supported: drp, prproj, fcpxml, kdenlive, otio, xml, edl, aaf"
                    )
                })?,
                None => default_target_for_source(project.source_format),
            };
            let selected_sequence_ids = resolve_selected_sequences(&project, &sequences)?;
            let plan = analyze_project_effects(&project, &selected_sequence_ids, target_fmt);

            if let Some(preset_path) = save_preset {
                let mut actions = std::collections::BTreeMap::new();
                for fx in &plan.effects {
                    actions.insert(fx.key.clone(), fx.default_action.clone());
                }
                let preset = EffectMappingPreset {
                    name: format!("{} Mapping Preset", inspection.name),
                    source_format: inspection.source_format,
                    target_format: target_fmt,
                    decisions: UserEffectDecisions { actions },
                };
                if let Some(parent) = preset_path.parent()
                    && !parent.as_os_str().is_empty()
                {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::write(&preset_path, serde_json::to_string_pretty(&preset)?)?;
                if !json {
                    println!("Saved effect mapping preset to {}", preset_path.display());
                }
            }

            if json {
                let payload = serde_json::json!({
                    "inspection": inspection,
                    "suggested_relink_prefix": nle_core::detect_common_media_prefix_from_inspection(&inspection),
                    "effect_plan": plan,
                });
                println!("{}", serde_json::to_string_pretty(&payload)?);
                return Ok(());
            }

            println!(
                "Project: {} ({})",
                inspection.name,
                inspection.source_format.display_name()
            );
            println!(
                "Bins: {} | Media: {} ({} missing) | Sequences: {}",
                inspection.bin_count,
                inspection.media_count,
                inspection.missing_media_count,
                inspection.sequences.len()
            );
            if inspection.missing_media_count > 0
                && let Some(embedded) = project.metadata.get("otioz_embedded_media_count")
            {
                println!(
                    "  Note: {embedded} media file(s) are embedded inside this .otioz bundle (pass --extract-bundle-media when converting to unpack and link them)."
                );
            }
            for seq in &inspection.sequences {
                let kind_tag = match seq.kind {
                    SequenceKind::CompoundClip => " [Compound]",
                    SequenceKind::MulticamClip => " [Multicam]",
                    SequenceKind::Timeline => "",
                };
                let mut extras = String::new();
                if seq.retimed_clip_count > 0 {
                    extras.push_str(&format!(" | {} retimed", seq.retimed_clip_count));
                }
                if seq.speed_ramp_clip_count > 0 {
                    extras.push_str(&format!(" ({} speed ramps)", seq.speed_ramp_clip_count));
                }
                if seq.nested_clip_count > 0 {
                    extras.push_str(&format!(
                        " | {} compound/multicam/nested",
                        seq.nested_clip_count
                    ));
                }
                if seq.audio_bus_count > 0 {
                    extras.push_str(&format!(" | {} audio buses", seq.audio_bus_count));
                }
                if seq.title_clip_count > 0 {
                    extras.push_str(&format!(" | {} titles", seq.title_clip_count));
                }
                if seq.adjustment_layer_count > 0 {
                    extras.push_str(&format!(
                        " | {} adjustment layers",
                        seq.adjustment_layer_count
                    ));
                }
                if seq.subtitle_cue_count > 0 {
                    extras.push_str(&format!(
                        " | ST:{} ({} subtitles)",
                        seq.subtitle_track_count, seq.subtitle_cue_count
                    ));
                }
                println!(
                    "  • {}{} — {}x{} @ {} fps | {} | V:{} ({} clips) A:{} ({} clips) | {} transitions | {} effects{}",
                    seq.name,
                    kind_tag,
                    seq.width,
                    seq.height,
                    seq.fps_label,
                    seq.duration_tc,
                    seq.video_track_count,
                    seq.video_clip_count,
                    seq.audio_track_count,
                    seq.audio_clip_count,
                    seq.transition_count,
                    seq.effect_count,
                    extras
                );
            }
            if missing_media {
                let missing: Vec<_> = inspection
                    .media_preview
                    .iter()
                    .filter(|m| !m.exists_on_disk)
                    .collect();
                if missing.is_empty() {
                    println!("\nAll media files exist at their recorded paths.");
                } else {
                    println!("\nMissing Media ({}):", missing.len());
                    for m in &missing {
                        println!("  • {} -> {}", m.name, m.path);
                    }
                    if let Some(prefix) =
                        nle_core::detect_common_media_prefix_from_inspection(&inspection)
                    {
                        println!("Suggested relink prefix: --relink \"{prefix}=<NEW_PATH>\"");
                    }
                }
            }
            if !plan.effects.is_empty() {
                println!("\nDetected Effects (target: {}):", target_fmt.short_name());
                for fx in &plan.effects {
                    println!(
                        "  [{:?}] {} ({}) × {} clips",
                        fx.fidelity, fx.display_name, fx.match_name, fx.clip_count
                    );
                }
            }
        }
        Commands::Convert {
            input,
            output,
            preset,
            effect_policy,
            relink,
            project_name,
            sequences,
            flatten_nested,
            extract_bundle_media,
            no_bins,
            no_unused_media,
            no_markers,
            no_clip_colors,
            no_grades,
            no_fx_markers,
            json,
        } => {
            let out_ext = output.extension().and_then(|s| s.to_str()).unwrap_or("");
            let target_fmt = writable_format_from_ext(out_ext).ok_or_else(|| {
                format!(
                    "Unsupported output extension '.{out_ext}'. Supported writable outputs: .drp, .prproj, .fcpxml, .kdenlive, .otio, .xml, .edl, .aaf"
                )
            })?;

            let mut relink_rules = Vec::with_capacity(relink.len());
            for r in relink {
                let Some((from, to)) = r.split_once('=') else {
                    return Err(format!(
                        "Invalid --relink value '{r}': expected FROM=TO format (e.g. \"D:\\Media=/Volumes/RAID/Media\")"
                    )
                    .into());
                };
                if from.trim().is_empty() {
                    return Err(format!(
                        "Invalid --relink value '{r}': FROM prefix before '=' cannot be empty"
                    )
                    .into());
                }
                relink_rules.push(nle_core::PathRelinkRule {
                    from_prefix: from.to_string(),
                    to_prefix: to.to_string(),
                });
            }

            let mut project = load_project(&input)?;
            if extract_bundle_media
                && input
                    .extension()
                    .and_then(|s| s.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("otioz"))
                && project.metadata.contains_key("otioz_embedded_media_count")
            {
                let out_parent = output
                    .parent()
                    .filter(|p| !p.as_os_str().is_empty())
                    .unwrap_or_else(|| Path::new("."));
                let out_stem = output
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or("otioz");
                let media_dest = out_parent.join(format!("{out_stem}_bundle"));
                let extracted = nle_interchange::extract_otioz_media(&input, &media_dest)?;
                if !extracted.is_empty() {
                    let mut path_remap = std::collections::HashMap::new();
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
                    if !json {
                        println!(
                            "Extracted {} embedded .otioz media file(s) to {}",
                            extracted.len(),
                            media_dest.display()
                        );
                    }
                }
            }
            let selected_sequence_ids = resolve_selected_sequences(&project, &sequences)?;

            let mut options = ConversionOptions {
                target_format: target_fmt,
                project_name,
                selected_sequence_ids,
                include_bins: !no_bins,
                include_unused_media: !no_unused_media,
                include_markers: !no_markers,
                include_clip_colors: !no_clip_colors,
                include_lumetri_grades: !no_grades,
                inject_effect_review_markers: !no_fx_markers,
                flatten_nested_and_multicam: flatten_nested,
                relink_rules,
            };
            nle_core::apply_relink_rules(&mut project, &options.relink_rules);

            let mut pre_messages = Vec::new();
            if options.flatten_nested_and_multicam {
                let flat = flatten_nested_and_multicam_clips(&mut project);
                pre_messages.extend(flat.messages);
                options.flatten_nested_and_multicam = false;
            }

            // Decouple --no-markers (source timeline markers) from --no-fx-markers (injected review markers)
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

            let plan =
                analyze_project_effects(&project, &options.selected_sequence_ids, target_fmt);
            let mut decisions = UserEffectDecisions::default();
            if effect_policy != EffectPolicyArg::Recommended {
                for fx in &plan.effects {
                    let action = match effect_policy {
                        EffectPolicyArg::Recommended => fx.default_action.clone(),
                        EffectPolicyArg::Markers => MappingAction::PlaceMarkerOnly,
                        EffectPolicyArg::Skip => MappingAction::Skip,
                    };
                    decisions.actions.insert(fx.key.clone(), action);
                }
            }
            if let Some(preset_path) = preset {
                let text = std::fs::read_to_string(&preset_path)?;
                if let Ok(full_preset) = serde_json::from_str::<EffectMappingPreset>(&text) {
                    if full_preset.target_format != target_fmt {
                        pre_messages.push(ConversionMessage {
                            severity: Severity::Warning,
                            code: "PRESET_TARGET_MISMATCH".into(),
                            sequence: None,
                            clip: None,
                            message: format!(
                                "Preset '{}' targets {} but output format is {}; applying matching keys.",
                                full_preset.name,
                                full_preset.target_format.short_name(),
                                target_fmt.short_name()
                            ),
                        });
                    }
                    decisions.actions.extend(full_preset.decisions.actions);
                } else {
                    let parsed = UserEffectDecisions::from_json_str(&text)?;
                    decisions.actions.extend(parsed.actions);
                }
            }
            let fx_summary = apply_effect_decisions(
                &mut project,
                &plan,
                &decisions,
                options.inject_effect_review_markers,
            );
            if !preserve_source_markers && fx_summary.markers_injected > 0 {
                options.include_markers = true;
            }
            if fx_summary.disable_lumetri_native {
                options.include_lumetri_grades = false;
            }

            let mut report = match target_fmt {
                NleFormat::PremierePro => {
                    nle_premiere::write_prproj_file(&project, &output, &options)?
                }
                NleFormat::DaVinciResolve => {
                    nle_resolve::write_drp_file(&project, &output, &options)?
                }
                NleFormat::FinalCutPro => {
                    nle_interchange::write_fcpxml_file(&project, &output, &options)?
                }
                NleFormat::Kdenlive => {
                    nle_interchange::write_kdenlive_file(&project, &output, &options)?
                }
                NleFormat::OpenTimelineIo => {
                    nle_interchange::write_otio_file(&project, &output, &options)?
                }
                NleFormat::Fcp7Xml => {
                    nle_interchange::write_fcp7_xml_file(&project, &output, &options)?
                }
                NleFormat::Edl => nle_interchange::write_edl_file(&project, &output, &options)?,
                NleFormat::Aaf => nle_interchange::write_aaf_file(&project, &output, &options)?,
                NleFormat::AvidMediaComposer => {
                    return Err(
                        "Writing native Avid .avp/.avb bins is not supported yet; export to .aaf for Avid Media Composer."
                            .into(),
                    );
                }
            };
            report.effect_markers_injected = fx_summary.markers_injected;
            pre_messages.append(&mut report.messages);
            pre_messages.extend(fx_summary.messages);
            report.messages = pre_messages;

            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!(
                    "Converted {} -> {} ({} sequences, {} video clips, {} audio clips, {} grades, {} markers, {} effect review markers)",
                    input.display(),
                    report.output_path,
                    report.sequences_converted,
                    report.video_clips_converted,
                    report.audio_clips_converted,
                    report.grades_attached,
                    report.markers_written,
                    report.effect_markers_injected
                );
                for msg in &report.messages {
                    println!("  [{:?}] {} ({})", msg.severity, msg.message, msg.code);
                }
            }
        }
    }
    Ok(())
}

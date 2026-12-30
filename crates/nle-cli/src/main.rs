use clap::{Parser, Subcommand, ValueEnum};
use nle_core::{
    ConversionOptions, ConversionReport, FcpNoteMapping, NleFormat, Project, ProjectInspection,
    SequenceKind, TimelineInspection, flatten_nested_and_multicam_clips,
};
use nle_draft::{
    CompileOptions, DraftSpec, FallbackProber, InitDraftOptions, InitSortOrder, MediaManifest,
    PatchOptions, PatchSpec, ProberMode, ScanOptions, apply_patch_to_project, compile_draft,
    draft_spec_json_schema, init_draft_from_manifest, media_manifest_json_schema,
    patch_spec_json_schema, scan_media_folder,
};
use nle_effects::{
    EffectMappingPreset, InstalledPluginRegistry, UserEffectDecisions, analyze_project_effects,
};
use nle_pipeline::{
    ConversionPipelineParams, EffectPolicy, default_target_for_source, load_effect_preset_for_target,
    paths_refer_to_same_file, resolve_selected_sequences, writable_format_from_ext,
};
use std::io::Read;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum SchemaKindArg {
    /// JSON Schema for DraftSpec (`nle-convert assemble`)
    Draft,
    /// JSON Schema for MediaManifest (`nle-convert scan --json`)
    Manifest,
    /// JSON Schema for Universal NLE Project (`.nleproject`)
    Nleproject,
    /// JSON Schema for PatchSpec (`nle-convert patch`)
    Patch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum FcpNoteMappingArg {
    /// Map Final Cut Pro Notes to/from Description (default)
    Description,
    /// Map Final Cut Pro Notes to/from Comments
    Comments,
    /// Map Final Cut Pro Notes to/from Log Note
    LogNote,
    /// Combine Description, Comments, and Log Note into labeled lines for FCP (and split back on import)
    Combine,
}

impl From<FcpNoteMappingArg> for FcpNoteMapping {
    fn from(value: FcpNoteMappingArg) -> Self {
        match value {
            FcpNoteMappingArg::Description => FcpNoteMapping::Description,
            FcpNoteMappingArg::Comments => FcpNoteMapping::Comments,
            FcpNoteMappingArg::LogNote => FcpNoteMapping::LogNote,
            FcpNoteMappingArg::Combine => FcpNoteMapping::Combine,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum EffectPolicyArg {
    /// Use recommended native / equivalent mappings (default)
    Recommended,
    /// Convert all non-native effects to timeline review markers only
    Markers,
    /// Skip all non-native effects
    Skip,
}

impl From<EffectPolicyArg> for EffectPolicy {
    fn from(value: EffectPolicyArg) -> Self {
        match value {
            EffectPolicyArg::Recommended => EffectPolicy::Recommended,
            EffectPolicyArg::Markers => EffectPolicy::Markers,
            EffectPolicyArg::Skip => EffectPolicy::Skip,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum InitSortArg {
    /// Order standalone clips lexicographically by relative path (default)
    Path,
    /// Order clips chronologically by embedded SMPTE timecode
    Timecode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum ProberModeArg {
    /// Prefer ffprobe when installed; fall back automatically to pure-Rust native container probing
    Auto,
    /// Require ffprobe (fail if ffprobe is unavailable)
    Ffprobe,
    /// Force pure-Rust native container probing (MP4/MOV/M4V/M4A, WAV/BWF, PNG, JPEG)
    Native,
}

impl From<ProberModeArg> for ProberMode {
    fn from(value: ProberModeArg) -> Self {
        match value {
            ProberModeArg::Auto => ProberMode::Auto,
            ProberModeArg::Ffprobe => ProberMode::Ffprobe,
            ProberModeArg::Native => ProberMode::Native,
        }
    }
}

#[derive(Parser)]
#[command(
    name = "nle-convert",
    version,
    about = "Direct open-source NLE project converter (Premiere Pro ↔ DaVinci Resolve, Final Cut Pro, Avid Media Composer, CapCut, Kdenlive, FilmCraft, OpenShot, Shotcut, OTIO, FCP7 XML, EDL, AAF)"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Inspect a .prproj, .drp/.drt, .fcpxml/.fcpxmld, .fcpbundle, Avid project/.avp/.avb, CapCut draft folder/draft_info.json, .kdenlive, .fcproj, .osp, .mlt, .otio/.otiod/.otioz, .xml, .edl, .aaf, or .nleproject/.nleprojz project
    Inspect {
        /// Project file or folder to inspect
        input: PathBuf,
        /// Target format for effect mapping analysis (drp, prproj, fcpxml, kdenlive, fcproj, osp, mlt, otio, xml, edl, aaf, nleproject; defaults automatically to the opposite NLE)
        #[arg(long)]
        target: Option<String>,
        /// Optional sequence ID or exact name to scope effect / timeline inspection or saved preset (repeatable)
        #[arg(long = "sequence")]
        sequences: Vec<String>,
        /// Include clip-by-clip timeline structure (tracks, clips, transitions, subtitles, markers)
        #[arg(long)]
        timeline: bool,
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
    /// Convert a .prproj, .drp/.drt, .fcpxml/.fcpxmld, .fcpbundle, Avid project/.avp/.avb, CapCut draft folder/draft_info.json, .kdenlive, .fcproj, .osp, .mlt, .otio/.otiod/.otioz, .xml, .edl, or .aaf directly to .prproj, .drp, .fcpxml, .kdenlive, .fcproj, .osp, .mlt, .otio, .xml, .edl, or .aaf
    Convert {
        /// Source project file or folder
        input: PathBuf,
        /// Output project path; its extension selects the target format (.drp, .prproj, .fcpxml, .kdenlive, .fcproj, .osp, .mlt, .otio, .xml, .edl, .aaf, .nleproject, .nleprojz)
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
        /// Allow replacing an existing file at -o/--output (off by default to protect earlier outputs)
        #[arg(long)]
        overwrite: bool,
        /// Allow overwriting the input project file in place (off by default to protect source files)
        #[arg(long)]
        in_place: bool,
        /// Target Adobe Premiere Pro version when writing `.prproj` (e.g. 2026, 2025, 2024, 2023, CS6, or v43)
        #[arg(long)]
        premiere_version: Option<String>,
        /// How Final Cut Pro's single editable Notes field maps to/from Description, Comments, or Log Note
        #[arg(long, value_enum, default_value_t = FcpNoteMappingArg::Description)]
        fcp_note_mapping: FcpNoteMappingArg,
        /// Emit machine-readable JSON ConversionReport output
        #[arg(long)]
        json: bool,
    },
    /// Downgrade an Adobe Premiere Pro project (.prproj), .prodset, or Production folder to an older Premiere Pro version (lossless XML-preserving downgrade with Premiere 2026 sparse-field reconstruction)
    Downgrade {
        /// Path to a .prproj file, .prodset file, or Premiere Pro Production folder (omit with --list-versions)
        input: Option<PathBuf>,
        /// Output file or Production folder path (defaults to a non-colliding sibling next to input)
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Target Premiere Pro release (e.g. 2025, 2024, 2023, 2022, CC2019, CS6, or v43; defaults to the release immediately below the source)
        #[arg(long = "to")]
        to: Option<String>,
        /// Allow overwriting an existing file at --output (or overwriting the input file in place when combined with --in-place)
        #[arg(long)]
        overwrite: bool,
        /// Allow overwriting the input file in place (off by default to protect source files)
        #[arg(long)]
        in_place: bool,
        /// Preview compatibility impact (what features may be lost, degraded, or auto-reconstructed) without writing any files
        #[arg(long, visible_alias = "preview")]
        dry_run: bool,
        /// List all supported Adobe Premiere Pro releases and internal schema versions
        #[arg(long)]
        list_versions: bool,
        /// Emit machine-readable JSON output
        #[arg(long)]
        json: bool,
    },
    /// Generate a sample .prproj file containing bins, Lumetri, Motion, and app-exclusive effects
    Demo {
        /// Output .prproj path
        output: PathBuf,
    },
    /// Scan locally installed third-party NLE plugins (Premiere MediaCore, Resolve OFX, FCP FxPlug, AU/VST3)
    Plugins {
        /// Show all installed third-party plugins (by default shows plugins installed in 2+ NLEs)
        #[arg(long)]
        all: bool,
        /// Emit machine-readable JSON output
        #[arg(long)]
        json: bool,
    },
    /// Scan a folder of media files via ffprobe, pair .srt / Whisper .json transcripts, and detect timecode sync groups
    Scan {
        /// Folder containing raw media files (and optional sidecar transcripts)
        dir: PathBuf,
        /// Optional output path to write the MediaManifest JSON file
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Emit machine-readable MediaManifest JSON to stdout
        #[arg(long)]
        json: bool,
        /// Only scan the top-level directory (do not recurse into subfolders)
        #[arg(long)]
        no_recursive: bool,
        /// Include hidden files and folders (starting with '.')
        #[arg(long)]
        include_hidden: bool,
        /// Optional comma-separated list of file extensions to include (e.g. "mov,mp4,wav")
        #[arg(long)]
        extensions: Option<String>,
        /// Path to the ffprobe binary (defaults to "ffprobe" on PATH)
        #[arg(long, default_value = "ffprobe")]
        ffprobe: PathBuf,
        /// Media metadata prober backend ("auto", "ffprobe", or "native")
        #[arg(long, value_enum, default_value_t = ProberModeArg::Auto)]
        prober: ProberModeArg,
        /// Maximum number of parallel prober worker threads
        #[arg(long, default_value_t = 8)]
        threads: usize,
    },
    /// Assemble a DraftSpec JSON file into a native NLE project (.drp, .prproj, .fcpxml, .kdenlive, .fcproj, .osp, .mlt, .otio, .xml, .edl, .aaf, .nleproject/.nleprojz)
    Assemble {
        /// Path to DraftSpec JSON file (use "-" to read JSON from stdin)
        spec: PathBuf,
        /// Output project file path (.drp, .prproj, .fcpxml, .kdenlive, .fcproj, .osp, .mlt, .otio, .xml, .edl, .aaf, .nleproject, .nleprojz). Required unless --validate-only is set.
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Optional pre-scanned MediaManifest JSON from `nle-convert scan` (avoids re-probing media)
        #[arg(long)]
        manifest: Option<PathBuf>,
        /// Override `media_root` from the DraftSpec / manifest
        #[arg(long)]
        media_root: Option<PathBuf>,
        /// Path to the ffprobe binary when probing media on the fly
        #[arg(long, default_value = "ffprobe")]
        ffprobe: PathBuf,
        /// Media metadata prober backend when probing on the fly ("auto", "ffprobe", or "native")
        #[arg(long, value_enum, default_value_t = ProberModeArg::Auto)]
        prober: ProberModeArg,
        /// Optional output project name override
        #[arg(long)]
        project_name: Option<String>,
        /// Clamp out-of-bounds source in/out points and short J/L-cut handles with warnings instead of errors
        #[arg(long)]
        clamp: bool,
        /// Treat validation warnings as hard errors
        #[arg(long)]
        strict: bool,
        /// Compile and validate the DraftSpec without writing an output NLE project
        #[arg(long)]
        validate_only: bool,
        /// Flatten multicam and compound clips into direct source clips before writing
        #[arg(long)]
        flatten_nested: bool,
        /// Do not emit project bins / Media Pool folders
        #[arg(long)]
        no_bins: bool,
        /// Do not include unplaced project bin media assets
        #[arg(long)]
        no_unused_media: bool,
        /// Do not include sequence/track/clip markers
        #[arg(long)]
        no_markers: bool,
        /// Do not include clip label colors
        #[arg(long)]
        no_clip_colors: bool,
        /// Optional path to dump the compiled canonical `nle_core::Project` IR JSON
        #[arg(long)]
        dump_ir: Option<PathBuf>,
        /// Target Adobe Premiere Pro version when writing `.prproj` (e.g. 2026, 2025, 2024, 2023, CS6, or v43)
        #[arg(long)]
        premiere_version: Option<String>,
        /// How Final Cut Pro's single editable Notes field maps to/from Description, Comments, or Log Note
        #[arg(long, value_enum, default_value_t = FcpNoteMappingArg::Description)]
        fcp_note_mapping: FcpNoteMappingArg,
        /// Emit machine-readable JSON output (DraftReport + optional ConversionReport)
        #[arg(long)]
        json: bool,
    },
    /// Scan a folder (or existing MediaManifest) and generate a starter stringout/selects DraftSpec JSON (auto-wiring detected timecode sync groups into multicams)
    InitDraft {
        /// Folder containing raw media files (and optional sidecar transcripts). Optional if --manifest is provided.
        dir: Option<PathBuf>,
        /// Optional pre-scanned MediaManifest JSON from `nle-convert scan` (avoids re-running ffprobe)
        #[arg(long)]
        manifest: Option<PathBuf>,
        /// Optional output path to write the generated DraftSpec JSON file
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Emit the generated DraftSpec JSON to stdout (default when --output is omitted)
        #[arg(long)]
        json: bool,
        /// Optional project name override (defaults to folder name)
        #[arg(long)]
        project_name: Option<String>,
        /// Name for the generated starter stringout sequence
        #[arg(long, default_value = "01_Stringout")]
        sequence_name: String,
        /// Starting SMPTE timecode for the generated sequence
        #[arg(long, default_value = "01:00:00:00")]
        start_tc: String,
        /// Sort order for clips on the starter spine
        #[arg(long, value_enum, default_value_t = InitSortArg::Path)]
        sort: InitSortArg,
        /// Do not auto-wire overlapping timecode sync groups into multicams
        #[arg(long)]
        no_multicam: bool,
        /// Also place standalone still images onto the stringout spine
        #[arg(long)]
        include_stills: bool,
        /// Also place standalone audio-only files onto the stringout spine
        #[arg(long)]
        include_audio: bool,
        /// Do not auto-enable a subtitle track when paired transcripts are detected
        #[arg(long)]
        no_subtitles: bool,
        /// Only scan the top-level directory (do not recurse into subfolders)
        #[arg(long)]
        no_recursive: bool,
        /// Include hidden files and folders (starting with '.')
        #[arg(long)]
        include_hidden: bool,
        /// Optional comma-separated list of file extensions to include (e.g. "mov,mp4,wav")
        #[arg(long)]
        extensions: Option<String>,
        /// Path to the ffprobe binary (defaults to "ffprobe" on PATH)
        #[arg(long, default_value = "ffprobe")]
        ffprobe: PathBuf,
        /// Media metadata prober backend ("auto", "ffprobe", or "native")
        #[arg(long, value_enum, default_value_t = ProberModeArg::Auto)]
        prober: ProberModeArg,
        /// Maximum number of parallel prober worker threads
        #[arg(long, default_value_t = 8)]
        threads: usize,
    },
    /// Non-destructively apply declarative edits (markers, B-roll/audio tracks, subtitles, appended selects sequences) onto an existing .nleproject, .drp, .prproj, or .fcpxml while preserving all existing grades, masks, and audio buses
    Patch {
        /// Existing input NLE project (.nleproject, .nleprojz, .drp, .prproj, .fcpxml, .kdenlive, .fcproj, .osp, .mlt, .otio, .xml, .edl, .aaf)
        input: PathBuf,
        /// Path to PatchSpec JSON file (use "-" to read JSON from stdin)
        patch: PathBuf,
        /// Output project path (.nleproject, .nleprojz, .drp, .prproj, .fcpxml, ...). Required unless --validate-only is set.
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Optional pre-scanned MediaManifest JSON for resolving newly added B-roll / audio clips
        #[arg(long)]
        manifest: Option<PathBuf>,
        /// Optional base folder for resolving newly added media or transcript paths
        #[arg(long)]
        media_root: Option<PathBuf>,
        /// Path to the ffprobe binary when probing newly added media on demand
        #[arg(long, default_value = "ffprobe")]
        ffprobe: PathBuf,
        /// Media metadata prober backend ("auto", "ffprobe", or "native")
        #[arg(long, value_enum, default_value_t = ProberModeArg::Auto)]
        prober: ProberModeArg,
        /// Clamp out-of-bounds source in/out points with warnings instead of errors
        #[arg(long)]
        clamp: bool,
        /// Treat validation warnings as hard errors
        #[arg(long)]
        strict: bool,
        /// Validate and dry-run the patch without writing an output file
        #[arg(long)]
        validate_only: bool,
        /// Allow overwriting the input project file in place (off by default to protect source files)
        #[arg(long)]
        in_place: bool,
        /// Emit machine-readable JSON output (PatchReport + optional ConversionReport)
        #[arg(long)]
        json: bool,
    },
    /// Print the JSON Schema (Draft 2020-12) for DraftSpec, MediaManifest, Universal NLE Project, or PatchSpec
    DraftSchema {
        /// Which schema to print ("draft", "manifest", "nleproject", or "patch")
        #[arg(long, value_enum, default_value_t = SchemaKindArg::Draft)]
        kind: SchemaKindArg,
    },
}

fn load_project(path: &Path) -> Result<Project, Box<dyn std::error::Error>> {
    if !path.exists() {
        return Err(format!("input project not found: {}", path.display()).into());
    }
    nle_pipeline::load_project(path)
        .map_err(|e| format!("failed to read {}: {e}", path.display()).into())
}

fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err}");
            std::process::ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::parse();
    match cli.command {
        Commands::Demo { output } => {
            nle_pipeline::write_demo_project(&output)?;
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
            timeline,
            json,
            missing_media,
            save_preset,
        } => {
            let project = load_project(&input)?;
            let inspection = ProjectInspection::from_project(&project);
            let target_fmt = match target {
                Some(t) => writable_format_from_ext(&t).ok_or_else(|| {
                    format!(
                        "Unsupported target format '{t}'. Supported: drp, prproj, fcpxml, kdenlive, fcproj, osp, mlt, otio, xml, edl, aaf, nleproject"
                    )
                })?,
                None => default_target_for_source(project.source_format),
            };
            let selected_sequence_ids = resolve_selected_sequences(&project, &sequences)?;
            let plan = analyze_project_effects(&project, &selected_sequence_ids, target_fmt);
            let timelines = timeline
                .then(|| TimelineInspection::from_project(&project, &selected_sequence_ids));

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
                let json_bytes = serde_json::to_vec_pretty(&preset)?;
                nle_core::atomic_write_bytes(&preset_path, &json_bytes)?;
                if !json {
                    println!("Saved effect mapping preset to {}", preset_path.display());
                }
            }

            if json {
                let mut payload = serde_json::json!({
                    "inspection": inspection,
                    "suggested_relink_prefix": nle_core::detect_common_media_prefix_from_inspection(&inspection),
                    "effect_plan": plan,
                });
                if let Some(tls) = timelines {
                    payload["timelines"] = serde_json::to_value(tls)?;
                }
                println!("{}", serde_json::to_string_pretty(&payload)?);
                return Ok(());
            }

            let version_suffix = inspection
                .source_version
                .as_deref()
                .map(|v| format!(" · {v}"))
                .unwrap_or_default();
            println!(
                "Project: {} ({}{})",
                inspection.name,
                inspection.source_format.display_name(),
                version_suffix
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
            if let Some(tls) = &timelines {
                for tl in tls {
                    print_timeline_inspection(tl);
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
            overwrite,
            in_place,
            premiere_version,
            fcp_note_mapping,
            json,
        } => {
            let is_same_as_input = paths_refer_to_same_file(&input, &output);
            if !in_place && is_same_as_input {
                return Err(format!(
                    "Refusing to overwrite input project '{}' in place; specify a different -o/--output path (or pass --in-place to overwrite explicitly)",
                    input.display()
                )
                .into());
            }
            if !overwrite && !is_same_as_input && output.exists() {
                return Err(format!(
                    "Refusing to overwrite existing output '{}'; pass --overwrite to replace it or choose a different -o/--output path",
                    output.display()
                )
                .into());
            }
            let out_ext = output.extension().and_then(|s| s.to_str()).unwrap_or("");
            let target_fmt = writable_format_from_ext(out_ext).ok_or_else(|| {
                format!(
                    "Unsupported output extension '.{out_ext}'. Supported writable outputs: .drp, .prproj, .fcpxml, .kdenlive, .fcproj, .osp, .mlt, .otio, .xml, .edl, .aaf, .nleproject, .nleprojz"
                )
            })?;
            let premiere_target_version = match premiere_version {
                Some(spec) => {
                    if target_fmt != NleFormat::PremierePro {
                        return Err(format!(
                            "--premiere-version only applies when converting to .prproj (output format is {})",
                            target_fmt.display_name()
                        )
                        .into());
                    }
                    Some(nle_pipeline::resolve_premiere_release(&spec)?)
                }
                None => None,
            };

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
                relink_rules.push(nle_core::PathRelinkRule::new(from, to));
            }

            let project = load_project(&input)?;
            // Validate --sequence and --preset before extracting potentially large .otioz bundles
            let selected_sequence_ids = resolve_selected_sequences(&project, &sequences)?;
            let mut pre_messages = Vec::new();
            let preset_overrides = if let Some(preset_path) = preset {
                let (decisions, mismatch_msg) =
                    load_effect_preset_for_target(&preset_path, target_fmt)?;
                if let Some(msg) = mismatch_msg {
                    pre_messages.push(msg);
                }
                Some(decisions)
            } else {
                None
            };

            let options = ConversionOptions {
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
                premiere_target_version,
                fcp_note_mapping: fcp_note_mapping.into(),
            };

            let report = nle_pipeline::convert_project_owned(
                project,
                ConversionPipelineParams {
                    output_path: &output,
                    options,
                    effect_policy: effect_policy.into(),
                    decision_overrides: preset_overrides.as_ref(),
                    pre_messages,
                    source_archive_path: Some(&input),
                    extract_bundle_media,
                },
            )?;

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
        Commands::Downgrade {
            input,
            output,
            to,
            overwrite,
            in_place,
            dry_run,
            list_versions,
            json,
        } => {
            if list_versions {
                let releases: Vec<_> = nle_pipeline::premiere_releases().iter().rev().collect();
                if json {
                    println!("{}", serde_json::to_string_pretty(&releases)?);
                } else {
                    println!("Supported Adobe Premiere Pro releases (newest first):");
                    for rel in releases {
                        let note = if rel.project_version
                            == nle_pipeline::PREMIERE_LAST_DENSE_VERSION
                        {
                            "  [dense serialization boundary]"
                        } else if rel.project_version
                            == nle_pipeline::PREMIERE_FIRST_PRODUCTION_VERSION
                        {
                            "  [minimum version for Productions]"
                        } else {
                            ""
                        };
                        let aliases = if rel.aliases.is_empty() {
                            String::new()
                        } else {
                            format!(" (aliases: {})", rel.aliases.join(", "))
                        };
                        println!(
                            "  • Premiere Pro {:<8}  v{}{}{}",
                            rel.name, rel.project_version, aliases, note
                        );
                    }
                }
                return Ok(());
            }

            let input = input.ok_or(
                "Missing <INPUT> path to a .prproj file, .prodset file, or Premiere Production folder (or pass --list-versions).",
            )?;
            let target_version = match to {
                Some(spec) => Some(nle_pipeline::resolve_premiere_release(&spec)?),
                None => None,
            };

            if dry_run {
                let preview =
                    nle_pipeline::preview_premiere_downgrade_path(&input, target_version)?;
                if json {
                    println!("{}", serde_json::to_string_pretty(&preview)?);
                } else {
                    println!(
                        "Downgrade Compatibility Preview: {} -> {} ({})",
                        preview.source_release, preview.target_release, preview.kind
                    );
                    if preview.kind == "production" {
                        println!(
                            "  Projects to downgrade: {} | Already compatible (copied unchanged): {}",
                            preview.projects_to_downgrade, preview.projects_already_compatible
                        );
                    }
                    println!(
                        "  Summary: {} feature(s) may be lost | {} partial/degraded | {} auto-handled",
                        preview.loss_count, preview.partial_count, preview.auto_handled_count
                    );
                    if preview.items.is_empty() {
                        println!("  No known version-specific compatibility issues detected.");
                    } else {
                        for item in &preview.items {
                            let tag = match item.impact {
                                nle_pipeline::DowngradeImpact::Loss => "LOSS",
                                nle_pipeline::DowngradeImpact::Partial => "PARTIAL",
                                nle_pipeline::DowngradeImpact::AutoHandled => "AUTO",
                            };
                            let count_str = if item.count > 0 {
                                format!(" ({}x)", item.count)
                            } else {
                                String::new()
                            };
                            let examples = if item.examples.is_empty() {
                                String::new()
                            } else {
                                format!(" [{}]", item.examples.join(", "))
                            };
                            println!(
                                "  [{tag}] {}{}{} (requires {}+)",
                                item.feature, count_str, examples, item.introduced_in_release
                            );
                            println!("      {}", item.detail);
                        }
                    }
                    for w in &preview.warnings {
                        println!("  [Warning] {w}");
                    }
                }
                return Ok(());
            }

            if in_place && input.is_dir() {
                return Err(
                    "--in-place is not supported for Premiere Production folders; specify a new -o/--output folder or omit -o for a sibling folder"
                        .into(),
                );
            }
            let effective_output = match output.as_deref() {
                Some(out) => Some(out),
                None if in_place => Some(input.as_path()),
                None => None,
            };
            let is_same_as_input =
                effective_output.is_some_and(|out| paths_refer_to_same_file(&input, out));
            if is_same_as_input && !in_place {
                return Err(format!(
                    "Refusing to overwrite input '{}' in place; specify a different -o/--output path (or pass --in-place to overwrite explicitly)",
                    input.display()
                )
                .into());
            }
            let preview_before = if !json {
                nle_pipeline::preview_premiere_downgrade_path(&input, target_version).ok()
            } else {
                None
            };
            let allow_overwrite = overwrite || (in_place && is_same_as_input);
            let outcome = nle_pipeline::downgrade_premiere_path(
                &input,
                effective_output,
                target_version,
                allow_overwrite,
            )?;

            if json {
                println!("{}", serde_json::to_string_pretty(&outcome)?);
            } else {
                match outcome {
                    nle_pipeline::PremiereDowngradeOutcome::Project(rep) => {
                        println!(
                            "Downgraded {} -> {}",
                            rep.input_path, rep.output_path
                        );
                        println!(
                            "  Version: {} -> {}",
                            rep.source_release, rep.target_release
                        );
                        if rep.sparse_reconstruction_applied {
                            let total: usize = rep.fields_reinserted.values().sum();
                            println!(
                                "  Sparse-to-dense reconstruction: re-inserted {total} VideoComponentParam bound field(s)"
                            );
                        }
                        for w in &rep.warnings {
                            println!("  [Warning] {w}");
                        }
                    }
                    nle_pipeline::PremiereDowngradeOutcome::Prodset(rep) => {
                        println!(
                            "Downgraded {} -> {}",
                            rep.input_path, rep.output_path
                        );
                        println!(
                            "  Version: {} -> {} (encoding: {})",
                            rep.source_release,
                            rep.target_release,
                            if rep.encoded_as_utf16_le {
                                "UTF-16LE"
                            } else {
                                "UTF-8"
                            }
                        );
                        for w in &rep.warnings {
                            println!("  [Warning] {w}");
                        }
                    }
                    nle_pipeline::PremiereDowngradeOutcome::Production(rep) => {
                        println!(
                            "Downgraded Premiere Production {} -> {}",
                            rep.input_dir, rep.output_dir
                        );
                        println!(
                            "  Version: {} -> {} (settings: {})",
                            rep.source_release, rep.target_release, rep.prodset_renamed_to
                        );
                        println!(
                            "  Projects downgraded: {} | Already compatible (copied): {} | Other files copied: {}",
                            rep.projects_downgraded,
                            rep.projects_copied_unchanged,
                            rep.other_files_copied
                        );
                        let total: usize = rep.fields_reinserted.values().sum();
                        if total > 0 {
                            println!(
                                "  Sparse-to-dense reconstruction: re-inserted {total} VideoComponentParam bound field(s)"
                            );
                        }
                        for w in &rep.warnings {
                            println!("  [Warning] {w}");
                        }
                    }
                }
                if let Some(preview) = preview_before
                    && (preview.loss_count > 0 || preview.partial_count > 0)
                {
                    println!(
                        "  Compatibility notes ({} may be lost, {} partial/degraded):",
                        preview.loss_count, preview.partial_count
                    );
                    for item in preview
                        .items
                        .iter()
                        .filter(|i| i.impact != nle_pipeline::DowngradeImpact::AutoHandled)
                    {
                        let tag = match item.impact {
                            nle_pipeline::DowngradeImpact::Loss => "LOSS",
                            nle_pipeline::DowngradeImpact::Partial => "PARTIAL",
                            nle_pipeline::DowngradeImpact::AutoHandled => "AUTO",
                        };
                        println!("    [{tag}] {} ({}x) — {}", item.feature, item.count, item.detail);
                    }
                }
            }
        }
        Commands::InitDraft {
            dir,
            manifest,
            output,
            json,
            project_name,
            sequence_name,
            start_tc,
            sort,
            no_multicam,
            include_stills,
            include_audio,
            no_subtitles,
            no_recursive,
            include_hidden,
            extensions,
            ffprobe,
            prober,
            threads,
        } => {
            let loaded_manifest = if let Some(mf_path) = &manifest {
                let mf_text = std::fs::read_to_string(mf_path)?;
                let mut mf: MediaManifest = serde_json::from_str(&mf_text)?;
                if let Some(d) = &dir {
                    let canon = std::fs::canonicalize(d).unwrap_or_else(|_| d.clone());
                    mf.media_root = canon.to_string_lossy().into_owned();
                }
                mf
            } else {
                let scan_dir = dir.ok_or(
                    "Missing media folder <DIR> (provide a folder path or pass --manifest <manifest.json>).",
                )?;
                let prober_impl = FallbackProber::new(ffprobe, prober.into())?;
                let ext_set = extensions.map(|csv| {
                    csv.split(',')
                        .map(|s| s.trim().trim_start_matches('.').to_ascii_lowercase())
                        .filter(|s| !s.is_empty())
                        .collect()
                });
                let scan_opts = ScanOptions {
                    recursive: !no_recursive,
                    include_hidden,
                    extensions: ext_set,
                    max_threads: threads.max(1),
                };
                scan_media_folder(&scan_dir, &prober_impl, &scan_opts)?
            };

            let init_opts = InitDraftOptions {
                project_name,
                sequence_name,
                start_tc,
                sort: match sort {
                    InitSortArg::Path => InitSortOrder::Path,
                    InitSortArg::Timecode => InitSortOrder::Timecode,
                },
                group_multicams: !no_multicam,
                include_stills,
                include_audio_only: include_audio,
                include_subtitles: !no_subtitles,
                ..Default::default()
            };
            let draft_spec = init_draft_from_manifest(&loaded_manifest, &init_opts);
            let serialized = serde_json::to_string_pretty(&draft_spec)?;

            if let Some(out_path) = &output {
                nle_core::atomic_write_bytes(out_path, serialized.as_bytes())?;
            }

            if json || output.is_none() {
                println!("{serialized}");
            } else if let Some(out_path) = &output {
                let seq = draft_spec.sequences.first();
                let spine_len = seq.map(|s| s.spine.len()).unwrap_or(0);
                let has_subs = seq.is_some_and(|s| !s.subtitles.is_empty());
                println!(
                    "Generated starter DraftSpec '{}' -> {} ({} asset(s) scanned, {} multicam(s) auto-wired, {} spine item(s){})",
                    draft_spec.project_name.as_deref().unwrap_or("Draft Project"),
                    out_path.display(),
                    loaded_manifest.assets.len(),
                    draft_spec.multicams.len(),
                    spine_len,
                    if has_subs { ", auto-subtitles enabled" } else { "" }
                );
                for mc in &draft_spec.multicams {
                    let angles: Vec<&str> = mc.angles.iter().map(|a| a.name.as_str()).collect();
                    let audio_note = mc
                        .default_audio_angle
                        .as_deref()
                        .map(|a| format!(" (audio: {a})"))
                        .unwrap_or_default();
                    println!(
                        "  • Multicam {} ({}): [{}]{}",
                        mc.id,
                        mc.name,
                        angles.join(", "),
                        audio_note
                    );
                }
                for w in &loaded_manifest.warnings {
                    println!("  [Warning] {w}");
                }
            }
        }
        Commands::Patch {
            input,
            patch,
            output,
            manifest,
            media_root,
            ffprobe,
            prober,
            clamp,
            strict,
            validate_only,
            in_place,
            json,
        } => {
            if !validate_only && output.is_none() {
                return Err(
                    "Missing required --output <path> (or pass --validate-only to dry-run without writing)."
                        .into(),
                );
            }
            if !validate_only
                && !in_place
                && let Some(out_path) = &output
                && paths_refer_to_same_file(&input, out_path)
            {
                return Err(format!(
                    "Refusing to overwrite input project '{}' in place; specify a different -o/--output path (or pass --in-place to overwrite explicitly)",
                    input.display()
                )
                .into());
            }
            let target_fmt = if let Some(out_path) = &output {
                let out_ext = out_path.extension().and_then(|s| s.to_str()).unwrap_or("");
                Some(writable_format_from_ext(out_ext).ok_or_else(|| {
                    format!(
                        "Unsupported output extension '.{out_ext}'. Supported writable outputs: .nleproject, .nleprojz, .drp, .prproj, .fcpxml, .kdenlive, .fcproj, .osp, .mlt, .otio, .xml, .edl, .aaf"
                    )
                })?)
            } else {
                None
            };

            let patch_text = if patch.as_os_str() == "-" {
                let mut buf = String::new();
                std::io::stdin().read_to_string(&mut buf)?;
                buf
            } else {
                std::fs::read_to_string(&patch)?
            };
            let patch_spec: PatchSpec = serde_json::from_str(&patch_text)?;

            // Preserve existing .nleproject/.nleprojz extensions when input is already .nleproject
            let input_ext = input
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            let (mut project, mut preserved_extensions, preserved_sidecars) =
                if matches!(input_ext.as_str(), "nleproject" | "nleprojz") {
                    let doc = nle_interchange::read_nleproject_document(&input)?;
                    let sidecars = if input_ext == "nleprojz" {
                        nle_interchange::read_nleprojz_sidecars(&input)
                    } else {
                        Vec::new()
                    };
                    (doc.project, doc.extensions, sidecars)
                } else {
                    (
                        load_project(&input)?,
                        std::collections::BTreeMap::new(),
                        Vec::new(),
                    )
                };

            let loaded_manifest = if let Some(mf_path) = &manifest {
                let text = std::fs::read_to_string(mf_path)?;
                Some(serde_json::from_str::<MediaManifest>(&text)?)
            } else {
                None
            };

            let resolved_root = media_root
                .clone()
                .or_else(|| {
                    patch_spec
                        .media_root
                        .as_deref()
                        .filter(|s| !s.trim().is_empty())
                        .map(PathBuf::from)
                })
                .or_else(|| {
                    loaded_manifest
                        .as_ref()
                        .filter(|m| !m.media_root.trim().is_empty())
                        .map(|m| PathBuf::from(&m.media_root))
                })
                .or_else(|| {
                    if input.is_dir() {
                        Some(input.clone())
                    } else {
                        input
                            .parent()
                            .filter(|p| !p.as_os_str().is_empty())
                            .map(Path::to_path_buf)
                    }
                });

            let prober_impl = FallbackProber::new(ffprobe, prober.into())?;
            let prober_ref: Option<&dyn nle_draft::MediaProber> =
                Some(&prober_impl as &dyn nle_draft::MediaProber);

            let patch_report = apply_patch_to_project(
                &mut project,
                &patch_spec,
                loaded_manifest.as_ref(),
                resolved_root.as_deref(),
                prober_ref,
                PatchOptions { clamp, strict },
            )?;

            let valid =
                patch_report.error_count == 0 && (!strict || patch_report.warning_count == 0);
            if !valid {
                if json {
                    let payload = serde_json::json!({
                        "valid": false,
                        "patch_report": patch_report,
                    });
                    println!("{}", serde_json::to_string_pretty(&payload)?);
                } else {
                    eprintln!(
                        "Patch validation failed ({} error(s), {} warning(s)):",
                        patch_report.error_count, patch_report.warning_count
                    );
                    for d in &patch_report.diagnostics {
                        let loc = d
                            .path
                            .as_deref()
                            .map(|p| format!(" at {p}"))
                            .unwrap_or_default();
                        eprintln!("  [{:?}] {}{} — {}", d.severity, d.code, loc, d.message);
                    }
                }
                return Err(format!(
                    "PatchSpec validation failed ({} error(s), {} warning(s))",
                    patch_report.error_count, patch_report.warning_count
                )
                .into());
            }

            if validate_only {
                if json {
                    let payload = serde_json::json!({
                        "valid": true,
                        "patch_report": patch_report,
                    });
                    println!("{}", serde_json::to_string_pretty(&payload)?);
                } else {
                    println!(
                        "Validated patch on '{}' ({} sequence(s) patched, {} appended, +{} markers, +{} V-clips, +{} A-clips, +{} sub track(s), {} sub cue(s) modified)",
                        patch_report.project_name,
                        patch_report.sequences_patched,
                        patch_report.sequences_appended,
                        patch_report.markers_added,
                        patch_report.video_clips_added,
                        patch_report.audio_clips_added,
                        patch_report.subtitle_tracks_added,
                        patch_report.subtitle_cues_modified,
                    );
                }
                return Ok(());
            }

            let out_path = output.expect("checked above");
            let fmt = target_fmt.expect("checked above");
            if let Some(parent) = out_path.parent()
                && !parent.as_os_str().is_empty()
            {
                std::fs::create_dir_all(parent)?;
            }

            let options = ConversionOptions {
                target_format: fmt,
                project_name: patch_spec.project_name.clone(),
                selected_sequence_ids: Vec::new(),
                include_bins: true,
                include_unused_media: true,
                include_markers: true,
                include_clip_colors: true,
                include_lumetri_grades: true,
                inject_effect_review_markers: false,
                flatten_nested_and_multicam: false,
                relink_rules: Vec::new(),
                premiere_target_version: None,
                fcp_note_mapping: FcpNoteMapping::Description,
            };

            let conv_report = if fmt == NleFormat::NleProject {
                let entry = serde_json::json!({
                    "patch": patch_spec,
                    "report": patch_report,
                });
                let history = preserved_extensions
                    .entry("aagedal.patches".to_string())
                    .or_insert_with(|| serde_json::Value::Array(Vec::new()));
                if let Some(arr) = history.as_array_mut() {
                    arr.push(entry);
                }
                nle_interchange::write_nleproject_with_extensions(
                    &project,
                    &out_path,
                    &options,
                    preserved_extensions,
                    &preserved_sidecars,
                )?
            } else {
                write_project_file(&project, fmt, &out_path, &options)?
            };

            if json {
                let payload = serde_json::json!({
                    "valid": true,
                    "patch_report": patch_report,
                    "conversion_report": conv_report,
                });
                println!("{}", serde_json::to_string_pretty(&payload)?);
            } else {
                println!(
                    "Patched {} -> {} ({} sequence(s) patched, {} appended, +{} markers, +{} V-clips, +{} A-clips, +{} sub track(s), {} sub cue(s) modified)",
                    input.display(),
                    conv_report.output_path,
                    patch_report.sequences_patched,
                    patch_report.sequences_appended,
                    patch_report.markers_added,
                    patch_report.video_clips_added,
                    patch_report.audio_clips_added,
                    patch_report.subtitle_tracks_added,
                    patch_report.subtitle_cues_modified,
                );
                for d in &patch_report.diagnostics {
                    let loc = d
                        .path
                        .as_deref()
                        .map(|p| format!(" at {p}"))
                        .unwrap_or_default();
                    println!("  [{:?}] {}{} — {}", d.severity, d.code, loc, d.message);
                }
            }
        }
        Commands::DraftSchema { kind } => {
            let schema = match kind {
                SchemaKindArg::Draft => draft_spec_json_schema(),
                SchemaKindArg::Manifest => media_manifest_json_schema(),
                SchemaKindArg::Nleproject => nle_interchange::nleproject_json_schema(),
                SchemaKindArg::Patch => patch_spec_json_schema(),
            };
            println!("{}", serde_json::to_string_pretty(&schema)?);
        }
        Commands::Scan {
            dir,
            output,
            json,
            no_recursive,
            include_hidden,
            extensions,
            ffprobe,
            prober,
            threads,
        } => {
            let prober_impl = FallbackProber::new(ffprobe, prober.into())?;
            let ext_set = extensions.map(|csv| {
                csv.split(',')
                    .map(|s| s.trim().trim_start_matches('.').to_ascii_lowercase())
                    .filter(|s| !s.is_empty())
                    .collect()
            });
            let opts = ScanOptions {
                recursive: !no_recursive,
                include_hidden,
                extensions: ext_set,
                max_threads: threads.max(1),
            };
            let manifest = scan_media_folder(&dir, &prober_impl, &opts)?;
            let serialized = serde_json::to_string_pretty(&manifest)?;

            if let Some(out_path) = &output {
                nle_core::atomic_write_bytes(out_path, serialized.as_bytes())?;
            }

            if json {
                println!("{serialized}");
            } else {
                let videos = manifest
                    .assets
                    .iter()
                    .filter(|a| a.kind == nle_core::MediaKind::Video)
                    .count();
                let audios = manifest
                    .assets
                    .iter()
                    .filter(|a| a.kind == nle_core::MediaKind::Audio)
                    .count();
                let images = manifest
                    .assets
                    .iter()
                    .filter(|a| a.kind == nle_core::MediaKind::Image)
                    .count();
                let paired = manifest
                    .assets
                    .iter()
                    .filter(|a| a.transcript.is_some())
                    .count();
                println!(
                    "Scanned {} — {} asset(s) ({} video, {} audio, {} image) | {} paired transcript(s) | {} TC sync group(s)",
                    manifest.media_root,
                    manifest.assets.len(),
                    videos,
                    audios,
                    images,
                    paired,
                    manifest.timecode_sync_groups.len()
                );
                for a in &manifest.assets {
                    let fps = a.fps.as_deref().unwrap_or("-");
                    let tc = a.start_tc.as_deref().unwrap_or("-");
                    let tr = a
                        .transcript
                        .as_deref()
                        .map(|t| format!(" | transcript: {t}"))
                        .unwrap_or_default();
                    println!(
                        "  • {} [{:?}] {}x{} @ {} fps | {:.2}s | TC {} | {}ch{}",
                        a.path, a.kind, a.width, a.height, fps, a.duration_sec, tc, a.audio_channels, tr
                    );
                }
                if !manifest.timecode_sync_groups.is_empty() {
                    println!("\nTimecode Sync Groups (multicam candidates):");
                    for g in &manifest.timecode_sync_groups {
                        println!(
                            "  • {} ({} .. {}): {}",
                            g.group_id,
                            g.start_tc,
                            g.end_tc,
                            g.assets.join(", ")
                        );
                    }
                }
                if !manifest.unpaired_transcripts.is_empty() {
                    println!(
                        "\nUnpaired Transcripts ({}): {}",
                        manifest.unpaired_transcripts.len(),
                        manifest.unpaired_transcripts.join(", ")
                    );
                }
                for w in &manifest.warnings {
                    println!("  [Warning] {w}");
                }
                if let Some(out_path) = output {
                    println!("\nWrote manifest to {}", out_path.display());
                }
            }
        }
        Commands::Assemble {
            spec,
            output,
            manifest,
            media_root,
            ffprobe,
            prober,
            project_name,
            clamp,
            strict,
            validate_only,
            flatten_nested,
            no_bins,
            no_unused_media,
            no_markers,
            no_clip_colors,
            dump_ir,
            premiere_version,
            fcp_note_mapping,
            json,
        } => {
            if !validate_only && output.is_none() {
                return Err(
                    "Missing required --output <path> (or pass --validate-only to validate without writing)."
                        .into(),
                );
            }
            let target_fmt = if let Some(out_path) = &output {
                let out_ext = out_path.extension().and_then(|s| s.to_str()).unwrap_or("");
                Some(writable_format_from_ext(out_ext).ok_or_else(|| {
                    format!(
                        "Unsupported output extension '.{out_ext}'. Supported writable outputs: .drp, .prproj, .fcpxml, .kdenlive, .fcproj, .osp, .mlt, .otio, .xml, .edl, .aaf, .nleproject, .nleprojz"
                    )
                })?)
            } else {
                None
            };
            let premiere_target_version = match premiere_version {
                Some(spec) => {
                    if let Some(fmt) = target_fmt
                        && fmt != NleFormat::PremierePro
                    {
                        return Err(format!(
                            "--premiere-version only applies when assembling to .prproj (output format is {})",
                            fmt.display_name()
                        )
                        .into());
                    }
                    Some(nle_pipeline::resolve_premiere_release(&spec)?)
                }
                None => None,
            };

            let spec_text = if spec.as_os_str() == "-" {
                let mut buf = String::new();
                std::io::stdin().read_to_string(&mut buf)?;
                buf
            } else {
                std::fs::read_to_string(&spec)?
            };
            let draft_spec: DraftSpec = serde_json::from_str(&spec_text)?;

            let (loaded_manifest, resolved_root) = if let Some(mf_path) = &manifest {
                let mf_text = std::fs::read_to_string(mf_path)?;
                let mf: MediaManifest = serde_json::from_str(&mf_text)?;
                let root = media_root
                    .clone()
                    .or_else(|| {
                        draft_spec
                            .media_root
                            .as_deref()
                            .filter(|s| !s.trim().is_empty())
                            .map(PathBuf::from)
                    })
                    .or_else(|| {
                        if !mf.media_root.trim().is_empty() {
                            Some(PathBuf::from(&mf.media_root))
                        } else {
                            None
                        }
                    })
                    .unwrap_or_else(|| PathBuf::from("."));
                (mf, root)
            } else {
                let root = media_root
                    .clone()
                    .or_else(|| {
                        draft_spec
                            .media_root
                            .as_deref()
                            .filter(|s| !s.trim().is_empty())
                            .map(PathBuf::from)
                    })
                    .or_else(|| {
                        if spec.as_os_str() != "-" {
                            spec.parent()
                                .filter(|p| !p.as_os_str().is_empty())
                                .map(Path::to_path_buf)
                        } else {
                            None
                        }
                    })
                    .unwrap_or_else(|| PathBuf::from("."));
                let prober_impl = FallbackProber::new(ffprobe, prober.into())?;
                let mf = scan_media_folder(&root, &prober_impl, &ScanOptions::default())?;
                (mf, root)
            };

            let mut compiled = compile_draft(
                &draft_spec,
                &loaded_manifest,
                &resolved_root,
                CompileOptions {
                    clamp,
                    strict,
                    ..Default::default()
                },
                project_name.as_deref(),
            )?;

            let valid = compiled.report.error_count == 0
                && (!strict || compiled.report.warning_count == 0);

            if !valid {
                if json {
                    let payload = serde_json::json!({
                        "valid": false,
                        "draft_report": compiled.report,
                    });
                    println!("{}", serde_json::to_string_pretty(&payload)?);
                } else {
                    eprintln!(
                        "Draft validation failed ({} error(s), {} warning(s)):",
                        compiled.report.error_count, compiled.report.warning_count
                    );
                    for d in &compiled.report.diagnostics {
                        let loc = d
                            .path
                            .as_deref()
                            .map(|p| format!(" at {p}"))
                            .unwrap_or_default();
                        eprintln!("  [{:?}] {}{} — {}", d.severity, d.code, loc, d.message);
                    }
                }
                return Err(format!(
                    "DraftSpec validation failed ({} error(s), {} warning(s))",
                    compiled.report.error_count, compiled.report.warning_count
                )
                .into());
            }

            if let Some(ir_path) = &dump_ir {
                let ir_bytes = serde_json::to_vec_pretty(&compiled.project)?;
                nle_core::atomic_write_bytes(ir_path, &ir_bytes)?;
            }

            if validate_only {
                if json {
                    let payload = serde_json::json!({
                        "valid": true,
                        "draft_report": compiled.report,
                    });
                    println!("{}", serde_json::to_string_pretty(&payload)?);
                } else {
                    print_draft_summary(&compiled.report, None);
                }
                return Ok(());
            }

            let out_path = output.expect("checked above");
            let fmt = target_fmt.expect("checked above");

            let mut pre_messages = Vec::new();
            if flatten_nested {
                let flat = flatten_nested_and_multicam_clips(&mut compiled.project);
                pre_messages.extend(flat.messages);
            }

            let options = ConversionOptions {
                target_format: fmt,
                project_name,
                selected_sequence_ids: Vec::new(),
                include_bins: !no_bins,
                include_unused_media: !no_unused_media && draft_spec.include_unused_media,
                include_markers: !no_markers,
                include_clip_colors: !no_clip_colors,
                include_lumetri_grades: true,
                inject_effect_review_markers: false,
                flatten_nested_and_multicam: false,
                relink_rules: Vec::new(),
                premiere_target_version,
                fcp_note_mapping: fcp_note_mapping.into(),
            };

            if let Some(parent) = out_path.parent()
                && !parent.as_os_str().is_empty()
            {
                std::fs::create_dir_all(parent)?;
            }

            let mut conv_report = if fmt == NleFormat::NleProject {
                let mut exts = std::collections::BTreeMap::new();
                exts.insert(
                    "aagedal.draft".to_string(),
                    serde_json::json!({
                        "spec": draft_spec,
                        "report": compiled.report,
                    }),
                );
                let mut sidecars = Vec::new();
                if out_path
                    .extension()
                    .and_then(|s| s.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("nleprojz"))
                {
                    sidecars.push(("sidecars/draft.json".to_string(), spec_text.into_bytes()));
                    if let Ok(mf_bytes) = serde_json::to_vec_pretty(&loaded_manifest) {
                        sidecars.push(("sidecars/manifest.json".to_string(), mf_bytes));
                    }
                }
                nle_interchange::write_nleproject_with_extensions(
                    &compiled.project,
                    &out_path,
                    &options,
                    exts,
                    &sidecars,
                )?
            } else {
                write_project_file(&compiled.project, fmt, &out_path, &options)?
            };
            pre_messages.append(&mut conv_report.messages);
            conv_report.messages = pre_messages;

            if json {
                let payload = serde_json::json!({
                    "valid": true,
                    "draft_report": compiled.report,
                    "conversion_report": conv_report,
                });
                println!("{}", serde_json::to_string_pretty(&payload)?);
            } else {
                print_draft_summary(&compiled.report, Some(&conv_report));
            }
        }
    }
    Ok(())
}

fn write_project_file(
    project: &Project,
    target_fmt: NleFormat,
    output: &Path,
    options: &ConversionOptions,
) -> Result<ConversionReport, Box<dyn std::error::Error>> {
    Ok(nle_pipeline::write_project(project, target_fmt, output, options)?)
}

fn print_draft_summary(report: &nle_draft::DraftReport, conv: Option<&ConversionReport>) {
    if let Some(c) = conv {
        println!(
            "Assembled '{}' -> {} ({} assets, {} bins, {} sequences, {} video clips, {} audio clips, {} markers)",
            report.project_name,
            c.output_path,
            report.assets_included,
            report.bins_created,
            c.sequences_converted,
            c.video_clips_converted,
            c.audio_clips_converted,
            c.markers_written
        );
    } else {
        println!(
            "Validated '{}' ({} assets, {} bins, {} sequences, {} warnings)",
            report.project_name,
            report.assets_included,
            report.bins_created,
            report.sequences.len(),
            report.warning_count
        );
    }
    for s in &report.sequences {
        println!(
            "  • {} [{:?}] — {}x{} @ {} fps | {} ({:.2}s) | V:{} ({} clips) A:{} ({} clips) | {} subtitles | {} markers",
            s.name,
            s.kind,
            s.width,
            s.height,
            s.fps,
            s.duration_tc,
            s.duration_sec,
            s.video_tracks,
            s.video_clips,
            s.audio_tracks,
            s.audio_clips,
            s.subtitle_cues,
            s.markers
        );
    }
    for d in &report.diagnostics {
        let loc = d
            .path
            .as_deref()
            .map(|p| format!(" at {p}"))
            .unwrap_or_default();
        println!("  [{:?}] {}{} — {}", d.severity, d.code, loc, d.message);
    }
}

fn print_timeline_inspection(tl: &TimelineInspection) {
    println!(
        "\nTimeline: {} [{:?}] — {}x{} @ {} fps | start {} | dur {} ({:.2}s)",
        tl.name, tl.kind, tl.width, tl.height, tl.fps, tl.start_tc, tl.duration_tc, tl.duration_sec
    );
    for track in tl.video_tracks.iter().chain(tl.audio_tracks.iter()) {
        let prefix = match track.kind {
            nle_core::TrackKind::Video => format!("V{}", track.index),
            nle_core::TrackKind::Audio => format!("A{}", track.index),
        };
        let mut flags = String::new();
        if track.audio_channels > 0 {
            flags.push_str(&format!(" {}ch", track.audio_channels));
        }
        if !track.enabled {
            flags.push_str(" [disabled]");
        }
        if track.muted {
            flags.push_str(" [muted]");
        }
        println!(
            "  [{prefix}] {} ({} clip(s){flags}):",
            track.name,
            track.clips.len()
        );
        for c in &track.clips {
            let mut tags = Vec::new();
            if let Some(ang) = &c.active_angle {
                tags.push(format!("angle={ang}"));
            }
            if let Some(txt) = &c.title_text {
                let single_line = txt.replace('\n', " / ");
                tags.push(format!("title=\"{single_line}\""));
            }
            if let Some(spd) = c.speed_percent {
                tags.push(format!("speed={spd:.1}%"));
            }
            if c.reversed {
                tags.push("rev".into());
            }
            if let Some(ch) = c.audio_channel {
                tags.push(format!("ch{ch}"));
            }
            if let Some(db) = c.volume_db {
                tags.push(format!("{db:+.1}dB"));
            }
            if c.has_grade {
                tags.push("graded".into());
            }
            if !c.effects.is_empty() {
                tags.push(format!("fx=[{}]", c.effects.join(", ")));
            }
            if !c.enabled {
                tags.push("disabled".into());
            }
            let src_info = if let (Some(si), Some(so)) = (&c.source_in_tc, &c.source_out_tc) {
                format!(" | src {si}..{so}")
            } else {
                String::new()
            };
            let tag_str = if tags.is_empty() {
                String::new()
            } else {
                format!(" | {}", tags.join(", "))
            };
            println!(
                "    {}..{} ({:.2}s)  {}{}{}",
                c.start_tc, c.end_tc, c.duration_sec, c.name, src_info, tag_str
            );
        }
        for tr in &track.transitions {
            println!(
                "    ~ Transition: {} @ {} ({:.2}s)",
                tr.name, tr.start_tc, tr.duration_sec
            );
        }
    }
    for st in &tl.subtitle_tracks {
        let lang = st
            .language
            .as_deref()
            .map(|l| format!(" [{l}]"))
            .unwrap_or_default();
        println!(
            "  [ST{}] {}{} ({} cue(s)):",
            st.index,
            st.name,
            lang,
            st.cues.len()
        );
        for cue in &st.cues {
            println!(
                "    {}..{}  \"{}\"",
                cue.start_tc,
                cue.end_tc,
                cue.text.replace('\n', " / ")
            );
        }
    }
    if !tl.markers.is_empty() {
        println!("  Markers ({}):", tl.markers.len());
        for m in &tl.markers {
            let color = if m.color.is_empty() {
                String::new()
            } else {
                format!(" [{}]", m.color)
            };
            let comment = if m.comment.is_empty() {
                String::new()
            } else {
                format!(" — {}", m.comment)
            };
            println!("    {}  {}{}{}", m.tc, m.name, color, comment);
        }
    }
}

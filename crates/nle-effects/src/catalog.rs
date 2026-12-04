use nle_core::{EffectCategory, NleFormat};
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;

/// How well an effect can be translated into the target NLE.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MappingFidelity {
    /// Natively encoded directly into the output project file (e.g. Motion, Lumetri Basic, Speed).
    NativeAutomatic,
    /// App-exclusive effect with a known equivalent in the target NLE — asks the user for confirmation.
    AskUserSuggested,
    /// No known built-in equivalent (e.g. third-party plugin) — user can place a marker or skip.
    Unmapped,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TargetEffectOption {
    pub id: String,
    pub display_name: String,
    pub target_nle: NleFormat,
    pub category: EffectCategory,
    pub studio_only: bool,
    pub notes: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EffectRule {
    pub id: String,
    pub source_nle: NleFormat,
    /// Case-insensitive substring or exact match against Premiere `MatchName` / effect id.
    pub match_patterns: Vec<String>,
    pub source_display_name: String,
    pub category: EffectCategory,
    pub fidelity: MappingFidelity,
    pub notes: String,
    pub targets: Vec<TargetEffectOption>,
}

static BUILTIN_EFFECT_CATALOG: OnceLock<Vec<EffectRule>> = OnceLock::new();

/// Returns a cached static reference to the built-in cross-NLE effect equivalency catalog.
pub fn builtin_effect_catalog_ref() -> &'static [EffectRule] {
    BUILTIN_EFFECT_CATALOG.get_or_init(build_builtin_effect_catalog)
}

/// Returns the built-in cross-NLE effect equivalency catalog.
pub fn builtin_effect_catalog() -> Vec<EffectRule> {
    builtin_effect_catalog_ref().to_vec()
}

fn build_builtin_effect_catalog() -> Vec<EffectRule> {
    vec![
        // ── Native Automatic ──────────────────────────────────────────
        EffectRule {
            id: "pr_motion".into(),
            source_nle: NleFormat::PremierePro,
            match_patterns: vec!["adbe motion".into()],
            source_display_name: "Motion (Transform)".into(),
            category: EffectCategory::Transform,
            fidelity: MappingFidelity::NativeAutomatic,
            notes: "Static Scale, Position, and Rotation are natively encoded into Resolve EffectFiltersBA (with fit-scaling compensation).".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.inspector.transform".into(),
                    display_name: "Inspector → Transform (Zoom / Position / Rotation)".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Transform,
                    studio_only: false,
                    notes: "Written natively into Sm2TiVideoClip EffectFiltersBA.".into(),
                },
                TargetEffectOption {
                    id: "fcp.transform".into(),
                    display_name: "Video Inspector → Transform".into(),
                    target_nle: NleFormat::FinalCutPro,
                    category: EffectCategory::Transform,
                    studio_only: false,
                    notes: "Written as FCPXML <adjust-transform>.".into(),
                },
            ],
        },
        EffectRule {
            id: "pr_lumetri".into(),
            source_nle: NleFormat::PremierePro,
            match_patterns: vec!["lumetri".into()],
            source_display_name: "Lumetri Color".into(),
            category: EffectCategory::Color,
            fidelity: MappingFidelity::NativeAutomatic,
            notes: "Basic Correction (Temp, Tint, Exposure, Contrast, Highlights, Shadows, Whites, Blacks, Saturation), Creative Vibrance/Sharpen, and Color Wheels (Shadows/Midtones/Highlights → Lift/Gamma/Gain) are encoded natively as Resolve Color Page serial nodes (Primaries - Color Wheels). Curves/HSL/LUTs are flagged for review.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.color.serial_node".into(),
                    display_name: "Color Page → Serial Node (Primaries - Color Wheels)".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Color,
                    studio_only: false,
                    notes: "Maps Basic Correction + Shadows/Midtones/Highlights Color Wheels to Resolve Primaries (Lift, Gamma, Gain, Temp, Tint, Contrast, Highlights, Shadows, Sat, Color Boost, Mid/Detail).".into(),
                },
                TargetEffectOption {
                    id: "fcp.color_wheels".into(),
                    display_name: "Color Inspector → Color Wheels".into(),
                    target_nle: NleFormat::FinalCutPro,
                    category: EffectCategory::Color,
                    studio_only: false,
                    notes: "Annotated via timeline marker with original Lumetri values.".into(),
                },
            ],
        },
        // ── App-Exclusive Video Effects (Ask User) ────────────────────
        EffectRule {
            id: "pr_warp_stabilizer".into(),
            source_nle: NleFormat::PremierePro,
            match_patterns: vec!["subspacestabilizer".into(), "warp stabilizer".into()],
            source_display_name: "Warp Stabilizer".into(),
            category: EffectCategory::Stabilization,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Premiere-exclusive analysis data cannot be transferred verbatim; target NLE must re-analyze clip.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.inspector.stabilization".into(),
                    display_name: "Inspector → Stabilization (Perspective / Similarity)".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Stabilization,
                    studio_only: false,
                    notes: "Activates Resolve Inspector Stabilization (ready to click Stabilize) and adds a review marker with Premiere smoothness settings.".into(),
                },
                TargetEffectOption {
                    id: "resolve.fusion.planar_tracker".into(),
                    display_name: "Fusion → Planar Tracker / Camera Lock".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Stabilization,
                    studio_only: false,
                    notes: "Best for difficult handheld shots where Inspector Stabilization warps.".into(),
                },
                TargetEffectOption {
                    id: "fcp.stabilization".into(),
                    display_name: "Video Inspector → Stabilization (InertiaCam)".into(),
                    target_nle: NleFormat::FinalCutPro,
                    category: EffectCategory::Stabilization,
                    studio_only: false,
                    notes: "Built-in Final Cut Pro stabilizer.".into(),
                },
                TargetEffectOption {
                    id: "premiere.warp_stabilizer".into(),
                    display_name: "Warp Stabilizer (AE.ADBE SubspaceStabilizer)".into(),
                    target_nle: NleFormat::PremierePro,
                    category: EffectCategory::Stabilization,
                    studio_only: false,
                    notes: "Attaches Premiere Warp Stabilizer (unanalyzed; click Analyze in Premiere Pro).".into(),
                },
            ],
        },
        EffectRule {
            id: "pr_gaussian_blur".into(),
            source_nle: NleFormat::PremierePro,
            match_patterns: vec![
                "gaussian blur".into(),
                "fast blur".into(),
                "adbe gaussian".into(),
                "impact_blur_fx".into(),
            ],
            source_display_name: "Gaussian Blur".into(),
            category: EffectCategory::Blur,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Maps Premiere Gaussian Blur (including tracked & negative masks) natively to target blur effect.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.ofx.gaussian_blur".into(),
                    display_name: "Resolve FX Blur → Gaussian Blur".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Blur,
                    studio_only: false,
                    notes: "Written natively as a Color Page OFX Gaussian Blur node with Power Windows & tracking.".into(),
                },
                TargetEffectOption {
                    id: "resolve.ofx.lens_blur".into(),
                    display_name: "Resolve FX Blur → Lens Blur".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Blur,
                    studio_only: true,
                    notes: "Optical bokeh look (Resolve Studio).".into(),
                },
                TargetEffectOption {
                    id: "fcp.gaussian_blur".into(),
                    display_name: "Effects → Blur → Gaussian".into(),
                    target_nle: NleFormat::FinalCutPro,
                    category: EffectCategory::Blur,
                    studio_only: false,
                    notes: "Written natively as FCP Gaussian Blur with <filter-video-mask> shape masks.".into(),
                },
                TargetEffectOption {
                    id: "premiere.gaussian_blur".into(),
                    display_name: "Video Effects → Blur & Sharpen → Gaussian Blur".into(),
                    target_nle: NleFormat::PremierePro,
                    category: EffectCategory::Blur,
                    studio_only: false,
                    notes: "Written natively as Premiere Gaussian Blur with tracked & negative masks.".into(),
                },
            ],
        },
        EffectRule {
            id: "pr_mosaic".into(),
            source_nle: NleFormat::PremierePro,
            match_patterns: vec![
                "impact_mosaic_fx".into(),
                "adbe mosaic".into(),
                "mosaic".into(),
            ],
            source_display_name: "Mosaic".into(),
            category: EffectCategory::Stylize,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Maps Premiere Mosaic (including tracked & negative masks) natively to Resolve Mosaic Blur or FCP Pixellate.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.ofx.mosaic_blur".into(),
                    display_name: "Resolve FX Blur → Mosaic Blur".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Stylize,
                    studio_only: false,
                    notes: "Written natively as a Color Page OFX Mosaic Blur node with Power Windows & tracking.".into(),
                },
                TargetEffectOption {
                    id: "fcp.pixellate".into(),
                    display_name: "Effects → Stylize → Pixellate".into(),
                    target_nle: NleFormat::FinalCutPro,
                    category: EffectCategory::Stylize,
                    studio_only: false,
                    notes: "Written natively as FCP Pixellate with <filter-video-mask> shape masks.".into(),
                },
                TargetEffectOption {
                    id: "premiere.mosaic".into(),
                    display_name: "Video Effects → Stylize → Mosaic".into(),
                    target_nle: NleFormat::PremierePro,
                    category: EffectCategory::Stylize,
                    studio_only: false,
                    notes: "Written natively as Premiere Mosaic with tracked & negative masks.".into(),
                },
            ],
        },
        EffectRule {
            id: "pr_ultra_key".into(),
            source_nle: NleFormat::PremierePro,
            match_patterns: vec!["ultra key".into(), "ultrakey".into(), "keylight".into(), "color key".into()],
            source_display_name: "Ultra Key / Chroma Key".into(),
            category: EffectCategory::Keying,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Chroma keying parameters differ across engines; target keyer needs quick key-color sample.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.ofx.3d_keyer".into(),
                    display_name: "Resolve FX Key → 3D Keyer".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Keying,
                    studio_only: false,
                    notes: "Fastest Edit-page chroma keyer in Resolve with spill suppression.".into(),
                },
                TargetEffectOption {
                    id: "resolve.fusion.delta_keyer".into(),
                    display_name: "Fusion → Delta Keyer".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Keying,
                    studio_only: false,
                    notes: "Production-grade keying for hair/fine edges.".into(),
                },
                TargetEffectOption {
                    id: "fcp.keyer".into(),
                    display_name: "Effects → Keying → Keyer".into(),
                    target_nle: NleFormat::FinalCutPro,
                    category: EffectCategory::Keying,
                    studio_only: false,
                    notes: "Automatic green/blue screen keyer in FCP.".into(),
                },
                TargetEffectOption {
                    id: "premiere.ultra_key".into(),
                    display_name: "Video Effects → Keying → Ultra Key".into(),
                    target_nle: NleFormat::PremierePro,
                    category: EffectCategory::Keying,
                    studio_only: false,
                    notes: "Built-in Premiere Pro chroma keyer.".into(),
                },
            ],
        },
        EffectRule {
            id: "pr_crop".into(),
            source_nle: NleFormat::PremierePro,
            match_patterns: vec!["adbe crop".into()],
            source_display_name: "Crop".into(),
            category: EffectCategory::Transform,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Premiere uses percentage edge crops; Resolve Inspector Cropping uses pixel offsets.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.inspector.cropping".into(),
                    display_name: "Inspector → Cropping (L/R/T/B + Softness)".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Transform,
                    studio_only: false,
                    notes: "Pixel equivalents calculated from sequence resolution and recorded in marker.".into(),
                },
                TargetEffectOption {
                    id: "fcp.crop".into(),
                    display_name: "Video Inspector → Crop (Trim)".into(),
                    target_nle: NleFormat::FinalCutPro,
                    category: EffectCategory::Transform,
                    studio_only: false,
                    notes: "Native FCP Trim crop.".into(),
                },
            ],
        },
        EffectRule {
            id: "pr_opacity".into(),
            source_nle: NleFormat::PremierePro,
            match_patterns: vec!["adbe opacity".into()],
            source_display_name: "Opacity & Blend Mode (Animated / Masked)".into(),
            category: EffectCategory::Transform,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Static opacity and blend modes translate natively across Premiere, Resolve, and Final Cut Pro; animated opacity keyframes or masks are flagged for review.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.inspector.composite".into(),
                    display_name: "Inspector → Composite (Opacity & Composite Mode)".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Transform,
                    studio_only: false,
                    notes: "Maps opacity % and blend mode.".into(),
                },
                TargetEffectOption {
                    id: "fcp.compositing".into(),
                    display_name: "Video Inspector → Compositing".into(),
                    target_nle: NleFormat::FinalCutPro,
                    category: EffectCategory::Transform,
                    studio_only: false,
                    notes: "Native FCP opacity & blend mode.".into(),
                },
            ],
        },
        EffectRule {
            id: "pr_sharpen".into(),
            source_nle: NleFormat::PremierePro,
            match_patterns: vec!["adbe sharpen".into(), "unsharp mask".into()],
            source_display_name: "Sharpen / Unsharp Mask".into(),
            category: EffectCategory::Stylize,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Maps sharpening intensity to target sharpening filter.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.ofx.sharpen".into(),
                    display_name: "Resolve FX Sharpen → Sharpen".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Stylize,
                    studio_only: false,
                    notes: "Edit/Color page OpenFX sharpen.".into(),
                },
                TargetEffectOption {
                    id: "resolve.color.blur_sharpen".into(),
                    display_name: "Color Page → Blur/Sharpen Radius".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Stylize,
                    studio_only: false,
                    notes: "Zero-overhead GPU sharpening on the Color page.".into(),
                },
            ],
        },
        EffectRule {
            id: "pr_essential_graphics".into(),
            source_nle: NleFormat::PremierePro,
            match_patterns: vec![
                "ae.adbe graphic".into(),
                "essential graphics".into(),
                "ae.adbe text".into(),
                "mogrt".into(),
            ],
            source_display_name: "Essential Graphics / Text".into(),
            category: EffectCategory::Title,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Premiere MOGRTs & Essential Graphics layers are app-exclusive vector templates.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.titles.text_plus".into(),
                    display_name: "Titles → Text+ (Fusion Title)".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Title,
                    studio_only: false,
                    notes: "Full typography & animation control in Resolve.".into(),
                },
                TargetEffectOption {
                    id: "resolve.titles.basic".into(),
                    display_name: "Titles → Text (Basic Title)".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Title,
                    studio_only: false,
                    notes: "Lightweight Edit-page title.".into(),
                },
                TargetEffectOption {
                    id: "fcp.basic_title".into(),
                    display_name: "Titles → Basic Title".into(),
                    target_nle: NleFormat::FinalCutPro,
                    category: EffectCategory::Title,
                    studio_only: false,
                    notes: "Native FCP title generator.".into(),
                },
            ],
        },
        EffectRule {
            id: "pr_morph_cut".into(),
            source_nle: NleFormat::PremierePro,
            match_patterns: vec!["morph cut".into(), "morphcut".into()],
            source_display_name: "Morph Cut".into(),
            category: EffectCategory::Transition,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Optical-flow jump-cut smoothing transition.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.transition.smooth_cut".into(),
                    display_name: "Video Transitions → Smooth Cut".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Transition,
                    studio_only: false,
                    notes: "Direct DaVinci Resolve optical-flow equivalent to Morph Cut.".into(),
                },
                TargetEffectOption {
                    id: "fcp.flow".into(),
                    display_name: "Transitions → Dissolves → Flow".into(),
                    target_nle: NleFormat::FinalCutPro,
                    category: EffectCategory::Transition,
                    studio_only: false,
                    notes: "Direct Final Cut Pro optical-flow equivalent.".into(),
                },
            ],
        },
        EffectRule {
            id: "pr_tint_bw".into(),
            source_nle: NleFormat::PremierePro,
            match_patterns: vec!["adbe tint".into(), "black & white".into(), "black and white".into()],
            source_display_name: "Tint / Black & White".into(),
            category: EffectCategory::Color,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Monochrome or two-tone color remapping.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.color.monochrome".into(),
                    display_name: "Color Page → RGB Mixer (Monochrome) / Tint".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Color,
                    studio_only: false,
                    notes: "Clean node-based monochrome conversion.".into(),
                },
            ],
        },
        EffectRule {
            id: "pr_corner_pin".into(),
            source_nle: NleFormat::PremierePro,
            match_patterns: vec!["corner pin".into()],
            source_display_name: "Corner Pin".into(),
            category: EffectCategory::Distort,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Four-point perspective screen replacement / warp.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.ofx.transform_pin".into(),
                    display_name: "Resolve FX Transform → Corner Positioner".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Distort,
                    studio_only: false,
                    notes: "Edit-page four-corner warp.".into(),
                },
                TargetEffectOption {
                    id: "resolve.fusion.corner_positioner".into(),
                    display_name: "Fusion → Corner Positioner".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Distort,
                    studio_only: false,
                    notes: "Full sub-pixel perspective tracking & pinning.".into(),
                },
            ],
        },
        // ── Audio Effects (Ask User) ──────────────────────────────────
        EffectRule {
            id: "pr_essential_sound".into(),
            source_nle: NleFormat::PremierePro,
            match_patterns: vec!["premiere.essentialsound".into(), "essential sound".into()],
            source_display_name: "Essential Sound".into(),
            category: EffectCategory::Audio,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Premiere Essential Sound panel processing (Dialogue / Music / SFX / Ambience restoration, clarity, loudness).".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.fairlight.voice_isolation".into(),
                    display_name: "Fairlight → Voice Isolation & Track EQ / Dynamics".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Audio,
                    studio_only: true,
                    notes: "Rebuilt using Fairlight Voice Isolation / Noise Reduction, EQ, and Dynamics.".into(),
                },
                TargetEffectOption {
                    id: "fcp.voice_isolation".into(),
                    display_name: "Audio Inspector → Voice Isolation & Channel EQ".into(),
                    target_nle: NleFormat::FinalCutPro,
                    category: EffectCategory::Audio,
                    studio_only: false,
                    notes: "Built-in FCP Voice Isolation & EQ.".into(),
                },
            ],
        },
        EffectRule {
            id: "pr_denoise".into(),
            source_nle: NleFormat::PremierePro,
            match_patterns: vec!["denoise".into(), "de-noise".into(), "enhance speech".into()],
            source_display_name: "DeNoise / Enhance Speech".into(),
            category: EffectCategory::Audio,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "AI / spectral dialogue cleanup.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.fairlight.voice_isolation".into(),
                    display_name: "Fairlight → Voice Isolation (AI)".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Audio,
                    studio_only: true,
                    notes: "DaVinci Resolve Studio neural voice isolation.".into(),
                },
                TargetEffectOption {
                    id: "resolve.fairlight.noise_reduction".into(),
                    display_name: "Fairlight FX → Noise Reduction".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Audio,
                    studio_only: false,
                    notes: "Auto speech / manual noise print reduction.".into(),
                },
                TargetEffectOption {
                    id: "fcp.voice_isolation".into(),
                    display_name: "Audio Inspector → Voice Isolation".into(),
                    target_nle: NleFormat::FinalCutPro,
                    category: EffectCategory::Audio,
                    studio_only: false,
                    notes: "Built-in FCP Voice Isolation.".into(),
                },
            ],
        },
        EffectRule {
            id: "pr_parametric_eq".into(),
            source_nle: NleFormat::PremierePro,
            match_patterns: vec![
                "parametric eq".into(),
                "graphic equalizer".into(),
                "equalizer".into(),
                "ae.adbe eq".into(),
                "highpass".into(),
                "lowpass".into(),
            ],
            source_display_name: "Parametric Equalizer".into(),
            category: EffectCategory::Audio,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Maps EQ band settings to target mixer EQ.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.fairlight.eq".into(),
                    display_name: "Fairlight → Track / Clip Parametric EQ".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Audio,
                    studio_only: false,
                    notes: "6-band built-in Fairlight EQ.".into(),
                },
                TargetEffectOption {
                    id: "fcp.channel_eq".into(),
                    display_name: "Audio Effects → Channel EQ".into(),
                    target_nle: NleFormat::FinalCutPro,
                    category: EffectCategory::Audio,
                    studio_only: false,
                    notes: "Built-in Logic/FCP Channel EQ.".into(),
                },
            ],
        },
        EffectRule {
            id: "pr_dynamics".into(),
            source_nle: NleFormat::PremierePro,
            match_patterns: vec!["dynamics".into(), "compressor".into(), "limiter".into(), "multiband".into()],
            source_display_name: "Dynamics / Compressor / Limiter".into(),
            category: EffectCategory::Audio,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Maps dynamics processing to target Fairlight/Audio dynamics.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.fairlight.dynamics".into(),
                    display_name: "Fairlight → Track Dynamics (Compressor / Limiter)".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Audio,
                    studio_only: false,
                    notes: "Built-in per-track Fairlight Dynamics processor.".into(),
                },
            ],
        },
        EffectRule {
            id: "resolve_stabilization".into(),
            source_nle: NleFormat::DaVinciResolve,
            match_patterns: vec!["resolve.inspector.stabilization".into(), "stabilization".into()],
            source_display_name: "Stabilization".into(),
            category: EffectCategory::Stabilization,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Resolve per-frame stabilization analysis cannot be transferred verbatim; target NLE must re-analyze clip.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "premiere.warp_stabilizer".into(),
                    display_name: "Warp Stabilizer (AE.ADBE SubspaceStabilizer)".into(),
                    target_nle: NleFormat::PremierePro,
                    category: EffectCategory::Stabilization,
                    studio_only: false,
                    notes: "Attaches Warp Stabilizer onto the clip in Premiere (ready to click Analyze) and adds a review marker.".into(),
                },
                TargetEffectOption {
                    id: "fcp.stabilization".into(),
                    display_name: "Video Inspector → Stabilization (InertiaCam)".into(),
                    target_nle: NleFormat::FinalCutPro,
                    category: EffectCategory::Stabilization,
                    studio_only: false,
                    notes: "Built-in Final Cut Pro stabilizer.".into(),
                },
                TargetEffectOption {
                    id: "resolve.inspector.stabilization".into(),
                    display_name: "Inspector → Stabilization (Perspective)".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Stabilization,
                    studio_only: false,
                    notes: "Preserves Resolve Inspector Stabilization (Corrector 10) for DaVinci Resolve round-trips.".into(),
                },
            ],
        },
        EffectRule {
            id: "resolve_gaussian_blur".into(),
            source_nle: NleFormat::DaVinciResolve,
            match_patterns: vec![
                "resolvefx.gaussianblur".into(),
                "resolve.ofx.gaussian_blur".into(),
                "gaussian blur".into(),
            ],
            source_display_name: "Gaussian Blur (Resolve FX)".into(),
            category: EffectCategory::Blur,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Maps Resolve FX Gaussian Blur (and Power Window / tracked masks) natively to Premiere or FCP.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "premiere.gaussian_blur".into(),
                    display_name: "Video Effects → Blur & Sharpen → Gaussian Blur".into(),
                    target_nle: NleFormat::PremierePro,
                    category: EffectCategory::Blur,
                    studio_only: false,
                    notes: "Written natively as AE.Impact_Blur_FX with AEMask2 shapes & tracking.".into(),
                },
                TargetEffectOption {
                    id: "fcp.gaussian_blur".into(),
                    display_name: "Effects → Blur → Gaussian".into(),
                    target_nle: NleFormat::FinalCutPro,
                    category: EffectCategory::Blur,
                    studio_only: false,
                    notes: "Written natively as FCP Gaussian Blur with <filter-video-mask>.".into(),
                },
            ],
        },
        EffectRule {
            id: "resolve_mosaic_blur".into(),
            source_nle: NleFormat::DaVinciResolve,
            match_patterns: vec![
                "resolvefx.mosaicblur".into(),
                "resolve.ofx.mosaic_blur".into(),
                "mosaic blur".into(),
            ],
            source_display_name: "Mosaic Blur (Resolve FX)".into(),
            category: EffectCategory::Stylize,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Maps Resolve FX Mosaic Blur (and Power Window / tracked masks) natively to Premiere Mosaic or FCP Pixellate.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "premiere.mosaic".into(),
                    display_name: "Video Effects → Stylize → Mosaic".into(),
                    target_nle: NleFormat::PremierePro,
                    category: EffectCategory::Stylize,
                    studio_only: false,
                    notes: "Written natively as AE.Impact_Mosaic_FX with AEMask2 shapes & tracking.".into(),
                },
                TargetEffectOption {
                    id: "fcp.pixellate".into(),
                    display_name: "Effects → Stylize → Pixellate".into(),
                    target_nle: NleFormat::FinalCutPro,
                    category: EffectCategory::Stylize,
                    studio_only: false,
                    notes: "Written natively as FCP Pixellate with <filter-video-mask>.".into(),
                },
            ],
        },
        EffectRule {
            id: "resolve_smooth_cut".into(),
            source_nle: NleFormat::DaVinciResolve,
            match_patterns: vec!["smooth cut".into()],
            source_display_name: "Smooth Cut".into(),
            category: EffectCategory::Transition,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Optical-flow jump-cut smoothing transition.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "premiere.morph_cut".into(),
                    display_name: "Video Transitions → Dissolve → Morph Cut".into(),
                    target_nle: NleFormat::PremierePro,
                    category: EffectCategory::Transition,
                    studio_only: false,
                    notes: "Direct Premiere Pro optical-flow equivalent to Smooth Cut.".into(),
                },
                TargetEffectOption {
                    id: "fcp.flow".into(),
                    display_name: "Transitions → Dissolves → Flow".into(),
                    target_nle: NleFormat::FinalCutPro,
                    category: EffectCategory::Transition,
                    studio_only: false,
                    notes: "Direct Final Cut Pro optical-flow equivalent.".into(),
                },
            ],
        },
        EffectRule {
            id: "pr_reverb".into(),
            source_nle: NleFormat::PremierePro,
            match_patterns: vec!["reverb".into()],
            source_display_name: "Studio / Convolution Reverb".into(),
            category: EffectCategory::Audio,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Maps room reverb to Fairlight / FCP Reverb.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.fairlight.reverb".into(),
                    display_name: "Fairlight FX → Reverb".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Audio,
                    studio_only: false,
                    notes: "Built-in Fairlight Reverb.".into(),
                },
            ],
        },
        // ── Final Cut Pro Source Effects (FCP → Resolve / Premiere) ───
        EffectRule {
            id: "fcp_stabilization".into(),
            source_nle: NleFormat::FinalCutPro,
            match_patterns: vec!["fcp.stabilization".into(), "stabilization".into()],
            source_display_name: "Stabilization (FCP)".into(),
            category: EffectCategory::Stabilization,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Final Cut Pro stabilization analysis cannot transfer verbatim; target NLE must re-analyze clip.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.inspector.stabilization".into(),
                    display_name: "Inspector → Stabilization (Perspective / Similarity)".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Stabilization,
                    studio_only: false,
                    notes: "Activates Resolve Inspector Stabilization (ready to click Stabilize) and adds a review marker.".into(),
                },
                TargetEffectOption {
                    id: "premiere.warp_stabilizer".into(),
                    display_name: "Warp Stabilizer (AE.ADBE SubspaceStabilizer)".into(),
                    target_nle: NleFormat::PremierePro,
                    category: EffectCategory::Stabilization,
                    studio_only: false,
                    notes: "Attaches Warp Stabilizer onto the clip in Premiere (ready to click Analyze) and adds a review marker.".into(),
                },
            ],
        },
        EffectRule {
            id: "fcp_compositing".into(),
            source_nle: NleFormat::FinalCutPro,
            match_patterns: vec!["fcp.compositing".into(), "blend mode".into()],
            source_display_name: "Compositing / Blend Mode".into(),
            category: EffectCategory::Transform,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Non-Normal FCP blend mode (e.g. Overlay, Multiply, Screen).".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.inspector.composite".into(),
                    display_name: "Inspector → Composite (Composite Mode)".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Transform,
                    studio_only: false,
                    notes: "Set matching Composite Mode in Resolve Inspector.".into(),
                },
                TargetEffectOption {
                    id: "premiere.opacity_blend".into(),
                    display_name: "Effect Controls → Opacity → Blend Mode".into(),
                    target_nle: NleFormat::PremierePro,
                    category: EffectCategory::Transform,
                    studio_only: false,
                    notes: "Set matching Blend Mode under Opacity in Premiere Pro.".into(),
                },
            ],
        },
        EffectRule {
            id: "fcp_gaussian_blur".into(),
            source_nle: NleFormat::FinalCutPro,
            match_patterns: vec!["fcp.gaussian".into(), "gaussian blur".into()],
            source_display_name: "Gaussian Blur (FCP)".into(),
            category: EffectCategory::Blur,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Maps FCP blur effect to Resolve FX / Premiere Blur.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.ofx.gaussian_blur".into(),
                    display_name: "Resolve FX Blur → Gaussian Blur".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Blur,
                    studio_only: false,
                    notes: "Direct equivalent in DaVinci Resolve.".into(),
                },
                TargetEffectOption {
                    id: "premiere.gaussian_blur".into(),
                    display_name: "Video Effects → Blur & Sharpen → Gaussian Blur".into(),
                    target_nle: NleFormat::PremierePro,
                    category: EffectCategory::Blur,
                    studio_only: false,
                    notes: "Direct equivalent in Adobe Premiere Pro.".into(),
                },
            ],
        },
        EffectRule {
            id: "fcp_pixellate".into(),
            source_nle: NleFormat::FinalCutPro,
            match_patterns: vec!["fcp.pixellate".into(), "pixellate".into()],
            source_display_name: "Pixellate (FCP)".into(),
            category: EffectCategory::Stylize,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Maps FCP Pixellate (and shape/tracked masks) natively to Resolve Mosaic Blur or Premiere Mosaic.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.ofx.mosaic_blur".into(),
                    display_name: "Resolve FX Blur → Mosaic Blur".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Stylize,
                    studio_only: false,
                    notes: "Written natively as a Color Page OFX Mosaic Blur node with Power Windows & tracking.".into(),
                },
                TargetEffectOption {
                    id: "premiere.mosaic".into(),
                    display_name: "Video Effects → Stylize → Mosaic".into(),
                    target_nle: NleFormat::PremierePro,
                    category: EffectCategory::Stylize,
                    studio_only: false,
                    notes: "Written natively as AE.Impact_Mosaic_FX with AEMask2 shapes & tracking.".into(),
                },
            ],
        },
        EffectRule {
            id: "fcp_keyer".into(),
            source_nle: NleFormat::FinalCutPro,
            match_patterns: vec!["fcp.keyer".into(), "keyer".into(), "chroma key".into()],
            source_display_name: "Keyer (FCP)".into(),
            category: EffectCategory::Keying,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "FCP chroma keyer requires re-sampling in target NLE.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.ofx.3d_keyer".into(),
                    display_name: "Resolve FX Key → 3D Keyer".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Keying,
                    studio_only: false,
                    notes: "Fastest Edit-page chroma keyer in Resolve.".into(),
                },
                TargetEffectOption {
                    id: "premiere.ultra_key".into(),
                    display_name: "Video Effects → Keying → Ultra Key".into(),
                    target_nle: NleFormat::PremierePro,
                    category: EffectCategory::Keying,
                    studio_only: false,
                    notes: "Built-in Premiere Pro chroma keyer.".into(),
                },
            ],
        },
        EffectRule {
            id: "fcp_color".into(),
            source_nle: NleFormat::FinalCutPro,
            match_patterns: vec![
                "color board".into(),
                "color wheels".into(),
                "color curves".into(),
                "hue/saturation".into(),
                "custom lut".into(),
            ],
            source_display_name: "Color Adjustments (FCP)".into(),
            category: EffectCategory::Color,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "FCP color corrections are flagged for review in target color pipeline.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.color.serial_node".into(),
                    display_name: "Color Page → Serial Node (Primaries / Curves)".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Color,
                    studio_only: false,
                    notes: "Rebuild color grade on Resolve Color page.".into(),
                },
                TargetEffectOption {
                    id: "premiere.lumetri".into(),
                    display_name: "Lumetri Color".into(),
                    target_nle: NleFormat::PremierePro,
                    category: EffectCategory::Color,
                    studio_only: false,
                    notes: "Rebuild color grade in Premiere Pro Lumetri Color.".into(),
                },
            ],
        },
        EffectRule {
            id: "fcp_voice_isolation".into(),
            source_nle: NleFormat::FinalCutPro,
            match_patterns: vec!["fcp.voice_isolation".into(), "voice isolation".into()],
            source_display_name: "Voice Isolation (FCP)".into(),
            category: EffectCategory::Audio,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Neural dialogue isolation.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.fairlight.voice_isolation".into(),
                    display_name: "Fairlight → Voice Isolation (AI)".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Audio,
                    studio_only: true,
                    notes: "DaVinci Resolve Studio neural voice isolation.".into(),
                },
                TargetEffectOption {
                    id: "premiere.enhance_speech".into(),
                    display_name: "Essential Sound → Enhance Speech / DeNoise".into(),
                    target_nle: NleFormat::PremierePro,
                    category: EffectCategory::Audio,
                    studio_only: false,
                    notes: "Premiere Pro AI dialogue cleanup.".into(),
                },
            ],
        },
        EffectRule {
            id: "fcp_flow".into(),
            source_nle: NleFormat::FinalCutPro,
            match_patterns: vec!["fcp.flow".into(), "flow transition".into()],
            source_display_name: "Flow Transition (FCP)".into(),
            category: EffectCategory::Transition,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Optical-flow jump-cut smoothing transition.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.transition.smooth_cut".into(),
                    display_name: "Video Transitions → Smooth Cut".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Transition,
                    studio_only: false,
                    notes: "Direct DaVinci Resolve optical-flow equivalent.".into(),
                },
                TargetEffectOption {
                    id: "premiere.morph_cut".into(),
                    display_name: "Video Transitions → Dissolve → Morph Cut".into(),
                    target_nle: NleFormat::PremierePro,
                    category: EffectCategory::Transition,
                    studio_only: false,
                    notes: "Direct Premiere Pro optical-flow equivalent.".into(),
                },
            ],
        },
        // ── Kdenlive Source Effects ───────────────────────────────────
        EffectRule {
            id: "kdenlive_gaussian_blur".into(),
            source_nle: NleFormat::Kdenlive,
            match_patterns: vec![
                "avfilter.gblur".into(),
                "frei0r.iirblur".into(),
                "frei0r.squareblur".into(),
                "box_blur".into(),
            ],
            source_display_name: "Gaussian Blur (Kdenlive)".into(),
            category: EffectCategory::Blur,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Maps Kdenlive blur filter to target NLE Gaussian Blur.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.ofx.gaussian_blur".into(),
                    display_name: "Resolve FX Blur → Gaussian Blur".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Blur,
                    studio_only: false,
                    notes: "Native DaVinci Resolve OFX Gaussian Blur.".into(),
                },
                TargetEffectOption {
                    id: "premiere.gaussian_blur".into(),
                    display_name: "Video Effects → Blur & Sharpen → Gaussian Blur".into(),
                    target_nle: NleFormat::PremierePro,
                    category: EffectCategory::Blur,
                    studio_only: false,
                    notes: "Native Premiere Pro Gaussian Blur.".into(),
                },
                TargetEffectOption {
                    id: "fcp.gaussian_blur".into(),
                    display_name: "Effects → Blur → Gaussian".into(),
                    target_nle: NleFormat::FinalCutPro,
                    category: EffectCategory::Blur,
                    studio_only: false,
                    notes: "Native Final Cut Pro Gaussian Blur.".into(),
                },
            ],
        },
        EffectRule {
            id: "kdenlive_pixelize".into(),
            source_nle: NleFormat::Kdenlive,
            match_patterns: vec!["frei0r.pixeliz0r".into(), "pixelize".into()],
            source_display_name: "Pixelize (Kdenlive)".into(),
            category: EffectCategory::Stylize,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Maps Kdenlive Pixelize to target NLE Mosaic / Pixellate.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.ofx.mosaic_blur".into(),
                    display_name: "Resolve FX Blur → Mosaic Blur".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Stylize,
                    studio_only: false,
                    notes: "Native DaVinci Resolve OFX Mosaic Blur.".into(),
                },
                TargetEffectOption {
                    id: "premiere.mosaic".into(),
                    display_name: "Video Effects → Stylize → Mosaic".into(),
                    target_nle: NleFormat::PremierePro,
                    category: EffectCategory::Stylize,
                    studio_only: false,
                    notes: "Native Premiere Pro Mosaic.".into(),
                },
                TargetEffectOption {
                    id: "fcp.pixellate".into(),
                    display_name: "Effects → Stylize → Pixellate".into(),
                    target_nle: NleFormat::FinalCutPro,
                    category: EffectCategory::Stylize,
                    studio_only: false,
                    notes: "Native Final Cut Pro Pixellate.".into(),
                },
            ],
        },
        EffectRule {
            id: "kdenlive_color".into(),
            source_nle: NleFormat::Kdenlive,
            match_patterns: vec![
                "frei0r.coloradj_rgb".into(),
                "lift_gamma_gain".into(),
                "frei0r.levels".into(),
                "frei0r.colorbalance".into(),
                "frei0r.curves".into(),
                "avfilter.lut3d".into(),
            ],
            source_display_name: "Color Adjustment (Kdenlive)".into(),
            category: EffectCategory::Color,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Kdenlive color filters are flagged for review in the target color pipeline.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.color.serial_node".into(),
                    display_name: "Color Page → Serial Node (Primaries / Curves)".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Color,
                    studio_only: false,
                    notes: "Rebuild color grade on Resolve Color page.".into(),
                },
                TargetEffectOption {
                    id: "premiere.lumetri".into(),
                    display_name: "Lumetri Color".into(),
                    target_nle: NleFormat::PremierePro,
                    category: EffectCategory::Color,
                    studio_only: false,
                    notes: "Rebuild color grade in Premiere Pro Lumetri Color.".into(),
                },
                TargetEffectOption {
                    id: "fcp.color_wheels".into(),
                    display_name: "Color Inspector → Color Wheels".into(),
                    target_nle: NleFormat::FinalCutPro,
                    category: EffectCategory::Color,
                    studio_only: false,
                    notes: "Rebuild color grade in Final Cut Pro Color Inspector.".into(),
                },
            ],
        },
        EffectRule {
            id: "kdenlive_chroma_key".into(),
            source_nle: NleFormat::Kdenlive,
            match_patterns: vec![
                "frei0r.select0r".into(),
                "frei0r.bluescreen0r".into(),
                "chroma key".into(),
            ],
            source_display_name: "Chroma Key (Kdenlive)".into(),
            category: EffectCategory::Keying,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Kdenlive chroma key requires re-sampling in target NLE.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.ofx.3d_keyer".into(),
                    display_name: "Resolve FX Key → 3D Keyer".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Keying,
                    studio_only: false,
                    notes: "Fastest Edit-page chroma keyer in Resolve.".into(),
                },
                TargetEffectOption {
                    id: "premiere.ultra_key".into(),
                    display_name: "Video Effects → Keying → Ultra Key".into(),
                    target_nle: NleFormat::PremierePro,
                    category: EffectCategory::Keying,
                    studio_only: false,
                    notes: "Built-in Premiere Pro chroma keyer.".into(),
                },
                TargetEffectOption {
                    id: "fcp.keyer".into(),
                    display_name: "Effects → Keying → Keyer".into(),
                    target_nle: NleFormat::FinalCutPro,
                    category: EffectCategory::Keying,
                    studio_only: false,
                    notes: "Built-in Final Cut Pro chroma keyer.".into(),
                },
            ],
        },
        EffectRule {
            id: "kdenlive_vidstab".into(),
            source_nle: NleFormat::Kdenlive,
            match_patterns: vec!["vidstab".into()],
            source_display_name: "Vidstab Stabilize (Kdenlive)".into(),
            category: EffectCategory::Stabilization,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Kdenlive stabilization cache cannot be transferred verbatim; target NLE must re-analyze clip.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.inspector.stabilization".into(),
                    display_name: "Inspector → Stabilization".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Stabilization,
                    studio_only: false,
                    notes: "Activates Resolve Inspector Stabilization ready to analyze.".into(),
                },
                TargetEffectOption {
                    id: "premiere.warp_stabilizer".into(),
                    display_name: "Video Effects → Distort → Warp Stabilizer".into(),
                    target_nle: NleFormat::PremierePro,
                    category: EffectCategory::Stabilization,
                    studio_only: false,
                    notes: "Activates Premiere Pro Warp Stabilizer ready to analyze.".into(),
                },
                TargetEffectOption {
                    id: "fcp.stabilization".into(),
                    display_name: "Video Inspector → Stabilization".into(),
                    target_nle: NleFormat::FinalCutPro,
                    category: EffectCategory::Stabilization,
                    studio_only: false,
                    notes: "Built-in Final Cut Pro stabilizer.".into(),
                },
            ],
        },
        // ── Avid Media Composer Source Effects ────────────────────────
        EffectRule {
            id: "avid_paint_blur".into(),
            source_nle: NleFormat::AvidMediaComposer,
            match_patterns: vec![
                "eff_paint_blur".into(),
                "blur effect".into(),
                "eff_blur".into(),
            ],
            source_display_name: "Blur Effect (Avid)".into(),
            category: EffectCategory::Blur,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Maps Avid Paint/Blur Effect (including BZFX masks and tracked 2D motion paths) natively to target Gaussian Blur.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.ofx.gaussian_blur".into(),
                    display_name: "Resolve FX Blur → Gaussian Blur".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Blur,
                    studio_only: false,
                    notes: "Written natively as a Color Page OFX Gaussian Blur node with Power Windows & tracking.".into(),
                },
                TargetEffectOption {
                    id: "premiere.gaussian_blur".into(),
                    display_name: "Video Effects → Blur & Sharpen → Gaussian Blur".into(),
                    target_nle: NleFormat::PremierePro,
                    category: EffectCategory::Blur,
                    studio_only: false,
                    notes: "Written natively as Premiere Gaussian Blur with tracked AE.ADBE AEMask2 masks.".into(),
                },
                TargetEffectOption {
                    id: "fcp.gaussian_blur".into(),
                    display_name: "Effects → Blur → Gaussian".into(),
                    target_nle: NleFormat::FinalCutPro,
                    category: EffectCategory::Blur,
                    studio_only: false,
                    notes: "Written natively as FCP Gaussian Blur with <filter-video-mask> shape masks.".into(),
                },
            ],
        },
        EffectRule {
            id: "avid_paint_mosaic".into(),
            source_nle: NleFormat::AvidMediaComposer,
            match_patterns: vec![
                "eff_paint_mosaic".into(),
                "mosaic effect".into(),
                "eff_mosaic".into(),
            ],
            source_display_name: "Mosaic Effect (Avid)".into(),
            category: EffectCategory::Stylize,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Maps Avid Mosaic Effect (including BZFX masks and tracking) natively to target Mosaic / Pixellate.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.ofx.mosaic_blur".into(),
                    display_name: "Resolve FX Blur → Mosaic Blur".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Stylize,
                    studio_only: false,
                    notes: "Written natively as a Color Page OFX Mosaic Blur node with Power Windows & tracking.".into(),
                },
                TargetEffectOption {
                    id: "premiere.mosaic".into(),
                    display_name: "Video Effects → Stylize → Mosaic".into(),
                    target_nle: NleFormat::PremierePro,
                    category: EffectCategory::Stylize,
                    studio_only: false,
                    notes: "Written natively as Premiere Mosaic with tracked AE.ADBE AEMask2 masks.".into(),
                },
                TargetEffectOption {
                    id: "fcp.pixellate".into(),
                    display_name: "Effects → Stylize → Pixellate".into(),
                    target_nle: NleFormat::FinalCutPro,
                    category: EffectCategory::Stylize,
                    studio_only: false,
                    notes: "Written natively as FCP Pixellate with <filter-video-mask> shape masks.".into(),
                },
            ],
        },
        EffectRule {
            id: "avid_color_correction".into(),
            source_nle: NleFormat::AvidMediaComposer,
            match_patterns: vec![
                "eff2_rgb_color_correction".into(),
                "color correction".into(),
            ],
            source_display_name: "Color Correction (Avid)".into(),
            category: EffectCategory::Color,
            fidelity: MappingFidelity::NativeAutomatic,
            notes: "Avid Color Correction primary adjustments are translated into native Resolve Color Page nodes / Premiere Lumetri Color.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.color.serial_node".into(),
                    display_name: "Color Page → Serial Node (Primaries - Color Wheels)".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Color,
                    studio_only: false,
                    notes: "Translated natively into DaVinci Resolve primary grade node.".into(),
                },
                TargetEffectOption {
                    id: "premiere.lumetri".into(),
                    display_name: "Lumetri Color".into(),
                    target_nle: NleFormat::PremierePro,
                    category: EffectCategory::Color,
                    studio_only: false,
                    notes: "Translated natively into Premiere Pro Lumetri Color.".into(),
                },
                TargetEffectOption {
                    id: "fcp.color_wheels".into(),
                    display_name: "Color Inspector → Color Wheels".into(),
                    target_nle: NleFormat::FinalCutPro,
                    category: EffectCategory::Color,
                    studio_only: false,
                    notes: "Annotated via timeline marker with original Avid color values.".into(),
                },
            ],
        },
        EffectRule {
            id: "avid_chroma_key".into(),
            source_nle: NleFormat::AvidMediaComposer,
            match_patterns: vec![
                "spectramatte".into(),
                "rgb_keyer".into(),
                "chroma_key".into(),
            ],
            source_display_name: "SpectraMatte / Chroma Key (Avid)".into(),
            category: EffectCategory::Keying,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Avid chroma key requires re-sampling key color in target NLE.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.ofx.3d_keyer".into(),
                    display_name: "Resolve FX Key → 3D Keyer".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Keying,
                    studio_only: false,
                    notes: "Fastest Edit-page chroma keyer in Resolve.".into(),
                },
                TargetEffectOption {
                    id: "premiere.ultra_key".into(),
                    display_name: "Video Effects → Keying → Ultra Key".into(),
                    target_nle: NleFormat::PremierePro,
                    category: EffectCategory::Keying,
                    studio_only: false,
                    notes: "Built-in Premiere Pro chroma keyer.".into(),
                },
                TargetEffectOption {
                    id: "fcp.keyer".into(),
                    display_name: "Effects → Keying → Keyer".into(),
                    target_nle: NleFormat::FinalCutPro,
                    category: EffectCategory::Keying,
                    studio_only: false,
                    notes: "Built-in Final Cut Pro chroma keyer.".into(),
                },
            ],
        },
        EffectRule {
            id: "avid_stabilize".into(),
            source_nle: NleFormat::AvidMediaComposer,
            match_patterns: vec!["eff_stabilize".into(), "stabilize".into()],
            source_display_name: "Stabilize (Avid)".into(),
            category: EffectCategory::Stabilization,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Avid stabilization analysis cannot be transferred verbatim; target NLE must re-analyze clip.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.inspector.stabilization".into(),
                    display_name: "Inspector → Stabilization".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Stabilization,
                    studio_only: false,
                    notes: "Activates Resolve Inspector Stabilization ready to analyze.".into(),
                },
                TargetEffectOption {
                    id: "premiere.warp_stabilizer".into(),
                    display_name: "Video Effects → Distort → Warp Stabilizer".into(),
                    target_nle: NleFormat::PremierePro,
                    category: EffectCategory::Stabilization,
                    studio_only: false,
                    notes: "Activates Premiere Pro Warp Stabilizer ready to analyze.".into(),
                },
                TargetEffectOption {
                    id: "fcp.stabilization".into(),
                    display_name: "Video Inspector → Stabilization".into(),
                    target_nle: NleFormat::FinalCutPro,
                    category: EffectCategory::Stabilization,
                    studio_only: false,
                    notes: "Built-in Final Cut Pro stabilizer.".into(),
                },
            ],
        },
        // ── CapCut Source Effects ─────────────────────────────────────
        EffectRule {
            id: "capcut_chroma_key".into(),
            source_nle: NleFormat::CapCut,
            match_patterns: vec!["capcut.chromakey".into()],
            source_display_name: "Chroma Key (CapCut)".into(),
            category: EffectCategory::Keying,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "CapCut chroma key requires re-sampling the key color in the target NLE.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.ofx.3d_keyer".into(),
                    display_name: "Resolve FX Key → 3D Keyer".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Keying,
                    studio_only: false,
                    notes: "Fastest Edit-page chroma keyer in Resolve.".into(),
                },
                TargetEffectOption {
                    id: "premiere.ultra_key".into(),
                    display_name: "Video Effects → Keying → Ultra Key".into(),
                    target_nle: NleFormat::PremierePro,
                    category: EffectCategory::Keying,
                    studio_only: false,
                    notes: "Built-in Premiere Pro chroma keyer.".into(),
                },
                TargetEffectOption {
                    id: "fcp.keyer".into(),
                    display_name: "Effects → Keying → Keyer".into(),
                    target_nle: NleFormat::FinalCutPro,
                    category: EffectCategory::Keying,
                    studio_only: false,
                    notes: "Built-in Final Cut Pro chroma keyer.".into(),
                },
            ],
        },
        EffectRule {
            id: "capcut_vocal_separation".into(),
            source_nle: NleFormat::CapCut,
            match_patterns: vec!["capcut.vocalseparation".into()],
            source_display_name: "Vocal Isolation (CapCut)".into(),
            category: EffectCategory::Audio,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "CapCut AI vocal separation maps to built-in voice isolation / speech enhancement in the target NLE.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.fairlight.voice_isolation".into(),
                    display_name: "Fairlight → Voice Isolation".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Audio,
                    studio_only: true,
                    notes: "DaVinci Resolve Studio AI Voice Isolation.".into(),
                },
                TargetEffectOption {
                    id: "premiere.enhance_speech".into(),
                    display_name: "Essential Sound → Enhance Speech".into(),
                    target_nle: NleFormat::PremierePro,
                    category: EffectCategory::Audio,
                    studio_only: false,
                    notes: "Premiere Pro built-in AI speech enhancement.".into(),
                },
                TargetEffectOption {
                    id: "fcp.voice_isolation".into(),
                    display_name: "Audio Inspector → Voice Isolation".into(),
                    target_nle: NleFormat::FinalCutPro,
                    category: EffectCategory::Audio,
                    studio_only: false,
                    notes: "Built-in Final Cut Pro Voice Isolation.".into(),
                },
            ],
        },
        EffectRule {
            id: "capcut_loudness_normalize".into(),
            source_nle: NleFormat::CapCut,
            match_patterns: vec!["capcut.loudnessnormalize".into()],
            source_display_name: "Loudness Normalization (CapCut)".into(),
            category: EffectCategory::Audio,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Re-apply loudness normalization to target LUFS in the destination NLE.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.fairlight.normalize_audio".into(),
                    display_name: "Clip → Normalize Audio Levels".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Audio,
                    studio_only: false,
                    notes: "Resolve built-in ITU-R BS.1770 loudness normalization.".into(),
                },
                TargetEffectOption {
                    id: "premiere.loudness_radar".into(),
                    display_name: "Essential Sound → Auto-Match Loudness".into(),
                    target_nle: NleFormat::PremierePro,
                    category: EffectCategory::Audio,
                    studio_only: false,
                    notes: "Premiere Pro Essential Sound loudness matching.".into(),
                },
            ],
        },
    ]
}

/// Find the best matching catalog rule for an effect match_name / display_name.
pub fn find_catalog_rule<'a>(
    catalog: &'a [EffectRule],
    match_name: &str,
    display_name: &str,
) -> Option<&'a EffectRule> {
    let m_lower = match_name.to_ascii_lowercase();
    let d_lower = display_name.to_ascii_lowercase();
    catalog.iter().find(|rule| {
        rule.match_patterns
            .iter()
            .any(|pat| m_lower.contains(pat) || d_lower.contains(pat))
    })
}

fn rule_matches_media_kind(rule: &EffectRule, media_kind: nle_core::TrackKind) -> bool {
    match media_kind {
        nle_core::TrackKind::Audio => rule.category == EffectCategory::Audio,
        nle_core::TrackKind::Video => rule.category != EffectCategory::Audio,
    }
}

/// Find the best matching catalog rule preferring rules authored for `source_nle` and matching
/// `media_kind`. During cross-NLE fallback, prefers rules that provide a target for `target_nle`.
pub fn find_catalog_rule_for_conversion<'a>(
    catalog: &'a [EffectRule],
    source_nle: NleFormat,
    target_nle: NleFormat,
    media_kind: nle_core::TrackKind,
    match_name: &str,
    display_name: &str,
) -> Option<&'a EffectRule> {
    let m_lower = match_name.to_ascii_lowercase();
    let d_lower = display_name.to_ascii_lowercase();
    let matches_pattern = |rule: &EffectRule| {
        rule.match_patterns
            .iter()
            .any(|pat| m_lower.contains(pat) || d_lower.contains(pat))
    };
    let is_fallback_eligible = |rule: &EffectRule| {
        (rule.fidelity != MappingFidelity::NativeAutomatic
            || matches!(rule.id.as_str(), "pr_motion" | "pr_lumetri"))
            && rule_matches_media_kind(rule, media_kind)
            && matches_pattern(rule)
    };
    catalog
        .iter()
        .find(|rule| {
            rule.source_nle == source_nle
                && rule_matches_media_kind(rule, media_kind)
                && matches_pattern(rule)
        })
        .or_else(|| {
            // Prefer a cross-NLE fallback rule that actually has a target for `target_nle`
            // (or is a canonical IR native rule like `pr_motion` / `pr_lumetri`).
            catalog.iter().find(|rule| {
                is_fallback_eligible(rule)
                    && (matches!(rule.id.as_str(), "pr_motion" | "pr_lumetri")
                        || rule.targets.iter().any(|t| t.target_nle == target_nle))
            })
        })
        .or_else(|| catalog.iter().find(|rule| is_fallback_eligible(rule)))
}

/// Find the best matching catalog rule preferring rules authored for `source_nle` and matching `media_kind`.
pub fn find_catalog_rule_for_source_and_kind<'a>(
    catalog: &'a [EffectRule],
    source_nle: NleFormat,
    media_kind: nle_core::TrackKind,
    match_name: &str,
    display_name: &str,
) -> Option<&'a EffectRule> {
    find_catalog_rule_for_conversion(
        catalog,
        source_nle,
        source_nle,
        media_kind,
        match_name,
        display_name,
    )
}

/// Find the best matching catalog rule preferring rules authored for `source_nle`.
pub fn find_catalog_rule_for_source<'a>(
    catalog: &'a [EffectRule],
    source_nle: NleFormat,
    match_name: &str,
    display_name: &str,
) -> Option<&'a EffectRule> {
    let m_lower = match_name.to_ascii_lowercase();
    let d_lower = display_name.to_ascii_lowercase();
    catalog
        .iter()
        .find(|rule| {
            rule.source_nle == source_nle
                && rule
                    .match_patterns
                    .iter()
                    .any(|pat| m_lower.contains(pat) || d_lower.contains(pat))
        })
        .or_else(|| {
            catalog.iter().find(|rule| {
                rule.match_patterns
                    .iter()
                    .any(|pat| m_lower.contains(pat) || d_lower.contains(pat))
            })
        })
}

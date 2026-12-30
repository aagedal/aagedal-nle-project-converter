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
                TargetEffectOption {
                    id: "fc.gaussian_blur".into(),
                    display_name: "Video Effects → Blur & Sharpen → Gaussian Blur (FilmCraft)".into(),
                    target_nle: NleFormat::FilmCraft,
                    category: EffectCategory::Blur,
                    studio_only: false,
                    notes: "Written natively as FilmCraft Gaussian Blur with Bezier effect masks.".into(),
                },
                TargetEffectOption {
                    id: "openshot.Blur".into(),
                    display_name: "Effects → Blur (OpenShot)".into(),
                    target_nle: NleFormat::OpenShot,
                    category: EffectCategory::Blur,
                    studio_only: false,
                    notes: "Written natively as OpenShot Blur effect (with rectangular region margins if masked).".into(),
                },
            ],
        },
        EffectRule {
            id: "pr_mosaic".into(),
            source_nle: NleFormat::PremierePro,
            match_patterns: vec![
                "mosaic".into(),
                "adbe mosaic".into(),
                "impact_mosaic_fx".into(),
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
                TargetEffectOption {
                    id: "fc.mosaic".into(),
                    display_name: "Video Effects → Stylize → Mosaic (FilmCraft)".into(),
                    target_nle: NleFormat::FilmCraft,
                    category: EffectCategory::Stylize,
                    studio_only: false,
                    notes: "Written natively as FilmCraft Mosaic with Bezier effect masks.".into(),
                },
                TargetEffectOption {
                    id: "openshot.Pixelate".into(),
                    display_name: "Effects → Pixelate (OpenShot)".into(),
                    target_nle: NleFormat::OpenShot,
                    category: EffectCategory::Stylize,
                    studio_only: false,
                    notes: "Written natively as OpenShot Pixelate effect.".into(),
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
                    id: "fc.ultra_key".into(),
                    display_name: "Video Effects → Keying → Ultra Key (FilmCraft)".into(),
                    target_nle: NleFormat::FilmCraft,
                    category: EffectCategory::Keying,
                    studio_only: false,
                    notes: "Written natively as FilmCraft Ultra Key.".into(),
                },
                TargetEffectOption {
                    id: "openshot.ChromaKey".into(),
                    display_name: "Effects → Chroma Key (OpenShot)".into(),
                    target_nle: NleFormat::OpenShot,
                    category: EffectCategory::Keying,
                    studio_only: false,
                    notes: "Written natively as OpenShot ChromaKey effect.".into(),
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
            match_patterns: vec!["adbe aecrop".into(), "adbe crop".into()],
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
                TargetEffectOption {
                    id: "fcp.sharpen".into(),
                    display_name: "Effects → Blur → Sharpen".into(),
                    target_nle: NleFormat::FinalCutPro,
                    category: EffectCategory::Stylize,
                    studio_only: false,
                    notes: "Native FCP Sharpen filter.".into(),
                },
                TargetEffectOption {
                    id: "openshot.Sharpen".into(),
                    display_name: "Effects → Sharpen (OpenShot)".into(),
                    target_nle: NleFormat::OpenShot,
                    category: EffectCategory::Stylize,
                    studio_only: false,
                    notes: "Written natively as OpenShot Sharpen effect.".into(),
                },
            ],
        },
        EffectRule {
            id: "pr_vignette".into(),
            source_nle: NleFormat::PremierePro,
            match_patterns: vec![
                "ae.impact_vignette_fx".into(),
                "impact_vignette".into(),
                "adbe vignette".into(),
            ],
            source_display_name: "Vignette".into(),
            category: EffectCategory::Stylize,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Maps Premiere Vignette effect to Resolve FX Vignette, FCP Vignette, or Kdenlive frei0r.vignette.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.ofx.vignette".into(),
                    display_name: "Resolve FX Stylize → Vignette".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Stylize,
                    studio_only: false,
                    notes: "Direct Resolve FX Vignette equivalent.".into(),
                },
                TargetEffectOption {
                    id: "fcp.vignette".into(),
                    display_name: "Effects → Stylize → Vignette".into(),
                    target_nle: NleFormat::FinalCutPro,
                    category: EffectCategory::Stylize,
                    studio_only: false,
                    notes: "Direct Final Cut Pro Vignette equivalent.".into(),
                },
                TargetEffectOption {
                    id: "kdenlive.vignette".into(),
                    display_name: "Effects → Stylize → Vignette (frei0r.vignette)".into(),
                    target_nle: NleFormat::Kdenlive,
                    category: EffectCategory::Stylize,
                    studio_only: false,
                    notes: "Built-in MLT/frei0r vignette filter.".into(),
                },
            ],
        },
        EffectRule {
            id: "pr_noise".into(),
            source_nle: NleFormat::PremierePro,
            match_patterns: vec![
                "ae.adbe_noise_fx".into(),
                "adbe_noise_fx".into(),
                "adbe noise".into(),
            ],
            source_display_name: "Noise / Grain".into(),
            category: EffectCategory::Stylize,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Maps Premiere Noise effect to Resolve FX Film Grain or FCP Add Noise.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.ofx.film_grain".into(),
                    display_name: "Resolve FX Texture → Film Grain".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Stylize,
                    studio_only: true,
                    notes: "Resolve Studio Film Grain OpenFX texture filter.".into(),
                },
                TargetEffectOption {
                    id: "fcp.add_noise".into(),
                    display_name: "Effects → Stylize → Add Noise".into(),
                    target_nle: NleFormat::FinalCutPro,
                    category: EffectCategory::Stylize,
                    studio_only: false,
                    notes: "Direct Final Cut Pro Add Noise equivalent.".into(),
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
            id: "pr_zoom_blur_transition".into(),
            source_nle: NleFormat::PremierePro,
            match_patterns: vec!["impact_zoom_blur".into(), "zoom blur".into()],
            source_display_name: "Zoom Blur".into(),
            category: EffectCategory::Transition,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Premiere Pro 2026 Film Impact Zoom Blur transition.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.transition.zoom_blur".into(),
                    display_name: "Video Transitions → Zoom Blur (Fusion)".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Transition,
                    studio_only: false,
                    notes: "Closest DaVinci Resolve Fusion transition equivalent.".into(),
                },
                TargetEffectOption {
                    id: "fcp.cross_zoom".into(),
                    display_name: "Transitions → Blurs → Cross Zoom".into(),
                    target_nle: NleFormat::FinalCutPro,
                    category: EffectCategory::Transition,
                    studio_only: false,
                    notes: "Closest Final Cut Pro zoom blur transition.".into(),
                },
            ],
        },
        EffectRule {
            id: "pr_lens_blur_transition".into(),
            source_nle: NleFormat::PremierePro,
            match_patterns: vec!["impact_lens_blur".into(), "lens blur".into()],
            source_display_name: "Lens Blur".into(),
            category: EffectCategory::Transition,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Premiere Pro 2026 Film Impact Lens Blur transition.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.transition.blur_dissolve".into(),
                    display_name: "Video Transitions → Blur Dissolve".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Transition,
                    studio_only: false,
                    notes: "Closest DaVinci Resolve blur dissolve transition.".into(),
                },
                TargetEffectOption {
                    id: "fcp.blur".into(),
                    display_name: "Transitions → Blurs → Focus / Cross Blur".into(),
                    target_nle: NleFormat::FinalCutPro,
                    category: EffectCategory::Transition,
                    studio_only: false,
                    notes: "Closest Final Cut Pro optical blur transition.".into(),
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
                TargetEffectOption {
                    id: "fc.denoise".into(),
                    display_name: "Audio Effects → Noise Reduction → DeNoise (FilmCraft)".into(),
                    target_nle: NleFormat::FilmCraft,
                    category: EffectCategory::Audio,
                    studio_only: false,
                    notes: "Written natively as FilmCraft DeNoise.".into(),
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
                TargetEffectOption {
                    id: "fc.parametric_eq".into(),
                    display_name: "Audio Effects → Filter and EQ → Parametric Equalizer (FilmCraft)".into(),
                    target_nle: NleFormat::FilmCraft,
                    category: EffectCategory::Audio,
                    studio_only: false,
                    notes: "Written natively as FilmCraft Parametric Equalizer.".into(),
                },
                TargetEffectOption {
                    id: "openshot.ParametricEQ".into(),
                    display_name: "Audio Effects → Parametric EQ (OpenShot)".into(),
                    target_nle: NleFormat::OpenShot,
                    category: EffectCategory::Audio,
                    studio_only: false,
                    notes: "Written natively as OpenShot ParametricEQ audio effect.".into(),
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
                TargetEffectOption {
                    id: "fc.dynamics".into(),
                    display_name: "Audio Effects → Amplitude and Compression → Dynamics (FilmCraft)".into(),
                    target_nle: NleFormat::FilmCraft,
                    category: EffectCategory::Audio,
                    studio_only: false,
                    notes: "Written natively as FilmCraft Dynamics.".into(),
                },
                TargetEffectOption {
                    id: "openshot.Compressor".into(),
                    display_name: "Audio Effects → Compressor (OpenShot)".into(),
                    target_nle: NleFormat::OpenShot,
                    category: EffectCategory::Audio,
                    studio_only: false,
                    notes: "Written natively as OpenShot Compressor audio effect.".into(),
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
                TargetEffectOption {
                    id: "openshot.Blur".into(),
                    display_name: "Effects → Blur (OpenShot)".into(),
                    target_nle: NleFormat::OpenShot,
                    category: EffectCategory::Blur,
                    studio_only: false,
                    notes: "Written natively as OpenShot Blur effect (with rectangular region margins if masked).".into(),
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
                TargetEffectOption {
                    id: "openshot.Pixelate".into(),
                    display_name: "Effects → Pixelate (OpenShot)".into(),
                    target_nle: NleFormat::OpenShot,
                    category: EffectCategory::Stylize,
                    studio_only: false,
                    notes: "Written natively as OpenShot Pixelate effect.".into(),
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
            id: "resolve_film_grain".into(),
            source_nle: NleFormat::DaVinciResolve,
            match_patterns: vec![
                "resolvefx.filmgrain".into(),
                "resolve.ofx.film_grain".into(),
            ],
            source_display_name: "Film Grain (Resolve FX)".into(),
            category: EffectCategory::Stylize,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Maps Resolve FX Film Grain to Premiere Noise or FCP Add Noise.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "premiere.noise".into(),
                    display_name: "Video Effects → Noise & Grain → Noise".into(),
                    target_nle: NleFormat::PremierePro,
                    category: EffectCategory::Stylize,
                    studio_only: false,
                    notes: "Closest built-in Premiere Pro grain/noise filter.".into(),
                },
                TargetEffectOption {
                    id: "fcp.add_noise".into(),
                    display_name: "Effects → Stylize → Add Noise".into(),
                    target_nle: NleFormat::FinalCutPro,
                    category: EffectCategory::Stylize,
                    studio_only: false,
                    notes: "Direct Final Cut Pro Add Noise / Film Grain equivalent.".into(),
                },
            ],
        },
        EffectRule {
            id: "resolve_sharpen".into(),
            source_nle: NleFormat::DaVinciResolve,
            match_patterns: vec![
                "resolvefx.sharpen".into(),
                "resolve.ofx.sharpen".into(),
            ],
            source_display_name: "Sharpen (Resolve FX)".into(),
            category: EffectCategory::Stylize,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Maps Resolve FX Sharpen to Premiere Sharpen/Unsharp Mask or FCP Sharpen.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "premiere.sharpen".into(),
                    display_name: "Video Effects → Blur & Sharpen → Unsharp Mask".into(),
                    target_nle: NleFormat::PremierePro,
                    category: EffectCategory::Stylize,
                    studio_only: false,
                    notes: "Premiere Pro sharpening filter.".into(),
                },
                TargetEffectOption {
                    id: "fcp.sharpen".into(),
                    display_name: "Effects → Blur → Sharpen".into(),
                    target_nle: NleFormat::FinalCutPro,
                    category: EffectCategory::Stylize,
                    studio_only: false,
                    notes: "Direct Final Cut Pro Sharpen filter.".into(),
                },
                TargetEffectOption {
                    id: "openshot.Sharpen".into(),
                    display_name: "Effects → Sharpen (OpenShot)".into(),
                    target_nle: NleFormat::OpenShot,
                    category: EffectCategory::Stylize,
                    studio_only: false,
                    notes: "Written natively as OpenShot Sharpen effect.".into(),
                },
            ],
        },
        EffectRule {
            id: "resolve_radial_blur".into(),
            source_nle: NleFormat::DaVinciResolve,
            match_patterns: vec![
                "resolvefx.radialblur".into(),
                "resolve.ofx.radial_blur".into(),
            ],
            source_display_name: "Radial Blur (Resolve FX)".into(),
            category: EffectCategory::Blur,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Maps Resolve FX Radial Blur to Premiere Radial/Zoom Blur or FCP Radial Blur.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "premiere.radial_blur".into(),
                    display_name: "Video Effects → Blur & Sharpen → Radial Blur".into(),
                    target_nle: NleFormat::PremierePro,
                    category: EffectCategory::Blur,
                    studio_only: false,
                    notes: "Closest Premiere Pro radial/spin blur filter.".into(),
                },
                TargetEffectOption {
                    id: "fcp.radial_blur".into(),
                    display_name: "Effects → Blur → Radial".into(),
                    target_nle: NleFormat::FinalCutPro,
                    category: EffectCategory::Blur,
                    studio_only: false,
                    notes: "Direct Final Cut Pro Radial blur equivalent.".into(),
                },
            ],
        },
        EffectRule {
            id: "resolve_blanking_fill".into(),
            source_nle: NleFormat::DaVinciResolve,
            match_patterns: vec![
                "resolvefx.blankingfill".into(),
                "blanking fill".into(),
                "blankingfill".into(),
            ],
            source_display_name: "Blanking Fill (Resolve FX)".into(),
            category: EffectCategory::Stylize,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Resolve FX Blanking Fill stretches & blurs letterboxing/pillarboxing; recreate with a duplicated blurred background track in target NLEs.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "premiere.blanking_fill_guidance".into(),
                    display_name: "Duplicate Clip Below + Scale to Fill + Gaussian Blur".into(),
                    target_nle: NleFormat::PremierePro,
                    category: EffectCategory::Stylize,
                    studio_only: false,
                    notes: "Premiere Pro has no single Blanking Fill filter; duplicate the clip underneath, scale to fill, and apply Gaussian Blur.".into(),
                },
                TargetEffectOption {
                    id: "fcp.blanking_fill_guidance".into(),
                    display_name: "Duplicate Clip Below + Spatial Conform Fill + Gaussian Blur".into(),
                    target_nle: NleFormat::FinalCutPro,
                    category: EffectCategory::Stylize,
                    studio_only: false,
                    notes: "Recreate Blanking Fill in FCP by layering a scaled blurred copy underneath.".into(),
                },
            ],
        },
        EffectRule {
            id: "resolve_cst".into(),
            source_nle: NleFormat::DaVinciResolve,
            match_patterns: vec![
                "color space transform".into(),
                "resolvefx.colorspacetransform".into(),
                "colorspacetransformv2".into(),
            ],
            source_display_name: "Color Space Transform (Resolve FX)".into(),
            category: EffectCategory::Color,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Resolve FX Color Space Transform converts camera log/gamut to timeline color space; configure Interpret Footage / Color Management or a technical LUT in target NLE.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "premiere.color_management_cst".into(),
                    display_name: "Lumetri Color → Settings / Interpret Footage Color Space".into(),
                    target_nle: NleFormat::PremierePro,
                    category: EffectCategory::Color,
                    studio_only: false,
                    notes: "Match input/output gamma & gamut via Premiere Pro Color Management or a technical conversion LUT.".into(),
                },
                TargetEffectOption {
                    id: "fcp.color_space_override".into(),
                    display_name: "Info Inspector → Color Space Override / Camera LUT".into(),
                    target_nle: NleFormat::FinalCutPro,
                    category: EffectCategory::Color,
                    studio_only: false,
                    notes: "Match input log/gamut using Final Cut Pro Camera LUT or Custom LUT effect.".into(),
                },
            ],
        },
        EffectRule {
            id: "resolve_clip_eq".into(),
            source_nle: NleFormat::DaVinciResolve,
            match_patterns: vec![
                "resolve.fairlight.clip_eq".into(),
                "resolve.fairlight.eq".into(),
                "clip equalizer".into(),
            ],
            source_display_name: "Clip Equalizer (Fairlight)".into(),
            category: EffectCategory::Audio,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Maps Fairlight 6-band Clip Equalizer parameters to target NLE parametric EQ.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "premiere.parametric_eq".into(),
                    display_name: "Audio Effects → Filter and EQ → Parametric Equalizer".into(),
                    target_nle: NleFormat::PremierePro,
                    category: EffectCategory::Audio,
                    studio_only: false,
                    notes: "Band frequencies, gains, and Q values recorded in marker/effect parameters.".into(),
                },
                TargetEffectOption {
                    id: "fcp.channel_eq".into(),
                    display_name: "Audio Effects → EQ → Channel EQ".into(),
                    target_nle: NleFormat::FinalCutPro,
                    category: EffectCategory::Audio,
                    studio_only: false,
                    notes: "Native Final Cut Pro parametric EQ.".into(),
                },
                TargetEffectOption {
                    id: "openshot.ParametricEQ".into(),
                    display_name: "Audio Effects → Parametric EQ (OpenShot)".into(),
                    target_nle: NleFormat::OpenShot,
                    category: EffectCategory::Audio,
                    studio_only: false,
                    notes: "Written natively as OpenShot ParametricEQ audio effect.".into(),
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
            id: "fcp_eq".into(),
            source_nle: NleFormat::FinalCutPro,
            match_patterns: vec!["fcp.eq".into()],
            source_display_name: "Channel EQ (FCP)".into(),
            category: EffectCategory::Audio,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Built-in Final Cut Pro Equalization preset / 10-band EQ.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.fairlight.eq".into(),
                    display_name: "Fairlight → Track / Clip Equalizer".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Audio,
                    studio_only: false,
                    notes: "Rebuilt using Fairlight 6-band Parametric EQ.".into(),
                },
                TargetEffectOption {
                    id: "premiere.parametric_eq".into(),
                    display_name: "Audio Effects → Parametric Equalizer".into(),
                    target_nle: NleFormat::PremierePro,
                    category: EffectCategory::Audio,
                    studio_only: false,
                    notes: "Rebuilt using Premiere Pro Parametric Equalizer.".into(),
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
        EffectRule {
            id: "fcp_add_noise".into(),
            source_nle: NleFormat::FinalCutPro,
            match_patterns: vec![
                "fcp.add noise".into(),
                "add noise.moef".into(),
                "fcp.film grain".into(),
            ],
            source_display_name: "Add Noise / Film Grain (FCP)".into(),
            category: EffectCategory::Stylize,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Maps Final Cut Pro Add Noise / Film Grain to Resolve FX Film Grain or Premiere Noise.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.ofx.film_grain".into(),
                    display_name: "Resolve FX Texture → Film Grain".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Stylize,
                    studio_only: true,
                    notes: "DaVinci Resolve Studio Film Grain OpenFX filter.".into(),
                },
                TargetEffectOption {
                    id: "premiere.noise".into(),
                    display_name: "Video Effects → Noise & Grain → Noise".into(),
                    target_nle: NleFormat::PremierePro,
                    category: EffectCategory::Stylize,
                    studio_only: false,
                    notes: "Direct Premiere Pro Noise filter equivalent.".into(),
                },
            ],
        },
        EffectRule {
            id: "fcp_noise_reduction".into(),
            source_nle: NleFormat::FinalCutPro,
            match_patterns: vec![
                "fcp.noise reduction".into(),
                "henoisereduction".into(),
            ],
            source_display_name: "Noise Reduction (FCP)".into(),
            category: EffectCategory::Stylize,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Maps Final Cut Pro video Noise Reduction to Resolve Color Page NR or Premiere VR De-Noise.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.color.noise_reduction".into(),
                    display_name: "Color Page → Motion Effects → Temporal/Spatial NR".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Stylize,
                    studio_only: true,
                    notes: "DaVinci Resolve Studio temporal/spatial video noise reduction.".into(),
                },
                TargetEffectOption {
                    id: "premiere.vr_denoise".into(),
                    display_name: "Video Effects → Immersive Video → VR De-Noise".into(),
                    target_nle: NleFormat::PremierePro,
                    category: EffectCategory::Stylize,
                    studio_only: false,
                    notes: "Built-in GPU video denoiser in Premiere Pro.".into(),
                },
            ],
        },
        // ── Kdenlive Source Effects ───────────────────────────────────
        EffectRule {
            id: "kdenlive_gaussian_blur".into(),
            source_nle: NleFormat::Kdenlive,
            match_patterns: vec![
                "avfilter.gblur".into(),
                "avfilter.boxblur".into(),
                "avfilter.avgblur".into(),
                "frei0r.iirblur".into(),
                "frei0r.squareblur".into(),
                "box_blur".into(),
                "boxblur".into(),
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
            match_patterns: vec![
                "frei0r.pixeliz0r".into(),
                "avfilter.pixelize".into(),
                "pixelize".into(),
            ],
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
                "chroma_hold".into(),
                "avfilter.chromahold".into(),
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
        EffectRule {
            id: "kdenlive_denoise".into(),
            source_nle: NleFormat::Kdenlive,
            match_patterns: vec![
                "avfilter.hqdn3d".into(),
                "frei0r.hqdn3d".into(),
                "avfilter.atadenoise".into(),
                "avfilter.fftdnoiz".into(),
            ],
            source_display_name: "Denoise (Kdenlive)".into(),
            category: EffectCategory::Stylize,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Maps Kdenlive temporal/spatial denoiser to target NLE Noise Reduction.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.color.noise_reduction".into(),
                    display_name: "Color Page → Temporal / Spatial Noise Reduction".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Stylize,
                    studio_only: true,
                    notes: "Native Resolve Studio Noise Reduction.".into(),
                },
                TargetEffectOption {
                    id: "premiere.vr_denoise".into(),
                    display_name: "Video Effects → Noise & Grain → VR De-Noise".into(),
                    target_nle: NleFormat::PremierePro,
                    category: EffectCategory::Stylize,
                    studio_only: false,
                    notes: "Built-in Premiere Pro video denoiser.".into(),
                },
            ],
        },
        EffectRule {
            id: "kdenlive_lens_correction".into(),
            source_nle: NleFormat::Kdenlive,
            match_patterns: vec![
                "avfilter.lenscorrection".into(),
                "frei0r.defish0r".into(),
                "frei0r.lenscorrection".into(),
            ],
            source_display_name: "Lens Correction (Kdenlive)".into(),
            category: EffectCategory::Distort,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Maps Kdenlive Lens Correction / Defish to target NLE Lens Distortion.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.inspector.lens_correction".into(),
                    display_name: "Inspector → Lens Correction".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Distort,
                    studio_only: true,
                    notes: "Native Resolve Lens Correction.".into(),
                },
                TargetEffectOption {
                    id: "premiere.lens_distortion".into(),
                    display_name: "Video Effects → Distort → Lens Distortion".into(),
                    target_nle: NleFormat::PremierePro,
                    category: EffectCategory::Distort,
                    studio_only: false,
                    notes: "Built-in Premiere Pro Lens Distortion.".into(),
                },
            ],
        },
        EffectRule {
            id: "kdenlive_audio_compressor".into(),
            source_nle: NleFormat::Kdenlive,
            match_patterns: vec![
                "avfilter.acompressor".into(),
                "avfilter.compand".into(),
                "avfilter.alimiter".into(),
            ],
            source_display_name: "Audio Compressor / Dynamics (Kdenlive)".into(),
            category: EffectCategory::Audio,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Maps Kdenlive FFmpeg dynamics filter to target NLE Compressor / Dynamics.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.fairlight.dynamics".into(),
                    display_name: "Fairlight → Dynamics".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Audio,
                    studio_only: false,
                    notes: "Built-in Fairlight channel/clip dynamics.".into(),
                },
                TargetEffectOption {
                    id: "premiere.single_band_compressor".into(),
                    display_name: "Audio Effects → Amplitude and Compression → Single-Band Compressor".into(),
                    target_nle: NleFormat::PremierePro,
                    category: EffectCategory::Audio,
                    studio_only: false,
                    notes: "Built-in Premiere Pro compressor.".into(),
                },
            ],
        },
        EffectRule {
            id: "kdenlive_audio_eq".into(),
            source_nle: NleFormat::Kdenlive,
            match_patterns: vec![
                "avfilter.equalizer".into(),
                "avfilter.highpass".into(),
                "avfilter.lowpass".into(),
                "avfilter.highshelf".into(),
                "avfilter.lowshelf".into(),
            ],
            source_display_name: "Audio Equalizer (Kdenlive)".into(),
            category: EffectCategory::Audio,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Maps Kdenlive FFmpeg EQ filter to target NLE Parametric Equalizer.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.fairlight.eq".into(),
                    display_name: "Fairlight → Track / Clip EQ".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Audio,
                    studio_only: false,
                    notes: "Built-in Fairlight 6-band EQ.".into(),
                },
                TargetEffectOption {
                    id: "premiere.parametric_eq".into(),
                    display_name: "Audio Effects → Filter and EQ → Parametric Equalizer".into(),
                    target_nle: NleFormat::PremierePro,
                    category: EffectCategory::Audio,
                    studio_only: false,
                    notes: "Built-in Premiere Pro Parametric EQ.".into(),
                },
            ],
        },
        // ── FilmCraft Source Effects ──────────────────────────────────
        EffectRule {
            id: "filmcraft_gaussian_blur".into(),
            source_nle: NleFormat::FilmCraft,
            match_patterns: vec![
                "fc.gaussian_blur".into(),
                "fc.directional_blur".into(),
                "fc.camera_blur".into(),
            ],
            source_display_name: "Gaussian Blur (FilmCraft)".into(),
            category: EffectCategory::Blur,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Maps FilmCraft blur effect to target NLE Gaussian Blur.".into(),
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
            id: "filmcraft_mosaic".into(),
            source_nle: NleFormat::FilmCraft,
            match_patterns: vec!["fc.mosaic".into()],
            source_display_name: "Mosaic (FilmCraft)".into(),
            category: EffectCategory::Stylize,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Maps FilmCraft Mosaic to target NLE Mosaic / Pixellate.".into(),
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
            id: "filmcraft_sharpen".into(),
            source_nle: NleFormat::FilmCraft,
            match_patterns: vec!["fc.sharpen".into(), "fc.unsharp_mask".into()],
            source_display_name: "Sharpen / Unsharp Mask (FilmCraft)".into(),
            category: EffectCategory::Blur,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Maps FilmCraft Sharpen / Unsharp Mask to target NLE Sharpen.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.ofx.sharpen".into(),
                    display_name: "Resolve FX Sharpen → Sharpen".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Blur,
                    studio_only: false,
                    notes: "Native DaVinci Resolve Sharpen.".into(),
                },
                TargetEffectOption {
                    id: "premiere.sharpen".into(),
                    display_name: "Video Effects → Blur & Sharpen → Sharpen".into(),
                    target_nle: NleFormat::PremierePro,
                    category: EffectCategory::Blur,
                    studio_only: false,
                    notes: "Native Premiere Pro Sharpen.".into(),
                },
                TargetEffectOption {
                    id: "openshot.Sharpen".into(),
                    display_name: "Effects → Sharpen (OpenShot)".into(),
                    target_nle: NleFormat::OpenShot,
                    category: EffectCategory::Blur,
                    studio_only: false,
                    notes: "Written natively as OpenShot Sharpen effect.".into(),
                },
            ],
        },
        EffectRule {
            id: "filmcraft_chroma_key".into(),
            source_nle: NleFormat::FilmCraft,
            match_patterns: vec!["fc.ultra_key".into(), "fc.color_key".into(), "fc.luma_key".into()],
            source_display_name: "Ultra Key / Keying (FilmCraft)".into(),
            category: EffectCategory::Keying,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "FilmCraft keyers map to target NLE keyer (re-sample key color in target NLE).".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.ofx.3d_keyer".into(),
                    display_name: "Resolve FX Key → 3D Keyer".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Keying,
                    studio_only: false,
                    notes: "Built-in Resolve 3D Keyer.".into(),
                },
                TargetEffectOption {
                    id: "premiere.ultra_key".into(),
                    display_name: "Video Effects → Keying → Ultra Key".into(),
                    target_nle: NleFormat::PremierePro,
                    category: EffectCategory::Keying,
                    studio_only: false,
                    notes: "Built-in Premiere Pro Ultra Key.".into(),
                },
            ],
        },
        EffectRule {
            id: "filmcraft_warp_stabilizer".into(),
            source_nle: NleFormat::FilmCraft,
            match_patterns: vec!["fc.warp_stabilizer".into()],
            source_display_name: "Warp Stabilizer (FilmCraft)".into(),
            category: EffectCategory::Stabilization,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Stabilization analysis cannot transfer verbatim; re-analyze in target NLE.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.stabilize".into(),
                    display_name: "Inspector → Stabilization".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Stabilization,
                    studio_only: false,
                    notes: "Built-in DaVinci Resolve Stabilization.".into(),
                },
                TargetEffectOption {
                    id: "premiere.warp_stabilizer".into(),
                    display_name: "Video Effects → Distort → Warp Stabilizer".into(),
                    target_nle: NleFormat::PremierePro,
                    category: EffectCategory::Stabilization,
                    studio_only: false,
                    notes: "Built-in Premiere Pro Warp Stabilizer.".into(),
                },
            ],
        },
        EffectRule {
            id: "filmcraft_lens_distortion".into(),
            source_nle: NleFormat::FilmCraft,
            match_patterns: vec!["fc.lens_distortion".into()],
            source_display_name: "Lens Distortion (FilmCraft)".into(),
            category: EffectCategory::Distort,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Maps FilmCraft Lens Distortion to target NLE Lens Distortion.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.ofx.lens_distortion".into(),
                    display_name: "Resolve FX Warp → Lens Distortion".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Distort,
                    studio_only: true,
                    notes: "DaVinci Resolve Studio OFX Lens Distortion.".into(),
                },
                TargetEffectOption {
                    id: "premiere.lens_distortion".into(),
                    display_name: "Video Effects → Distort → Lens Distortion".into(),
                    target_nle: NleFormat::PremierePro,
                    category: EffectCategory::Distort,
                    studio_only: false,
                    notes: "Built-in Premiere Pro Lens Distortion.".into(),
                },
            ],
        },
        EffectRule {
            id: "filmcraft_audio_eq".into(),
            source_nle: NleFormat::FilmCraft,
            match_patterns: vec!["fc.parametric_eq".into()],
            source_display_name: "Parametric Equalizer (FilmCraft)".into(),
            category: EffectCategory::Audio,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Maps FilmCraft Parametric Equalizer to target NLE EQ.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.fairlight.eq".into(),
                    display_name: "Fairlight → Track / Clip EQ".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Audio,
                    studio_only: false,
                    notes: "Built-in Fairlight 6-band EQ.".into(),
                },
                TargetEffectOption {
                    id: "premiere.parametric_eq".into(),
                    display_name: "Audio Effects → Filter and EQ → Parametric Equalizer".into(),
                    target_nle: NleFormat::PremierePro,
                    category: EffectCategory::Audio,
                    studio_only: false,
                    notes: "Built-in Premiere Pro Parametric EQ.".into(),
                },
            ],
        },
        EffectRule {
            id: "filmcraft_audio_dynamics".into(),
            source_nle: NleFormat::FilmCraft,
            match_patterns: vec![
                "fc.dynamics".into(),
                "fc.multiband_compressor".into(),
                "fc.hard_limiter".into(),
                "fc.deesser".into(),
            ],
            source_display_name: "Audio Dynamics / Compressor (FilmCraft)".into(),
            category: EffectCategory::Audio,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Maps FilmCraft dynamics processor to target NLE Dynamics / Compressor.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.fairlight.dynamics".into(),
                    display_name: "Fairlight → Track Dynamics".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Audio,
                    studio_only: false,
                    notes: "Built-in Fairlight Dynamics.".into(),
                },
                TargetEffectOption {
                    id: "premiere.dynamics".into(),
                    display_name: "Audio Effects → Amplitude and Compression → Dynamics".into(),
                    target_nle: NleFormat::PremierePro,
                    category: EffectCategory::Audio,
                    studio_only: false,
                    notes: "Built-in Premiere Pro Dynamics.".into(),
                },
            ],
        },
        // ── OpenShot Source Effects ───────────────────────────────────
        EffectRule {
            id: "openshot_blur".into(),
            source_nle: NleFormat::OpenShot,
            match_patterns: vec!["openshot.blur".into()],
            source_display_name: "Blur (OpenShot)".into(),
            category: EffectCategory::Blur,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Maps OpenShot Blur to target NLE Gaussian Blur (preserving rectangular region margins as a mask when set).".into(),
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
            id: "openshot_pixelate".into(),
            source_nle: NleFormat::OpenShot,
            match_patterns: vec!["openshot.pixelate".into()],
            source_display_name: "Pixelate (OpenShot)".into(),
            category: EffectCategory::Stylize,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Maps OpenShot Pixelate to target NLE Mosaic / Pixellate.".into(),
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
            id: "openshot_sharpen".into(),
            source_nle: NleFormat::OpenShot,
            match_patterns: vec!["openshot.sharpen".into()],
            source_display_name: "Sharpen (OpenShot)".into(),
            category: EffectCategory::Blur,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Maps OpenShot Sharpen to target NLE Sharpen.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.ofx.sharpen".into(),
                    display_name: "Resolve FX Sharpen → Sharpen".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Blur,
                    studio_only: false,
                    notes: "Native DaVinci Resolve Sharpen.".into(),
                },
                TargetEffectOption {
                    id: "premiere.sharpen".into(),
                    display_name: "Video Effects → Blur & Sharpen → Sharpen".into(),
                    target_nle: NleFormat::PremierePro,
                    category: EffectCategory::Blur,
                    studio_only: false,
                    notes: "Native Premiere Pro Sharpen.".into(),
                },
            ],
        },
        EffectRule {
            id: "openshot_chroma_key".into(),
            source_nle: NleFormat::OpenShot,
            match_patterns: vec!["openshot.chromakey".into()],
            source_display_name: "Chroma Key (OpenShot)".into(),
            category: EffectCategory::Keying,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Maps OpenShot ChromaKey to target NLE keyer (re-sample key color in target NLE).".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.ofx.3d_keyer".into(),
                    display_name: "Resolve FX Key → 3D Keyer".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Keying,
                    studio_only: false,
                    notes: "Built-in Resolve 3D Keyer.".into(),
                },
                TargetEffectOption {
                    id: "premiere.ultra_key".into(),
                    display_name: "Video Effects → Keying → Ultra Key".into(),
                    target_nle: NleFormat::PremierePro,
                    category: EffectCategory::Keying,
                    studio_only: false,
                    notes: "Built-in Premiere Pro Ultra Key.".into(),
                },
            ],
        },
        EffectRule {
            id: "openshot_stabilizer".into(),
            source_nle: NleFormat::OpenShot,
            match_patterns: vec!["openshot.stabilizer".into()],
            source_display_name: "Stabilizer (OpenShot)".into(),
            category: EffectCategory::Stabilization,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Stabilization analysis cannot transfer verbatim; re-analyze in target NLE.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.stabilize".into(),
                    display_name: "Inspector → Stabilization".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Stabilization,
                    studio_only: false,
                    notes: "Built-in DaVinci Resolve Stabilization.".into(),
                },
                TargetEffectOption {
                    id: "premiere.warp_stabilizer".into(),
                    display_name: "Video Effects → Distort → Warp Stabilizer".into(),
                    target_nle: NleFormat::PremierePro,
                    category: EffectCategory::Stabilization,
                    studio_only: false,
                    notes: "Built-in Premiere Pro Warp Stabilizer.".into(),
                },
            ],
        },
        EffectRule {
            id: "openshot_parametric_eq".into(),
            source_nle: NleFormat::OpenShot,
            match_patterns: vec!["openshot.parametriceq".into()],
            source_display_name: "Parametric EQ (OpenShot)".into(),
            category: EffectCategory::Audio,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Maps OpenShot ParametricEQ to target NLE Parametric Equalizer.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.fairlight.eq".into(),
                    display_name: "Fairlight → Track / Clip EQ".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Audio,
                    studio_only: false,
                    notes: "Built-in Fairlight 6-band EQ.".into(),
                },
                TargetEffectOption {
                    id: "premiere.parametric_eq".into(),
                    display_name: "Audio Effects → Filter and EQ → Parametric Equalizer".into(),
                    target_nle: NleFormat::PremierePro,
                    category: EffectCategory::Audio,
                    studio_only: false,
                    notes: "Built-in Premiere Pro Parametric EQ.".into(),
                },
            ],
        },
        EffectRule {
            id: "openshot_compressor".into(),
            source_nle: NleFormat::OpenShot,
            match_patterns: vec!["openshot.compressor".into(), "openshot.expander".into()],
            source_display_name: "Compressor / Expander (OpenShot)".into(),
            category: EffectCategory::Audio,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: "Maps OpenShot Compressor / Expander to target NLE Dynamics.".into(),
            targets: vec![
                TargetEffectOption {
                    id: "resolve.fairlight.dynamics".into(),
                    display_name: "Fairlight → Track Dynamics".into(),
                    target_nle: NleFormat::DaVinciResolve,
                    category: EffectCategory::Audio,
                    studio_only: false,
                    notes: "Built-in Fairlight Dynamics.".into(),
                },
                TargetEffectOption {
                    id: "premiere.dynamics".into(),
                    display_name: "Audio Effects → Amplitude and Compression → Dynamics".into(),
                    target_nle: NleFormat::PremierePro,
                    category: EffectCategory::Audio,
                    studio_only: false,
                    notes: "Built-in Premiere Pro Dynamics.".into(),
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

fn rule_matches_media_kind(
    rule: &EffectRule,
    media_kind: nle_core::TrackKind,
    is_transition: bool,
) -> bool {
    if (rule.category == EffectCategory::Transition) != is_transition {
        return false;
    }
    match media_kind {
        nle_core::TrackKind::Audio => rule.category == EffectCategory::Audio,
        nle_core::TrackKind::Video => rule.category != EffectCategory::Audio,
    }
}

/// Find the best matching catalog rule preferring rules authored for `source_nle`, matching
/// `media_kind`, and matching `is_transition` (so transition rules never hijack clip effects).
/// During cross-NLE fallback, prefers rules that provide a target for `target_nle`.
#[allow(clippy::too_many_arguments)]
pub fn find_catalog_rule_for_conversion<'a>(
    catalog: &'a [EffectRule],
    source_nle: NleFormat,
    target_nle: NleFormat,
    media_kind: nle_core::TrackKind,
    is_transition: bool,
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
            && rule_matches_media_kind(rule, media_kind, is_transition)
            && matches_pattern(rule)
    };
    catalog
        .iter()
        .find(|rule| {
            rule.source_nle == source_nle
                && rule_matches_media_kind(rule, media_kind, is_transition)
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
        false,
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

/// Summary of a known built-in effect or transition for a specific NLE, used by searchable
/// mapping browsers in Settings so users can pick overrides without memorizing match names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownNleItem {
    pub display_name: String,
    pub match_pattern: String,
    pub kind_label: String,
    pub builtin_target: Option<String>,
}

fn effect_category_label(cat: EffectCategory) -> &'static str {
    match cat {
        EffectCategory::Transform => "Transform",
        EffectCategory::Color => "Color",
        EffectCategory::Blur => "Blur",
        EffectCategory::Keying => "Keying",
        EffectCategory::Stabilization => "Stabilization",
        EffectCategory::Distort => "Distort",
        EffectCategory::Stylize => "Stylize",
        EffectCategory::Transition => "Transition",
        EffectCategory::Audio => "Audio",
        EffectCategory::Title => "Title",
        EffectCategory::Plugin => "Plugin",
        EffectCategory::Other => "Effect",
    }
}

fn builtin_transition_target(
    display_name: &str,
    match_pattern: &str,
    is_audio: bool,
    target_nle: NleFormat,
) -> Option<String> {
    let lower = format!("{display_name} {match_pattern}").to_ascii_lowercase();
    if is_audio {
        return Some(
            match target_nle {
                NleFormat::DaVinciResolve => {
                    if lower.contains("exponential") || lower.contains("-3") {
                        "Cross Fade -3DB"
                    } else if lower.contains("constant gain")
                        || lower.contains("custom fade")
                        || lower.contains("0db")
                        || lower.contains("0 db")
                    {
                        "Cross Fade 0DB"
                    } else {
                        "Cross Fade +3DB"
                    }
                }
                NleFormat::PremierePro => {
                    if lower.contains("exponential") || lower.contains("-3") {
                        "Exponential Fade"
                    } else if lower.contains("constant gain")
                        || lower.contains("0db")
                        || lower.contains("0 db")
                    {
                        "Constant Gain"
                    } else {
                        "Constant Power"
                    }
                }
                NleFormat::FinalCutPro => "Audio Crossfade",
                _ => "Crossfade",
            }
            .to_string(),
        );
    }

    if lower.contains("whip") {
        return None;
    }
    if lower.contains("zoom blur") || lower.contains("cross zoom") {
        return match target_nle {
            NleFormat::DaVinciResolve => Some("Zoom Blur (Fusion)".into()),
            NleFormat::FinalCutPro => Some("Cross Zoom".into()),
            NleFormat::PremierePro => Some("Zoom Blur".into()),
            _ => None,
        };
    }
    if lower.contains("lens blur") || lower.contains("blur dissolve") || lower.contains("focus") {
        return match target_nle {
            NleFormat::DaVinciResolve => Some("Blur Dissolve".into()),
            NleFormat::FinalCutPro => Some("Focus / Cross Blur".into()),
            NleFormat::PremierePro => Some("Lens Blur".into()),
            _ => None,
        };
    }
    if lower.contains("morph cut")
        || lower.contains("morphcut")
        || lower.contains("smooth cut")
        || lower.contains("flow")
        || lower.contains("fluidmorph")
    {
        return match target_nle {
            NleFormat::DaVinciResolve => Some("Smooth Cut".into()),
            NleFormat::PremierePro => Some("Morph Cut".into()),
            NleFormat::FinalCutPro => Some("Flow".into()),
            _ => Some("Cross Dissolve".into()),
        };
    }
    if lower.contains("dip")
        || lower.contains("fade to color")
        || lower.contains("blur_to_color")
        || lower.contains("black fade")
        || lower.contains("white fade")
    {
        return match target_nle {
            NleFormat::DaVinciResolve => Some("Dip To Color Dissolve".into()),
            NleFormat::PremierePro => Some(if lower.contains("white") {
                "Dip to White".into()
            } else {
                "Dip to Black".into()
            }),
            NleFormat::FinalCutPro => Some("Fade To Color".into()),
            _ => Some("Dip to Color".into()),
        };
    }
    if lower.contains("non-additive") || lower.contains("non additive") {
        return match target_nle {
            NleFormat::DaVinciResolve => Some("Non-Additive Dissolve".into()),
            NleFormat::PremierePro => Some("Non-Additive Dissolve".into()),
            NleFormat::FinalCutPro => Some("Cross Dissolve".into()),
            _ => Some("Non-Additive Dissolve".into()),
        };
    }
    if lower.contains("additive") {
        return match target_nle {
            NleFormat::DaVinciResolve => Some("Additive Dissolve".into()),
            NleFormat::PremierePro => Some("Additive Dissolve".into()),
            NleFormat::FinalCutPro => Some("Cross Dissolve".into()),
            _ => Some("Additive Dissolve".into()),
        };
    }
    if lower.contains("wipe") || lower.contains("luma") {
        return match target_nle {
            NleFormat::DaVinciResolve => Some("Edge Wipe".into()),
            NleFormat::PremierePro => Some("Wipe".into()),
            NleFormat::FinalCutPro => Some("Wipe".into()),
            _ => Some("Wipe".into()),
        };
    }
    if lower.contains("push") {
        return Some("Push".into());
    }
    if lower.contains("slide") {
        return Some("Slide".into());
    }
    if lower.contains("dissolve") || lower.contains("mix") {
        return Some("Cross Dissolve".into());
    }
    None
}

/// Return a searchable list of known built-in transitions or effects for `source_nle`,
/// annotated with their built-in default mapping into `target_nle`.
pub fn known_items_for_nle(
    source_nle: NleFormat,
    target_nle: NleFormat,
    is_transition: bool,
) -> Vec<KnownNleItem> {
    if is_transition {
        let raw: &[(&str, &str, bool)] = match source_nle {
            NleFormat::PremierePro => &[
                ("Cross Dissolve", "AE.AE_Impact_Dissolve", false),
                ("Cross Dissolve (Classic)", "AE.ADBE Cross Dissolve", false),
                ("Dip to Black", "AE.AE_Impact_Dip_To_Black", false),
                ("Dip to Black (Classic)", "AE.ADBE Dip to Black", false),
                ("Dip to White", "AE.AE_Impact_Dip_To_White", false),
                ("Dip to White (Classic)", "AE.ADBE Dip to White", false),
                ("Dip to Color", "AE.AE_Impact_Blur_To_Color", false),
                ("Film Dissolve", "AE.ADBE Film Dissolve", false),
                ("Additive Dissolve", "AE.ADBE Additive Dissolve", false),
                ("Non-Additive Dissolve", "AE.ADBE Non-Additive Dissolve", false),
                ("Morph Cut", "AE.ADBE MorphCut", false),
                ("Push", "AE.AE_Impact_Push", false),
                ("Slide", "AE.ADBE Slide", false),
                ("Linear Wipe", "AE.AE_Impact_Linear_Wipe", false),
                ("Radial Wipe", "AE.Impact_Radial_Wipe", false),
                ("Wipe (Classic)", "AE.ADBE Wipe", false),
                ("Whip", "AE.Impact_Whip", false),
                ("Zoom Blur", "AE.AE_Impact_Zoom_Blur", false),
                ("Lens Blur", "AE.AE_Impact_Lens_Blur", false),
                ("Constant Power", "Constant Power", true),
                ("Constant Gain", "Constant Gain", true),
                ("Exponential Fade", "Exponential Fade", true),
                ("Custom Fade", "Custom Fade", true),
            ],
            NleFormat::DaVinciResolve => &[
                ("Cross Dissolve", "Cross Dissolve", false),
                ("Additive Dissolve", "Additive Dissolve", false),
                ("Non-Additive Dissolve", "Non-Additive Dissolve", false),
                ("Dip To Color Dissolve", "Dip To Color Dissolve", false),
                ("Smooth Cut", "Smooth Cut", false),
                ("Blur Dissolve", "Blur Dissolve", false),
                ("Push", "Push", false),
                ("Push (Motion Blur)", "Push (Motion Blur)", false),
                ("Push Right (Motion Blur)", "Push Right (Motion Blur)", false),
                ("Slide", "Slide", false),
                ("Slide Right", "Templates/Edit/Transitions/Slide Right", false),
                ("Slide Right (Motion Blur)", "Slide Right (Motion Blur)", false),
                ("Edge Wipe", "Edge Wipe", false),
                ("Zoom Blur (Fusion)", "Templates/Edit/Transitions/Zoom Blur", false),
                ("Cross Fade +3DB", "Cross Fade +3DB", true),
                ("Cross Fade 0DB", "Cross Fade 0DB", true),
                ("Cross Fade -3DB", "Cross Fade -3DB", true),
            ],
            NleFormat::FinalCutPro => &[
                ("Cross Dissolve", "Cross Dissolve", false),
                ("Fade To Color", "Fade To Color", false),
                ("Flow", "Flow", false),
                ("Push", "Push", false),
                ("Slide", "Slide", false),
                ("Wipe", "Wipe", false),
                ("Cross Zoom", "Cross Zoom", false),
                ("Focus / Cross Blur", "Focus", false),
                ("Audio Crossfade", "FFAudioTransition", true),
            ],
            NleFormat::AvidMediaComposer => &[
                ("Dissolve", "Dissolve", false),
                ("Dip to Color", "Dip to Color", false),
                ("Film Dissolve", "Film Dissolve", false),
                ("FluidMorph", "FluidMorph", false),
                ("Push", "Push", false),
                ("Wipe", "Wipe", false),
                ("Audio Crossfade", "Audio Crossfade", true),
            ],
            NleFormat::CapCut => &[
                ("Mix / Dissolve", "Mix", false),
                ("Black Fade", "Black Fade", false),
                ("White Fade", "White Fade", false),
                ("Push", "Push", false),
                ("Slide", "Slide", false),
                ("Wipe", "Wipe", false),
                ("Zoom Blur", "Zoom Blur", false),
                ("Whip Pan", "Whip Pan", false),
            ],
            NleFormat::Kdenlive => &[
                ("Dissolve / Wipe", "luma", false),
                ("Slide", "slide", false),
                ("Push", "push", false),
                ("Audio Crossfade", "mix", true),
            ],
            NleFormat::FilmCraft => &[
                ("Cross Dissolve", "cross_dissolve", false),
                ("Dip to Black", "dip_to_black", false),
                ("Dip to White", "dip_to_white", false),
                ("Dip to Color", "dip_to_color", false),
                ("Additive Dissolve", "additive_dissolve", false),
                ("Film Dissolve", "film_dissolve", false),
                ("Push", "push", false),
                ("Slide", "slide", false),
                ("Linear Wipe", "linear_wipe", false),
                ("Clock Wipe", "clock_wipe", false),
                ("Constant Power", "constant_power", true),
                ("Constant Gain", "constant_gain", true),
                ("Exponential Fade", "exponential_fade", true),
            ],
            NleFormat::Shotcut => &[
                ("Dissolve", "luma", false),
                ("Wipe", "luma", false),
                ("Audio Crossfade", "mix", true),
            ],
            NleFormat::OpenShot => &[
                ("Fade (Cross Dissolve)", "fade", false),
                ("Wipe", "wipe", false),
                ("Circle In / Out", "circle", false),
                ("Audio Fade", "fade_audio", true),
            ],
            _ => &[
                ("Cross Dissolve", "Cross Dissolve", false),
                ("Dip to Color", "Dip to Color", false),
                ("Push", "Push", false),
                ("Slide", "Slide", false),
                ("Wipe", "Wipe", false),
                ("Audio Crossfade", "Audio Crossfade", true),
            ],
        };

        return raw
            .iter()
            .map(|&(name, pat, is_audio)| KnownNleItem {
                display_name: name.to_string(),
                match_pattern: pat.to_string(),
                kind_label: if is_audio {
                    "Audio Transition".to_string()
                } else {
                    "Video Transition".to_string()
                },
                builtin_target: builtin_transition_target(name, pat, is_audio, target_nle),
            })
            .collect();
    }

    // Effects: collect from built-in effect catalog for `source_nle`
    let catalog = builtin_effect_catalog_ref();
    let mut items: Vec<KnownNleItem> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();

    for rule in catalog {
        if rule.category == EffectCategory::Transition || rule.source_nle != source_nle {
            continue;
        }
        let key = rule.source_display_name.to_ascii_lowercase();
        if !seen.insert(key) {
            continue;
        }
        let match_pattern = rule
            .match_patterns
            .iter()
            .map(|p| p.trim())
            .find(|p| !p.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| rule.source_display_name.trim().to_string());
        if match_pattern.is_empty() {
            continue;
        }
        let builtin_target = rule
            .targets
            .iter()
            .find(|t| t.target_nle == target_nle)
            .map(|t| t.display_name.clone());
        items.push(KnownNleItem {
            display_name: rule.source_display_name.clone(),
            match_pattern,
            kind_label: effect_category_label(rule.category).to_string(),
            builtin_target,
        });
    }

    // Also include any target-side entries authored for `source_nle` (helps Avid/CapCut/Kdenlive/FCP),
    // skipping guidance-only workflow hints that are not real selectable effects.
    for rule in catalog {
        if rule.category == EffectCategory::Transition {
            continue;
        }
        for t in &rule.targets {
            if t.target_nle != source_nle {
                continue;
            }
            let clean_name = t
                .display_name
                .rsplit('→')
                .next()
                .unwrap_or(&t.display_name)
                .trim();
            if is_guidance_only_target(t, clean_name) {
                continue;
            }
            let key = clean_name.to_ascii_lowercase();
            if clean_name.is_empty() || !seen.insert(key) {
                continue;
            }
            let builtin_target = if rule.source_nle == target_nle {
                Some(rule.source_display_name.clone())
            } else {
                rule.targets
                    .iter()
                    .find(|ot| ot.target_nle == target_nle)
                    .map(|ot| ot.display_name.clone())
            };
            items.push(KnownNleItem {
                display_name: clean_name.to_string(),
                match_pattern: clean_name.to_string(),
                kind_label: effect_category_label(t.category).to_string(),
                builtin_target,
            });
        }
    }

    items.sort_by(|a, b| {
        a.display_name
            .to_ascii_lowercase()
            .cmp(&b.display_name.to_ascii_lowercase())
    });
    items
}

fn is_guidance_only_target(target: &TargetEffectOption, clean_name: &str) -> bool {
    let id_lower = target.id.to_ascii_lowercase();
    let name_lower = clean_name.to_ascii_lowercase();
    id_lower.ends_with("_guidance")
        || id_lower.contains("guidance")
        || id_lower.ends_with("_cst")
        || id_lower.ends_with("_override")
        || name_lower.starts_with("duplicate clip")
        || clean_name.contains(" + ")
        || clean_name.contains(" & ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_items_for_nle_lists_transitions_and_effects_for_major_nles() {
        let pr_trs = known_items_for_nle(
            NleFormat::PremierePro,
            NleFormat::DaVinciResolve,
            true,
        );
        let whip = pr_trs
            .iter()
            .find(|i| i.display_name == "Whip")
            .expect("Premiere Whip transition");
        assert_eq!(whip.match_pattern, "AE.Impact_Whip");
        assert_eq!(whip.builtin_target, None);

        let dip = pr_trs
            .iter()
            .find(|i| i.display_name == "Dip to Color")
            .expect("Premiere Dip to Color");
        assert_eq!(dip.builtin_target.as_deref(), Some("Dip To Color Dissolve"));

        let pr_fx = known_items_for_nle(
            NleFormat::PremierePro,
            NleFormat::DaVinciResolve,
            false,
        );
        assert!(pr_fx.len() >= 10);
        assert!(pr_fx.iter().any(|i| i.display_name.contains("Gaussian Blur")));

        let dr_trs = known_items_for_nle(
            NleFormat::DaVinciResolve,
            NleFormat::PremierePro,
            true,
        );
        assert!(dr_trs.iter().any(|i| i.display_name == "Push Right (Motion Blur)"));
    }

    #[test]
    fn catalog_covers_corpus_resolve_premiere_and_fcp_effects() {
        let cat = builtin_effect_catalog_ref();
        let mut seen_ids = std::collections::HashSet::new();
        for rule in cat {
            assert!(seen_ids.insert(rule.id.as_str()), "duplicate rule id: {}", rule.id);
        }
        let has_rule = |src: NleFormat, target: NleFormat, sample: &str| -> bool {
            let lower = sample.to_ascii_lowercase();
            cat.iter().any(|r| {
                r.source_nle == src
                    && r.match_patterns.iter().any(|p| lower.contains(p))
                    && r.targets.iter().any(|t| t.target_nle == target)
            })
        };
        assert!(has_rule(NleFormat::PremierePro, NleFormat::DaVinciResolve, "AE.Impact_Vignette_FX"));
        assert!(has_rule(NleFormat::PremierePro, NleFormat::FinalCutPro, "AE.Impact_Vignette_FX"));
        assert!(has_rule(NleFormat::PremierePro, NleFormat::DaVinciResolve, "AE.ADBE_Noise_FX"));
        assert!(has_rule(NleFormat::FinalCutPro, NleFormat::DaVinciResolve, "fcp.Add Noise:.../Add Noise.moef"));
        assert!(has_rule(NleFormat::FinalCutPro, NleFormat::PremierePro, "fcp.Noise Reduction:HENoiseReduction"));
        assert!(has_rule(NleFormat::DaVinciResolve, NleFormat::PremierePro, "com.blackmagicdesign.resolvefx.filmgrain"));
        assert!(has_rule(NleFormat::DaVinciResolve, NleFormat::FinalCutPro, "com.blackmagicdesign.resolvefx.sharpen"));
        assert!(has_rule(NleFormat::DaVinciResolve, NleFormat::PremierePro, "com.blackmagicdesign.resolvefx.radialblur"));
        assert!(has_rule(NleFormat::DaVinciResolve, NleFormat::PremierePro, "com.blackmagicdesign.resolvefx.blankingfill"));
        assert!(has_rule(NleFormat::DaVinciResolve, NleFormat::PremierePro, "com.blackmagicdesign.resolvefx.colorspacetransformv2"));
        assert!(has_rule(NleFormat::DaVinciResolve, NleFormat::PremierePro, "resolve.fairlight.clip_eq"));
    }

    #[test]
    fn transition_rules_never_hijack_clip_video_effects() {
        let cat = builtin_effect_catalog_ref();

        // Clip video effects must NOT match transition catalog rules
        assert!(
            find_catalog_rule_for_conversion(
                cat,
                NleFormat::PremierePro,
                NleFormat::DaVinciResolve,
                nle_core::TrackKind::Video,
                false,
                "AE.ADBE Camera Lens Blur",
                "Camera Lens Blur",
            )
            .is_none()
        );
        assert!(
            find_catalog_rule_for_conversion(
                cat,
                NleFormat::DaVinciResolve,
                NleFormat::PremierePro,
                nle_core::TrackKind::Video,
                false,
                "com.blackmagicdesign.resolvefx.lensblur",
                "Lens Blur",
            )
            .is_none()
        );
        assert!(
            find_catalog_rule_for_conversion(
                cat,
                NleFormat::DaVinciResolve,
                NleFormat::PremierePro,
                nle_core::TrackKind::Video,
                false,
                "com.blackmagicdesign.resolvefx.zoomblur",
                "Zoom Blur",
            )
            .is_none()
        );

        // Real transition instances DO match transition rules when is_transition == true
        let zb = find_catalog_rule_for_conversion(
            cat,
            NleFormat::PremierePro,
            NleFormat::DaVinciResolve,
            nle_core::TrackKind::Video,
            true,
            "AE.AE_Impact_Zoom_Blur",
            "Zoom Blur",
        )
        .expect("Zoom Blur transition should match");
        assert_eq!(zb.id, "pr_zoom_blur_transition");
        assert_eq!(zb.category, EffectCategory::Transition);

        let lb = find_catalog_rule_for_conversion(
            cat,
            NleFormat::PremierePro,
            NleFormat::DaVinciResolve,
            nle_core::TrackKind::Video,
            true,
            "AE.AE_Impact_Lens_Blur",
            "Lens Blur",
        )
        .expect("Lens Blur transition should match");
        assert_eq!(lb.id, "pr_lens_blur_transition");
        assert_eq!(lb.category, EffectCategory::Transition);
    }

    #[test]
    fn known_items_for_nle_have_clean_patterns_and_skip_guidance_targets() {
        let nles = [
            NleFormat::PremierePro,
            NleFormat::DaVinciResolve,
            NleFormat::FinalCutPro,
            NleFormat::AvidMediaComposer,
            NleFormat::CapCut,
            NleFormat::Kdenlive,
            NleFormat::FilmCraft,
            NleFormat::OpenShot,
        ];
        for src in nles {
            for is_tr in [false, true] {
                let items = known_items_for_nle(src, NleFormat::DaVinciResolve, is_tr);
                assert!(!items.is_empty(), "expected known items for {src:?} (tr={is_tr})");
                for item in &items {
                    assert!(
                        !item.display_name.trim().is_empty(),
                        "empty display_name in {src:?}"
                    );
                    assert!(
                        !item.match_pattern.trim().is_empty(),
                        "empty match_pattern for '{}' in {src:?}",
                        item.display_name
                    );
                    assert!(
                        !item.display_name.to_ascii_lowercase().starts_with("duplicate clip"),
                        "guidance-only target leaked into known_items_for_nle: {}",
                        item.display_name
                    );
                    assert!(
                        !item.match_pattern.to_ascii_lowercase().contains("guidance"),
                        "guidance-only pattern leaked into known_items_for_nle: {}",
                        item.match_pattern
                    );
                }
            }
        }
    }
}

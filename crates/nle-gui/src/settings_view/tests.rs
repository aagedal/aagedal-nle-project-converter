use super::types::{resolve_target_effect_id, target_input_value_for_rule};
use nle_core::NleFormat;

#[test]
fn resolve_target_effect_id_maps_display_names_and_leaf_names_to_canonical_ids() {
    let (id, display) =
        resolve_target_effect_id(NleFormat::DaVinciResolve, false, "Gaussian Blur");
    assert_eq!(id, "resolve.ofx.gaussian_blur");
    assert_eq!(display, "Resolve FX Blur → Gaussian Blur");

    let (id_full, display_full) = resolve_target_effect_id(
        NleFormat::DaVinciResolve,
        false,
        "Resolve FX Blur → Gaussian Blur",
    );
    assert_eq!(id_full, "resolve.ofx.gaussian_blur");
    assert_eq!(display_full, "Resolve FX Blur → Gaussian Blur");

    let (id_by_id, display_by_id) = resolve_target_effect_id(
        NleFormat::DaVinciResolve,
        false,
        "resolve.ofx.gaussian_blur",
    );
    assert_eq!(id_by_id, "resolve.ofx.gaussian_blur");
    assert_eq!(display_by_id, "Resolve FX Blur → Gaussian Blur");

    // Transitions check catalog and known_items_for_nle
    let (tr_id, tr_display) =
        resolve_target_effect_id(NleFormat::DaVinciResolve, true, "Smooth Cut");
    assert_eq!(tr_id, "resolve.transition.smooth_cut");
    assert_eq!(tr_display, "Video Transitions → Smooth Cut");

    let (tr_slide_id, tr_slide_display) =
        resolve_target_effect_id(NleFormat::DaVinciResolve, true, "Slide Right");
    assert_eq!(tr_slide_id, "Templates/Edit/Transitions/Slide Right");
    assert_eq!(tr_slide_display, "Slide Right");

    // Truly custom names fall back verbatim
    let (custom_id, custom_display) =
        resolve_target_effect_id(NleFormat::DaVinciResolve, false, "My Custom Vendor FX");
    assert_eq!(custom_id, "My Custom Vendor FX");
    assert_eq!(custom_display, "My Custom Vendor FX");
}

#[test]
fn target_input_value_strips_appended_note_without_clobbering_builtin_parens() {
    assert_eq!(
        target_input_value_for_rule(
            "resolve.ofx.gaussian_blur",
            "Resolve FX Blur → Gaussian Blur (Strength 0.5)",
            "Strength 0.5"
        ),
        "Resolve FX Blur → Gaussian Blur"
    );
    assert_eq!(
        target_input_value_for_rule(
            "Push Right (Motion Blur)",
            "Push Right (Motion Blur)",
            "Native Resolve Push Right with 100% Motion Blur"
        ),
        "Push Right (Motion Blur)"
    );
}

use super::production::{
    check_production_target_version, detect_prodset_version_file, find_top_level_prodset,
};
use super::xml_helpers::{
    ResolveTargetError, detect_prproj_version_from_xml, read_maybe_gzip_bounded,
    resolve_target_version,
};
use super::{
    DEFAULT_WRITER_PROJECT_VERSION, FIRST_UTF8_PRODSET_VERSION, LUMETRI_COLOR_SELECTOR_CLASS_ID,
    MAX_PRPROJ_XML_BYTES, format_premiere_version, needs_field_reinsertion,
};
use nle_core::{ClipSourceKind, MaskGeometry, NleError, NleResult, Project};
use roxmltree::{Document, Node, ParsingOptions};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::Path;

// ── Downgrade Compatibility Preview ────────────────────────────────────

/// Severity/impact of a version-gated Premiere Pro feature when downgrading to an older release.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DowngradeImpact {
    /// Feature does not exist in the target release and will be dropped, ignored, or show as offline.
    Loss,
    /// Feature may degrade partially or lose auxiliary metadata while core timeline edits remain intact.
    Partial,
    /// Handled automatically by the downgrader (e.g. sparse parameter bound reconstruction or `.prodset` encoding).
    AutoHandled,
}

/// One detected feature or compatibility finding for a planned Premiere Pro downgrade.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DowngradeCompatibilityItem {
    pub code: String,
    pub feature: String,
    pub impact: DowngradeImpact,
    pub introduced_in_version: u32,
    pub introduced_in_release: String,
    pub count: usize,
    pub detail: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub examples: Vec<String>,
}

/// Complete compatibility preview before downgrading a `.prproj`, `.prodset`, Premiere Production,
/// or exporting canonical IR to an older Premiere Pro version.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PremiereDowngradePreview {
    /// `"prproj"`, `"prodset"`, `"production"`, or `"ir_export"`.
    pub kind: String,
    pub source_version: u32,
    pub source_release: String,
    pub target_version: u32,
    pub target_release: String,
    pub sparse_reconstruction_needed: bool,
    pub sparse_bounds_to_reconstruct: usize,
    pub lumetri_bound_overrides: usize,
    pub prodset_utf16_conversion_needed: bool,
    pub projects_to_downgrade: usize,
    pub projects_already_compatible: usize,
    pub loss_count: usize,
    pub partial_count: usize,
    pub auto_handled_count: usize,
    pub items: Vec<DowngradeCompatibilityItem>,
    pub warnings: Vec<String>,
}

const PREVIEW_XML_OPTIONS: ParsingOptions = ParsingOptions {
    allow_dtd: false,
    nodes_limit: 4_000_000,
};

#[derive(Default)]
struct XmlFeatureTallies {
    sparse_missing_bounds: usize,
    sparse_lumetri_overrides: usize,
    aemask2_object_masks: usize,
    aemask2_shape_masks: usize,
    film_impact_count: usize,
    film_impact_examples: BTreeSet<String>,
    motion_intrinsic_crop: usize,
    color_management_v2: usize,
    enhance_speech: usize,
    transcript_clips: usize,
    audio_remix: usize,
    caption_tracks: usize,
    caption_cues: usize,
    auto_reframe: usize,
    lumetri_count: usize,
    lumetri_curves_wheels: usize,
    essential_graphics: usize,
}

impl XmlFeatureTallies {
    fn merge_from(&mut self, other: Self) {
        self.sparse_missing_bounds += other.sparse_missing_bounds;
        self.sparse_lumetri_overrides += other.sparse_lumetri_overrides;
        self.aemask2_object_masks += other.aemask2_object_masks;
        self.aemask2_shape_masks += other.aemask2_shape_masks;
        self.film_impact_count += other.film_impact_count;
        for ex in other.film_impact_examples {
            if self.film_impact_examples.len() < 6 {
                self.film_impact_examples.insert(ex);
            }
        }
        self.motion_intrinsic_crop += other.motion_intrinsic_crop;
        self.color_management_v2 += other.color_management_v2;
        self.enhance_speech += other.enhance_speech;
        self.transcript_clips += other.transcript_clips;
        self.audio_remix += other.audio_remix;
        self.caption_tracks += other.caption_tracks;
        self.caption_cues += other.caption_cues;
        self.auto_reframe += other.auto_reframe;
        self.lumetri_count += other.lumetri_count;
        self.lumetri_curves_wheels += other.lumetri_curves_wheels;
        self.essential_graphics += other.essential_graphics;
    }
}

fn direct_child_text<'a>(node: Node<'a, 'a>, tag: &str) -> Option<&'a str> {
    node.children()
        .find(|n| n.is_element() && n.tag_name().name() == tag)
        .and_then(|n| n.text())
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn find_descendant_text<'a>(node: Node<'a, 'a>, tag: &str) -> Option<&'a str> {
    node.descendants()
        .find(|n| n.is_element() && n.tag_name().name() == tag)
        .and_then(|n| n.text())
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn start_keyframe_scalar(param: Node<'_, '_>) -> Option<f64> {
    let raw = direct_child_text(param, "StartKeyframe")?;
    let val = raw.split(',').nth(1)?.trim();
    val.parse::<f64>().ok()
}

fn param_has_non_empty_blob_or_keyframes(param: Node<'_, '_>) -> bool {
    if direct_child_text(param, "Keyframes").is_some() {
        return true;
    }
    if param
        .children()
        .find(|n| n.is_element() && n.tag_name().name() == "StartKeyframeValue")
        .is_some_and(|n| {
            n.text().is_some_and(|t| !t.trim().is_empty()) || n.attribute("BinaryHash").is_some()
        })
    {
        return true;
    }
    false
}

fn collect_component_param_refs<'a>(comp: Node<'a, 'a>) -> Vec<&'a str> {
    let mut refs = Vec::new();
    for desc in comp.descendants().filter(|n| n.is_element()) {
        if desc.tag_name().name() == "Param"
            && let Some(r) = desc.attribute("ObjectRef")
        {
            refs.push(r);
        }
    }
    refs
}

fn tally_prproj_xml_features(xml: &str, count_sparse_bounds: bool) -> NleResult<XmlFeatureTallies> {
    let cleaned = nle_core::strip_safe_xml_doctype(xml)?;
    let doc = Document::parse_with_options(&cleaned, PREVIEW_XML_OPTIONS)
        .map_err(|e| NleError::Xml(e.to_string()))?;
    let root = doc.root_element();

    let mut tallies = XmlFeatureTallies::default();

    // Index top-level params by ObjectID so component checks (AEMask2 Type=4, Lumetri curves/wheels) stay O(1).
    let mut params_by_id: HashMap<&str, Node<'_, '_>> = HashMap::new();
    for node in root.children().filter(|n| n.is_element()) {
        let tag = node.tag_name().name();
        if matches!(
            tag,
            "VideoComponentParam" | "ArbVideoComponentParam" | "PointComponentParam"
        ) && let Some(id) = node.attribute("ObjectID")
        {
            params_by_id.entry(id).or_insert(node);
        }
    }

    for node in root.descendants().filter(|n| n.is_element()) {
        let tag = node.tag_name().name();

        // 1. Sparse VideoComponentParam bounds + non-zero intrinsic Motion Crop
        if tag == "VideoComponentParam"
            && node
                .attribute("Version")
                .is_some_and(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()))
            && node.has_children()
        {
            if count_sparse_bounds {
                let mut has_lower = false;
                let mut has_upper = false;
                for c in node.children().filter(|c| c.is_element()) {
                    match c.tag_name().name() {
                        "LowerBound" => has_lower = true,
                        "UpperBound" => has_upper = true,
                        _ => {}
                    }
                }
                if !has_lower {
                    tallies.sparse_missing_bounds += 1;
                }
                if !has_upper {
                    tallies.sparse_missing_bounds += 1;
                    if node
                        .attribute("ClassID")
                        .is_some_and(|cid| cid.eq_ignore_ascii_case(LUMETRI_COLOR_SELECTOR_CLASS_ID))
                    {
                        tallies.sparse_lumetri_overrides += 1;
                    }
                }
            }

            if let Some(name) = direct_child_text(node, "Name")
                && matches!(name, "Crop Left" | "Crop Top" | "Crop Right" | "Crop Bottom")
            {
                let has_kf = direct_child_text(node, "Keyframes").is_some();
                let non_zero = start_keyframe_scalar(node).is_some_and(|v| v.abs() > 1e-4);
                if has_kf || non_zero {
                    tallies.motion_intrinsic_crop += 1;
                }
            }
        }

        // 2. VideoFilterComponent / VideoTransitionTrackItem / AudioFilterComponent match names
        if matches!(
            tag,
            "VideoFilterComponent" | "VideoTransitionTrackItem" | "AudioFilterComponent"
        ) && let Some(match_name) = find_descendant_text(node, "MatchName")
            .or_else(|| find_descendant_text(node, "FilterMatchName"))
        {
            let lower = match_name.to_ascii_lowercase();
            if lower == "ae.adbe aemask2" {
                // Distinguish AI Object Mask (ParameterID = 22, value = 4) vs shape/tracked masks
                let mut is_object_mask = false;
                for pref in collect_component_param_refs(node) {
                    if let Some(&pnode) = params_by_id.get(pref)
                        && direct_child_text(pnode, "ParameterID") == Some("22")
                        && start_keyframe_scalar(pnode)
                            .is_some_and(|v| v.is_finite() && v.round() as i64 == 4)
                    {
                        is_object_mask = true;
                        break;
                    }
                }
                if is_object_mask {
                    tallies.aemask2_object_masks += 1;
                } else {
                    tallies.aemask2_shape_masks += 1;
                }
            } else if lower.starts_with("ae.impact_") || lower.starts_with("ae.ae_impact_") {
                tallies.film_impact_count += 1;
                if tallies.film_impact_examples.len() < 6 {
                    let display = find_descendant_text(node, "DisplayName")
                        .unwrap_or(match_name)
                        .to_string();
                    tallies.film_impact_examples.insert(display);
                }
            } else if lower == "ae.adbe text" || lower == "ae.adbe vector motion" {
                tallies.essential_graphics += 1;
            } else if lower == "ae.adbe lumetri" {
                tallies.lumetri_count += 1;
                // Check for selective Hue/Sat/Luma curves (ParameterID 40..=44, 106, 108, 110, 112) or Color Wheels (47)
                let mut has_curves_or_wheels = false;
                for pref in collect_component_param_refs(node) {
                    if let Some(&pnode) = params_by_id.get(pref)
                        && let Some(pid) = direct_child_text(pnode, "ParameterID")
                            .and_then(|s| s.parse::<u32>().ok())
                        && matches!(pid, 40..=44 | 47 | 106 | 108 | 110 | 112)
                        && param_has_non_empty_blob_or_keyframes(pnode)
                    {
                        has_curves_or_wheels = true;
                        break;
                    }
                }
                if has_curves_or_wheels {
                    tallies.lumetri_curves_wheels += 1;
                }
            } else if lower.contains("autoreframe") {
                tallies.auto_reframe += 1;
            } else if lower.contains("audioremix") || lower == "ae.adbe remix" {
                tallies.audio_remix += 1;
            }
        }

        // 3. Dedicated XML elements for newer Premiere features
        match tag {
            "CaptionDataClipTrack" => tallies.caption_tracks += 1,
            "CaptionDataClipTrackItem" => tallies.caption_cues += 1,
            "TranscriptClip" => tallies.transcript_clips += 1,
            "AudioRemix" | "RemixClip" => tallies.audio_remix += 1,
            _ => {}
        }

        // 4. Essential Sound Enhance Speech / AI restoration (ESP.*)
        if (tag.starts_with("ESP.RestorationSection.") || tag.starts_with("ESP.EnhanceSpeech"))
            && let Some(t) = node.text().map(str::trim)
            && !t.is_empty()
            && !t.eq_ignore_ascii_case("false")
            && t != "0"
            && t != "0.0"
        {
            tallies.enhance_speech += 1;
        }

        // 5. Wide-gamut / Log Color Management v2 settings
        if (tag == "ColorManagementSettings" || tag.contains("ColorManagement"))
            && let Some(txt) = node.text()
            && (txt.contains("\"autoToneMapEnabled\":true")
                || txt.contains("\"enableLogColorManagement\":1")
                || txt.contains("\"enableLogColorManagement\":2"))
        {
            tallies.color_management_v2 += 1;
        }
    }

    Ok(tallies)
}

fn build_compatibility_items(
    tallies: &XmlFeatureTallies,
    source_version: u32,
    target_version: u32,
    prodset_utf16_needed: bool,
) -> Vec<DowngradeCompatibilityItem> {
    let mut items = Vec::new();
    let target_label = format_premiere_version(target_version);

    // ── Loss items (highest impact first) ──
    if target_version < 45 && tallies.aemask2_object_masks > 0 {
        items.push(DowngradeCompatibilityItem {
            code: "aemask2_object_mask".into(),
            feature: "AI Object Masks (AEMask2)".into(),
            impact: DowngradeImpact::Loss,
            introduced_in_version: 45,
            introduced_in_release: "Premiere Pro 2026".into(),
            count: tallies.aemask2_object_masks,
            detail: format!(
                "AI Object Masks were introduced in Premiere Pro 2026 and are not recognized by {target_label}; affected masks will be dropped on open."
            ),
            examples: Vec::new(),
        });
    }

    if target_version < 45 && tallies.aemask2_shape_masks > 0 {
        items.push(DowngradeCompatibilityItem {
            code: "aemask2_shape_mask".into(),
            feature: "Premiere 2026 Vector / Tracked Masks (AEMask2)".into(),
            impact: DowngradeImpact::Loss,
            introduced_in_version: 45,
            introduced_in_release: "Premiere Pro 2026".into(),
            count: tallies.aemask2_shape_masks,
            detail: format!(
                "Premiere Pro 2026 uses the new AE.ADBE AEMask2 mask engine; {target_label} cannot read AEMask2 shapes or tracking keyframes."
            ),
            examples: Vec::new(),
        });
    }

    if target_version < 45 && tallies.film_impact_count > 0 {
        items.push(DowngradeCompatibilityItem {
            code: "film_impact_fx".into(),
            feature: "Built-in Film Impact Effects & Transitions".into(),
            impact: DowngradeImpact::Loss,
            introduced_in_version: 45,
            introduced_in_release: "Premiere Pro 2026".into(),
            count: tallies.film_impact_count,
            detail: format!(
                "Built-in Film Impact effects/transitions appear as offline/missing plugins in {target_label} unless the third-party Film Impact plugin pack is installed."
            ),
            examples: tallies.film_impact_examples.iter().cloned().collect(),
        });
    }

    if target_version < 45 && tallies.motion_intrinsic_crop > 0 {
        items.push(DowngradeCompatibilityItem {
            code: "motion_intrinsic_crop".into(),
            feature: "Intrinsic Motion Crop".into(),
            impact: DowngradeImpact::Loss,
            introduced_in_version: 45,
            introduced_in_release: "Premiere Pro 2026".into(),
            count: tallies.motion_intrinsic_crop,
            detail: format!(
                "Non-zero Crop Left/Top/Right/Bottom values inside intrinsic AE.ADBE Motion were added in Premiere Pro 2026 and will be ignored in {target_label}."
            ),
            examples: Vec::new(),
        });
    }

    if target_version < 42 && tallies.enhance_speech > 0 {
        items.push(DowngradeCompatibilityItem {
            code: "enhance_speech".into(),
            feature: "Essential Sound Enhance Speech / AI Restoration".into(),
            impact: DowngradeImpact::Loss,
            introduced_in_version: 42,
            introduced_in_release: "Premiere Pro 2024".into(),
            count: tallies.enhance_speech,
            detail: format!(
                "AI Enhance Speech audio restoration properties are not supported in {target_label} and will be ignored."
            ),
            examples: Vec::new(),
        });
    }

    if target_version < 40 && tallies.audio_remix > 0 {
        items.push(DowngradeCompatibilityItem {
            code: "audio_remix".into(),
            feature: "Audio Remix Retiming".into(),
            impact: DowngradeImpact::Loss,
            introduced_in_version: 40,
            introduced_in_release: "Premiere Pro 2022".into(),
            count: tallies.audio_remix,
            detail: format!(
                "Intelligent Audio Remix retiming was introduced in Premiere Pro 2022 and will not function in {target_label}."
            ),
            examples: Vec::new(),
        });
    }

    if target_version < 39 && (tallies.caption_tracks > 0 || tallies.caption_cues > 0) {
        let cue_note = if tallies.caption_cues > 0 {
            format!(
                " ({} caption track(s), {} cue(s))",
                tallies.caption_tracks, tallies.caption_cues
            )
        } else {
            String::new()
        };
        items.push(DowngradeCompatibilityItem {
            code: "modern_captions_track".into(),
            feature: "Modern Captions Tracks (Text Panel)".into(),
            impact: DowngradeImpact::Loss,
            introduced_in_version: 39,
            introduced_in_release: "Premiere Pro 2021".into(),
            count: tallies.caption_tracks.max(1),
            detail: format!(
                "Modern CaptionDataClipTrack captions{cue_note} were introduced in Premiere Pro 2021 and will not load in {target_label}."
            ),
            examples: Vec::new(),
        });
    }

    if target_version < 37 && tallies.auto_reframe > 0 {
        items.push(DowngradeCompatibilityItem {
            code: "auto_reframe".into(),
            feature: "Auto Reframe Effect".into(),
            impact: DowngradeImpact::Loss,
            introduced_in_version: 37,
            introduced_in_release: "Premiere Pro 2020".into(),
            count: tallies.auto_reframe,
            detail: format!(
                "Auto Reframe was introduced in Premiere Pro 2020 and will appear offline in {target_label}."
            ),
            examples: Vec::new(),
        });
    }

    if target_version < 32 && tallies.essential_graphics > 0 {
        items.push(DowngradeCompatibilityItem {
            code: "essential_graphics".into(),
            feature: "Essential Graphics Titles & Vector Motion".into(),
            impact: DowngradeImpact::Loss,
            introduced_in_version: 32,
            introduced_in_release: "Premiere Pro 2017".into(),
            count: tallies.essential_graphics,
            detail: format!(
                "Essential Graphics (AE.ADBE Text / Vector Motion) was introduced in Premiere Pro CC 2017 and will not render in {target_label}."
            ),
            examples: Vec::new(),
        });
    }

    if target_version < 29 && tallies.lumetri_count > 0 {
        items.push(DowngradeCompatibilityItem {
            code: "lumetri_color".into(),
            feature: "Lumetri Color Grades".into(),
            impact: DowngradeImpact::Loss,
            introduced_in_version: 29,
            introduced_in_release: "Premiere Pro 2015".into(),
            count: tallies.lumetri_count,
            detail: format!(
                "Lumetri Color was introduced in Premiere Pro CC 2015 and will appear offline in {target_label}."
            ),
            examples: Vec::new(),
        });
    }

    // ── Partial / degraded items ──
    if target_version < 43 && tallies.color_management_v2 > 0 {
        items.push(DowngradeCompatibilityItem {
            code: "color_management_v2".into(),
            feature: "Log Color Management & Auto Tone Mapping".into(),
            impact: DowngradeImpact::Partial,
            introduced_in_version: 43,
            introduced_in_release: "Premiere Pro 2025".into(),
            count: tallies.color_management_v2,
            detail: format!(
                "Premiere Color Management v2 settings (auto log decode / HDR tone mapping) are ignored by {target_label}; standard Rec. 709 timelines still open normally, while log/HDR clips may need manual LUTs."
            ),
            examples: Vec::new(),
        });
    }

    if target_version < 41 && tallies.transcript_clips > 0 {
        items.push(DowngradeCompatibilityItem {
            code: "text_based_editing_transcripts".into(),
            feature: "Text-Based Editing Transcripts".into(),
            impact: DowngradeImpact::Partial,
            introduced_in_version: 41,
            introduced_in_release: "Premiere Pro 2023".into(),
            count: tallies.transcript_clips,
            detail: format!(
                "Text-Based Editing transcript metadata will be unavailable in {target_label}; all timeline cuts and clips remain intact."
            ),
            examples: Vec::new(),
        });
    }

    if (29..35).contains(&target_version) && tallies.lumetri_curves_wheels > 0 {
        items.push(DowngradeCompatibilityItem {
            code: "lumetri_curves_wheels".into(),
            feature: "Lumetri Selective Hue/Sat/Luma Curves & Color Wheels".into(),
            impact: DowngradeImpact::Partial,
            introduced_in_version: 35,
            introduced_in_release: "Premiere Pro 2019".into(),
            count: tallies.lumetri_curves_wheels,
            detail: format!(
                "Selective Hue/Sat/Luma curves added in Premiere Pro CC 2019 may reset or be ignored in {target_label} while basic Lumetri adjustments remain."
            ),
            examples: Vec::new(),
        });
    }

    // ── Auto-handled compatibility adaptations ──
    if needs_field_reinsertion(source_version, target_version) {
        let override_note = if tallies.sparse_lumetri_overrides > 0 {
            format!(
                " (including {} Lumetri Color selector u64::MAX override(s))",
                tallies.sparse_lumetri_overrides
            )
        } else {
            String::new()
        };
        let detail = if tallies.sparse_missing_bounds > 0 {
            format!(
                "Automatically re-inserts {} missing LowerBound/UpperBound tag(s){override_note} into VideoComponentParam blocks so {target_label} opens the project cleanly without reporting damage.",
                tallies.sparse_missing_bounds
            )
        } else {
            format!(
                "Sparse-to-dense reconstruction check will run for {target_label} (all VideoComponentParam bounds are already present)."
            )
        };
        items.push(DowngradeCompatibilityItem {
            code: "sparse_bounds_reconstructed".into(),
            feature: "Premiere 2026 Sparse Parameter Bounds".into(),
            impact: DowngradeImpact::AutoHandled,
            introduced_in_version: 45,
            introduced_in_release: "Premiere Pro 2026".into(),
            count: tallies.sparse_missing_bounds,
            detail,
            examples: Vec::new(),
        });
    }

    if prodset_utf16_needed {
        items.push(DowngradeCompatibilityItem {
            code: "prodset_utf16_reencode".into(),
            feature: "Production Settings (.prodset) UTF-16LE Encoding".into(),
            impact: DowngradeImpact::AutoHandled,
            introduced_in_version: 45,
            introduced_in_release: "Premiere Pro 2026".into(),
            count: 1,
            detail: format!(
                "Automatically converts .prodset JSON from UTF-8 to BOM-less UTF-16LE so {target_label} preserves scratch disk, ingest, and project settings."
            ),
            examples: Vec::new(),
        });
    }

    items
}

fn summarize_preview_counts(items: &[DowngradeCompatibilityItem]) -> (usize, usize, usize) {
    let mut loss = 0usize;
    let mut partial = 0usize;
    let mut auto_handled = 0usize;
    for item in items {
        match item.impact {
            DowngradeImpact::Loss => loss += 1,
            DowngradeImpact::Partial => partial += 1,
            DowngradeImpact::AutoHandled => auto_handled += 1,
        }
    }
    (loss, partial, auto_handled)
}

/// Preview what features may be lost, degraded, or automatically reconstructed when downgrading
/// decompressed `.prproj` XML to `target_version` (or the immediately previous release when `None`).
pub fn preview_prproj_downgrade_xml(
    xml: &str,
    target_version: Option<u32>,
) -> NleResult<PremiereDowngradePreview> {
    let source_version = detect_prproj_version_from_xml(xml)?;
    let mut warnings = Vec::new();
    let target = match resolve_target_version(source_version, target_version, &mut warnings) {
        Ok(v) => v,
        Err(ResolveTargetError::NotOlder { target, source }) => {
            return Err(NleError::InvalidFormat(format!(
                "Target version {} is not older than the source project's version {}; choose an older Premiere Pro release.",
                format_premiere_version(target),
                format_premiere_version(source),
            )));
        }
        Err(ResolveTargetError::Other(e)) => return Err(e),
    };

    let reinsert = needs_field_reinsertion(source_version, target);
    let tallies = tally_prproj_xml_features(xml, reinsert)?;
    let items = build_compatibility_items(&tallies, source_version, target, false);
    let (loss_count, partial_count, auto_handled_count) = summarize_preview_counts(&items);

    Ok(PremiereDowngradePreview {
        kind: "prproj".into(),
        source_version,
        source_release: format_premiere_version(source_version),
        target_version: target,
        target_release: format_premiere_version(target),
        sparse_reconstruction_needed: reinsert,
        sparse_bounds_to_reconstruct: tallies.sparse_missing_bounds,
        lumetri_bound_overrides: tallies.sparse_lumetri_overrides,
        prodset_utf16_conversion_needed: false,
        projects_to_downgrade: 1,
        projects_already_compatible: 0,
        loss_count,
        partial_count,
        auto_handled_count,
        items,
        warnings,
    })
}

/// Preview downgrading a `.prproj` file on disk without modifying anything.
pub fn preview_prproj_downgrade_file(
    path: &Path,
    target_version: Option<u32>,
) -> NleResult<PremiereDowngradePreview> {
    let xml_bytes = read_maybe_gzip_bounded(path, MAX_PRPROJ_XML_BYTES, ".prproj file")?;
    let xml = String::from_utf8(xml_bytes)
        .map_err(|e| NleError::InvalidFormat(format!(".prproj is not valid UTF-8 XML: {e}")))?;
    preview_prproj_downgrade_xml(&xml, target_version)
}

/// Preview downgrading a standalone `.prodset` file without modifying anything.
pub fn preview_prodset_downgrade_file(
    path: &Path,
    target_version: Option<u32>,
) -> NleResult<PremiereDowngradePreview> {
    let info = detect_prodset_version_file(path)?;
    let mut warnings = Vec::new();
    let target = match resolve_target_version(info.project_version, target_version, &mut warnings) {
        Ok(v) => v,
        Err(ResolveTargetError::NotOlder { target, source }) => {
            return Err(NleError::InvalidFormat(format!(
                "Target version {} is not older than the Production's version {}; choose an older Premiere Pro release.",
                format_premiere_version(target),
                format_premiere_version(source),
            )));
        }
        Err(ResolveTargetError::Other(e)) => return Err(e),
    };
    check_production_target_version(target)?;

    let utf16_needed = info.project_version >= FIRST_UTF8_PRODSET_VERSION
        && target < FIRST_UTF8_PRODSET_VERSION;
    let tallies = XmlFeatureTallies::default();
    let items = build_compatibility_items(&tallies, info.project_version, target, utf16_needed);
    let (loss_count, partial_count, auto_handled_count) = summarize_preview_counts(&items);

    Ok(PremiereDowngradePreview {
        kind: "prodset".into(),
        source_version: info.project_version,
        source_release: format_premiere_version(info.project_version),
        target_version: target,
        target_release: format_premiere_version(target),
        sparse_reconstruction_needed: false,
        sparse_bounds_to_reconstruct: 0,
        lumetri_bound_overrides: 0,
        prodset_utf16_conversion_needed: utf16_needed,
        projects_to_downgrade: 0,
        projects_already_compatible: 0,
        loss_count,
        partial_count,
        auto_handled_count,
        items,
        warnings,
    })
}

fn walk_preview_production_dir(
    dir: &Path,
    target_version: u32,
    tallies: &mut XmlFeatureTallies,
    to_downgrade: &mut usize,
    already_compat: &mut usize,
    any_sparse: &mut bool,
    warnings: &mut Vec<String>,
) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = rd.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        let path = entry.path();
        if ft.is_dir() {
            walk_preview_production_dir(
                &path,
                target_version,
                tallies,
                to_downgrade,
                already_compat,
                any_sparse,
                warnings,
            );
            continue;
        }
        if !ft.is_file()
            || !path
                .extension()
                .and_then(|s| s.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("prproj"))
        {
            continue;
        }
        let bytes = match read_maybe_gzip_bounded(&path, MAX_PRPROJ_XML_BYTES, ".prproj file") {
            Ok(b) => b,
            Err(err) => {
                warnings.push(format!("Could not inspect '{}': {err}", path.display()));
                continue;
            }
        };
        let xml = match String::from_utf8(bytes) {
            Ok(s) => s,
            Err(err) => {
                warnings.push(format!(
                    "Could not decode '{}' as UTF-8: {err}",
                    path.display()
                ));
                continue;
            }
        };
        let src_ver = match detect_prproj_version_from_xml(&xml) {
            Ok(v) => v,
            Err(err) => {
                warnings.push(format!("Could not read version of '{}': {err}", path.display()));
                continue;
            }
        };
        if src_ver <= target_version {
            *already_compat += 1;
            continue;
        }
        *to_downgrade += 1;
        let reinsert = needs_field_reinsertion(src_ver, target_version);
        if reinsert {
            *any_sparse = true;
        }
        match tally_prproj_xml_features(&xml, reinsert) {
            Ok(t) => tallies.merge_from(t),
            Err(err) => warnings.push(format!("Could not scan '{}': {err}", path.display())),
        }
    }
}

/// Preview downgrading an entire Premiere Pro Production folder without modifying anything.
pub fn preview_production_downgrade_dir(
    src_dir: &Path,
    target_version: Option<u32>,
) -> NleResult<PremiereDowngradePreview> {
    let prodset_path = find_top_level_prodset(src_dir)?;
    let info = detect_prodset_version_file(&prodset_path)?;
    let mut warnings = Vec::new();
    let target = match resolve_target_version(info.project_version, target_version, &mut warnings) {
        Ok(v) => v,
        Err(ResolveTargetError::NotOlder { target, source }) => {
            return Err(NleError::InvalidFormat(format!(
                "Target version {} is not older than the Production's version {}; choose an older Premiere Pro release.",
                format_premiere_version(target),
                format_premiere_version(source),
            )));
        }
        Err(ResolveTargetError::Other(e)) => return Err(e),
    };
    check_production_target_version(target)?;

    let mut tallies = XmlFeatureTallies::default();
    let mut projects_to_downgrade = 0usize;
    let mut projects_already_compatible = 0usize;
    let mut any_sparse = false;

    walk_preview_production_dir(
        src_dir,
        target,
        &mut tallies,
        &mut projects_to_downgrade,
        &mut projects_already_compatible,
        &mut any_sparse,
        &mut warnings,
    );

    let utf16_needed = info.project_version >= FIRST_UTF8_PRODSET_VERSION
        && target < FIRST_UTF8_PRODSET_VERSION;
    let effective_src_for_sparse = if any_sparse {
        info.project_version.max(DEFAULT_WRITER_PROJECT_VERSION)
    } else {
        target
    };
    let items = build_compatibility_items(
        &tallies,
        effective_src_for_sparse,
        target,
        utf16_needed,
    );
    let (loss_count, partial_count, auto_handled_count) = summarize_preview_counts(&items);

    Ok(PremiereDowngradePreview {
        kind: "production".into(),
        source_version: info.project_version,
        source_release: format_premiere_version(info.project_version),
        target_version: target,
        target_release: format_premiere_version(target),
        sparse_reconstruction_needed: any_sparse,
        sparse_bounds_to_reconstruct: tallies.sparse_missing_bounds,
        lumetri_bound_overrides: tallies.sparse_lumetri_overrides,
        prodset_utf16_conversion_needed: utf16_needed,
        projects_to_downgrade,
        projects_already_compatible,
        loss_count,
        partial_count,
        auto_handled_count,
        items,
        warnings,
    })
}

/// Preview Premiere Pro version compatibility when exporting a canonical [`Project`] IR
/// (e.g. DaVinci Resolve / Final Cut Pro / Kdenlive / Avid → Premiere Pro `.prproj`) to an older
/// Premiere Pro `target_version` (`< 45`).
pub fn preview_project_premiere_compatibility(
    project: &Project,
    target_version: u32,
) -> PremiereDowngradePreview {
    let source_version = DEFAULT_WRITER_PROJECT_VERSION;
    let mut tallies = XmlFeatureTallies::default();

    for seq in &project.sequences {
        tallies.caption_tracks += seq.subtitle_tracks.len();
        tallies.caption_cues += seq.subtitle_tracks.iter().map(|t| t.cues.len()).sum::<usize>();

        for track in &seq.video_tracks {
            for clip in &track.clips {
                if clip.source_kind == ClipSourceKind::Title {
                    tallies.essential_graphics += 1;
                }
                if clip.motion.crop_left.abs() > 1e-4
                    || clip.motion.crop_right.abs() > 1e-4
                    || clip.motion.crop_top.abs() > 1e-4
                    || clip.motion.crop_bottom.abs() > 1e-4
                {
                    tallies.motion_intrinsic_crop += 1;
                }
                for lum in &clip.lumetri_effects {
                    tallies.lumetri_count += 1;
                    if lum.curves.is_some()
                        || lum.hue_sat_curves.is_some()
                        || lum.shadows_wheel.is_some()
                        || lum.midtones_wheel.is_some()
                        || lum.highlights_wheel.is_some()
                    {
                        tallies.lumetri_curves_wheels += 1;
                    }
                    for m in &lum.masks {
                        if matches!(m.geometry, MaskGeometry::AiMask { .. }) {
                            tallies.aemask2_object_masks += 1;
                        } else {
                            tallies.aemask2_shape_masks += 1;
                        }
                    }
                }
                for fx in &clip.effects {
                    let id_lower = fx.match_name.to_ascii_lowercase();
                    if id_lower.contains("gaussian")
                        || id_lower.contains("impact_blur")
                        || id_lower.contains("mosaic")
                        || id_lower.contains("pixellate")
                        || id_lower.starts_with("ae.impact_")
                        || id_lower.starts_with("ae.ae_impact_")
                    {
                        tallies.film_impact_count += 1;
                        if tallies.film_impact_examples.len() < 6 {
                            tallies.film_impact_examples.insert(fx.display_name.clone());
                        }
                    }
                    for m in &fx.masks {
                        if matches!(m.geometry, MaskGeometry::AiMask { .. }) {
                            tallies.aemask2_object_masks += 1;
                        } else {
                            tallies.aemask2_shape_masks += 1;
                        }
                    }
                }
            }
        }
    }

    let items = build_compatibility_items(&tallies, source_version, target_version, false);
    let (loss_count, partial_count, auto_handled_count) = summarize_preview_counts(&items);

    PremiereDowngradePreview {
        kind: "ir_export".into(),
        source_version,
        source_release: format_premiere_version(source_version),
        target_version,
        target_release: format_premiere_version(target_version),
        sparse_reconstruction_needed: needs_field_reinsertion(source_version, target_version),
        sparse_bounds_to_reconstruct: 0,
        lumetri_bound_overrides: 0,
        prodset_utf16_conversion_needed: false,
        projects_to_downgrade: 1,
        projects_already_compatible: 0,
        loss_count,
        partial_count,
        auto_handled_count,
        items,
        warnings: Vec::new(),
    }
}

use crate::catalog::{
    MappingFidelity, TargetEffectOption, builtin_effect_catalog_ref,
    find_catalog_rule_for_conversion, known_items_for_nle,
};
use crate::plugins::{InstalledPlugin, InstalledPluginRegistry};
use nle_core::{
    ConversionMessage, EffectCategory, Marker, MarkerScope, NleFormat, Project, Severity, TrackKind,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

/// User decision for one detected source effect type.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MappingAction {
    /// Convert directly using the built-in native encoder (e.g. Motion, Lumetri DRX).
    NativeConvert,
    /// Map to a target-NLE equivalent (and optionally place a color-coded review marker on the timeline).
    MapToEquivalent {
        target_effect_id: String,
        target_display_name: String,
        add_review_marker: bool,
    },
    /// Drop the effect, but place a timeline marker with the original parameters so the editor can rebuild it.
    PlaceMarkerOnly,
    /// Skip this effect completely.
    Skip,
}

/// Summary of one distinct effect detected across the selected sequences.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DetectedEffectGroup {
    pub key: String,
    pub match_name: String,
    pub display_name: String,
    pub category: EffectCategory,
    pub media_kind: TrackKind,
    pub clip_count: usize,
    pub sample_clips: Vec<String>,
    pub has_keyframes: bool,
    pub fidelity: MappingFidelity,
    pub notes: String,
    pub available_targets: Vec<TargetEffectOption>,
    pub default_action: MappingAction,
}

/// Full effect analysis plan presented to the user before conversion.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EffectMappingPlan {
    pub source_format: NleFormat,
    pub target_format: NleFormat,
    #[serde(default)]
    pub selected_sequence_ids: Vec<String>,
    pub effects: Vec<DetectedEffectGroup>,
    pub native_auto_count: usize,
    pub needs_user_review_count: usize,
    pub unmapped_count: usize,
}

/// User choices keyed by `DetectedEffectGroup.key` (normalized match name).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UserEffectDecisions {
    pub actions: BTreeMap<String, MappingAction>,
}

impl UserEffectDecisions {
    /// Parse either a full GUI-saved `EffectMappingPreset` JSON or a bare `UserEffectDecisions` JSON.
    pub fn from_json_str(raw: &str) -> Result<Self, serde_json::Error> {
        if let Ok(preset) = serde_json::from_str::<EffectMappingPreset>(raw) {
            return Ok(preset.decisions);
        }
        serde_json::from_str::<Self>(raw)
    }
}

/// Serializable studio preset for saving/loading user effect-mapping preferences.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EffectMappingPreset {
    pub name: String,
    pub source_format: NleFormat,
    pub target_format: NleFormat,
    pub decisions: UserEffectDecisions,
}

/// Persistent user-defined default mapping rule for an effect or transition
/// (e.g. Premiere Pro "Whip" → DaVinci Resolve "Push" with a note to enable Motion Blur).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomMappingRule {
    pub id: String,
    pub source_nle: NleFormat,
    pub target_nle: NleFormat,
    #[serde(default)]
    pub is_transition: bool,
    /// Effect/transition display name or match name pattern (case-insensitive).
    pub source_pattern: String,
    pub action: MappingAction,
    #[serde(default)]
    pub note: String,
}

fn tokenize_alnum(s: &str) -> Vec<&str> {
    s.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect()
}

fn is_namespace_prefix(tok: &str) -> bool {
    matches!(
        tok,
        "ae" | "adbe"
            | "impact"
            | "film"
            | "premiere"
            | "resolve"
            | "resolvefx"
            | "ofx"
            | "com"
            | "blackmagicdesign"
            | "apple"
            | "adobe"
            | "avid"
            | "capcut"
            | "kdenlive"
            | "filmcraft"
            | "openshot"
            | "fc"
            | "avfilter"
            | "frei0r"
            | "mlt"
            | "fcp"
            | "eff"
            | "eff2"
            | "paint"
            | "templates"
            | "edit"
            | "transitions"
            | "video"
            | "audio"
            | "effects"
            | "filter"
            | "vst3"
            | "au"
            | "plugin"
    )
}

fn is_boilerplate_suffix(tok: &str) -> bool {
    matches!(
        tok,
        "fx" | "moef" | "motr" | "2" | "v2" | "3" | "v3" | "effect" | "transition"
    )
}

fn strip_namespace_tokens<'a, 'b>(mut tokens: &'a [&'b str]) -> &'a [&'b str] {
    while tokens.len() > 1 && is_namespace_prefix(tokens[0]) {
        tokens = &tokens[1..];
    }
    while tokens.len() > 1 && is_boilerplate_suffix(tokens[tokens.len() - 1]) {
        tokens = &tokens[..tokens.len() - 1];
    }
    tokens
}

fn candidate_matches_pattern_tokens(candidate: &str, pat_tokens: &[&str]) -> bool {
    if candidate.is_empty() || pat_tokens.is_empty() {
        return false;
    }
    let cand_tokens = tokenize_alnum(candidate);
    if cand_tokens.is_empty() {
        return false;
    }
    if pat_tokens.len() >= 2 {
        return cand_tokens
            .windows(pat_tokens.len())
            .any(|w| w == pat_tokens);
    }
    // Single-token pattern: require at least 3 chars and exact match on the candidate's
    // namespace-stripped core token (or colon-prefix / path basename core token) so short
    // patterns like "noise" do NOT match "Noise Reduction", "VR De-Noise", or "DeNoise".
    let single = pat_tokens[0];
    if single.len() < 3 {
        return false;
    }
    if strip_namespace_tokens(&cand_tokens) == [single] {
        return true;
    }
    if let Some((prefix, _)) = candidate.split_once(':') {
        let p_tokens = tokenize_alnum(prefix);
        if !p_tokens.is_empty() && strip_namespace_tokens(&p_tokens) == [single] {
            return true;
        }
    }
    if let Some((_, tail)) = candidate.rsplit_once('/') {
        let t_tokens = tokenize_alnum(tail);
        if !t_tokens.is_empty() && strip_namespace_tokens(&t_tokens) == [single] {
            return true;
        }
    }
    false
}

impl CustomMappingRule {
    /// Returns true if this rule applies to a detected group with the given keys/names.
    pub fn matches_group(&self, key: &str, match_name: &str, display_name: &str) -> bool {
        let pat = self.source_pattern.trim().to_ascii_lowercase();
        if pat.is_empty() {
            return false;
        }
        let k = key.trim().to_ascii_lowercase();
        let m = match_name.trim().to_ascii_lowercase();
        let d = display_name.trim().to_ascii_lowercase();
        if k == pat || m == pat || d == pat {
            return true;
        }
        let pat_tokens = tokenize_alnum(&pat);
        if pat_tokens.is_empty() {
            return false;
        }
        candidate_matches_pattern_tokens(&k, &pat_tokens)
            || candidate_matches_pattern_tokens(&m, &pat_tokens)
            || candidate_matches_pattern_tokens(&d, &pat_tokens)
    }
}

fn fidelity_for_action(action: &MappingAction, has_targets: bool) -> MappingFidelity {
    match action {
        MappingAction::NativeConvert => MappingFidelity::NativeAutomatic,
        MappingAction::MapToEquivalent { .. } | MappingAction::Skip => {
            MappingFidelity::AskUserSuggested
        }
        MappingAction::PlaceMarkerOnly => {
            if has_targets {
                MappingFidelity::AskUserSuggested
            } else {
                MappingFidelity::Unmapped
            }
        }
    }
}

fn is_standard_audio_transition_name(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    lower.contains("constant power")
        || lower.contains("constant gain")
        || lower.contains("exponential fade")
        || lower.contains("custom fade")
        || lower.contains("cross fade")
        || lower.contains("crossfade")
        || lower.contains("audio fade")
        || lower.contains("ffaudiotransition")
        || lower.contains("kgaudiotranscrossfade")
        || lower == "mix"
}

/// Overlay user-defined persistent default mapping rules onto an analyzed `EffectMappingPlan`.
///
/// Matching rules update fidelity consistently across all `MappingAction` variants, insert custom
/// target equivalents into `available_targets` so they appear in UI selectors, surface custom
/// overrides targeting standard native transitions, update `default_action`, and recompute plan
/// fidelity counters. Returns the set of matched `DetectedEffectGroup.key` strings.
pub fn apply_custom_mapping_rules(
    plan: &mut EffectMappingPlan,
    rules: &[CustomMappingRule],
) -> std::collections::HashSet<String> {
    let mut matched_keys = std::collections::HashSet::new();
    if rules.is_empty() {
        return matched_keys;
    }

    for group in &mut plan.effects {
        let group_is_tr = group.category == EffectCategory::Transition;
        // Last matching rule wins so newer overrides take precedence.
        let Some(rule) = rules.iter().rev().find(|r| {
            r.source_nle == plan.source_format
                && r.target_nle == plan.target_format
                && r.is_transition == group_is_tr
                && r.matches_group(&group.key, &group.match_name, &group.display_name)
        }) else {
            continue;
        };

        matched_keys.insert(group.key.clone());

        if let MappingAction::MapToEquivalent {
            target_effect_id,
            target_display_name,
            ..
        } = &rule.action
            && !group
                .available_targets
                .iter()
                .any(|t| t.id == *target_effect_id && t.display_name == *target_display_name)
        {
            group.available_targets.insert(
                0,
                TargetEffectOption {
                    id: target_effect_id.clone(),
                    display_name: target_display_name.clone(),
                    target_nle: plan.target_format,
                    category: group.category,
                    studio_only: false,
                    notes: if rule.note.trim().is_empty() {
                        "Custom default mapping from Settings.".to_string()
                    } else {
                        rule.note.trim().to_string()
                    },
                },
            );
        }

        group.fidelity = fidelity_for_action(&rule.action, !group.available_targets.is_empty());
        group.default_action = rule.action.clone();
        if !rule.note.trim().is_empty() {
            let note = format!("Default mapping note: {}", rule.note.trim());
            if group.notes.trim().is_empty() {
                group.notes = note;
            } else if !group.notes.contains(rule.note.trim()) {
                group.notes = format!("{note} · {}", group.notes);
            }
        }
    }

    // Surface persistent custom transition rules that target standard native transitions
    // (which `analyze_project_effects` omits from `plan.effects` by default to keep UI uncluttered)
    // so Settings overrides for e.g. "Cross Dissolve" or "Push" actually apply.
    let mut synthesized_rev: Vec<DetectedEffectGroup> = Vec::new();
    let known_source_transitions =
        known_items_for_nle(plan.source_format, plan.target_format, true);
    for rule in rules.iter().rev() {
        if rule.source_nle != plan.source_format
            || rule.target_nle != plan.target_format
            || !rule.is_transition
        {
            continue;
        }
        let pattern = rule.source_pattern.trim();
        if pattern.is_empty() || !is_standard_native_transition(pattern, pattern) {
            continue;
        }
        let already_present = plan
            .effects
            .iter()
            .chain(synthesized_rev.iter())
            .any(|g| {
                g.category == EffectCategory::Transition
                    && rule.matches_group(&g.key, &g.match_name, &g.display_name)
            });
        if already_present {
            continue;
        }
        let raw_key = pattern.to_ascii_lowercase();
        let key = if plan
            .effects
            .iter()
            .any(|g| g.category != EffectCategory::Transition && g.key == raw_key)
        {
            format!("transition:{raw_key}")
        } else {
            raw_key
        };
        let known_match = known_source_transitions.iter().find(|item| {
            item.match_pattern.eq_ignore_ascii_case(pattern)
                || item.display_name.eq_ignore_ascii_case(pattern)
        });
        let display_name = known_match
            .map(|item| item.display_name.clone())
            .unwrap_or_else(|| pattern.to_string());
        let is_audio = known_match
            .is_some_and(|item| item.kind_label.to_ascii_lowercase().contains("audio"))
            || is_standard_audio_transition_name(pattern);
        let mut available_targets = Vec::new();
        if let MappingAction::MapToEquivalent {
            target_effect_id,
            target_display_name,
            ..
        } = &rule.action
        {
            available_targets.push(TargetEffectOption {
                id: target_effect_id.clone(),
                display_name: target_display_name.clone(),
                target_nle: plan.target_format,
                category: EffectCategory::Transition,
                studio_only: false,
                notes: if rule.note.trim().is_empty() {
                    "Custom default mapping from Settings.".to_string()
                } else {
                    rule.note.trim().to_string()
                },
            });
        }
        let fidelity = fidelity_for_action(&rule.action, !available_targets.is_empty());
        let notes = if rule.note.trim().is_empty() {
            "Custom default transition mapping from Settings.".to_string()
        } else {
            format!("Default mapping note: {}", rule.note.trim())
        };
        matched_keys.insert(key.clone());
        synthesized_rev.push(DetectedEffectGroup {
            key,
            match_name: pattern.to_string(),
            display_name,
            category: EffectCategory::Transition,
            media_kind: if is_audio {
                TrackKind::Audio
            } else {
                TrackKind::Video
            },
            clip_count: 0,
            sample_clips: Vec::new(),
            has_keyframes: false,
            fidelity,
            notes,
            available_targets,
            default_action: rule.action.clone(),
        });
    }
    synthesized_rev.reverse();
    plan.effects.extend(synthesized_rev);

    // Recompute fidelity counters from `plan.effects` so counts stay strictly synchronized.
    let mut native_auto_count = 0usize;
    let mut needs_user_review_count = 0usize;
    let mut unmapped_count = 0usize;
    for group in &plan.effects {
        match group.fidelity {
            MappingFidelity::NativeAutomatic => native_auto_count += 1,
            MappingFidelity::AskUserSuggested => needs_user_review_count += 1,
            MappingFidelity::Unmapped => unmapped_count += 1,
        }
    }
    plan.native_auto_count = native_auto_count;
    plan.needs_user_review_count = needs_user_review_count;
    plan.unmapped_count = unmapped_count;

    matched_keys
}

#[derive(Debug, Clone, Default)]
pub struct EffectApplicationSummary {
    pub markers_injected: usize,
    pub messages: Vec<ConversionMessage>,
    pub disable_lumetri_native: bool,
    pub disable_motion_native: bool,
}

/// Inspect the selected sequences of a `Project` and produce an interactive `EffectMappingPlan`,
/// automatically cross-matching third-party plugins installed locally for the target NLE.
///
/// The OS plugin directory scan is deferred lazily and only runs if the project actually contains
/// a third-party or unmapped effect that requires plugin matching.
pub fn analyze_project_effects(
    project: &Project,
    selected_sequence_ids: &[String],
    target_format: NleFormat,
) -> EffectMappingPlan {
    let mut cached_system: Option<std::sync::Arc<InstalledPluginRegistry>> = None;
    analyze_project_effects_impl(project, selected_sequence_ids, target_format, || {
        cached_system
            .get_or_insert_with(InstalledPluginRegistry::system)
            .clone()
    })
}

/// Inspect the selected sequences of a `Project` using an explicit `InstalledPluginRegistry`.
pub fn analyze_project_effects_with_plugins(
    project: &Project,
    selected_sequence_ids: &[String],
    target_format: NleFormat,
    plugin_registry: &InstalledPluginRegistry,
) -> EffectMappingPlan {
    let shared = std::sync::Arc::new(plugin_registry.clone());
    analyze_project_effects_impl(project, selected_sequence_ids, target_format, || {
        std::sync::Arc::clone(&shared)
    })
}

fn analyze_project_effects_impl<F>(
    project: &Project,
    selected_sequence_ids: &[String],
    target_format: NleFormat,
    mut get_registry: F,
) -> EffectMappingPlan
where
    F: FnMut() -> std::sync::Arc<InstalledPluginRegistry>,
{
    let catalog = builtin_effect_catalog_ref();

    struct Accum {
        match_name: String,
        display_name: String,
        category: EffectCategory,
        media_kind: TrackKind,
        is_transition: bool,
        clip_count: usize,
        sample_clips: Vec<String>,
        has_keyframes: bool,
    }

    let mut groups: BTreeMap<(bool, String), Accum> = BTreeMap::new();
    let target_seq_ids: std::collections::HashSet<&str> =
        nle_core::collect_target_sequences(project, selected_sequence_ids)
            .into_iter()
            .map(|s| s.id.as_str())
            .collect();

    for seq in &project.sequences {
        if !selected_sequence_ids.is_empty() && !target_seq_ids.contains(seq.id.as_str()) {
            continue;
        }
        for track in seq.video_tracks.iter().chain(seq.audio_tracks.iter()) {
            for clip in &track.clips {
                // Non-identity Motion
                if !clip.motion.is_identity() {
                    let key = "ae.adbe motion".to_string();
                    let acc = groups.entry((false, key)).or_insert_with(|| Accum {
                        match_name: "AE.ADBE Motion".to_string(),
                        display_name: "Motion (Transform)".to_string(),
                        category: EffectCategory::Transform,
                        media_kind: TrackKind::Video,
                        is_transition: false,
                        clip_count: 0,
                        sample_clips: Vec::new(),
                        has_keyframes: false,
                    });
                    acc.clip_count += 1;
                    acc.has_keyframes |= clip.motion.has_any_keyframes();
                    if acc.sample_clips.len() < 4 && !acc.sample_clips.contains(&clip.name) {
                        acc.sample_clips.push(clip.name.clone());
                    }
                }

                // Lumetri Color
                if !clip.lumetri_effects.is_empty() {
                    let key = "ae.adbe lumetri".to_string();
                    let acc = groups.entry((false, key)).or_insert_with(|| Accum {
                        match_name: "AE.ADBE Lumetri".to_string(),
                        display_name: "Lumetri Color".to_string(),
                        category: EffectCategory::Color,
                        media_kind: TrackKind::Video,
                        is_transition: false,
                        clip_count: 0,
                        sample_clips: Vec::new(),
                        has_keyframes: false,
                    });
                    acc.clip_count += clip.lumetri_effects.len();
                    acc.has_keyframes |= clip.lumetri_effects.iter().any(|l| l.is_animated);
                    if acc.sample_clips.len() < 4 && !acc.sample_clips.contains(&clip.name) {
                        acc.sample_clips.push(clip.name.clone());
                    }
                }

                // All other effects (app-exclusive, third-party, audio effects, non-default opacity/crop)
                for eff in &clip.effects {
                    if eff.is_intrinsic {
                        continue;
                    }
                    let raw_key = if eff.match_name.trim().is_empty() {
                        eff.display_name.trim()
                    } else {
                        eff.match_name.trim()
                    };
                    let key = raw_key.to_ascii_lowercase();
                    let acc = groups.entry((false, key)).or_insert_with(|| Accum {
                        match_name: raw_key.to_string(),
                        display_name: eff.display_name.clone(),
                        category: eff.category,
                        media_kind: eff.media_kind,
                        is_transition: false,
                        clip_count: 0,
                        sample_clips: Vec::new(),
                        has_keyframes: false,
                    });
                    acc.clip_count += 1;
                    acc.has_keyframes |= eff.is_animated;
                    if acc.sample_clips.len() < 4 && !acc.sample_clips.contains(&clip.name) {
                        acc.sample_clips.push(clip.name.clone());
                    }
                }
            }

            // Non-standard / third-party / app-exclusive transitions
            for tr in &track.transitions {
                if is_standard_native_transition(&tr.effect_id, &tr.name) {
                    continue;
                }
                let match_name = if tr.effect_id.is_empty() {
                    tr.name.clone()
                } else {
                    tr.effect_id.clone()
                };
                let key = match_name.trim().to_ascii_lowercase();
                let acc = groups.entry((true, key)).or_insert_with(|| Accum {
                    match_name,
                    display_name: tr.name.clone(),
                    category: EffectCategory::Transition,
                    media_kind: track.kind,
                    is_transition: true,
                    clip_count: 0,
                    sample_clips: Vec::new(),
                    has_keyframes: false,
                });
                acc.clip_count += 1;
                let label = format!("{} @ {}", track.name, tr.start_frame);
                if acc.sample_clips.len() < 4 && !acc.sample_clips.contains(&label) {
                    acc.sample_clips.push(label);
                }
            }
        }
    }

    let mut effects = Vec::new();
    let mut native_auto_count = 0usize;
    let mut needs_user_review_count = 0usize;
    let mut unmapped_count = 0usize;

    let clip_effect_keys: std::collections::HashSet<String> = groups
        .keys()
        .filter(|(is_tr, _)| !*is_tr)
        .map(|(_, k)| k.clone())
        .collect();

    for ((is_tr, raw_key), acc) in groups {
        let key = if is_tr && clip_effect_keys.contains(&raw_key) {
            format!("transition:{raw_key}")
        } else {
            raw_key
        };
        if target_format == NleFormat::NleProject {
            native_auto_count += 1;
            effects.push(DetectedEffectGroup {
                key,
                match_name: acc.match_name,
                display_name: acc.display_name,
                category: acc.category,
                media_kind: acc.media_kind,
                clip_count: acc.clip_count,
                sample_clips: acc.sample_clips,
                has_keyframes: acc.has_keyframes,
                fidelity: MappingFidelity::NativeAutomatic,
                notes: "Preserved losslessly in Universal NLE Project (.nleproject).".into(),
                available_targets: Vec::new(),
                default_action: MappingAction::NativeConvert,
            });
            continue;
        }
        // For likely third-party plugins (e.g. Neat Video DeNoise, Valhalla Reverb, BCC Blur),
        // check locally installed cross-NLE plugins BEFORE generic built-in catalog fallback so
        // installed plugins aren't swallowed by generic built-in rules.
        let installed_first = if !acc.is_transition && is_likely_third_party_effect(&acc.match_name)
        {
            let registry = get_registry();
            registry.find_target_matches(
                project.source_format,
                target_format,
                &acc.match_name,
                &acc.display_name,
                acc.media_kind,
            )
        } else {
            Vec::new()
        };
        let rule = if installed_first.is_empty() {
            find_catalog_rule_for_conversion(
                catalog,
                project.source_format,
                target_format,
                acc.media_kind,
                acc.is_transition,
                &acc.match_name,
                &acc.display_name,
            )
        } else {
            None
        };
        let (fidelity, notes, available_targets, default_action, category, display_name) =
            if let Some(rule) = rule {
                let targets: Vec<TargetEffectOption> = rule
                    .targets
                    .iter()
                    .filter(|t| t.target_nle == target_format)
                    .cloned()
                    .collect();

                let native_supported = matches!(
                    target_format,
                    NleFormat::DaVinciResolve | NleFormat::PremierePro | NleFormat::FilmCraft
                ) || (matches!(
                    target_format,
                    NleFormat::FinalCutPro | NleFormat::Kdenlive | NleFormat::OpenShot
                ) && matches!(
                    rule.category,
                    EffectCategory::Transform | EffectCategory::Color
                ))
                    || (matches!(
                        target_format,
                        NleFormat::Fcp7Xml | NleFormat::OpenTimelineIo
                    ) && rule.category == EffectCategory::Transform);

                let same_nle_roundtrip =
                    project.source_format == target_format && rule.source_nle == target_format;
                let default_action = match rule.fidelity {
                    MappingFidelity::NativeAutomatic if native_supported => {
                        MappingAction::NativeConvert
                    }
                    _ if same_nle_roundtrip && targets.is_empty() => MappingAction::NativeConvert,
                    _ => {
                        if let Some(first) = targets.first() {
                            MappingAction::MapToEquivalent {
                                target_effect_id: first.id.clone(),
                                target_display_name: first.display_name.clone(),
                                add_review_marker: true,
                            }
                        } else {
                            MappingAction::PlaceMarkerOnly
                        }
                    }
                };

                let effective_fidelity =
                    if same_nle_roundtrip && targets.is_empty() {
                        MappingFidelity::NativeAutomatic
                    } else if rule.fidelity == MappingFidelity::NativeAutomatic && !native_supported
                    {
                        if targets.is_empty() {
                            MappingFidelity::Unmapped
                        } else {
                            MappingFidelity::AskUserSuggested
                        }
                    } else if rule.fidelity == MappingFidelity::AskUserSuggested
                        && targets.is_empty()
                    {
                        MappingFidelity::Unmapped
                    } else {
                        rule.fidelity
                    };

                (
                    effective_fidelity,
                    rule.notes.clone(),
                    targets,
                    default_action,
                    rule.category,
                    if acc.display_name.is_empty() {
                        rule.source_display_name.clone()
                    } else {
                        acc.display_name
                    },
                )
            } else {
                let installed_matches = if !installed_first.is_empty() {
                    installed_first
                } else if !acc.is_transition {
                    let registry = get_registry();
                    registry.find_target_matches(
                        project.source_format,
                        target_format,
                        &acc.match_name,
                        &acc.display_name,
                        acc.media_kind,
                    )
                } else {
                    Vec::new()
                };
                if !installed_matches.is_empty() {
                    let targets: Vec<TargetEffectOption> = installed_matches
                        .iter()
                        .map(|p| installed_plugin_to_target_option(p, acc.category))
                        .collect();
                    let first = &targets[0];
                    let direct_note = if installed_matches[0]
                        .format
                        .supports_direct_attachment(target_format)
                    {
                        format!(
                            "Same third-party plugin detected locally for {} ({}) — will be attached directly onto matching clips with an annotated review marker for source parameters.",
                            target_format.short_name(),
                            installed_matches[0].native_id
                        )
                    } else {
                        format!(
                            "Same third-party plugin detected locally for {} ({}, {}) — mapped with target plugin ID and source parameters on timeline review markers.",
                            target_format.short_name(),
                            installed_matches[0].format.short_label(),
                            installed_matches[0].native_id
                        )
                    };
                    let default_action = MappingAction::MapToEquivalent {
                        target_effect_id: first.id.clone(),
                        target_display_name: first.display_name.clone(),
                        add_review_marker: true,
                    };
                    (
                        MappingFidelity::AskUserSuggested,
                        direct_note,
                        targets,
                        default_action,
                        acc.category,
                        acc.display_name,
                    )
                } else {
                    (
                        MappingFidelity::Unmapped,
                        "No built-in equivalent or locally installed matching third-party plugin found. You can place a review marker with parameters or skip it.".to_string(),
                        Vec::new(),
                        MappingAction::PlaceMarkerOnly,
                        acc.category,
                        acc.display_name,
                    )
                }
            };

        match fidelity {
            MappingFidelity::NativeAutomatic => native_auto_count += 1,
            MappingFidelity::AskUserSuggested => needs_user_review_count += 1,
            MappingFidelity::Unmapped => unmapped_count += 1,
        }

        effects.push(DetectedEffectGroup {
            key,
            match_name: acc.match_name,
            display_name,
            category,
            media_kind: acc.media_kind,
            clip_count: acc.clip_count,
            sample_clips: acc.sample_clips,
            has_keyframes: acc.has_keyframes,
            fidelity,
            notes,
            available_targets,
            default_action,
        });
    }

    // Sort: AskUserSuggested first, then Unmapped, then NativeAutomatic so the user sees actionable items at the top.
    effects.sort_by_key(|e| match e.fidelity {
        MappingFidelity::AskUserSuggested => 0,
        MappingFidelity::Unmapped => 1,
        MappingFidelity::NativeAutomatic => 2,
    });

    EffectMappingPlan {
        source_format: project.source_format,
        target_format,
        selected_sequence_ids: selected_sequence_ids.to_vec(),
        effects,
        native_auto_count,
        needs_user_review_count,
        unmapped_count,
    }
}

fn is_likely_third_party_effect(match_name: &str) -> bool {
    let lower = match_name.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    // Check explicit third-party FCP FxPlug / user Motion template markers BEFORE excluding `fcp.`
    // because FCPXML and `.fcpbundle` readers prefix all FCP effect IDs with `fcp.`.
    // Built-in FCP `.moef` effects use `.../Effects.localized/...` (or live inside Final Cut Pro.app / Motion.app),
    // while user/third-party templates live under `~/Effects.localized/...` or `.../Motion Templates.localized/...`.
    if lower.contains("fxplug:")
        || lower.contains("~/effects.localized")
        || (lower.contains(".moef")
            && lower.contains("motion templates.localized")
            && !lower.contains("final cut pro.app")
            && !lower.contains("motion.app"))
    {
        return true;
    }
    if lower.starts_with("ae.adbe ")
        || lower.starts_with("ae.adbe_")
        || lower.starts_with("ae.impact_")
        || lower.starts_with("ae.ae_impact_")
        || lower.starts_with("premiere.")
        || lower.starts_with("resolve.")
        || lower.starts_with("fcp.")
        || lower.starts_with("avid.")
        || lower.starts_with("capcut.")
        || lower.starts_with("kdenlive.")
        || lower.starts_with("openshot.")
        || lower.starts_with("fc.")
        || lower.starts_with("mlt.")
        || lower.starts_with("frei0r.")
        || lower.starts_with("avfilter.")
        || lower.starts_with("com.blackmagicdesign.")
        || lower.starts_with("com.apple.")
        || lower.starts_with("com.adobe.")
        || lower.starts_with("com.avid.")
    {
        return false;
    }
    if lower.starts_with("ae.")
        || lower.starts_with("ofx:")
        || lower.starts_with("au:")
        || lower.starts_with("vst3:")
    {
        return true;
    }
    // Resolve Color/Edit page third-party OFX plugins use raw reverse-DNS identifiers
    // (e.g. `com.borisfx.BCCGaussianBlur`, `me.aagedal.ofx.MultiLayerAnonymizer`).
    !lower.contains(char::is_whitespace)
        && lower.matches('.').count() >= 2
        && lower.split('.').all(|seg| !seg.is_empty())
}

fn format_lumetri_summary(grades: &[nle_core::LumetriData]) -> String {
    let Some(g) = grades.first() else {
        return String::new();
    };
    let mut parts = Vec::new();
    if let Some(v) = g.exposure
        && v.abs() > 1e-4
    {
        parts.push(format!("Exp={v:+.2}"));
    }
    if let Some(v) = g.contrast
        && v.abs() > 1e-4
    {
        parts.push(format!("Contrast={v:+.1}"));
    }
    if let Some(v) = g.saturation
        && (v - 100.0).abs() > 1e-4
    {
        parts.push(format!("Sat={v:.1}%"));
    }
    if let Some(v) = g.temperature
        && v.abs() > 1e-4
    {
        parts.push(format!("Temp={v:+.1}"));
    }
    if let Some(v) = g.tint
        && v.abs() > 1e-4
    {
        parts.push(format!("Tint={v:+.1}"));
    }
    if let Some(v) = g.highlights
        && v.abs() > 1e-4
    {
        parts.push(format!("Highlights={v:+.1}"));
    }
    if let Some(v) = g.shadows
        && v.abs() > 1e-4
    {
        parts.push(format!("Shadows={v:+.1}"));
    }
    let total_masks: usize = grades.iter().map(|l| l.masks.len()).sum();
    if total_masks > 0 {
        let any_tracked = grades
            .iter()
            .flat_map(|l| l.masks.iter())
            .any(|m| m.is_tracked());
        parts.push(if any_tracked {
            format!("{total_masks} tracked mask(s)")
        } else {
            format!("{total_masks} mask(s)")
        });
    }
    if parts.is_empty() {
        format!("{} grade node(s)", grades.len())
    } else if grades.len() > 1 {
        format!("{} (+{} more nodes)", parts.join(", "), grades.len() - 1)
    } else {
        parts.join(", ")
    }
}

/// Apply user effect decisions onto a mutable `Project`, injecting review markers & recording audit messages.
pub fn apply_effect_decisions(
    project: &mut Project,
    plan: &EffectMappingPlan,
    decisions: &UserEffectDecisions,
    inject_markers: bool,
) -> EffectApplicationSummary {
    let mut summary = EffectApplicationSummary::default();

    // Normalize decision keys to lowercase so user-edited preset JSON with mixed-case match_names matches.
    let lower_decisions: HashMap<String, MappingAction> = decisions
        .actions
        .iter()
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.clone()))
        .collect();
    let mut resolved_effects: HashMap<String, MappingAction> = HashMap::new();
    let mut resolved_transitions: HashMap<String, MappingAction> = HashMap::new();
    for g in &plan.effects {
        let action = decisions
            .actions
            .get(&g.key)
            .or_else(|| lower_decisions.get(&g.key))
            .cloned()
            .unwrap_or_else(|| g.default_action.clone());
        if g.category == EffectCategory::Transition {
            resolved_transitions.insert(g.key.clone(), action);
        } else {
            resolved_effects.insert(g.key.clone(), action);
        }
    }
    // Honor explicit user decisions even for entries omitted from `plan.effects`
    // (such as direct overrides targeting standard native transitions), without
    // letting a clip-effect key leak onto transitions or vice versa.
    for (k, v) in lower_decisions {
        if let Some(stripped) = k.strip_prefix("transition:") {
            resolved_transitions
                .entry(k.clone())
                .or_insert_with(|| v.clone());
            if !resolved_transitions.contains_key(stripped) {
                resolved_transitions.insert(stripped.to_string(), v);
            }
        } else {
            let in_effects = resolved_effects.contains_key(&k);
            let in_transitions = resolved_transitions.contains_key(&k);
            if !in_effects && !in_transitions {
                resolved_effects.insert(k.clone(), v.clone());
                resolved_transitions.insert(k, v);
            }
        }
    }

    let lumetri_action = resolved_effects.get("ae.adbe lumetri").cloned();
    let motion_action = resolved_effects.get("ae.adbe motion").cloned();
    if matches!(
        lumetri_action,
        Some(MappingAction::Skip | MappingAction::PlaceMarkerOnly)
    ) {
        summary.disable_lumetri_native = true;
    }
    if matches!(
        motion_action,
        Some(MappingAction::Skip | MappingAction::PlaceMarkerOnly)
    ) {
        summary.disable_motion_native = true;
    }

    let target_seq_ids: std::collections::HashSet<String> =
        nle_core::collect_target_sequences(project, &plan.selected_sequence_ids)
            .into_iter()
            .map(|s| s.id.clone())
            .collect();

    for seq in &mut project.sequences {
        if !plan.selected_sequence_ids.is_empty() && !target_seq_ids.contains(&seq.id) {
            continue;
        }
        let mut new_markers: Vec<Marker> = Vec::new();
        for track in seq
            .video_tracks
            .iter_mut()
            .chain(seq.audio_tracks.iter_mut())
        {
            let track_prefix = if track.kind == TrackKind::Video {
                format!("V{}", track.index)
            } else {
                format!("A{}", track.index)
            };
            for clip in &mut track.clips {
                let clip_name = clip.name.clone();
                let clip_start = clip.start_frame;
                let clip_dur = clip.duration_frames().max(1);

                // Honor user decision on Motion transform (skip / marker-only / mapped equivalent)
                if !clip.motion.is_identity() {
                    if summary.disable_motion_native {
                        if inject_markers
                            && matches!(motion_action, Some(MappingAction::PlaceMarkerOnly))
                        {
                            let m = &clip.motion;
                            new_markers.push(Marker {
                                frame: clip_start,
                                duration_frames: clip_dur,
                                name: "Skipped FX: Motion (Transform)".to_string(),
                                comment: format!(
                                    "[{track_prefix} · {clip_name}] Motion skipped per user choice | Scale={:.1}%, Pos=({:.3},{:.3}), Rot={:.1}°, Crop=({:.1}/{:.1}/{:.1}/{:.1}%)",
                                    m.scale, m.position_x, m.position_y, m.rotation,
                                    m.crop_left, m.crop_right, m.crop_top, m.crop_bottom
                                ),
                                color: "Yellow".to_string(),
                                scope: MarkerScope::Sequence,
                                ..Default::default()
                            });
                            summary.markers_injected += 1;
                        }
                        clip.motion = nle_core::MotionTransform::default();
                    } else if let Some(MappingAction::MapToEquivalent {
                        ref target_display_name,
                        add_review_marker,
                        ..
                    }) = motion_action
                    {
                        if inject_markers && add_review_marker {
                            let m = &clip.motion;
                            new_markers.push(Marker {
                                frame: clip_start,
                                duration_frames: clip_dur,
                                name: format!("FX → {target_display_name}"),
                                comment: format!(
                                    "[{track_prefix} · {clip_name}] Mapped Motion (Transform) → {target_display_name} | Scale={:.1}%, Pos=({:.3},{:.3}), Rot={:.1}°",
                                    m.scale, m.position_x, m.position_y, m.rotation
                                ),
                                color: "Purple".to_string(),
                                scope: MarkerScope::Sequence,
                                ..Default::default()
                            });
                            summary.markers_injected += 1;
                        }
                        summary.messages.push(ConversionMessage {
                            severity: Severity::Info,
                            code: "FX_MAPPED".into(),
                            sequence: Some(seq.name.clone()),
                            clip: Some(clip_name.clone()),
                            message: format!("Motion (Transform) → {target_display_name}"),
                        });
                    }
                }

                // Honor user decision on Lumetri / primary color grades (skip / marker-only / mapped equivalent)
                if !clip.lumetri_effects.is_empty() {
                    if summary.disable_lumetri_native {
                        if inject_markers
                            && matches!(lumetri_action, Some(MappingAction::PlaceMarkerOnly))
                        {
                            let detail = format_lumetri_summary(&clip.lumetri_effects);
                            new_markers.push(Marker {
                                frame: clip_start,
                                duration_frames: clip_dur,
                                name: "Skipped FX: Lumetri Color".to_string(),
                                comment: format!(
                                    "[{track_prefix} · {clip_name}] Lumetri color grade replaced with marker per user choice | {detail}"
                                ),
                                color: "Yellow".to_string(),
                                scope: MarkerScope::Sequence,
                                ..Default::default()
                            });
                            summary.markers_injected += 1;
                        }
                        clip.lumetri_effects.clear();
                    } else if let Some(MappingAction::MapToEquivalent {
                        ref target_display_name,
                        add_review_marker,
                        ..
                    }) = lumetri_action
                    {
                        let detail = format_lumetri_summary(&clip.lumetri_effects);
                        if inject_markers && add_review_marker {
                            new_markers.push(Marker {
                                frame: clip_start,
                                duration_frames: clip_dur,
                                name: format!("FX → {target_display_name}"),
                                comment: format!(
                                    "[{track_prefix} · {clip_name}] Mapped Lumetri Color → {target_display_name} | {detail}"
                                ),
                                color: "Purple".to_string(),
                                scope: MarkerScope::Sequence,
                                ..Default::default()
                            });
                            summary.markers_injected += 1;
                        }
                        summary.messages.push(ConversionMessage {
                            severity: Severity::Info,
                            code: "FX_MAPPED".into(),
                            sequence: Some(seq.name.clone()),
                            clip: Some(clip_name.clone()),
                            message: format!(
                                "Lumetri Color → {target_display_name} (review marker {})",
                                if inject_markers && add_review_marker {
                                    "placed"
                                } else {
                                    "disabled"
                                }
                            ),
                        });
                    }
                    // Flag any cache-backed AI masks attached to color grade / Lumetri nodes
                    // (e.g. Resolve Magic Mask on a primary grade node or Premiere Object Mask on Lumetri).
                    if !summary.disable_lumetri_native && inject_markers {
                        for lum in &clip.lumetri_effects {
                            for mask in &lum.masks {
                                if let nle_core::MaskGeometry::AiMask {
                                    ai_kind,
                                    prompts,
                                    subject_hint,
                                } = &mask.geometry
                                {
                                    let mut details = Vec::new();
                                    if let Some(hint) = subject_hint {
                                        details.push(format!("Subject: {hint}"));
                                    }
                                    if !prompts.is_empty() {
                                        let pts: Vec<String> = prompts
                                            .iter()
                                            .take(4)
                                            .map(|p| {
                                                format!("({:.2},{:.2})@{:.2}s", p.x, p.y, p.time_sec)
                                            })
                                            .collect();
                                        details.push(format!("Prompts: {}", pts.join(", ")));
                                    }
                                    let detail_suffix = if details.is_empty() {
                                        String::new()
                                    } else {
                                        format!(" | {}", details.join(" · "))
                                    };
                                    let target_label = if lum.display_name.is_empty() {
                                        "Lumetri Color"
                                    } else {
                                        lum.display_name.as_str()
                                    };
                                    new_markers.push(Marker {
                                        frame: clip_start,
                                        duration_frames: clip_dur,
                                        name: format!("AI Mask → {}", ai_kind.display_name()),
                                        comment: format!(
                                            "[{track_prefix} · {clip_name}] {} on '{target_label}' requires re-tracking in target NLE (cached AI matte does not export){detail_suffix}",
                                            ai_kind.display_name(),
                                        ),
                                        color: "Orange".to_string(),
                                        scope: MarkerScope::Sequence,
                                        ..Default::default()
                                    });
                                    summary.markers_injected += 1;
                                }
                            }
                        }
                    }
                }
                clip.effects.retain_mut(|eff| {
                    if eff.is_intrinsic {
                        return true;
                    }
                    let key = if eff.match_name.trim().is_empty() {
                        eff.display_name.trim().to_ascii_lowercase()
                    } else {
                        eff.match_name.trim().to_ascii_lowercase()
                    };
                    let action = resolved_effects
                        .get(&key)
                        .cloned()
                        .unwrap_or(MappingAction::PlaceMarkerOnly);

                    let keep_effect =
                        !matches!(action, MappingAction::Skip | MappingAction::PlaceMarkerOnly);
                    if !keep_effect {
                        eff.enabled = false;
                    }

                    let param_preview: String = eff
                        .parameters
                        .iter()
                        .take(5)
                        .filter(|p| !p.value.is_empty())
                        .map(|p| format!("{}={}", p.name, p.value))
                        .collect::<Vec<_>>()
                        .join(", ");

                    match action {
                        MappingAction::NativeConvert => {
                            summary.messages.push(ConversionMessage {
                                severity: Severity::Info,
                                code: "FX_NATIVE".into(),
                                sequence: Some(seq.name.clone()),
                                clip: Some(clip_name.clone()),
                                message: format!("Natively converted {}", eff.display_name),
                            });
                        }
                        MappingAction::MapToEquivalent {
                            target_effect_id,
                            target_display_name,
                            add_review_marker,
                        } => {
                            let resolved_plugin = extract_target_plugin_id(&target_effect_id);
                            if let Some((plugin_kind, native_id)) = resolved_plugin {
                                // Rewrite effect match_name to the matched target plugin's native ID
                                // so Premiere / FCPXML writers attach it directly onto the clip,
                                // while preserving the source clip's enabled/bypassed state.
                                eff.match_name = native_id.to_string();
                                if inject_markers && add_review_marker {
                                    let comment = if param_preview.is_empty() {
                                        format!(
                                            "[{track_prefix} · {}] Matched installed third-party plugin '{}' → {} ({})",
                                            clip_name,
                                            eff.display_name,
                                            target_display_name,
                                            native_id
                                        )
                                    } else {
                                        format!(
                                            "[{track_prefix} · {}] Matched installed third-party plugin '{}' → {} ({}) | Source params: {}",
                                            clip_name,
                                            eff.display_name,
                                            target_display_name,
                                            native_id,
                                            param_preview
                                        )
                                    };
                                    new_markers.push(Marker {
                                        frame: clip_start,
                                        duration_frames: clip_dur,
                                        name: format!("Plugin → {}", eff.display_name),
                                        comment,
                                        color: "Cyan".to_string(),
                                        scope: MarkerScope::Sequence,
                                        ..Default::default()
                                    });
                                    summary.markers_injected += 1;
                                }
                                let attached_hint = match plugin_kind {
                                    "plugin.premiere" | "plugin.fcp" | "plugin.resolve.ofx" => {
                                        "attached natively"
                                    }
                                    _ => "matched locally",
                                };
                                summary.messages.push(ConversionMessage {
                                    severity: Severity::Info,
                                    code: "FX_PLUGIN_MATCHED".into(),
                                    sequence: Some(seq.name.clone()),
                                    clip: Some(clip_name.clone()),
                                    message: format!(
                                        "Third-party plugin '{}' → {} [{} — {attached_hint}]",
                                        eff.display_name, target_display_name, native_id
                                    ),
                                });
                            } else {
                                if let Some(native_target_id) =
                                    builtin_native_target_match_name(&target_effect_id)
                                {
                                    eff.match_name = native_target_id.to_string();
                                }
                                if inject_markers && add_review_marker {
                                    let comment = if param_preview.is_empty() {
                                        format!(
                                            "[{track_prefix} · {}] Mapped '{}' → {}",
                                            clip_name, eff.display_name, target_display_name
                                        )
                                    } else {
                                        format!(
                                            "[{track_prefix} · {}] Mapped '{}' → {} | Source params: {}",
                                            clip_name,
                                            eff.display_name,
                                            target_display_name,
                                            param_preview
                                        )
                                    };
                                    new_markers.push(Marker {
                                        frame: clip_start,
                                        duration_frames: clip_dur,
                                        name: format!("FX → {}", target_display_name),
                                        comment,
                                        color: "Purple".to_string(),
                                        scope: MarkerScope::Sequence,
                                        ..Default::default()
                                    });
                                    summary.markers_injected += 1;
                                }
                                summary.messages.push(ConversionMessage {
                                    severity: Severity::Info,
                                    code: "FX_MAPPED".into(),
                                    sequence: Some(seq.name.clone()),
                                    clip: Some(clip_name.clone()),
                                    message: format!(
                                        "{} → {} (review marker {})",
                                        eff.display_name,
                                        target_display_name,
                                        if inject_markers && add_review_marker {
                                            "placed"
                                        } else {
                                            "disabled"
                                        }
                                    ),
                                });
                            }
                        }
                        MappingAction::PlaceMarkerOnly => {
                            if inject_markers {
                                let comment = if param_preview.is_empty() {
                                    format!(
                                        "[{track_prefix} · {}] Unmapped effect '{}' ({})",
                                        clip_name, eff.display_name, eff.match_name
                                    )
                                } else {
                                    format!(
                                        "[{track_prefix} · {}] Unmapped effect '{}' ({}) | Params: {}",
                                        clip_name, eff.display_name, eff.match_name, param_preview
                                    )
                                };
                                new_markers.push(Marker {
                                    frame: clip_start,
                                    duration_frames: clip_dur,
                                    name: format!("Unmapped FX: {}", eff.display_name),
                                    comment,
                                    color: "Red".to_string(),
                                    scope: MarkerScope::Sequence,
                                    ..Default::default()
                                });
                                summary.markers_injected += 1;
                            }
                            summary.messages.push(ConversionMessage {
                                severity: Severity::Warning,
                                code: "FX_UNMAPPED".into(),
                                sequence: Some(seq.name.clone()),
                                clip: Some(clip_name.clone()),
                                message: format!(
                                    "Unmapped effect '{}' ({}) flagged via timeline marker",
                                    eff.display_name, eff.match_name
                                ),
                            });
                        }
                        MappingAction::Skip => {
                            summary.messages.push(ConversionMessage {
                                severity: Severity::Info,
                                code: "FX_SKIPPED".into(),
                                sequence: Some(seq.name.clone()),
                                clip: Some(clip_name.clone()),
                                message: format!(
                                    "Skipped effect '{}' per user choice",
                                    eff.display_name
                                ),
                            });
                        }
                    }

                    // Flag any cache-backed AI masks (Magic Mask / Object Mask / Magnetic / Auto Mask)
                    // so the user knows to re-run AI tracking once in the target NLE.
                    if eff.enabled && inject_markers {
                        for mask in &eff.masks {
                            if let nle_core::MaskGeometry::AiMask {
                                ai_kind,
                                prompts,
                                subject_hint,
                            } = &mask.geometry
                            {
                                let mut details = Vec::new();
                                if let Some(hint) = subject_hint {
                                    details.push(format!("Subject: {hint}"));
                                }
                                if !prompts.is_empty() {
                                    let pts: Vec<String> = prompts
                                        .iter()
                                        .take(4)
                                        .map(|p| {
                                            format!("({:.2},{:.2})@{:.2}s", p.x, p.y, p.time_sec)
                                        })
                                        .collect();
                                    details.push(format!("Prompts: {}", pts.join(", ")));
                                }
                                let detail_suffix = if details.is_empty() {
                                    String::new()
                                } else {
                                    format!(" | {}", details.join(" · "))
                                };
                                new_markers.push(Marker {
                                    frame: clip_start,
                                    duration_frames: clip_dur,
                                    name: format!("AI Mask → {}", ai_kind.display_name()),
                                    comment: format!(
                                        "[{track_prefix} · {clip_name}] {} on '{}' requires re-tracking in target NLE (cached AI matte does not export){detail_suffix}",
                                        ai_kind.display_name(),
                                        eff.display_name
                                    ),
                                    color: "Orange".to_string(),
                                    scope: MarkerScope::Sequence,
                                    ..Default::default()
                                });
                                summary.markers_injected += 1;
                            }
                        }
                    }
                    keep_effect
                });
            }

            // Apply decisions to transitions (honoring explicit overrides for standard native transitions too)
            track.transitions.retain_mut(|tr| {
                let match_name = if tr.effect_id.is_empty() {
                    tr.name.clone()
                } else {
                    tr.effect_id.clone()
                };
                let orig_name = tr.name.clone();
                let key = match_name.trim().to_ascii_lowercase();
                let name_key = orig_name.trim().to_ascii_lowercase();
                let tr_key = format!("transition:{key}");
                let tr_name_key = format!("transition:{name_key}");
                let explicit_action = resolved_transitions
                    .get(&tr_key)
                    .or_else(|| resolved_transitions.get(&key))
                    .or_else(|| {
                        if name_key.is_empty() {
                            None
                        } else {
                            resolved_transitions
                                .get(&tr_name_key)
                                .or_else(|| resolved_transitions.get(&name_key))
                        }
                    })
                    .cloned();
                if explicit_action.is_none()
                    && is_standard_native_transition(&tr.effect_id, &tr.name)
                {
                    return true;
                }
                let action = explicit_action.unwrap_or(MappingAction::PlaceMarkerOnly);
                let dur = tr.end_frame.saturating_sub(tr.start_frame).max(1);

                match action {
                    MappingAction::NativeConvert => true,
                    MappingAction::MapToEquivalent {
                        target_effect_id,
                        target_display_name,
                        add_review_marker,
                    } => {
                        // Rewrite the transition's target identity so downstream NLE writers
                        // emit the chosen native equivalent (e.g. Premiere Whip → Resolve Push),
                        // translating synthetic catalog IDs and stripping UI menu breadcrumbs.
                        if let Some((native_name, native_id)) = builtin_native_target_transition(
                            &target_effect_id,
                            &target_display_name,
                            plan.target_format,
                        ) {
                            tr.name = strip_ui_breadcrumb(&native_name);
                            tr.effect_id = native_id.unwrap_or_else(|| tr.name.clone());
                        } else {
                            let clean_name = strip_ui_breadcrumb(&target_display_name);
                            tr.name = if clean_name.is_empty() {
                                strip_ui_breadcrumb(&target_effect_id)
                            } else {
                                clean_name
                            };
                            tr.effect_id = if target_effect_id.trim().is_empty() {
                                tr.name.clone()
                            } else {
                                strip_ui_breadcrumb(&target_effect_id)
                            };
                        }
                        if inject_markers && add_review_marker {
                            new_markers.push(Marker {
                                frame: tr.start_frame,
                                duration_frames: dur,
                                name: format!("Transition → {}", tr.name),
                                comment: format!(
                                    "[{track_prefix}] Mapped transition '{}' ({}) → {}",
                                    orig_name, match_name, target_display_name
                                ),
                                color: "Purple".to_string(),
                                scope: MarkerScope::Sequence,
                                ..Default::default()
                            });
                            summary.markers_injected += 1;
                        }
                        summary.messages.push(ConversionMessage {
                            severity: Severity::Info,
                            code: "TR_MAPPED".into(),
                            sequence: Some(seq.name.clone()),
                            clip: None,
                            message: format!(
                                "Transition '{}' → {} (review marker {})",
                                orig_name,
                                target_display_name,
                                if inject_markers && add_review_marker {
                                    "placed"
                                } else {
                                    "disabled"
                                }
                            ),
                        });
                        true
                    }
                    MappingAction::PlaceMarkerOnly => {
                        if inject_markers {
                            new_markers.push(Marker {
                                frame: tr.start_frame,
                                duration_frames: dur,
                                name: format!("Unmapped Transition: {}", orig_name),
                                comment: format!(
                                    "[{track_prefix}] Unmapped transition '{}' ({})",
                                    orig_name, match_name
                                ),
                                color: "Red".to_string(),
                                scope: MarkerScope::Sequence,
                                ..Default::default()
                            });
                            summary.markers_injected += 1;
                        }
                        summary.messages.push(ConversionMessage {
                            severity: Severity::Warning,
                            code: "TR_UNMAPPED".into(),
                            sequence: Some(seq.name.clone()),
                            clip: None,
                            message: format!(
                                "Unmapped transition '{}' ({}) flagged via timeline marker",
                                orig_name, match_name
                            ),
                        });
                        true
                    }
                    MappingAction::Skip => {
                        summary.messages.push(ConversionMessage {
                            severity: Severity::Info,
                            code: "TR_SKIPPED".into(),
                            sequence: Some(seq.name.clone()),
                            clip: None,
                            message: format!("Skipped transition '{}' per user choice", orig_name),
                        });
                        false
                    }
                }
            });
        }
        seq.markers.extend(new_markers);
    }

    summary
}

fn installed_plugin_to_target_option(
    plugin: &InstalledPlugin,
    category: EffectCategory,
) -> TargetEffectOption {
    let notes = if plugin.format.supports_direct_attachment(plugin.target_nle) {
        format!(
            "Installed at {} (ID: {}). Attached directly onto the clip in the exported project.",
            plugin.path, plugin.native_id
        )
    } else {
        format!(
            "Installed at {} (ID: {}). Flagged with exact target plugin ID and source parameters.",
            plugin.path, plugin.native_id
        )
    };
    TargetEffectOption {
        id: plugin.target_option_id(),
        display_name: plugin.target_display_label(),
        target_nle: plugin.target_nle,
        category,
        studio_only: false,
        notes,
    }
}

fn strip_ui_breadcrumb(label: &str) -> String {
    label
        .rsplit('→')
        .next()
        .unwrap_or(label)
        .trim()
        .to_string()
}

fn builtin_native_target_transition(
    target_effect_id: &str,
    target_display_name: &str,
    target_nle: NleFormat,
) -> Option<(String, Option<String>)> {
    match target_effect_id {
        "resolve.transition.smooth_cut" => {
            Some(("Smooth Cut".to_string(), Some("Smooth Cut".to_string())))
        }
        "resolve.transition.zoom_blur" => Some((
            "Zoom Blur".to_string(),
            Some("Templates/Edit/Transitions/Zoom Blur".to_string()),
        )),
        "resolve.transition.blur_dissolve" => Some((
            "Blur Dissolve".to_string(),
            Some("Blur Dissolve".to_string()),
        )),
        "premiere.morph_cut" => Some((
            "Morph Cut".to_string(),
            Some("AE.ADBE MorphCut".to_string()),
        )),
        "premiere.zoom_blur" => Some((
            "Zoom Blur".to_string(),
            Some("AE.AE_Impact_Zoom_Blur".to_string()),
        )),
        "premiere.lens_blur" => Some((
            "Lens Blur".to_string(),
            Some("AE.AE_Impact_Lens_Blur".to_string()),
        )),
        "fcp.flow" => Some(("Flow".to_string(), Some("Flow".to_string()))),
        "fcp.cross_zoom" => Some(("Cross Zoom".to_string(), Some("Cross Zoom".to_string()))),
        "fcp.blur" => Some(("Focus".to_string(), Some("Focus".to_string()))),
        _ => {
            let clean_name = strip_ui_breadcrumb(target_display_name);
            let is_synthetic = target_effect_id.starts_with("resolve.transition.")
                || target_effect_id.starts_with("premiere.")
                || target_effect_id.starts_with("fcp.");
            if is_synthetic && !clean_name.is_empty() {
                let native_id = match target_nle {
                    NleFormat::PremierePro => format!("AE.ADBE {clean_name}"),
                    _ => clean_name.clone(),
                };
                Some((clean_name, Some(native_id)))
            } else {
                None
            }
        }
    }
}

fn builtin_native_target_match_name(target_effect_id: &str) -> Option<&'static str> {
    match target_effect_id {
        "resolve.ofx.gaussian_blur" => Some("com.blackmagicdesign.resolvefx.gaussianblur"),
        "resolve.ofx.mosaic_blur" => Some("com.blackmagicdesign.resolvefx.mosaicblur"),
        "premiere.gaussian_blur" => Some("AE.Impact_Blur_FX"),
        "premiere.mosaic" => Some("AE.Impact_Mosaic_FX"),
        "fcp.gaussian_blur" => {
            Some(".../Effects.localized/Blur.localized/Gaussian.localized/Gaussian.moef")
        }
        "fcp.pixellate" => {
            Some(".../Effects.localized/Stylize.localized/Pixellate.localized/Pixellate.moef")
        }
        "openshot.Blur" => Some("openshot.Blur"),
        "openshot.Pixelate" => Some("openshot.Pixelate"),
        "openshot.Sharpen" => Some("openshot.Sharpen"),
        "openshot.ChromaKey" => Some("openshot.ChromaKey"),
        "openshot.ParametricEQ" => Some("openshot.ParametricEQ"),
        "openshot.Compressor" => Some("openshot.Compressor"),
        _ => None,
    }
}

fn extract_target_plugin_id(target_effect_id: &str) -> Option<(&str, &str)> {
    for prefix in [
        "plugin.premiere",
        "plugin.fcp",
        "plugin.resolve.ofx",
        "plugin.audio.au",
        "plugin.audio.vst3",
        "plugin.other",
    ] {
        if let Some(rest) = target_effect_id.strip_prefix(&format!("{prefix}:"))
            && !rest.is_empty()
        {
            return Some((prefix, rest));
        }
    }
    None
}

/// Returns true for standard cross-NLE video dissolves, simple geometric transitions, and audio
/// crossfades that translate natively without needing user effect review.
pub fn is_standard_native_transition(effect_id: &str, name: &str) -> bool {
    let id = effect_id.trim().to_ascii_lowercase();
    let nm = name.trim().to_ascii_lowercase();

    // Never treat Fusion templates or third-party plugin transitions as standard native transitions.
    if id.contains("templates/")
        || nm.contains("templates/")
        || id.contains("fxplug:")
        || nm.contains("fxplug:")
        || id.contains("~/transitions.localized")
        || (id.contains("motion templates.localized")
            && !id.contains("final cut pro.app")
            && !id.contains("motion.app"))
        || id.starts_with("bcc")
        || nm.starts_with("bcc")
        || id.contains("com.borisfx")
        || id.contains("red giant")
        || id.contains("sapphire")
        || id.contains("universe")
    {
        return false;
    }

    const EXACT_STANDARD_IDS: &[&str] = &[
        // Premiere Pro built-in video transitions (classic & 2026 Film Impact native replacements)
        "ae.adbe cross dissolve",
        "ae.adbe film dissolve",
        "ae.adbe additive dissolve",
        "ae.adbe non-additive dissolve",
        "ae.adbe dip to black",
        "ae.adbe dip to white",
        "ae.adbe wipe",
        "ae.adbe linear wipe",
        "ae.adbe push",
        "ae.adbe slide",
        "ae.ae_impact_dissolve",
        "ae.ae_impact_dip_to_black",
        "ae.ae_impact_dip_to_white",
        "ae.ae_impact_blur_to_color",
        "ae.ae_impact_push",
        "ae.ae_impact_linear_wipe",
        "ae.impact_dissolve",
        "ae.impact_dip_to_black",
        "ae.impact_dip_to_white",
        "ae.impact_blur_to_color",
        // Final Cut Pro / FCP7 / Avid / Kdenlive / CapCut native transition IDs
        "ffaudiotransition",
        "smpte_dissolve",
        "kgaudiotranscrossfade",
        "luma",
        "mix",
    ];

    const EXACT_STANDARD_NAMES: &[&str] = &[
        "cross dissolve",
        "dissolve",
        "film dissolve",
        "additive dissolve",
        "non-additive dissolve",
        "non additive dissolve",
        "dip to black",
        "dip to white",
        "dip to color",
        "dip to color dissolve",
        "fade to color",
        "black fade",
        "white fade",
        "fade in",
        "fade out",
        "audio fade",
        "constant power",
        "constant gain",
        "exponential fade",
        "custom fade",
        "cross fade",
        "cross fade +3db",
        "cross fade 0db",
        "cross fade -3db",
        "cross fade (+3db)",
        "cross fade (0db)",
        "cross fade (-3db)",
        "crossfade",
        "audio crossfade",
        "wipe",
        "linear wipe",
        "edge wipe",
        "push",
        "slide",
        "cross zoom",
    ];

    if !id.is_empty() {
        if EXACT_STANDARD_IDS.contains(&id.as_str())
            || id.contains("ffaudiotransition")
            || id.contains("smpte_dissolve")
            || id.contains("kgaudiotranscrossfade")
        {
            return true;
        }
        // Built-in FCPXML transition format `"Name (UID)"` where UID is a built-in Apple/FF identifier.
        if let Some((prefix, rest)) = id.split_once(" (")
            && let Some(uid) = rest.strip_suffix(')')
            && (uid.starts_with("ff")
                || uid.starts_with(".../")
                || uid.starts_with("com.apple.")
                || uid.contains("transitions.localized"))
        {
            return EXACT_STANDARD_NAMES.contains(&prefix.trim());
        }
        let bare_id = id.strip_prefix("ae.adbe ").unwrap_or(id.as_str());
        return EXACT_STANDARD_NAMES.contains(&bare_id);
    }

    EXACT_STANDARD_NAMES.contains(&nm.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::find_catalog_rule_for_source_and_kind;
    use nle_core::*;

    #[test]
    fn analyzes_and_maps_app_exclusive_effects() {
        let mut project = Project::default();
        project.sequences.push(Sequence {
            id: "seq-1".into(),
            name: "Main Edit".into(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 250,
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
                    id: "c1".into(),
                    name: "A001.mov".into(),
                    media_id: "m1".into(),
                    media_path: "/media/A001.mov".into(),
                    media_kind: MediaKind::Video,
                    source_kind: ClipSourceKind::Media,
                    active_angle: None,
                    start_frame: 0,
                    end_frame: 100,
                    source_in_frame: 0,
                    source_out_frame: 100,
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
                    retime_interpolation: nle_core::RetimeInterpolation::Default,
                    enabled: true,
                    audio_channel: 1,
                    link_group_id: None,
                    label_name: None,
                    label_preset_index: None,
                    motion: MotionTransform::default(),
                    opacity: 100.0,
                    blend_mode: BlendMode::Normal,
                    lumetri_effects: vec![LumetriData {
                        order: 0,
                        display_name: "Lumetri Color".into(),
                        exposure: Some(0.5),
                        ..Default::default()
                    }],
                    effects: vec![EffectInstance {
                        id: "fx1".into(),
                        match_name: "AE.ADBE SubspaceStabilizer".into(),
                        display_name: "Warp Stabilizer".into(),
                        category: EffectCategory::Stabilization,
                        media_kind: TrackKind::Video,
                        enabled: true,
                        is_intrinsic: false,
                        is_animated: false,
                        parameters: vec![EffectParameter {
                            id: "1".into(),
                            name: "Smoothness".into(),
                            value: "50".into(),
                            is_animated: false,
                        }],
                        masks: Vec::new(),
                    }],
                    markers: vec![],
                    ..Default::default()
                }],
                transitions: vec![],
                markers: vec![],
            }],
            audio_tracks: vec![],
            subtitle_tracks: Vec::new(),
            audio_buses: vec![],
            markers: vec![],
            metadata: BTreeMap::new(),
        });

        let plan = analyze_project_effects(&project, &[], NleFormat::DaVinciResolve);
        assert_eq!(plan.native_auto_count, 1);
        assert_eq!(plan.needs_user_review_count, 1);
        assert_eq!(plan.effects[0].display_name, "Warp Stabilizer");

        let summary =
            apply_effect_decisions(&mut project, &plan, &UserEffectDecisions::default(), true);
        assert_eq!(summary.markers_injected, 1);
        assert_eq!(project.sequences[0].markers.len(), 1);
        assert!(
            project.sequences[0].markers[0]
                .name
                .contains("Stabilization")
        );
    }

    #[test]
    fn parses_both_preset_and_raw_decisions_and_honors_motion_disable() {
        let preset = EffectMappingPreset {
            name: "Studio".into(),
            source_format: NleFormat::PremierePro,
            target_format: NleFormat::DaVinciResolve,
            decisions: UserEffectDecisions {
                actions: BTreeMap::from([(
                    "ae.adbe motion".into(),
                    MappingAction::PlaceMarkerOnly,
                )]),
            },
        };
        let preset_json = serde_json::to_string(&preset).unwrap();
        let parsed_from_preset = UserEffectDecisions::from_json_str(&preset_json).unwrap();
        assert_eq!(
            parsed_from_preset.actions.get("ae.adbe motion"),
            Some(&MappingAction::PlaceMarkerOnly)
        );

        let raw_json = serde_json::to_string(&preset.decisions).unwrap();
        let parsed_from_raw = UserEffectDecisions::from_json_str(&raw_json).unwrap();
        assert_eq!(
            parsed_from_raw.actions.get("ae.adbe motion"),
            Some(&MappingAction::PlaceMarkerOnly)
        );

        let mut project = Project::default();
        project.sequences.push(Sequence {
            id: "s1".into(),
            name: "Seq".into(),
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
                    id: "c1".into(),
                    name: "Shot.mov".into(),
                    media_id: "m1".into(),
                    media_path: "/Media/Shot.mov".into(),
                    media_kind: MediaKind::Video,
                    source_kind: ClipSourceKind::Media,
                    active_angle: None,
                    start_frame: 0,
                    end_frame: 50,
                    source_in_frame: 0,
                    source_out_frame: 50,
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
                    audio_channel: 0,
                    link_group_id: None,
                    label_name: None,
                    label_preset_index: None,
                    motion: MotionTransform {
                        scale: 120.0,
                        ..Default::default()
                    },
                    opacity: 100.0,
                    blend_mode: BlendMode::Normal,
                    lumetri_effects: vec![],
                    effects: vec![],
                    markers: vec![],
                    ..Default::default()
                }],
                transitions: vec![],
                markers: vec![],
            }],
            audio_tracks: vec![],
            subtitle_tracks: Vec::new(),
            audio_buses: vec![],
            markers: vec![],
            metadata: BTreeMap::new(),
        });

        let plan = analyze_project_effects(&project, &[], NleFormat::DaVinciResolve);
        let summary = apply_effect_decisions(&mut project, &plan, &parsed_from_preset, true);
        assert!(summary.disable_motion_native);
        assert!(
            project.sequences[0].video_tracks[0].clips[0]
                .motion
                .is_identity()
        );
        assert_eq!(summary.markers_injected, 1);
        assert!(project.sequences[0].markers[0].name.contains("Motion"));
    }

    #[test]
    fn scopes_effect_decisions_to_selected_sequences_removes_skipped_transitions_and_tightens_catalog()
     {
        let mut project = Project::default();
        project.sequences.push(Sequence {
            id: "seq-selected".into(),
            name: "Selected".into(),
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
                    id: "c1".into(),
                    name: "A.mov".into(),
                    start_frame: 0,
                    end_frame: 100,
                    lumetri_effects: vec![LumetriData {
                        order: 0,
                        display_name: "Lumetri Color".into(),
                        exposure: Some(0.75),
                        contrast: Some(12.0),
                        ..Default::default()
                    }],
                    effects: vec![EffectInstance {
                        id: "e1".into(),
                        match_name: "AE.ADBE Equalize".into(),
                        display_name: "Equalize".into(),
                        category: EffectCategory::Color,
                        media_kind: TrackKind::Video,
                        enabled: true,
                        is_intrinsic: false,
                        is_animated: false,
                        parameters: vec![],
                        masks: Vec::new(),
                    }],
                    ..Default::default()
                }],
                transitions: vec![Transition {
                    name: "Film Impact Whip".into(),
                    effect_id: "AE.Impact_Whip".into(),
                    start_frame: 40,
                    end_frame: 60,
                    alignment: "center".into(),
                    ..Default::default()
                }],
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
                    name: "A.mov".into(),
                    media_kind: MediaKind::Audio,
                    start_frame: 0,
                    end_frame: 100,
                    effects: vec![EffectInstance {
                        id: "aeq".into(),
                        match_name: "AE.ADBE Graphic Equalizer (10 Bands)".into(),
                        display_name: "Graphic Equalizer (10 Bands)".into(),
                        category: EffectCategory::Audio,
                        media_kind: TrackKind::Audio,
                        enabled: true,
                        is_intrinsic: false,
                        is_animated: false,
                        parameters: vec![],
                        masks: Vec::new(),
                    }],
                    ..Default::default()
                }],
                transitions: vec![],
                markers: vec![],
            }],
            subtitle_tracks: Vec::new(),
            audio_buses: vec![],
            markers: vec![],
            metadata: BTreeMap::new(),
        });
        project.sequences.push(Sequence {
            id: "seq-unselected".into(),
            name: "Unselected".into(),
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
                    id: "c2".into(),
                    name: "B.mov".into(),
                    start_frame: 0,
                    end_frame: 100,
                    effects: vec![EffectInstance {
                        id: "e2".into(),
                        match_name: "AE.CustomUnselectedFX".into(),
                        display_name: "Unselected FX".into(),
                        category: EffectCategory::Other,
                        media_kind: TrackKind::Video,
                        enabled: true,
                        is_intrinsic: false,
                        is_animated: false,
                        parameters: vec![],
                        masks: Vec::new(),
                    }],
                    ..Default::default()
                }],
                transitions: vec![],
                markers: vec![],
            }],
            audio_tracks: vec![],
            subtitle_tracks: Vec::new(),
            audio_buses: vec![],
            markers: vec![],
            metadata: BTreeMap::new(),
        });

        let selected = vec!["seq-selected".to_string()];
        let plan = analyze_project_effects(&project, &selected, NleFormat::FinalCutPro);

        // Video "Equalize" must NOT match audio Parametric EQ
        let eq_vid = plan
            .effects
            .iter()
            .find(|e| e.key == "ae.adbe equalize")
            .expect("video equalize");
        assert_eq!(eq_vid.category, EffectCategory::Color);
        assert_eq!(eq_vid.fidelity, MappingFidelity::Unmapped);

        // Audio "Graphic Equalizer (10 Bands)" must match Audio Parametric EQ, NOT Video Essential Graphics Title!
        let geq = plan
            .effects
            .iter()
            .find(|e| e.key == "ae.adbe graphic equalizer (10 bands)")
            .expect("audio graphic eq");
        assert_eq!(geq.category, EffectCategory::Audio);

        // Skip the non-standard transition; leave Lumetri on default MapToEquivalent -> FCP Color Wheels
        let mut decisions = UserEffectDecisions::default();
        decisions
            .actions
            .insert("ae.impact_whip".into(), MappingAction::Skip);
        let summary = apply_effect_decisions(&mut project, &plan, &decisions, true);

        // Unselected sequence must remain completely untouched (0 markers, 0 messages)
        assert!(project.sequences[1].markers.is_empty());
        assert!(
            !summary
                .messages
                .iter()
                .any(|m| m.sequence.as_deref() == Some("Unselected"))
        );

        // Skipped non-standard transition must actually be removed from the track
        assert!(project.sequences[0].video_tracks[0].transitions.is_empty());

        // Lumetri -> FCP now converts natively to FCP Color Adjustments / Color Curves / Hue/Sat Curves
        let lum_eff = plan
            .effects
            .iter()
            .find(|e| e.key.contains("lumetri"))
            .expect("lumetri effect in plan");
        assert_eq!(lum_eff.default_action, MappingAction::NativeConvert);
        assert_eq!(
            project.sequences[0].video_tracks[0].clips[0]
                .lumetri_effects
                .len(),
            1
        );
    }

    #[test]
    fn fcp_third_party_fxplug_detection_and_strict_catalog_patterns() {
        assert!(is_likely_third_party_effect("fcp.BCC Gaussian Blur:FxPlug:1234-5678"));
        assert!(is_likely_third_party_effect("fcp.CustomBlur:~/Effects.localized/MyBlur.moef"));
        assert!(!is_likely_third_party_effect("fcp.Gaussian"));

        let catalog = crate::builtin_effect_catalog_ref();
        // Generic "chroma" / "gaussian" must NOT hijack unrelated effects
        assert!(
            find_catalog_rule_for_source_and_kind(
                catalog,
                NleFormat::PremierePro,
                TrackKind::Video,
                "AE.Chromatic Aberration",
                "Chromatic Aberration",
            )
            .is_none()
        );
        assert!(
            find_catalog_rule_for_source_and_kind(
                catalog,
                NleFormat::PremierePro,
                TrackKind::Video,
                "AE.Gaussian Sharpen",
                "Gaussian Sharpen",
            )
            .is_none()
        );
        // Non-Avid "Color Correction" must NOT match Avid's NativeAutomatic rule
        let non_avid_cc = find_catalog_rule_for_source_and_kind(
            catalog,
            NleFormat::PremierePro,
            TrackKind::Video,
            "AE.ThirdParty.ColorCorrection",
            "Color Correction",
        );
        assert!(
            non_avid_cc.is_none_or(|r| r.fidelity != MappingFidelity::NativeAutomatic)
        );
    }

    #[test]
    fn kdenlive_target_preserves_motion_transform_natively() {
        let mut clip = Clip {
            id: "c1".into(),
            name: "A001.mov".into(),
            start_frame: 0,
            end_frame: 100,
            ..Default::default()
        };
        clip.motion.scale = 135.0;
        clip.motion.position_x = 0.42;
        clip.motion.rotation = 12.5;
        clip.motion.flip_h = true;
        clip.effects.push(EffectInstance {
            id: "e-motion".into(),
            match_name: "AE.ADBE Motion".into(),
            display_name: "Motion".into(),
            category: EffectCategory::Transform,
            media_kind: TrackKind::Video,
            enabled: true,
            is_intrinsic: false,
            is_animated: false,
            parameters: Vec::new(),
            masks: Vec::new(),
        });

        let mut project = Project {
            name: "KdenliveMotion".into(),
            source_format: NleFormat::PremierePro,
            sequences: vec![Sequence {
                id: "s1".into(),
                name: "Main".into(),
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
                    clips: vec![clip],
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

        let plan = analyze_project_effects(&project, &[], NleFormat::Kdenlive);
        let motion_group = plan
            .effects
            .iter()
            .find(|g| g.key == "ae.adbe motion")
            .expect("motion group present");
        assert_eq!(motion_group.fidelity, MappingFidelity::NativeAutomatic);
        assert_eq!(motion_group.default_action, MappingAction::NativeConvert);

        let summary = apply_effect_decisions(
            &mut project,
            &plan,
            &UserEffectDecisions::default(),
            true,
        );
        assert!(!summary.disable_motion_native);
        let out_motion = &project.sequences[0].video_tracks[0].clips[0].motion;
        assert!((out_motion.scale - 135.0).abs() < 1e-6);
        assert!((out_motion.position_x - 0.42).abs() < 1e-6);
        assert!((out_motion.rotation - 12.5).abs() < 1e-6);
        assert!(out_motion.flip_h);
    }

    #[test]
    fn map_to_equivalent_preserves_disabled_bypass_state() {
        let clip = Clip {
            id: "c1".into(),
            name: "A001.mov".into(),
            start_frame: 0,
            end_frame: 100,
            effects: vec![
                EffectInstance {
                    id: "e1".into(),
                    match_name: "AE.ADBE Gaussian Blur 2".into(),
                    display_name: "Gaussian Blur".into(),
                    category: EffectCategory::Blur,
                    media_kind: TrackKind::Video,
                    enabled: false,
                    is_intrinsic: false,
                    is_animated: false,
                    parameters: Vec::new(),
                    masks: Vec::new(),
                },
                EffectInstance {
                    id: "e2".into(),
                    match_name: "AE.Vendor.CustomFx".into(),
                    display_name: "CustomFx".into(),
                    category: EffectCategory::Other,
                    media_kind: TrackKind::Video,
                    enabled: false,
                    is_intrinsic: false,
                    is_animated: false,
                    parameters: Vec::new(),
                    masks: Vec::new(),
                },
            ],
            ..Default::default()
        };

        let mut project = Project {
            name: "BypassPreserve".into(),
            source_format: NleFormat::PremierePro,
            sequences: vec![Sequence {
                id: "s1".into(),
                name: "Main".into(),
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
                    clips: vec![clip],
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

        let plan = analyze_project_effects(&project, &[], NleFormat::DaVinciResolve);
        let mut decisions = UserEffectDecisions::default();
        decisions.actions.insert(
            "ae.vendor.customfx".into(),
            MappingAction::MapToEquivalent {
                target_effect_id: "plugin.resolve.ofx:com.vendor.CustomFx".into(),
                target_display_name: "CustomFx OFX".into(),
                add_review_marker: false,
            },
        );
        apply_effect_decisions(&mut project, &plan, &decisions, true);

        let effects = &project.sequences[0].video_tracks[0].clips[0].effects;
        assert_eq!(effects.len(), 2);
        assert_eq!(
            effects[0].match_name,
            "com.blackmagicdesign.resolvefx.gaussianblur"
        );
        assert!(
            !effects[0].enabled,
            "builtin mapped effect must stay bypassed"
        );
        assert_eq!(effects[1].match_name, "com.vendor.CustomFx");
        assert!(
            !effects[1].enabled,
            "plugin mapped effect must stay bypassed"
        );
    }

    #[test]
    fn apply_effect_decisions_matches_mixed_case_user_keys() {
        let mut project = Project {
            sequences: vec![Sequence {
                id: "s-case".into(),
                name: "CaseSeq".into(),
                kind: SequenceKind::Timeline,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                duration_frames: 50,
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
                        id: "c1".into(),
                        name: "Shot.mov".into(),
                        start_frame: 0,
                        end_frame: 50,
                        effects: vec![EffectInstance {
                            id: "e1".into(),
                            match_name: "AE.Vendor.MixedCaseFX".into(),
                            display_name: "MixedCaseFX".into(),
                            category: EffectCategory::Other,
                            media_kind: TrackKind::Video,
                            enabled: true,
                            is_intrinsic: false,
                            is_animated: false,
                            parameters: Vec::new(),
                            masks: Vec::new(),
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

        let plan = analyze_project_effects(&project, &[], NleFormat::DaVinciResolve);
        let mut decisions = UserEffectDecisions::default();
        // Deliberately mixed-case key in user decisions map
        decisions
            .actions
            .insert("AE.Vendor.MixedCaseFX".into(), MappingAction::Skip);
        let summary = apply_effect_decisions(&mut project, &plan, &decisions, true);
        assert_eq!(summary.markers_injected, 0);
        assert!(
            summary.messages.iter().any(|m| m.code == "FX_SKIPPED"),
            "expected FX_SKIPPED for mixed-case decision key, got: {:?}",
            summary.messages
        );
        assert!(
            project.sequences[0].video_tracks[0].clips[0]
                .effects
                .is_empty(),
            "skipped effect should be removed from clip.effects so downstream writers don't emit it"
        );
    }

    #[test]
    fn third_party_detection_and_cross_nle_premiere_fallback_work() {
        // Built-in FCP .moef is NOT third-party; user Motion template IS third-party
        assert!(!is_likely_third_party_effect(
            "fcp..../Effects.localized/Blur.localized/Gaussian.localized/Gaussian.moef"
        ));
        assert!(is_likely_third_party_effect(
            "fcp.../Users/me/Movies/Motion Templates.localized/Effects.localized/Custom/Custom.moef"
        ));
        // Resolve reverse-DNS third-party OFX IS third-party; built-in Blackmagic OFX is NOT
        assert!(is_likely_third_party_effect("com.borisfx.BCCGaussianBlur"));
        assert!(is_likely_third_party_effect(
            "me.aagedal.ofx.MultiLayerAnonymizer"
        ));
        assert!(!is_likely_third_party_effect(
            "com.blackmagicdesign.resolvefx.gaussianblur"
        ));

        // OTIO Gaussian Blur targeting Premiere Pro should map to premiere.gaussian_blur (not Unmapped)
        let catalog = builtin_effect_catalog_ref();
        let rule = find_catalog_rule_for_conversion(
            catalog,
            NleFormat::OpenTimelineIo,
            NleFormat::PremierePro,
            TrackKind::Video,
            false,
            "Gaussian Blur",
            "Gaussian Blur",
        )
        .expect("fallback rule");
        assert!(rule.targets.iter().any(|t| {
            t.target_nle == NleFormat::PremierePro && t.id == "premiere.gaussian_blur"
        }));
    }

    #[test]
    fn custom_mapping_rule_maps_premiere_whip_to_resolve_push_and_rewrites_transition() {
        let mut project = Project {
            source_format: NleFormat::PremierePro,
            ..Default::default()
        };
        project.sequences.push(Sequence {
            id: "s1".into(),
            name: "Edit".into(),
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
                clips: vec![],
                transitions: vec![Transition {
                    name: "Whip".into(),
                    effect_id: "AE.Impact_Whip".into(),
                    start_frame: 90,
                    end_frame: 110,
                    alignment: "center".into(),
                    ..Default::default()
                }],
                markers: vec![],
            }],
            audio_tracks: vec![],
            subtitle_tracks: vec![],
            audio_buses: vec![],
            markers: vec![],
            metadata: BTreeMap::new(),
        });

        let mut plan = analyze_project_effects(&project, &[], NleFormat::DaVinciResolve);
        assert_eq!(plan.unmapped_count, 1);

        let rules = vec![CustomMappingRule {
            id: "r1".into(),
            source_nle: NleFormat::PremierePro,
            target_nle: NleFormat::DaVinciResolve,
            is_transition: true,
            source_pattern: "Whip".into(),
            action: MappingAction::MapToEquivalent {
                target_effect_id: "Push".into(),
                target_display_name: "Push (Enable Motion Blur)".into(),
                add_review_marker: true,
            },
            note: "Enable Motion Blur in Resolve Inspector".into(),
        }];

        let matched = apply_custom_mapping_rules(&mut plan, &rules);
        assert!(matched.contains("ae.impact_whip"));
        assert_eq!(plan.unmapped_count, 0);
        assert_eq!(plan.needs_user_review_count, 1);

        let summary =
            apply_effect_decisions(&mut project, &plan, &UserEffectDecisions::default(), true);
        let tr = &project.sequences[0].video_tracks[0].transitions[0];
        assert_eq!(tr.effect_id, "Push");
        assert_eq!(tr.name, "Push (Enable Motion Blur)");
        assert_eq!(summary.markers_injected, 1);
        assert!(summary.messages.iter().any(|m| m.code == "TR_MAPPED"));
    }

    #[test]
    fn clip_blur_effects_are_not_reclassified_as_transitions() {
        let mut pr_project = Project {
            source_format: NleFormat::PremierePro,
            ..Default::default()
        };
        pr_project.sequences.push(Sequence {
            id: "s-pr".into(),
            name: "Edit".into(),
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
                clips: vec![Clip {
                    id: "c1".into(),
                    name: "Shot.mov".into(),
                    start_frame: 0,
                    end_frame: 100,
                    effects: vec![EffectInstance {
                        id: "e1".into(),
                        match_name: "AE.ADBE Camera Lens Blur".into(),
                        display_name: "Camera Lens Blur".into(),
                        category: EffectCategory::Blur,
                        media_kind: TrackKind::Video,
                        enabled: true,
                        is_intrinsic: false,
                        is_animated: false,
                        parameters: vec![],
                        masks: vec![],
                    }],
                    ..Default::default()
                }],
                ..Default::default()
            }],
            audio_tracks: vec![],
            subtitle_tracks: vec![],
            audio_buses: vec![],
            markers: vec![],
            metadata: BTreeMap::new(),
        });

        let pr_plan = analyze_project_effects(&pr_project, &[], NleFormat::DaVinciResolve);
        let clb = pr_plan
            .effects
            .iter()
            .find(|e| e.key == "ae.adbe camera lens blur")
            .expect("Camera Lens Blur group");
        assert_ne!(clb.category, EffectCategory::Transition);
        assert_eq!(clb.category, EffectCategory::Blur);

        let mut dr_project = Project {
            source_format: NleFormat::DaVinciResolve,
            ..Default::default()
        };
        dr_project.sequences.push(Sequence {
            id: "s-dr".into(),
            name: "Edit".into(),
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
                clips: vec![Clip {
                    id: "c1".into(),
                    name: "Shot.mov".into(),
                    start_frame: 0,
                    end_frame: 100,
                    effects: vec![
                        EffectInstance {
                            id: "e1".into(),
                            match_name: "com.blackmagicdesign.resolvefx.lensblur".into(),
                            display_name: "Lens Blur".into(),
                            category: EffectCategory::Blur,
                            media_kind: TrackKind::Video,
                            enabled: true,
                            is_intrinsic: false,
                            is_animated: false,
                            parameters: vec![],
                            masks: vec![],
                        },
                        EffectInstance {
                            id: "e2".into(),
                            match_name: "com.blackmagicdesign.resolvefx.zoomblur".into(),
                            display_name: "Zoom Blur".into(),
                            category: EffectCategory::Blur,
                            media_kind: TrackKind::Video,
                            enabled: true,
                            is_intrinsic: false,
                            is_animated: false,
                            parameters: vec![],
                            masks: vec![],
                        },
                    ],
                    ..Default::default()
                }],
                ..Default::default()
            }],
            audio_tracks: vec![],
            subtitle_tracks: vec![],
            audio_buses: vec![],
            markers: vec![],
            metadata: BTreeMap::new(),
        });

        let dr_plan = analyze_project_effects(&dr_project, &[], NleFormat::PremierePro);
        for key in [
            "com.blackmagicdesign.resolvefx.lensblur",
            "com.blackmagicdesign.resolvefx.zoomblur",
        ] {
            let fx = dr_plan
                .effects
                .iter()
                .find(|e| e.key == key)
                .unwrap_or_else(|| panic!("expected group {key}"));
            assert_ne!(fx.category, EffectCategory::Transition);
            assert_eq!(fx.category, EffectCategory::Blur);
        }
    }

    #[test]
    fn standard_native_transition_filter_is_narrow_and_overridable() {
        // Known standard native transitions
        assert!(is_standard_native_transition("AE.ADBE Cross Dissolve", "Cross Dissolve"));
        assert!(is_standard_native_transition("AE.AE_Impact_Dissolve", "Cross Dissolve"));
        assert!(is_standard_native_transition("AE.AE_Impact_Linear_Wipe", "Linear Wipe"));
        assert!(is_standard_native_transition("AE.AE_Impact_Push", "Push"));
        assert!(is_standard_native_transition("AE.ADBE Slide", "Slide"));
        assert!(is_standard_native_transition("Edge Wipe", "Edge Wipe"));
        assert!(is_standard_native_transition("Dip to Black", "Dip to Black"));
        assert!(is_standard_native_transition("Constant Power", "Constant Power"));
        assert!(is_standard_native_transition("Exponential Fade", "Exponential Fade"));
        assert!(is_standard_native_transition("Cross Zoom", "Cross Zoom"));
        assert!(is_standard_native_transition(
            "Cross Dissolve (FFVideoTransition:FFCrossDissolve)",
            "Cross Dissolve"
        ));

        // Non-standard / third-party / Fusion transitions must NOT be swallowed
        assert!(!is_standard_native_transition("AE.Impact_Radial_Wipe", "Radial Wipe"));
        assert!(!is_standard_native_transition("AE.Impact_Radial_Wipe", "Wipe"));
        assert!(!is_standard_native_transition("Clock Wipe", "Clock Wipe"));
        assert!(!is_standard_native_transition("Star Wipe", "Star Wipe"));
        assert!(!is_standard_native_transition("BCC Swish Push", "BCC Swish Push"));
        assert!(!is_standard_native_transition("Whip Push", "Whip Push"));
        assert!(!is_standard_native_transition(
            "Templates/Edit/Transitions/Slide Right",
            "Slide Right"
        ));
        assert!(!is_standard_native_transition("AE.Impact_Whip", "Whip"));
        assert!(!is_standard_native_transition("AE.AE_Impact_Zoom_Blur", "Zoom Blur"));
        assert!(!is_standard_native_transition("AE.AE_Impact_Lens_Blur", "Lens Blur"));

        // Custom rule overriding a standard native transition ("Cross Dissolve")
        let mut project = Project {
            source_format: NleFormat::PremierePro,
            ..Default::default()
        };
        project.sequences.push(Sequence {
            id: "s1".into(),
            name: "Edit".into(),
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
                transitions: vec![
                    Transition {
                        name: "Cross Dissolve".into(),
                        effect_id: "AE.ADBE Cross Dissolve".into(),
                        start_frame: 40,
                        end_frame: 60,
                        alignment: "center".into(),
                        ..Default::default()
                    },
                    Transition {
                        name: "Push".into(),
                        effect_id: "AE.AE_Impact_Push".into(),
                        start_frame: 90,
                        end_frame: 110,
                        alignment: "center".into(),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            }],
            audio_tracks: vec![],
            subtitle_tracks: vec![],
            audio_buses: vec![],
            markers: vec![],
            metadata: BTreeMap::new(),
        });

        let mut plan = analyze_project_effects(&project, &[], NleFormat::DaVinciResolve);
        assert!(plan.effects.is_empty());

        let rules = vec![CustomMappingRule {
            id: "r-cd".into(),
            source_nle: NleFormat::PremierePro,
            target_nle: NleFormat::DaVinciResolve,
            is_transition: true,
            source_pattern: "Cross Dissolve".into(),
            action: MappingAction::MapToEquivalent {
                target_effect_id: "Dip To Color Dissolve".into(),
                target_display_name: "Video Transitions → Dip To Color Dissolve".into(),
                add_review_marker: true,
            },
            note: "Use Dip instead of Cross Dissolve".into(),
        }];
        let matched = apply_custom_mapping_rules(&mut plan, &rules);
        assert!(matched.contains("cross dissolve"));
        assert_eq!(plan.needs_user_review_count, 1);

        // Also override "Push" directly via explicit UserEffectDecisions
        let mut decisions = UserEffectDecisions::default();
        decisions
            .actions
            .insert("ae.ae_impact_push".into(), MappingAction::Skip);

        apply_effect_decisions(&mut project, &plan, &decisions, true);
        let trs = &project.sequences[0].video_tracks[0].transitions;
        assert_eq!(trs.len(), 1, "Push should have been skipped by explicit decision");
        assert_eq!(trs[0].effect_id, "Dip To Color Dissolve");
        assert_eq!(trs[0].name, "Dip To Color Dissolve");
        assert!(!trs[0].name.contains('→'));
    }

    #[test]
    fn transition_mapping_translates_synthetic_ids_and_strips_breadcrumbs() {
        let mut project = Project {
            source_format: NleFormat::PremierePro,
            ..Default::default()
        };
        project.sequences.push(Sequence {
            id: "s1".into(),
            name: "Edit".into(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 300,
            start_tc_frame: 0,
            mark_in: None,
            mark_out: None,
            video_tracks: vec![Track {
                index: 1,
                kind: TrackKind::Video,
                name: "V1".into(),
                transitions: vec![
                    Transition {
                        name: "Zoom Blur".into(),
                        effect_id: "AE.AE_Impact_Zoom_Blur".into(),
                        start_frame: 40,
                        end_frame: 60,
                        alignment: "center".into(),
                        ..Default::default()
                    },
                    Transition {
                        name: "Lens Blur".into(),
                        effect_id: "AE.AE_Impact_Lens_Blur".into(),
                        start_frame: 100,
                        end_frame: 120,
                        alignment: "center".into(),
                        ..Default::default()
                    },
                    Transition {
                        name: "Morph Cut".into(),
                        effect_id: "AE.ADBE Morph Cut".into(),
                        start_frame: 160,
                        end_frame: 180,
                        alignment: "center".into(),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            }],
            audio_tracks: vec![],
            subtitle_tracks: vec![],
            audio_buses: vec![],
            markers: vec![],
            metadata: BTreeMap::new(),
        });

        let plan = analyze_project_effects(&project, &[], NleFormat::DaVinciResolve);
        apply_effect_decisions(&mut project, &plan, &UserEffectDecisions::default(), true);
        let trs = &project.sequences[0].video_tracks[0].transitions;
        assert_eq!(trs[0].name, "Zoom Blur");
        assert_eq!(trs[0].effect_id, "Templates/Edit/Transitions/Zoom Blur");
        assert_eq!(trs[1].name, "Blur Dissolve");
        assert_eq!(trs[1].effect_id, "Blur Dissolve");
        assert_eq!(trs[2].name, "Smooth Cut");
        assert_eq!(trs[2].effect_id, "Smooth Cut");
        for tr in trs {
            assert!(!tr.name.contains('→'), "breadcrumb leaked into tr.name: {}", tr.name);
        }
    }

    #[test]
    fn custom_rule_boundary_matching_premiere_2026_allowlist_and_fidelity_sync() {
        // Premiere 2026 built-ins are NOT third-party plugins
        for builtin_id in [
            "AE.ADBE_Noise_FX",
            "AE.Impact_Vignette_FX",
            "AE.AE_Impact_Zoom_Blur",
            "AE.AE_Impact_Lens_Blur",
            "AE.Impact_Blur_FX",
            "AE.Impact_Mosaic_FX",
        ] {
            assert!(
                !is_likely_third_party_effect(builtin_id),
                "{builtin_id} should be recognized as a Premiere 2026 built-in"
            );
        }

        // Tight boundary matching: "noise" must NOT match Noise Reduction / VR De-Noise / DeNoise
        let noise_rule = CustomMappingRule {
            id: "r-noise".into(),
            source_nle: NleFormat::PremierePro,
            target_nle: NleFormat::DaVinciResolve,
            is_transition: false,
            source_pattern: "noise".into(),
            action: MappingAction::Skip,
            note: String::new(),
        };
        assert!(noise_rule.matches_group("ae.adbe_noise_fx", "AE.ADBE_Noise_FX", "Noise"));
        assert!(!noise_rule.matches_group(
            "fcp.noise reduction:henoisereduction",
            "fcp.Noise Reduction:HENoiseReduction",
            "Noise Reduction"
        ));
        assert!(!noise_rule.matches_group(
            "ae.adbe vr de-noise",
            "AE.ADBE VR De-Noise",
            "VR De-Noise"
        ));
        assert!(!noise_rule.matches_group("ae.adbe denoise", "AE.ADBE DeNoise", "DeNoise"));

        // Real patterns still match cleanly
        let whip_rule = CustomMappingRule {
            id: "r-whip".into(),
            source_nle: NleFormat::PremierePro,
            target_nle: NleFormat::DaVinciResolve,
            is_transition: true,
            source_pattern: "whip".into(),
            action: MappingAction::Skip,
            note: String::new(),
        };
        assert!(whip_rule.matches_group("ae.impact_whip", "AE.Impact_Whip", "Film Impact Whip"));
        assert!(!whip_rule.matches_group("whip push", "Whip Push", "Whip Push"));

        let gblur_rule = CustomMappingRule {
            id: "r-gb".into(),
            source_nle: NleFormat::PremierePro,
            target_nle: NleFormat::DaVinciResolve,
            is_transition: false,
            source_pattern: "gaussian blur".into(),
            action: MappingAction::Skip,
            note: String::new(),
        };
        assert!(gblur_rule.matches_group(
            "ae.adbe gaussian blur 2",
            "AE.ADBE Gaussian Blur 2",
            "Gaussian Blur"
        ));

        // Fidelity & counter sync across all MappingAction variants in apply_custom_mapping_rules
        let mut plan = EffectMappingPlan {
            source_format: NleFormat::PremierePro,
            target_format: NleFormat::DaVinciResolve,
            selected_sequence_ids: vec![],
            effects: vec![
                DetectedEffectGroup {
                    key: "ae.vendor.fx_native".into(),
                    match_name: "AE.Vendor.FxNative".into(),
                    display_name: "FxNative".into(),
                    category: EffectCategory::Other,
                    media_kind: TrackKind::Video,
                    clip_count: 1,
                    sample_clips: vec![],
                    has_keyframes: false,
                    fidelity: MappingFidelity::Unmapped,
                    notes: String::new(),
                    available_targets: vec![],
                    default_action: MappingAction::PlaceMarkerOnly,
                },
                DetectedEffectGroup {
                    key: "ae.vendor.fx_skip".into(),
                    match_name: "AE.Vendor.FxSkip".into(),
                    display_name: "FxSkip".into(),
                    category: EffectCategory::Other,
                    media_kind: TrackKind::Video,
                    clip_count: 1,
                    sample_clips: vec![],
                    has_keyframes: false,
                    fidelity: MappingFidelity::Unmapped,
                    notes: String::new(),
                    available_targets: vec![],
                    default_action: MappingAction::PlaceMarkerOnly,
                },
                DetectedEffectGroup {
                    key: "ae.vendor.fx_marker_empty".into(),
                    match_name: "AE.Vendor.FxMarkerEmpty".into(),
                    display_name: "FxMarkerEmpty".into(),
                    category: EffectCategory::Other,
                    media_kind: TrackKind::Video,
                    clip_count: 1,
                    sample_clips: vec![],
                    has_keyframes: false,
                    fidelity: MappingFidelity::AskUserSuggested,
                    notes: String::new(),
                    available_targets: vec![],
                    default_action: MappingAction::Skip,
                },
                DetectedEffectGroup {
                    key: "ae.vendor.fx_marker_targets".into(),
                    match_name: "AE.Vendor.FxMarkerTargets".into(),
                    display_name: "FxMarkerTargets".into(),
                    category: EffectCategory::Other,
                    media_kind: TrackKind::Video,
                    clip_count: 1,
                    sample_clips: vec![],
                    has_keyframes: false,
                    fidelity: MappingFidelity::NativeAutomatic,
                    notes: String::new(),
                    available_targets: vec![TargetEffectOption {
                        id: "resolve.ofx.gaussian_blur".into(),
                        display_name: "Gaussian Blur".into(),
                        target_nle: NleFormat::DaVinciResolve,
                        category: EffectCategory::Blur,
                        studio_only: false,
                        notes: String::new(),
                    }],
                    default_action: MappingAction::NativeConvert,
                },
            ],
            native_auto_count: 1,
            needs_user_review_count: 1,
            unmapped_count: 2,
        };

        let rules = vec![
            CustomMappingRule {
                id: "r1".into(),
                source_nle: NleFormat::PremierePro,
                target_nle: NleFormat::DaVinciResolve,
                is_transition: false,
                source_pattern: "AE.Vendor.FxNative".into(),
                action: MappingAction::NativeConvert,
                note: String::new(),
            },
            CustomMappingRule {
                id: "r2".into(),
                source_nle: NleFormat::PremierePro,
                target_nle: NleFormat::DaVinciResolve,
                is_transition: false,
                source_pattern: "AE.Vendor.FxSkip".into(),
                action: MappingAction::Skip,
                note: String::new(),
            },
            CustomMappingRule {
                id: "r3".into(),
                source_nle: NleFormat::PremierePro,
                target_nle: NleFormat::DaVinciResolve,
                is_transition: false,
                source_pattern: "AE.Vendor.FxMarkerEmpty".into(),
                action: MappingAction::PlaceMarkerOnly,
                note: String::new(),
            },
            CustomMappingRule {
                id: "r4".into(),
                source_nle: NleFormat::PremierePro,
                target_nle: NleFormat::DaVinciResolve,
                is_transition: false,
                source_pattern: "AE.Vendor.FxMarkerTargets".into(),
                action: MappingAction::PlaceMarkerOnly,
                note: String::new(),
            },
        ];

        apply_custom_mapping_rules(&mut plan, &rules);
        assert_eq!(plan.effects[0].fidelity, MappingFidelity::NativeAutomatic);
        assert_eq!(plan.effects[1].fidelity, MappingFidelity::AskUserSuggested);
        assert_eq!(plan.effects[2].fidelity, MappingFidelity::Unmapped);
        assert_eq!(plan.effects[3].fidelity, MappingFidelity::AskUserSuggested);
        assert_eq!(plan.native_auto_count, 1);
        assert_eq!(plan.needs_user_review_count, 2);
        assert_eq!(plan.unmapped_count, 1);
    }

    #[test]
    fn clip_effects_and_transitions_with_same_key_stay_isolated() {
        let mut proj = Project {
            name: "CollisionTest".into(),
            source_format: NleFormat::CapCut,
            sequences: vec![Sequence {
                id: "s1".into(),
                name: "Main".into(),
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
                    name: "V1".into(),
                    kind: TrackKind::Video,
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
                        name: "Shot1".into(),
                        start_frame: 0,
                        end_frame: 100,
                        effects: vec![EffectInstance {
                            id: "fx1".into(),
                            display_name: "Zoom Blur".into(),
                            match_name: "Zoom Blur".into(),
                            category: EffectCategory::Blur,
                            media_kind: TrackKind::Video,
                            enabled: true,
                            is_intrinsic: false,
                            is_animated: false,
                            parameters: Vec::new(),
                            masks: Vec::new(),
                        }],
                        ..Default::default()
                    }],
                    transitions: vec![Transition {
                        name: "Zoom Blur".into(),
                        effect_id: "Zoom Blur".into(),
                        start_frame: 40,
                        end_frame: 60,
                        alignment: "center".into(),
                        parameters: BTreeMap::new(),
                    }],
                    markers: Vec::new(),
                }],
                audio_tracks: Vec::new(),
                subtitle_tracks: Vec::new(),
                audio_buses: Vec::new(),
                markers: Vec::new(),
                metadata: Default::default(),
            }],
            ..Default::default()
        };

        let plan = analyze_project_effects(&proj, &[], NleFormat::DaVinciResolve);
        let fx_group = plan
            .effects
            .iter()
            .find(|g| g.category != EffectCategory::Transition && g.match_name == "Zoom Blur")
            .expect("clip effect group must exist");
        let tr_group = plan
            .effects
            .iter()
            .find(|g| g.category == EffectCategory::Transition && g.match_name == "Zoom Blur")
            .expect("transition group must exist separately from clip effect");
        assert_ne!(fx_group.key, tr_group.key);

        let mut decisions = UserEffectDecisions::default();
        decisions
            .actions
            .insert(fx_group.key.clone(), MappingAction::Skip);
        decisions
            .actions
            .insert(tr_group.key.clone(), MappingAction::NativeConvert);

        apply_effect_decisions(&mut proj, &plan, &decisions, false);
        assert!(proj.sequences[0].video_tracks[0].clips[0].effects.is_empty());
        assert_eq!(proj.sequences[0].video_tracks[0].transitions.len(), 1);
    }

    #[test]
    fn synthesized_standard_transition_rule_disambiguates_clip_effect_key_and_extreme_bounds() {
        let mut proj = Project {
            source_format: NleFormat::PremierePro,
            sequences: vec![Sequence {
                id: "s1".into(),
                name: "Seq".into(),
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
                        name: "ClipA".into(),
                        start_frame: 0,
                        end_frame: 100,
                        effects: vec![EffectInstance {
                            id: "fx1".into(),
                            display_name: "Push".into(),
                            match_name: "Push".into(),
                            category: EffectCategory::Distort,
                            media_kind: TrackKind::Video,
                            enabled: true,
                            is_intrinsic: false,
                            is_animated: false,
                            parameters: Vec::new(),
                            masks: Vec::new(),
                        }],
                        ..Default::default()
                    }],
                    transitions: vec![Transition {
                        name: "Push".into(),
                        effect_id: "Push".into(),
                        start_frame: i64::MIN,
                        end_frame: 10,
                        alignment: "center".into(),
                        parameters: BTreeMap::new(),
                    }],
                    markers: Vec::new(),
                }],
                audio_tracks: Vec::new(),
                subtitle_tracks: Vec::new(),
                audio_buses: Vec::new(),
                markers: Vec::new(),
                metadata: Default::default(),
            }],
            ..Default::default()
        };

        let mut plan = analyze_project_effects(&proj, &[], NleFormat::DaVinciResolve);
        let rules = vec![CustomMappingRule {
            id: "r1".into(),
            source_nle: NleFormat::PremierePro,
            target_nle: NleFormat::DaVinciResolve,
            is_transition: true,
            source_pattern: "Push".into(),
            action: MappingAction::PlaceMarkerOnly,
            note: String::new(),
        }];
        apply_custom_mapping_rules(&mut plan, &rules);

        let fx_group = plan
            .effects
            .iter()
            .find(|g| g.category != EffectCategory::Transition && g.match_name == "Push")
            .expect("clip effect group must exist");
        let tr_group = plan
            .effects
            .iter()
            .find(|g| g.category == EffectCategory::Transition && g.match_name == "Push")
            .expect("synthesized transition group must exist");
        assert_ne!(fx_group.key, tr_group.key);
        assert_eq!(tr_group.key, "transition:push");

        let mut decisions = UserEffectDecisions::default();
        decisions
            .actions
            .insert(fx_group.key.clone(), MappingAction::Skip);
        decisions
            .actions
            .insert(tr_group.key.clone(), tr_group.default_action.clone());
        // Must not panic on i64::MIN..10 transition duration subtraction
        apply_effect_decisions(&mut proj, &plan, &decisions, true);
        assert!(proj.sequences[0].video_tracks[0].clips[0].effects.is_empty());
        assert_eq!(proj.sequences[0].markers.len(), 1);
        assert_eq!(proj.sequences[0].markers[0].duration_frames, i64::MAX);
    }

    #[test]
    fn premiere_and_filmcraft_sharpen_map_to_openshot_sharpen() {
        for (source_nle, match_name) in [
            (NleFormat::PremierePro, "AE.ADBE Sharpen"),
            (NleFormat::PremierePro, "AE.ADBE Unsharp Mask"),
            (NleFormat::FilmCraft, "fc.sharpen"),
        ] {
            let proj = Project {
                name: "SharpenTest".into(),
                source_format: source_nle,
                sequences: vec![Sequence {
                    id: "s1".into(),
                    name: "Main".into(),
                    kind: SequenceKind::Timeline,
                    width: 1920,
                    height: 1080,
                    frame_rate: Rational::FPS_25,
                    duration_frames: 50,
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
                            id: "c1".into(),
                            name: "Clip".into(),
                            start_frame: 0,
                            end_frame: 50,
                            source_in_frame: 0,
                            source_out_frame: 50,
                            source_fps: Rational::FPS_25,
                            enabled: true,
                            effects: vec![EffectInstance {
                                id: "fx1".into(),
                                display_name: "Sharpen".into(),
                                match_name: match_name.into(),
                                category: EffectCategory::Stylize,
                                media_kind: TrackKind::Video,
                                enabled: true,
                                is_intrinsic: false,
                                is_animated: false,
                                parameters: Vec::new(),
                                masks: Vec::new(),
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
                    metadata: Default::default(),
                }],
                ..Default::default()
            };
            let plan = analyze_project_effects(&proj, &[], NleFormat::OpenShot);
            assert_eq!(plan.effects.len(), 1, "source={source_nle:?} match={match_name}");
            assert!(
                plan.effects[0]
                    .available_targets
                    .iter()
                    .any(|t| t.id == "openshot.Sharpen"),
                "expected openshot.Sharpen target for {source_nle:?} / {match_name}"
            );
        }
    }
}

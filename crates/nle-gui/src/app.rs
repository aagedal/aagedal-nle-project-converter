use crate::about::open_about_window;
use crate::actions::{
    ApplyRecommendedEffects, CONVERT_KEYSTROKE, CloseProject, CloseWindow, ConvertProject,
    CopyConversionLog, DeselectAllSequences, DismissOverlay, LoadDemoProject, LoadEffectPreset,
    MinimizeWindow, OPEN_CAPCUT_KEYSTROKE, OPEN_PROJECT_KEYSTROKE, OpenCapCutProjects, OpenProject,
    OpenProjectFolder, OpenSettings, OpenShortcuts, RevealOutput, SETTINGS_KEYSTROKE,
    SaveEffectPreset, SelectAllSequences, SelectNonEmptySequences, ZoomWindow,
};
use crate::assets;
use crate::backend::{self, LoadedInput, LoadedPremiereProduction, LoadedProject, SUPPORTED_TARGETS};
use crate::settings::{AppSettings, AppSettingsGlobal, DefaultEffectPolicy};
use crate::settings_view::{SettingsSection, SettingsView, SettingsViewEvent};
use crate::terminology::{
    open_terminology_window, sequence_pair_callout, sequence_term, sequence_term_plural,
};
use crate::theme::{self, PillTone};
use gpui_kit::{
    component::{
        ActiveTheme as _, Disableable as _, Icon, IconName, IndexPath, Selectable as _,
        Sizable as _, TitleBar, VirtualListScrollHandle,
        button::{Button, ButtonVariants as _},
        checkbox::Checkbox,
        h_flex,
        input::{Input, InputState},
        kbd::Kbd,
        scroll::{ScrollableElement as _, Scrollbar, ScrollbarMode},
        select::{Select, SelectEvent, SelectItem, SelectState},
        tooltip::Tooltip,
        v_flex, v_virtual_list,
    },
    prelude::FluentBuilder as _,
    *,
};
use nle_core::{
    ConversionOptions, ConversionReport, EffectCategory, NleFormat, PathRelinkRule, RelinkTarget,
    SequenceKind, Severity,
};
use nle_effects::{
    CrossNlePluginSummary, CustomMappingRule, DetectedEffectGroup, EffectMappingPreset,
    InstalledPluginRegistry, MappingAction, MappingFidelity, UserEffectDecisions,
    analyze_project_effects, apply_custom_mapping_rules,
};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ActivePage {
    Converter,
    Settings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BulkEffectMode {
    Recommended,
    MarkerOnly,
    SkipAll,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EffectFilter {
    All,
    NeedsReview,
    Unmapped,
    Native,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum SequenceSortOrder {
    #[default]
    ProjectOrder,
    DurationDesc,
    DurationAsc,
}

impl SequenceSortOrder {
    const fn next(self) -> Self {
        match self {
            Self::ProjectOrder => Self::DurationDesc,
            Self::DurationDesc => Self::DurationAsc,
            Self::DurationAsc => Self::ProjectOrder,
        }
    }

    const fn button_label(self) -> &'static str {
        match self {
            Self::ProjectOrder => "Duration ↕",
            Self::DurationDesc => "Duration ↓",
            Self::DurationAsc => "Duration ↑",
        }
    }

    const fn tooltip(self) -> &'static str {
        match self {
            Self::ProjectOrder => "Sort by duration (click for longest first)",
            Self::DurationDesc => "Sorted by longest duration first (click for shortest first)",
            Self::DurationAsc => "Sorted by shortest duration first (click for project order)",
        }
    }
}

fn sequence_frame_rate(
    seq: &nle_core::SequenceSummary,
    project_seq: Option<&nle_core::Sequence>,
) -> nle_core::Rational {
    if let Some(ps) = project_seq
        && ps.id == seq.id
        && ps.frame_rate.num > 0
        && ps.frame_rate.den > 0
    {
        return ps.frame_rate;
    }
    seq.fps_label
        .trim()
        .parse::<f64>()
        .map(nle_core::Rational::from_fps_approx)
        .unwrap_or(nle_core::Rational::FPS_30)
}

fn compare_sequence_durations(
    frames_a: i64,
    fps_a: nle_core::Rational,
    frames_b: i64,
    fps_b: nle_core::Rational,
) -> std::cmp::Ordering {
    let rate_a = if fps_a.num > 0 && fps_a.den > 0 {
        fps_a
    } else {
        nle_core::Rational::FPS_30
    };
    let rate_b = if fps_b.num > 0 && fps_b.den > 0 {
        fps_b
    } else {
        nle_core::Rational::FPS_30
    };
    let lhs = (frames_a as i128)
        .checked_mul(rate_a.den as i128)
        .and_then(|v| v.checked_mul(rate_b.num as i128));
    let rhs = (frames_b as i128)
        .checked_mul(rate_b.den as i128)
        .and_then(|v| v.checked_mul(rate_a.num as i128));
    match (lhs, rhs) {
        (Some(l), Some(r)) => l.cmp(&r),
        _ => {
            let sec_a = (frames_a as f64) * (rate_a.den as f64) / (rate_a.num as f64);
            let sec_b = (frames_b as f64) * (rate_b.den as f64) / (rate_b.num as f64);
            sec_a.total_cmp(&sec_b)
        }
    }
}

fn visible_sequence_indices(
    sequences: &[nle_core::SequenceSummary],
    project_sequences: &[nle_core::Sequence],
    query: &str,
    sort_order: SequenceSortOrder,
) -> Vec<usize> {
    let mut indices: Vec<usize> = sequences
        .iter()
        .enumerate()
        .filter(|(_, seq)| query.is_empty() || seq.name.to_ascii_lowercase().contains(query))
        .map(|(idx, _)| idx)
        .collect();

    if sort_order != SequenceSortOrder::ProjectOrder {
        indices.sort_by(|&a, &b| {
            let seq_a = &sequences[a];
            let seq_b = &sequences[b];
            let fps_a = sequence_frame_rate(seq_a, project_sequences.get(a));
            let fps_b = sequence_frame_rate(seq_b, project_sequences.get(b));
            let dur_ord = match sort_order {
                SequenceSortOrder::ProjectOrder => std::cmp::Ordering::Equal,
                SequenceSortOrder::DurationDesc => {
                    compare_sequence_durations(seq_b.duration_frames, fps_b, seq_a.duration_frames, fps_a)
                }
                SequenceSortOrder::DurationAsc => {
                    compare_sequence_durations(seq_a.duration_frames, fps_a, seq_b.duration_frames, fps_b)
                }
            };
            dur_ord.then_with(|| a.cmp(&b))
        });
    }

    indices
}

fn non_empty_sequence_ids(sequences: &[nle_core::SequenceSummary]) -> HashSet<String> {
    sequences
        .iter()
        .filter(|s| s.duration_frames > 0)
        .map(|s| s.id.clone())
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MediaStatusFilter {
    All,
    Linked,
    Missing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MediaLinkTab {
    HiRes,
    Proxies,
}

impl MediaLinkTab {
    const fn is_proxy(self) -> bool {
        matches!(self, Self::Proxies)
    }

    const fn default_target(self) -> RelinkTarget {
        match self {
            Self::HiRes => RelinkTarget::HiRes,
            Self::Proxies => RelinkTarget::Proxy,
        }
    }
}

#[derive(Clone)]
struct RelinkRow {
    from: Entity<InputState>,
    to: Entity<InputState>,
    target: RelinkTarget,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum MediaTimelineFilter {
    All,
    SelectedTimelines,
    Timeline(String),
    Unused,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct MediaLinkCacheKey {
    project_epoch: u64,
    verify_epoch: u64,
    media_verifying: bool,
    tab: MediaLinkTab,
    status_filter: MediaStatusFilter,
    timeline_filter: MediaTimelineFilter,
    selected_seq_ids: Vec<String>,
    search_query: String,
    rules: Vec<(String, String, RelinkTarget)>,
}

#[derive(Clone)]
struct CachedMediaLinkRow {
    media_idx: usize,
    row_height: Pixels,
    status_label: &'static str,
    status_tone: PillTone,
    name: SharedString,
    companion_badge: Option<(SharedString, PillTone, SharedString)>,
    res_fps: SharedString,
    usage_label: SharedString,
    usage_tooltip: SharedString,
    usage_tone: PillTone,
    orig_path_display: SharedString,
    rewritten_display: Option<(SharedString, SharedString, bool)>,
    can_locate: bool,
    locate_name: String,
    locate_old_path: String,
    locate_tip: &'static str,
    default_target: RelinkTarget,
}

struct MediaLinkCache {
    key: MediaLinkCacheKey,
    total_linked: usize,
    total_missing: usize,
    relinked_verified: usize,
    relink_matched: usize,
    relink_total: usize,
    scoped_total: usize,
    scoped_linked: usize,
    scoped_missing: usize,
    rows: Rc<Vec<CachedMediaLinkRow>>,
    item_sizes: Rc<Vec<Size<Pixels>>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct MediaTimelineItem {
    filter: MediaTimelineFilter,
    label: SharedString,
}

impl SelectItem for MediaTimelineItem {
    type Value = MediaTimelineFilter;

    fn title(&self) -> SharedString {
        self.label.clone()
    }

    fn value(&self) -> &Self::Value {
        &self.filter
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct TargetFormatItem {
    format: NleFormat,
    label: &'static str,
}

impl SelectItem for TargetFormatItem {
    type Value = NleFormat;

    fn title(&self) -> SharedString {
        SharedString::from(self.label)
    }

    fn value(&self) -> &Self::Value {
        &self.format
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PremiereVersionItem {
    version: u32,
    label: SharedString,
}

impl SelectItem for PremiereVersionItem {
    type Value = u32;

    fn title(&self) -> SharedString {
        self.label.clone()
    }

    fn value(&self) -> &Self::Value {
        &self.version
    }
}

fn premiere_version_items(current_version: Option<u32>) -> Vec<PremiereVersionItem> {
    let mut items = Vec::new();
    if let Some(cur) = current_version
        && nle_pipeline::release_for_project_version(cur).is_none()
    {
        items.push(PremiereVersionItem {
            version: cur,
            label: format!("Premiere v{cur} — Current").into(),
        });
    }
    for rel in nle_pipeline::premiere_releases().iter().rev() {
        let suffix = if current_version == Some(rel.project_version) {
            " — Current"
        } else {
            ""
        };
        items.push(PremiereVersionItem {
            version: rel.project_version,
            label: format!("Premiere {} (v{}){suffix}", rel.name, rel.project_version).into(),
        });
    }
    items
}

fn premiere_production_version_items(current_version: Option<u32>) -> Vec<PremiereVersionItem> {
    let mut items = Vec::new();
    if let Some(cur) = current_version
        && nle_pipeline::release_for_project_version(cur).is_none()
    {
        items.push(PremiereVersionItem {
            version: cur,
            label: format!("Premiere v{cur} — Current").into(),
        });
    }
    for rel in nle_pipeline::premiere_releases()
        .iter()
        .rev()
        .filter(|rel| rel.project_version >= nle_pipeline::PREMIERE_FIRST_PRODUCTION_VERSION)
    {
        let suffix = if current_version == Some(rel.project_version) {
            " — Current"
        } else {
            ""
        };
        items.push(PremiereVersionItem {
            version: rel.project_version,
            label: format!("Premiere {} (v{}){suffix}", rel.name, rel.project_version).into(),
        });
    }
    items
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct EffectActionItem {
    action: MappingAction,
    label: SharedString,
}

impl SelectItem for EffectActionItem {
    type Value = MappingAction;

    fn title(&self) -> SharedString {
        self.label.clone()
    }

    fn value(&self) -> &Self::Value {
        &self.action
    }
}

fn reveal_label() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "Reveal in Finder"
    }
    #[cfg(target_os = "windows")]
    {
        "Reveal in File Explorer"
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        "Reveal in File Manager"
    }
}

fn format_conversion_log(rep: &ConversionReport) -> String {
    rep.messages
        .iter()
        .map(|m| {
            let prefix = match (&m.sequence, &m.clip) {
                (Some(s), Some(c)) => format!("[{s} · {c}] "),
                (Some(s), None) => format!("[{s}] "),
                _ => String::new(),
            };
            format!("[{:?}] {}{} ({})", m.severity, prefix, m.message, m.code)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn shortcut_hint_badge(keystroke: &'static str, on_primary: bool) -> Option<impl IntoElement> {
    Keystroke::parse(keystroke).ok().map(|s| {
        let mut kbd = Kbd::new(s)
            .ml(px(4.))
            .px(px(5.))
            .py(px(1.))
            .text_size(px(11.))
            .rounded(px(4.))
            .border_1();
        if on_primary {
            kbd = kbd
                .bg(theme::color_alpha(0xffffff, 0.16))
                .border_color(theme::color_alpha(0xffffff, 0.24))
                .text_color(theme::color_alpha(0xffffff, 0.92));
        } else {
            kbd = kbd
                .bg(theme::color_alpha(0xffffff, 0.06))
                .border_color(theme::color_alpha(0xffffff, 0.12))
                .text_color(rgb(theme::MUTED));
        }
        kbd
    })
}

fn compact_color_space_label(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    // Extract parenthesized label from FCPXML NCLC strings like "1-1-1 (Rec. 709)" or "9-18-9 (Rec. 2020 HLG)"
    let candidate = if let (Some(l), Some(r)) = (trimmed.find('('), trimmed.rfind(')')) {
        if r > l + 1
            && trimmed[..l]
                .trim()
                .chars()
                .all(|c| c.is_ascii_digit() || c == '-')
        {
            trimmed[l + 1..r].trim()
        } else {
            trimmed
        }
    } else {
        trimmed
    };
    // Strip Premiere verbose suffixes like ",8-bit,Display-Referred" or ",10-bit,Display-Referred"
    let base = candidate.split(',').next().unwrap_or(candidate).trim();
    let lower = base.to_ascii_lowercase();

    if lower.contains("2100") && lower.contains("hlg") {
        return "Rec.2100 HLG".to_string();
    }
    if lower.contains("2100") && (lower.contains("pq") || lower.contains("2084")) {
        return "Rec.2100 PQ".to_string();
    }
    if lower.contains("2020") && lower.contains("hlg") {
        return "Rec.2020 HLG".to_string();
    }
    if lower.contains("2020") && (lower.contains("pq") || lower.contains("2084")) {
        return "Rec.2020 PQ".to_string();
    }
    if lower.contains("709-a") || lower.contains("709a") {
        return "Rec.709-A".to_string();
    }
    if lower == "bt709"
        || lower == "bt.709"
        || lower == "rec709"
        || lower == "rec.709"
        || lower == "rec. 709"
        || lower.starts_with("bt.709")
        || lower.starts_with("rec. 709")
        || lower.starts_with("rec.709")
    {
        return "Rec.709".to_string();
    }
    if lower == "bt2020"
        || lower == "bt.2020"
        || lower == "rec2020"
        || lower == "rec.2020"
        || lower == "rec. 2020"
    {
        return "Rec.2020".to_string();
    }
    if lower.contains("acescct") {
        return "ACEScct".to_string();
    }
    if lower.contains("acescg") {
        return "ACEScg".to_string();
    }
    if lower.contains("acescc") {
        return "ACEScc".to_string();
    }
    if lower.contains("davinci") && lower.contains("wide") {
        return "DaVinci WG".to_string();
    }

    base.replace("Rec. ", "Rec.").replace("BT. ", "BT.")
}

fn format_timeline_spec(seq: &nle_core::SequenceSummary) -> String {
    let scan = if seq.interlaced { "i" } else { "p" };
    let base = format!("{}x{}@{}{scan}", seq.width, seq.height, seq.fps_label);
    if let Some(cs_raw) = seq.color_space.as_deref().filter(|s| !s.trim().is_empty()) {
        let cs = compact_color_space_label(cs_raw);
        if !cs.is_empty() {
            return format!("{base} – {cs}");
        }
    }
    base
}

fn target_items() -> Vec<TargetFormatItem> {
    SUPPORTED_TARGETS
        .iter()
        .map(|&(format, label)| TargetFormatItem { format, label })
        .collect()
}

fn effect_action_items(fx: &DetectedEffectGroup) -> Vec<EffectActionItem> {
    let mut items = Vec::new();
    if fx.fidelity == MappingFidelity::NativeAutomatic {
        items.push(EffectActionItem {
            action: MappingAction::NativeConvert,
            label: "Convert Natively into Output Project (Recommended)".into(),
        });
    }
    for target in &fx.available_targets {
        let studio = if target.studio_only { " [Studio]" } else { "" };
        let add_review_marker = match &fx.default_action {
            MappingAction::MapToEquivalent {
                target_effect_id,
                target_display_name,
                add_review_marker,
            } if target_effect_id.eq_ignore_ascii_case(&target.id)
                && target_display_name.eq_ignore_ascii_case(&target.display_name) =>
            {
                *add_review_marker
            }
            _ => true,
        };
        items.push(EffectActionItem {
            action: MappingAction::MapToEquivalent {
                target_effect_id: target.id.clone(),
                target_display_name: target.display_name.clone(),
                add_review_marker,
            },
            label: format!("Map → {}{studio}", target.display_name).into(),
        });
    }
    items.push(EffectActionItem {
        action: MappingAction::PlaceMarkerOnly,
        label: "Drop Effect + Place Timeline Marker with Parameters".into(),
    });
    items.push(EffectActionItem {
        action: MappingAction::Skip,
        label: "Skip Effect Completely".into(),
    });
    items
}

fn find_matching_effect_action_index(
    items: &[EffectActionItem],
    action: &MappingAction,
) -> Option<usize> {
    items
        .iter()
        .position(|item| &item.action == action)
        .or_else(|| {
            if let MappingAction::MapToEquivalent {
                target_effect_id,
                target_display_name,
                ..
            } = action
            {
                items.iter().position(|item| {
                    matches!(
                        &item.action,
                        MappingAction::MapToEquivalent {
                            target_effect_id: tid,
                            target_display_name: tname,
                            ..
                        } if tid.eq_ignore_ascii_case(target_effect_id)
                            && tname.eq_ignore_ascii_case(target_display_name)
                    )
                })
            } else {
                None
            }
        })
}

fn resolve_reanalyzed_effect_decisions(
    new_plan: &nle_effects::EffectMappingPlan,
    custom_matched: &HashSet<String>,
    policy: DefaultEffectPolicy,
    prev_decisions: &BTreeMap<String, MappingAction>,
    prev_defaults: &BTreeMap<String, MappingAction>,
    _prev_custom_matched: &HashSet<String>,
) -> (BTreeMap<String, MappingAction>, BTreeMap<String, MappingAction>) {
    let mut next_actions = BTreeMap::new();
    let mut next_defaults = BTreeMap::new();
    for fx in &new_plan.effects {
        let valid_items = effect_action_items(fx);
        let is_custom = custom_matched.contains(&fx.key);
        let default_for_policy = if fx.fidelity == MappingFidelity::NativeAutomatic || is_custom {
            fx.default_action.clone()
        } else {
            match policy {
                DefaultEffectPolicy::Recommended => fx.default_action.clone(),
                DefaultEffectPolicy::MarkerOnly => MappingAction::PlaceMarkerOnly,
                DefaultEffectPolicy::SkipAll => MappingAction::Skip,
            }
        };
        let prev_decision = prev_decisions.get(&fx.key);
        let prev_default = prev_defaults.get(&fx.key);
        let matches_prev_default = matches!(
            (prev_decision, prev_default),
            (Some(dec), Some(def)) if dec == def
        );
        let adopt_new_default = matches_prev_default
            || (is_custom
                && (prev_decision.is_none()
                    || matches!(prev_decision, Some(MappingAction::PlaceMarkerOnly))));
        let chosen = if adopt_new_default {
            default_for_policy.clone()
        } else {
            prev_decision
                .and_then(|prev| {
                    find_matching_effect_action_index(&valid_items, prev)
                        .map(|idx| valid_items[idx].action.clone())
                })
                .unwrap_or_else(|| default_for_policy.clone())
        };
        next_actions.insert(fx.key.clone(), chosen);
        next_defaults.insert(fx.key.clone(), default_for_policy);
    }
    (next_actions, next_defaults)
}

pub struct ConverterApp {
    focus_handle: FocusHandle,
    active_page: ActivePage,
    settings_view: Entity<SettingsView>,

    loaded: Option<LoadedProject>,
    loaded_production: Option<LoadedPremiereProduction>,
    target_format: NleFormat,
    premiere_target_version: u32,
    production_target_version: u32,
    selected_seq_ids: HashSet<String>,
    seq_sort_order: SequenceSortOrder,
    decisions: BTreeMap<String, MappingAction>,
    effect_plan_defaults: BTreeMap<String, MappingAction>,
    last_custom_matched: HashSet<String>,
    needs_reanalyze_on_render: bool,

    // Conversion options
    include_bins: bool,
    include_unused_media: bool,
    include_markers: bool,
    include_clip_colors: bool,
    include_lumetri: bool,
    inject_fx_markers: bool,
    flatten_nested_and_multicam: bool,
    extract_bundle_media: bool,

    // Inputs & Selects
    target_select: Entity<SelectState<Vec<TargetFormatItem>>>,
    premiere_version_select: Entity<SelectState<Vec<PremiereVersionItem>>>,
    production_version_select: Entity<SelectState<Vec<PremiereVersionItem>>>,
    output_name_input: Entity<InputState>,
    seq_search_input: Entity<InputState>,
    effect_search_input: Entity<InputState>,
    media_search_input: Entity<InputState>,
    media_timeline_select: Entity<SelectState<Vec<MediaTimelineItem>>>,
    relink_rows: Vec<RelinkRow>,
    relink_subscriptions: Vec<(Subscription, Subscription)>,
    effect_selects: BTreeMap<String, Entity<SelectState<Vec<EffectActionItem>>>>,
    effect_filter: EffectFilter,
    report_severity_filter: Option<Severity>,
    show_report_log: bool,
    show_media_link_overlay: bool,
    show_capcut_overlay: bool,
    capcut_scanning: bool,
    capcut_scan_epoch: u64,
    capcut_projects: Vec<backend::CapCutProjectEntry>,
    capcut_searched_roots: Vec<PathBuf>,
    capcut_first_existing_root: Option<PathBuf>,
    capcut_custom_root: Option<PathBuf>,
    capcut_search_input: Entity<InputState>,
    media_link_tab: MediaLinkTab,
    media_list_scroll_handle: VirtualListScrollHandle,
    media_link_cache: Option<MediaLinkCache>,
    media_status_filter: MediaStatusFilter,
    media_timeline_filter: MediaTimelineFilter,
    media_relink_status: HashMap<String, (Option<String>, bool)>,
    media_proxy_relink_status: HashMap<String, (Option<String>, bool)>,
    media_rule_stats: Vec<backend::RelinkRuleStats>,
    media_verify_epoch: u64,
    media_verifying: bool,
    media_folder_dialog_open: bool,
    media_folder_scanning: bool,
    media_folder_scan_epoch: u64,
    media_relink_feedback: Option<(PillTone, String)>,
    expanded_info: HashSet<String>,

    // Subscriptions
    _base_subscriptions: Vec<Subscription>,
    _premiere_ver_subscription: Subscription,
    _production_ver_subscription: Subscription,
    _media_timeline_subscription: Subscription,
    effect_subscriptions: Vec<Subscription>,

    // Status & Report
    busy: bool,
    analyzing_effects: bool,
    busy_label: Option<SharedString>,
    error_msg: Option<String>,
    status_toast: Option<String>,
    toast_seq: u64,
    project_epoch: u64,
    analysis_epoch: u64,
    plugins_epoch: u64,
    downgrade_preview_epoch: u64,
    downgrade_preview_loading: bool,
    downgrade_preview: Option<nle_pipeline::PremiereDowngradePreview>,
    report: Option<ConversionReport>,
    cross_plugins: Option<Vec<CrossNlePluginSummary>>,
}

impl ConverterApp {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);

        let initial_settings = cx
            .try_global::<AppSettingsGlobal>()
            .map(|g| g.0.clone())
            .unwrap_or_default();

        let targets = target_items();
        let initial_target_row = targets
            .iter()
            .position(|item| item.format == initial_settings.default_target_format)
            .unwrap_or(0);
        let initial_target = targets
            .get(initial_target_row)
            .map(|item| item.format)
            .unwrap_or(NleFormat::DaVinciResolve);

        let target_select = cx.new(|cx| {
            SelectState::new(
                targets,
                Some(IndexPath::default().row(initial_target_row)),
                window,
                cx,
            )
        });

        let premiere_versions = premiere_version_items(None);
        let default_pr_ver = nle_pipeline::PREMIERE_DEFAULT_PROJECT_VERSION;
        let default_pr_row = premiere_versions
            .iter()
            .position(|item| item.version == default_pr_ver)
            .unwrap_or(0);
        let premiere_version_select = cx.new(|cx| {
            SelectState::new(
                premiere_versions,
                Some(IndexPath::default().row(default_pr_row)),
                window,
                cx,
            )
        });

        let production_versions = premiere_production_version_items(None);
        let default_prod_ver = nle_pipeline::PREMIERE_LAST_DENSE_VERSION;
        let default_prod_row = production_versions
            .iter()
            .position(|item| item.version == default_prod_ver)
            .unwrap_or(0);
        let production_version_select = cx.new(|cx| {
            SelectState::new(
                production_versions,
                Some(IndexPath::default().row(default_prod_row)),
                window,
                cx,
            )
        });

        let initial_relink_from = if initial_settings.auto_fill_relink {
            initial_settings.default_relink_from.clone()
        } else {
            String::new()
        };
        let initial_relink_to = if initial_settings.auto_fill_relink {
            initial_settings.default_relink_to.clone()
        } else {
            String::new()
        };

        let relink_from = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("From prefix (e.g. D:\\Media or /Media)")
                .default_value(initial_relink_from)
        });
        let relink_to = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("To prefix (e.g. /Volumes/Edit)")
                .default_value(initial_relink_to)
        });
        let output_name_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Output project name")
        });
        let seq_search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Filter sequences...")
        });
        let effect_search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Filter effects or match names...")
        });
        let media_search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Search filename or path...")
        });
        let capcut_search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Filter CapCut projects...")
        });
        let media_timeline_items = vec![MediaTimelineItem {
            filter: MediaTimelineFilter::All,
            label: "All Project Media".into(),
        }];
        let media_timeline_select = cx.new(|cx| {
            SelectState::new(
                media_timeline_items,
                Some(IndexPath::default()),
                window,
                cx,
            )
        });

        let settings_view = cx.new(|cx| SettingsView::new(window, cx));

        let relink_from_obs = cx.observe(&relink_from, |this, _, cx| {
            this.refresh_media_relink_status(cx);
        });
        let relink_to_obs = cx.observe(&relink_to, |this, _, cx| {
            this.refresh_media_relink_status(cx);
        });
        let seq_search_obs = cx.observe(&seq_search_input, |_, _, cx| {
            cx.notify();
        });
        let effect_search_obs = cx.observe(&effect_search_input, |_, _, cx| {
            cx.notify();
        });
        let media_search_obs = cx.observe(&media_search_input, |_, _, cx| {
            cx.notify();
        });
        let capcut_search_obs = cx.observe(&capcut_search_input, |_, _, cx| {
            cx.notify();
        });
        let media_timeline_sub = cx.subscribe_in(
            &media_timeline_select,
            window,
            |this, _select, event: &SelectEvent<Vec<MediaTimelineItem>>, _window, cx| {
                if let SelectEvent::Confirm(Some(new_filter)) = event {
                    this.media_timeline_filter = new_filter.clone();
                    cx.notify();
                }
            },
        );
        let relink_rows = vec![RelinkRow {
            from: relink_from,
            to: relink_to,
            target: RelinkTarget::HiRes,
        }];
        let relink_subscriptions = vec![(relink_from_obs, relink_to_obs)];

        let target_sub = cx.subscribe_in(
            &target_select,
            window,
            |this, _select, event: &SelectEvent<Vec<TargetFormatItem>>, window, cx| {
                if this.busy {
                    return;
                }
                if let SelectEvent::Confirm(Some(new_fmt)) = event
                    && *new_fmt != this.target_format
                {
                    this.target_format = *new_fmt;
                    if *new_fmt == NleFormat::PremierePro {
                        this.sync_default_premiere_target_version(window, cx);
                    }
                    this.reanalyze_effects(window, cx);
                    this.refresh_downgrade_preview(window, cx);
                }
            },
        );

        let premiere_ver_sub = cx.subscribe_in(
            &premiere_version_select,
            window,
            |this, _select, event: &SelectEvent<Vec<PremiereVersionItem>>, window, cx| {
                if this.busy {
                    return;
                }
                if let SelectEvent::Confirm(Some(new_ver)) = event
                    && *new_ver != this.premiere_target_version
                {
                    this.premiere_target_version = *new_ver;
                    this.refresh_downgrade_preview(window, cx);
                    cx.notify();
                }
            },
        );

        let production_ver_sub = cx.subscribe_in(
            &production_version_select,
            window,
            |this, _select, event: &SelectEvent<Vec<PremiereVersionItem>>, window, cx| {
                if this.busy {
                    return;
                }
                if let SelectEvent::Confirm(Some(new_ver)) = event
                    && *new_ver != this.production_target_version
                {
                    this.production_target_version = *new_ver;
                    this.refresh_downgrade_preview(window, cx);
                    cx.notify();
                }
            },
        );

        let settings_sub = cx.subscribe_in(
            &settings_view,
            window,
            |this, _, event: &SettingsViewEvent, window, cx| match event {
                SettingsViewEvent::Changed => {
                    if this.loaded.is_none() {
                        let s = this.current_settings(cx);
                        this.apply_defaults_from_settings(&s, window, cx);
                    }
                    cx.notify();
                }
                SettingsViewEvent::ApplyDefaultsToProject => {
                    let s = this.current_settings(cx);
                    this.apply_defaults_from_settings(&s, window, cx);
                    if this.loaded.is_some() {
                        this.decisions.clear();
                        this.effect_plan_defaults.clear();
                        this.last_custom_matched.clear();
                        this.reanalyze_effects(window, cx);
                    }
                    this.set_toast("Applied default settings to current project.", cx);
                }
                SettingsViewEvent::PluginsRescanned(cross) => {
                    this.plugins_epoch = this.plugins_epoch.wrapping_add(1);
                    this.cross_plugins = Some(cross.clone());
                    if this.loaded.is_some() {
                        this.reanalyze_effects(window, cx);
                    }
                    cx.notify();
                }
                SettingsViewEvent::BackToConverter => {
                    this.close_settings(window, cx);
                }
            },
        );

        // Warm up the installed-plugin registry off the UI thread so startup stays instant.
        let initial_plugins_epoch = 0u64;
        cx.spawn_in(window, async move |this, cx| {
            let plugins = cx
                .background_executor()
                .spawn(async move { InstalledPluginRegistry::system().grouped_plugins(2) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.plugins_epoch == initial_plugins_epoch {
                    this.cross_plugins = Some(plugins);
                    cx.notify();
                }
            });
        })
        .detach();

        Self {
            focus_handle,
            active_page: ActivePage::Converter,
            settings_view,
            loaded: None,
            loaded_production: None,
            target_format: initial_target,
            premiere_target_version: default_pr_ver,
            production_target_version: default_prod_ver,
            selected_seq_ids: HashSet::new(),
            seq_sort_order: SequenceSortOrder::ProjectOrder,
            decisions: BTreeMap::new(),
            effect_plan_defaults: BTreeMap::new(),
            last_custom_matched: HashSet::new(),
            needs_reanalyze_on_render: false,
            include_bins: initial_settings.default_include_bins,
            include_unused_media: initial_settings.default_include_unused_media,
            include_markers: initial_settings.default_include_markers,
            include_clip_colors: initial_settings.default_include_clip_colors,
            include_lumetri: initial_settings.default_include_lumetri,
            inject_fx_markers: initial_settings.default_inject_fx_markers,
            flatten_nested_and_multicam: initial_settings.default_flatten_nested,
            extract_bundle_media: initial_settings.default_extract_bundle_media,
            target_select,
            premiere_version_select,
            production_version_select,
            output_name_input,
            seq_search_input,
            effect_search_input,
            media_search_input,
            media_timeline_select,
            relink_rows,
            relink_subscriptions,
            effect_selects: BTreeMap::new(),
            effect_filter: EffectFilter::All,
            report_severity_filter: None,
            show_report_log: false,
            show_media_link_overlay: false,
            show_capcut_overlay: false,
            capcut_scanning: false,
            capcut_scan_epoch: 0,
            capcut_projects: Vec::new(),
            capcut_searched_roots: Vec::new(),
            capcut_first_existing_root: None,
            capcut_custom_root: None,
            capcut_search_input,
            media_link_tab: MediaLinkTab::HiRes,
            media_list_scroll_handle: VirtualListScrollHandle::new(),
            media_link_cache: None,
            media_status_filter: MediaStatusFilter::All,
            media_timeline_filter: MediaTimelineFilter::All,
            media_relink_status: HashMap::new(),
            media_proxy_relink_status: HashMap::new(),
            media_rule_stats: Vec::new(),
            media_verify_epoch: 0,
            media_verifying: false,
            media_folder_dialog_open: false,
            media_folder_scanning: false,
            media_folder_scan_epoch: 0,
            media_relink_feedback: None,
            expanded_info: HashSet::new(),
            _base_subscriptions: vec![
                target_sub,
                settings_sub,
                seq_search_obs,
                effect_search_obs,
                media_search_obs,
                capcut_search_obs,
            ],
            _premiere_ver_subscription: premiere_ver_sub,
            _production_ver_subscription: production_ver_sub,
            _media_timeline_subscription: media_timeline_sub,
            effect_subscriptions: Vec::new(),
            busy: false,
            analyzing_effects: false,
            busy_label: None,
            error_msg: None,
            status_toast: None,
            toast_seq: 0,
            project_epoch: 0,
            analysis_epoch: 0,
            plugins_epoch: 0,
            downgrade_preview_epoch: 0,
            downgrade_preview_loading: false,
            downgrade_preview: None,
            report: None,
            cross_plugins: None,
        }
    }

    fn set_toast(&mut self, msg: impl Into<String>, cx: &mut Context<Self>) {
        self.toast_seq = self.toast_seq.wrapping_add(1);
        let seq = self.toast_seq;
        self.status_toast = Some(msg.into());
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(4500))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.toast_seq == seq {
                    this.status_toast = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn persist_settings_coalesced(updated: AppSettings, cx: &mut Context<Self>) {
        crate::settings::enqueue_settings_save(updated);
        cx.background_executor()
            .spawn(async move {
                let _ = crate::settings::flush_queued_settings_save();
            })
            .detach();
    }

    /// Atomically update both `last_directory` and `recent_projects` in a single settings save
    /// when a project is opened, avoiding back-to-back racing writes.
    fn record_opened_project_path(&self, path: &Path, cx: &mut Context<Self>) {
        if !cx.has_global::<AppSettingsGlobal>() {
            return;
        }
        let dir_candidate = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(|p| p.to_string_lossy().into_owned());
        let (changed, updated) = {
            let g = cx.global_mut::<AppSettingsGlobal>();
            let mut dirty = false;
            if g.0.remember_last_directory
                && let Some(dir_str) = dir_candidate
                && g.0.last_directory.as_deref() != Some(dir_str.as_str())
            {
                g.0.last_directory = Some(dir_str);
                dirty = true;
            }
            if g.0.record_recent_project(path) {
                dirty = true;
            }
            (dirty, g.0.clone())
        };
        if changed {
            Self::persist_settings_coalesced(updated, cx);
        }
    }

    fn clear_recent_projects(&mut self, cx: &mut Context<Self>) {
        if !cx.has_global::<AppSettingsGlobal>() {
            return;
        }
        let updated = {
            let g = cx.global_mut::<AppSettingsGlobal>();
            g.0.recent_projects.clear();
            g.0.clone()
        };
        Self::persist_settings_coalesced(updated, cx);
        cx.notify();
    }

    fn on_browse_relink_to(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(to_input) = self.relink_rows.get(idx).map(|r| r.to.clone()) else {
            return;
        };
        let epoch = self.project_epoch;
        let current_val = to_input.read(cx).value().trim().to_string();
        let fallback_dir = self.current_settings(cx).last_dir_path();

        cx.spawn_in(window, async move |this, cx| {
            let initial_dir = cx
                .background_executor()
                .spawn(async move {
                    if !current_val.is_empty() {
                        let p = PathBuf::from(&current_val);
                        if p.is_dir() {
                            return Some(p);
                        }
                    }
                    fallback_dir.filter(|p| p.is_dir())
                })
                .await;
            let mut dialog = rfd::AsyncFileDialog::new()
                .set_title("Choose Destination Media Folder (To Prefix)");
            if let Some(dir) = initial_dir {
                dialog = dialog.set_directory(dir);
            }
            let Some(handle) = dialog.pick_folder().await else {
                return;
            };
            let picked = handle.path().to_string_lossy().into_owned();
            let _ = this.update_in(cx, |this, window, cx| {
                if this.project_epoch != epoch {
                    return;
                }
                to_input.update(cx, |input, cx| {
                    input.set_value(picked, window, cx);
                });
            });
        })
        .detach();
    }

    fn current_settings(&self, cx: &App) -> AppSettings {
        cx.try_global::<AppSettingsGlobal>()
            .map(|g| g.0.clone())
            .unwrap_or_default()
    }

    fn remember_directory(&self, path: &Path, cx: &mut Context<Self>) {
        let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) else {
            return;
        };
        let dir_str = parent.to_string_lossy().into_owned();
        if let Some(global) = cx.try_global::<AppSettingsGlobal>() {
            if !global.0.remember_last_directory
                || global.0.last_directory.as_deref() == Some(dir_str.as_str())
            {
                return;
            }
        } else {
            return;
        }
        let updated = {
            let g = cx.global_mut::<AppSettingsGlobal>();
            g.0.last_directory = Some(dir_str);
            g.0.clone()
        };
        Self::persist_settings_coalesced(updated, cx);
    }

    fn apply_defaults_from_settings(
        &mut self,
        s: &AppSettings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.include_bins = s.default_include_bins;
        self.include_unused_media = s.default_include_unused_media;
        self.include_markers = s.default_include_markers;
        self.include_clip_colors = s.default_include_clip_colors;
        self.include_lumetri = s.default_include_lumetri;
        self.inject_fx_markers = s.default_inject_fx_markers;
        self.flatten_nested_and_multicam = s.default_flatten_nested;
        self.extract_bundle_media = s.default_extract_bundle_media;

        if self.loaded.is_none() {
            self.target_format = s.default_target_format;
            self.target_select.update(cx, |state, cx| {
                state.set_selected_value(&s.default_target_format, window, cx);
            });
        }

        if s.auto_fill_relink
            && (!s.default_relink_from.trim().is_empty() || !s.default_relink_to.trim().is_empty())
            && let Some(first) = self.relink_rows.first_mut()
        {
            first.target = RelinkTarget::All;
            let first_from = first.from.clone();
            let first_to = first.to.clone();
            if !s.default_relink_from.trim().is_empty() {
                let from_val = s.default_relink_from.clone();
                first_from.update(cx, |input, cx| {
                    input.set_value(from_val, window, cx);
                });
            }
            if !s.default_relink_to.trim().is_empty() {
                let to_val = s.default_relink_to.clone();
                first_to.update(cx, |input, cx| {
                    input.set_value(to_val, window, cx);
                });
            }
        }
    }

    fn add_relink_row(
        &mut self,
        initial_from: String,
        initial_to: String,
        target: RelinkTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let idx = self.relink_rows.len();
        self.insert_relink_row(idx, initial_from, initial_to, target, window, cx);
    }

    fn insert_relink_row(
        &mut self,
        idx: usize,
        initial_from: String,
        initial_to: String,
        target: RelinkTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pos = idx.min(self.relink_rows.len());
        let from_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("From prefix (e.g. D:\\Media)")
                .default_value(initial_from)
        });
        let to_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("To prefix (e.g. /Volumes/RAID)")
                .default_value(initial_to)
        });
        let from_obs = cx.observe(&from_input, |this, _, cx| {
            this.refresh_media_relink_status(cx);
        });
        let to_obs = cx.observe(&to_input, |this, _, cx| {
            this.refresh_media_relink_status(cx);
        });
        self.relink_rows.insert(
            pos,
            RelinkRow {
                from: from_input,
                to: to_input,
                target,
            },
        );
        self.relink_subscriptions.insert(pos, (from_obs, to_obs));
        if pos <= self.media_rule_stats.len() {
            self.media_rule_stats
                .insert(pos, backend::RelinkRuleStats::default());
        }
        self.refresh_media_relink_status(cx);
    }

    fn cycle_relink_row_target(&mut self, idx: usize, cx: &mut Context<Self>) {
        if let Some(row) = self.relink_rows.get_mut(idx) {
            row.target = match row.target {
                RelinkTarget::HiRes => RelinkTarget::Proxy,
                RelinkTarget::Proxy => RelinkTarget::All,
                RelinkTarget::All => RelinkTarget::HiRes,
            };
            self.refresh_media_relink_status(cx);
        }
    }

    fn remove_relink_row(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.relink_rows.len() <= 1 || idx >= self.relink_rows.len() {
            return;
        }
        self.relink_rows.remove(idx);
        if idx < self.relink_subscriptions.len() {
            let _ = self.relink_subscriptions.remove(idx);
        }
        if idx < self.media_rule_stats.len() {
            let _ = self.media_rule_stats.remove(idx);
        }
        window.focus(&self.focus_handle, cx);
        self.refresh_media_relink_status(cx);
    }

    fn clear_relink_rows(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.relink_rows.is_empty() {
            self.add_relink_row(
                String::new(),
                String::new(),
                RelinkTarget::HiRes,
                window,
                cx,
            );
        } else {
            self.relink_rows.truncate(1);
            self.relink_subscriptions.truncate(1);
            if let Some(first) = self.relink_rows.first_mut() {
                first.target = RelinkTarget::HiRes;
                let first_from = first.from.clone();
                let first_to = first.to.clone();
                first_from.update(cx, |s, cx| s.set_value("", window, cx));
                first_to.update(cx, |s, cx| s.set_value("", window, cx));
            }
        }
        self.media_rule_stats.clear();
        self.media_relink_feedback = None;
        window.focus(&self.focus_handle, cx);
        self.refresh_media_relink_status(cx);
    }

    fn clear_relink_rows_for_tab(
        &mut self,
        tab: MediaLinkTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_proxy = tab.is_proxy();
        let opposite_target = if is_proxy {
            RelinkTarget::HiRes
        } else {
            RelinkTarget::Proxy
        };
        let mut new_rows = Vec::with_capacity(self.relink_rows.len());
        let mut new_subs = Vec::with_capacity(self.relink_subscriptions.len());
        let old_rows = std::mem::take(&mut self.relink_rows);
        let old_subs = std::mem::take(&mut self.relink_subscriptions);
        for (mut row, sub) in old_rows.into_iter().zip(old_subs) {
            if !row.target.applies_to(is_proxy) {
                new_rows.push(row);
                new_subs.push(sub);
            } else if row.target == RelinkTarget::All {
                // Narrow `Both` rules to the other tab rather than deleting active rules there.
                row.target = opposite_target;
                new_rows.push(row);
                new_subs.push(sub);
            }
        }
        if new_rows.is_empty() {
            self.clear_relink_rows(window, cx);
            if let Some(first) = self.relink_rows.first_mut() {
                first.target = tab.default_target();
            }
            return;
        }
        self.relink_rows = new_rows;
        self.relink_subscriptions = new_subs;
        self.media_rule_stats.clear();
        self.media_relink_feedback = None;
        window.focus(&self.focus_handle, cx);
        self.refresh_media_relink_status(cx);
    }

    fn apply_detected_relink_prefix(
        &mut self,
        prefix: String,
        target: RelinkTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(idx) = self.relink_rows.iter().position(|r| {
            r.from.read(cx).value().trim().is_empty()
                && (r.target == target || r.to.read(cx).value().trim().is_empty())
        }) {
            self.relink_rows[idx].target = target;
            let from_input = self.relink_rows[idx].from.clone();
            from_input.update(cx, |input, cx| input.set_value(prefix, window, cx));
            self.refresh_media_relink_status(cx);
        } else {
            self.add_relink_row(prefix, String::new(), target, window, cx);
        }
    }

    fn row_relink_rules(&self, cx: &App) -> Vec<Option<PathRelinkRule>> {
        self.relink_rows
            .iter()
            .map(|r| {
                let from_prefix = r.from.read(cx).value().to_string();
                let to_prefix = r.to.read(cx).value().to_string();
                if from_prefix.trim().is_empty() || to_prefix.trim().is_empty() {
                    None
                } else {
                    Some(PathRelinkRule::with_target(from_prefix, to_prefix, r.target))
                }
            })
            .collect()
    }

    fn active_relink_rules(&self, cx: &App) -> Vec<PathRelinkRule> {
        self.row_relink_rules(cx).into_iter().flatten().collect()
    }

    fn rebuild_media_timeline_select(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut items = Vec::new();
        if let Some(loaded) = self.loaded.as_ref() {
            let total_media = loaded.inspection.media_preview.len();
            items.push(MediaTimelineItem {
                filter: MediaTimelineFilter::All,
                label: format!("All Project Media ({total_media})").into(),
            });
            if loaded.inspection.sequences.len() > 1 {
                items.push(MediaTimelineItem {
                    filter: MediaTimelineFilter::SelectedTimelines,
                    label: "Checked Timelines".into(),
                });
            }
            for seq in &loaded.inspection.sequences {
                let count = loaded
                    .sequence_media_ids
                    .get(&seq.id)
                    .map(|set| set.len())
                    .unwrap_or(0);
                items.push(MediaTimelineItem {
                    filter: MediaTimelineFilter::Timeline(seq.id.clone()),
                    label: format!("{} ({count})", seq.name).into(),
                });
            }
            let unused_count = loaded
                .inspection
                .media_preview
                .iter()
                .filter(|m| {
                    loaded
                        .media_sequence_names
                        .get(&m.id)
                        .is_none_or(|names| names.is_empty())
                })
                .count();
            if unused_count > 0 {
                items.push(MediaTimelineItem {
                    filter: MediaTimelineFilter::Unused,
                    label: format!("Unused in Timelines ({unused_count})").into(),
                });
            }
        } else {
            items.push(MediaTimelineItem {
                filter: MediaTimelineFilter::All,
                label: "All Project Media".into(),
            });
        }

        self.media_timeline_filter = MediaTimelineFilter::All;
        let select = cx.new(|cx| {
            SelectState::new(items, Some(IndexPath::default()), window, cx)
        });
        let sub = cx.subscribe_in(
            &select,
            window,
            |this, _select, event: &SelectEvent<Vec<MediaTimelineItem>>, _window, cx| {
                if let SelectEvent::Confirm(Some(new_filter)) = event {
                    this.media_timeline_filter = new_filter.clone();
                    cx.notify();
                }
            },
        );
        self.media_timeline_select = select;
        self._media_timeline_subscription = sub;
    }

    fn refresh_media_relink_status(&mut self, cx: &mut Context<Self>) {
        self.media_verify_epoch = self.media_verify_epoch.wrapping_add(1);
        let epoch = self.media_verify_epoch;
        let row_rules = self.row_relink_rules(cx);
        let has_any_active = row_rules.iter().any(Option::is_some);
        let Some(loaded) = self.loaded.as_ref() else {
            self.media_relink_status.clear();
            self.media_proxy_relink_status.clear();
            self.media_rule_stats.clear();
            self.media_verifying = false;
            cx.notify();
            return;
        };
        if !has_any_active {
            self.media_relink_status.clear();
            self.media_proxy_relink_status.clear();
            self.media_rule_stats = vec![backend::RelinkRuleStats::default(); row_rules.len()];
            self.media_verifying = false;
            cx.notify();
            return;
        }
        let hires_items: Vec<(String, String, bool)> = loaded
            .inspection
            .media_preview
            .iter()
            .map(|m| (m.id.clone(), m.path.clone(), m.exists_on_disk))
            .collect();
        let proxy_items: Vec<(String, String, bool)> = loaded
            .inspection
            .media_preview
            .iter()
            .filter_map(|m| {
                m.proxy_path
                    .as_ref()
                    .map(|p| (m.id.clone(), p.clone(), m.proxy_exists_on_disk))
            })
            .collect();
        self.media_verifying = true;
        cx.notify();

        cx.spawn(async move |this, cx| {
            // Brief debounce so typing a prefix stays 60fps without spawning stat() per keystroke.
            cx.background_executor()
                .timer(std::time::Duration::from_millis(120))
                .await;
            let still_current = this
                .read_with(cx, |this, _| this.media_verify_epoch == epoch)
                .unwrap_or(false);
            if !still_current {
                return;
            }
            let result = cx
                .background_executor()
                .spawn(async move {
                    backend::verify_relinked_media_paths_with_proxies(
                        &hires_items,
                        &proxy_items,
                        &row_rules,
                    )
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.media_verify_epoch == epoch {
                    this.media_relink_status = result.media_status;
                    this.media_proxy_relink_status = result.proxy_status;
                    this.media_rule_stats = result.row_stats;
                    this.media_verifying = false;
                    this.media_link_cache = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn media_effective_status(&self, media: &nle_core::MediaSummary) -> (Option<&str>, bool) {
        if let Some((rewritten, exists)) = self.media_relink_status.get(&media.id) {
            (rewritten.as_deref(), *exists)
        } else {
            (None, media.exists_on_disk)
        }
    }

    fn proxy_effective_status(
        &self,
        media: &nle_core::MediaSummary,
    ) -> Option<(Option<&str>, bool)> {
        media.proxy_path.as_ref()?;
        if let Some((rewritten, exists)) = self.media_proxy_relink_status.get(&media.id) {
            Some((rewritten.as_deref(), *exists))
        } else {
            Some((None, media.proxy_exists_on_disk))
        }
    }

    /// Returns `(linked_count, missing_count, relinked_verified_count)` across all project HiRes media.
    fn effective_media_counts(&self, loaded: &LoadedProject) -> (usize, usize, usize) {
        let mut linked = 0usize;
        let mut missing = 0usize;
        let mut relinked_verified = 0usize;
        for m in &loaded.inspection.media_preview {
            let (rewritten, exists) = self.media_effective_status(m);
            if exists {
                linked += 1;
                if rewritten.is_some() && !m.exists_on_disk {
                    relinked_verified += 1;
                }
            } else {
                missing += 1;
            }
        }
        (linked, missing, relinked_verified)
    }

    /// Returns `(linked_count, missing_count, relinked_verified_count)` across all attached proxies.
    fn effective_proxy_counts(&self, loaded: &LoadedProject) -> (usize, usize, usize) {
        let mut linked = 0usize;
        let mut missing = 0usize;
        let mut relinked_verified = 0usize;
        for m in &loaded.inspection.media_preview {
            let Some((rewritten, exists)) = self.proxy_effective_status(m) else {
                continue;
            };
            if exists {
                linked += 1;
                if rewritten.is_some() && !m.proxy_exists_on_disk {
                    relinked_verified += 1;
                }
            } else {
                missing += 1;
            }
        }
        (linked, missing, relinked_verified)
    }

    fn media_matches_timeline_filter(&self, loaded: &LoadedProject, media_id: &str) -> bool {
        match &self.media_timeline_filter {
            MediaTimelineFilter::All => true,
            MediaTimelineFilter::SelectedTimelines => self.selected_seq_ids.iter().any(|sid| {
                loaded
                    .sequence_media_ids
                    .get(sid)
                    .is_some_and(|set| set.contains(media_id))
            }),
            MediaTimelineFilter::Timeline(sid) => loaded
                .sequence_media_ids
                .get(sid)
                .is_some_and(|set| set.contains(media_id)),
            MediaTimelineFilter::Unused => loaded
                .media_sequence_names
                .get(media_id)
                .is_none_or(|names| names.is_empty()),
        }
    }

    fn merge_inferred_relink_rules(
        &mut self,
        new_rules: Vec<PathRelinkRule>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> usize {
        let mut added = 0usize;
        // Snapshot which pre-existing rows are verified-empty before mutating `relink_rows`,
        // so rows inserted/updated during this call (or while verification is in flight) are
        // never clobbered by another rule in the same batch.
        let mut replaceable_row: Vec<bool> = (0..self.relink_rows.len())
            .map(|idx| {
                !self.media_verifying
                    && self
                        .media_rule_stats
                        .get(idx)
                        .is_some_and(|st| st.verified_on_disk == 0)
            })
            .collect();
        for rule in new_rules {
            let from_norm = rule.from_prefix.trim().replace('\\', "/");
            let to_norm = rule.to_prefix.trim().replace('\\', "/");
            let already_present = self.relink_rows.iter().any(|r| {
                r.target == rule.target
                    && r.from
                        .read(cx)
                        .value()
                        .trim()
                        .replace('\\', "/")
                        .eq_ignore_ascii_case(&from_norm)
                    && r.to
                        .read(cx)
                        .value()
                        .trim()
                        .replace('\\', "/")
                        .eq_ignore_ascii_case(&to_norm)
            });
            if already_present {
                continue;
            }
            // If an existing rule with the same target has the exact same From prefix but found
            // 0 files on disk, update its To prefix in place rather than leaving a dead rule.
            let replaceable_idx = self.relink_rows.iter().enumerate().find_map(|(idx, r)| {
                let same_target = r.target == rule.target;
                let same_from = r
                    .from
                    .read(cx)
                    .value()
                    .trim()
                    .replace('\\', "/")
                    .eq_ignore_ascii_case(&from_norm);
                let zero_verified = replaceable_row.get(idx).copied().unwrap_or(false);
                (same_target && same_from && zero_verified).then_some(idx)
            });
            if let Some(idx) = replaceable_idx {
                let rt = self.relink_rows[idx].to.clone();
                rt.update(cx, |i, cx| i.set_value(rule.to_prefix.clone(), window, cx));
                if let Some(slot) = replaceable_row.get_mut(idx) {
                    *slot = false;
                }
            } else {
                // If an existing broader rule with overlapping target already matches `rule.from_prefix`,
                // place this more specific rule BEFORE it so first-match-wins lets it take effect.
                let shadow_idx = self.relink_rows.iter().position(|r| {
                    if !r.target.overlaps(rule.target) {
                        return false;
                    }
                    let ef = r.from.read(cx).value().to_string();
                    let et = r.to.read(cx).value().to_string();
                    if ef.trim().is_empty() || et.trim().is_empty() {
                        return false;
                    }
                    let existing_rule = PathRelinkRule::with_target(ef, et, r.target);
                    nle_core::preview_relink_path(
                        &rule.from_prefix,
                        std::slice::from_ref(&existing_rule),
                    )
                    .is_some()
                });
                let usable_empty_idx = self.relink_rows.iter().position(|r| {
                    r.from.read(cx).value().trim().is_empty()
                        && r.to.read(cx).value().trim().is_empty()
                })
                .filter(|&empty_idx| shadow_idx.is_none_or(|s| empty_idx < s));
                if let Some(empty_idx) = usable_empty_idx {
                    self.relink_rows[empty_idx].target = rule.target;
                    let rf = self.relink_rows[empty_idx].from.clone();
                    let rt = self.relink_rows[empty_idx].to.clone();
                    rf.update(cx, |i, cx| i.set_value(rule.from_prefix.clone(), window, cx));
                    rt.update(cx, |i, cx| i.set_value(rule.to_prefix.clone(), window, cx));
                    if let Some(slot) = replaceable_row.get_mut(empty_idx) {
                        *slot = false;
                    }
                } else {
                    let insert_at = shadow_idx.unwrap_or(self.relink_rows.len());
                    self.insert_relink_row(
                        insert_at,
                        rule.from_prefix.clone(),
                        rule.to_prefix.clone(),
                        rule.target,
                        window,
                        cx,
                    );
                    replaceable_row.insert(insert_at, false);
                }
            }
            added += 1;
        }
        added
    }

    fn on_search_folder_for_media(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.media_folder_scanning || self.media_folder_dialog_open {
            return;
        }
        let Some(loaded) = self.loaded.as_ref() else {
            return;
        };

        let tab = self.media_link_tab;
        let is_proxy = tab.is_proxy();
        let target = tab.default_target();
        let kind_label = if is_proxy { "proxy" } else { "HiRes" };

        let has_missing = loaded.inspection.media_preview.iter().any(|m| {
            if is_proxy {
                m.proxy_path.as_ref().is_some_and(|p| !p.trim().is_empty())
                    && !self
                        .proxy_effective_status(m)
                        .map(|(_, ok)| ok)
                        .unwrap_or(m.proxy_exists_on_disk)
            } else {
                !m.path.trim().is_empty() && !self.media_effective_status(m).1
            }
        });
        if !has_missing {
            self.media_relink_feedback = Some((
                PillTone::Green,
                if is_proxy {
                    "All project proxy files are already linked on disk.".to_string()
                } else {
                    "All project HiRes media files are already linked on disk.".to_string()
                },
            ));
            cx.notify();
            return;
        }

        let epoch = self.project_epoch;
        let initial_dir = self
            .relink_rows
            .iter()
            .rev()
            .filter(|r| r.target.applies_to(is_proxy))
            .find_map(|r| {
                let v = r.to.read(cx).value().trim().to_string();
                (!v.is_empty()).then(|| PathBuf::from(v))
            })
            .or_else(|| self.current_settings(cx).last_dir_path());
        self.media_folder_dialog_open = true;

        cx.spawn_in(window, async move |this, cx| {
            let valid_dir = cx
                .background_executor()
                .spawn(async move {
                    initial_dir.and_then(|p| {
                        if p.is_dir() {
                            Some(p)
                        } else {
                            p.parent()
                                .filter(|parent| parent.is_dir())
                                .map(Path::to_path_buf)
                        }
                    })
                })
                .await;

            let mut dialog = rfd::AsyncFileDialog::new().set_title(if is_proxy {
                "Search Folder for Missing Proxy Files"
            } else {
                "Search Folder for Missing HiRes Media"
            });
            if let Some(dir) = valid_dir {
                dialog = dialog.set_directory(dir);
            }
            let handle_opt = dialog.pick_folder().await;
            let Some(handle) = handle_opt else {
                let _ = this.update(cx, |this, _| {
                    this.media_folder_dialog_open = false;
                });
                return;
            };
            let picked_dir = handle.path().to_path_buf();
            let folder_display = picked_dir
                .file_name()
                .and_then(|s| s.to_str())
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .unwrap_or_else(|| picked_dir.to_string_lossy().into_owned());

            // Snapshot missing/linked items *after* the folder dialog returns so any relink edits
            // made while the dialog was open are reflected accurately.
            let scan_prep = match this.update(cx, |this, cx| {
                this.media_folder_dialog_open = false;
                if this.project_epoch != epoch || this.media_folder_scanning {
                    return None;
                }
                let loaded = this.loaded.as_ref()?;
                let mut missing_items: Vec<(String, String)> = Vec::new();
                let mut already_linked_paths: Vec<String> = Vec::new();
                for m in &loaded.inspection.media_preview {
                    if is_proxy {
                        let Some(ppath) = m.proxy_path.as_ref().filter(|p| !p.trim().is_empty())
                        else {
                            continue;
                        };
                        let exists = this
                            .proxy_effective_status(m)
                            .map(|(_, ok)| ok)
                            .unwrap_or(m.proxy_exists_on_disk);
                        if exists {
                            already_linked_paths.push(ppath.clone());
                        } else {
                            missing_items.push((m.id.clone(), ppath.clone()));
                        }
                    } else {
                        if m.path.trim().is_empty() {
                            continue;
                        }
                        let (_, exists) = this.media_effective_status(m);
                        if exists {
                            already_linked_paths.push(m.path.clone());
                        } else {
                            missing_items.push((m.id.clone(), m.path.clone()));
                        }
                    }
                }
                if missing_items.is_empty() {
                    this.media_relink_feedback = Some((
                        PillTone::Green,
                        if is_proxy {
                            "All project proxy files are already linked on disk.".to_string()
                        } else {
                            "All project HiRes media files are already linked on disk.".to_string()
                        },
                    ));
                    cx.notify();
                    return None;
                }
                let missing_count = missing_items.len();
                this.media_folder_scan_epoch = this.media_folder_scan_epoch.wrapping_add(1);
                this.media_folder_scanning = true;
                this.media_relink_feedback = Some((
                    PillTone::Cyan,
                    format!(
                        "Searching \"{folder_display}\" for {missing_count} missing {kind_label} file(s)..."
                    ),
                ));
                cx.notify();
                Some((
                    this.media_folder_scan_epoch,
                    missing_items,
                    already_linked_paths,
                ))
            }) {
                Ok(Some(prep)) => prep,
                _ => return,
            };
            let (scan_epoch, missing_items, already_linked_paths) = scan_prep;

            let search_root = picked_dir.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    backend::search_folder_for_missing_media(
                        &search_root,
                        &missing_items,
                        &already_linked_paths,
                        target,
                    )
                })
                .await;

            let _ = this.update_in(cx, |this, window, cx| {
                if this.project_epoch != epoch || this.media_folder_scan_epoch != scan_epoch {
                    return;
                }
                this.media_folder_scanning = false;
                // Remember searched folder as last directory for convenience
                if let Some(global) = cx.try_global::<AppSettingsGlobal>()
                    && global.0.remember_last_directory
                {
                    let dir_str = picked_dir.to_string_lossy().into_owned();
                    if global.0.last_directory.as_deref() != Some(dir_str.as_str()) {
                        let updated = {
                            let g = cx.global_mut::<AppSettingsGlobal>();
                            g.0.last_directory = Some(dir_str);
                            g.0.clone()
                        };
                        Self::persist_settings_coalesced(updated, cx);
                    }
                }

                let added_rules =
                    this.merge_inferred_relink_rules(result.inferred_rules, window, cx);
                let limit_note = if result.hit_scan_limit {
                    " (scan limit reached — try a more specific subfolder)"
                } else {
                    ""
                };
                let rules_note = match added_rules {
                    0 => String::new(),
                    1 => format!(" · added 1 {kind_label} rule"),
                    n => format!(" · added {n} {kind_label} rules"),
                };
                this.media_relink_feedback = Some(if result.matched_count == 0 {
                    (
                        PillTone::Amber,
                        format!(
                            "No {kind_label} matches found in \"{folder_display}\" (scanned {} file(s) for {} missing {kind_label}).{limit_note}",
                            result.scanned_files, result.searched_missing_count
                        ),
                    )
                } else if result.unmatched_count == 0 {
                    (
                        PillTone::Green,
                        format!(
                            "Found all {} missing {kind_label} file(s) in \"{folder_display}\"{rules_note}.{limit_note}",
                            result.matched_count
                        ),
                    )
                } else {
                    (
                        PillTone::Cyan,
                        format!(
                            "Found {} of {} missing {kind_label} file(s) in \"{folder_display}\" ({} still missing{rules_note}).{limit_note}",
                            result.matched_count,
                            result.searched_missing_count,
                            result.unmatched_count
                        ),
                    )
                });
                this.refresh_media_relink_status(cx);
            });
        })
        .detach();
    }

    fn on_locate_media_file(
        &mut self,
        media_name: String,
        old_path: String,
        target: RelinkTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let epoch = self.project_epoch;
        let is_proxy = target == RelinkTarget::Proxy;
        let kind_label = if is_proxy { "proxy" } else { "HiRes" };
        let initial_dir = self
            .relink_rows
            .iter()
            .rev()
            .filter(|r| r.target.applies_to(is_proxy))
            .find_map(|r| {
                let v = r.to.read(cx).value().trim().to_string();
                (!v.is_empty()).then(|| PathBuf::from(v))
            })
            .or_else(|| self.current_settings(cx).last_dir_path());

        cx.spawn_in(window, async move |this, cx| {
            let valid_dir = cx
                .background_executor()
                .spawn(async move {
                    initial_dir.and_then(|p| {
                        if p.is_dir() {
                            Some(p)
                        } else {
                            p.parent().filter(|parent| parent.is_dir()).map(Path::to_path_buf)
                        }
                    })
                })
                .await;
            let mut dialog = rfd::AsyncFileDialog::new().set_title(format!(
                "Locate {} \"{media_name}\"",
                if is_proxy { "Proxy" } else { "HiRes Media" }
            ));
            if let Some(dir) = valid_dir {
                dialog = dialog.set_directory(dir);
            }
            let Some(handle) = dialog.pick_file().await else {
                return;
            };
            let picked = handle.path().to_path_buf();
            let picked_str = picked.to_string_lossy().into_owned();
            let rule = backend::infer_relink_rule_for_target(&old_path, &picked_str, target);
            let is_folder_rule = !rule
                .from_prefix
                .trim()
                .replace('\\', "/")
                .eq_ignore_ascii_case(&old_path.trim().replace('\\', "/"));

            let _ = this.update_in(cx, |this, window, cx| {
                if this.project_epoch != epoch {
                    return;
                }
                this.remember_directory(&picked, cx);
                let _ = this.merge_inferred_relink_rules(vec![rule], window, cx);
                this.media_relink_feedback = Some((
                    PillTone::Green,
                    if is_folder_rule {
                        format!(
                            "Located {kind_label} \"{media_name}\" — added {kind_label} folder prefix rule for sibling files."
                        )
                    } else {
                        format!(
                            "Located {kind_label} \"{media_name}\" — added exact {kind_label} file relink rule."
                        )
                    },
                ));
                this.refresh_media_relink_status(cx);
            });
        })
        .detach();
    }

    pub fn enqueue_pending_settings_for_quit(&mut self, cx: &mut Context<Self>) {
        self.settings_view
            .update(cx, |view, cx| view.enqueue_pending_settings_sync(cx));
    }

    fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings_view
            .update(cx, |view, cx| view.flush_pending_settings(cx));
        self.active_page = ActivePage::Converter;
        self.needs_reanalyze_on_render = false;
        if self.loaded.is_some() {
            self.reanalyze_effects(window, cx);
        }
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    pub fn toggle_settings_in_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_page == ActivePage::Settings {
            self.close_settings(window, cx);
        } else {
            self.show_media_link_overlay = false;
            self.show_capcut_overlay = false;
            self.active_page = ActivePage::Settings;
            window.focus(&self.focus_handle, cx);
            cx.notify();
        }
    }

    pub fn open_settings_section(
        &mut self,
        section: SettingsSection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_media_link_overlay = false;
        self.show_capcut_overlay = false;
        self.active_page = ActivePage::Settings;
        self.settings_view.update(cx, |view, cx| {
            view.set_section(section, cx);
        });
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    pub fn trigger_open_path(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.open_project_path(path, window, cx);
    }

    pub fn trigger_open_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.on_open_file(window, cx);
    }

    pub fn trigger_open_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.on_open_folder(window, cx);
    }

    pub fn trigger_open_capcut_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.active_page = ActivePage::Converter;
        self.show_media_link_overlay = false;
        self.show_capcut_overlay = true;
        self.error_msg = None;
        self.capcut_search_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        window.focus(&self.focus_handle, cx);
        self.scan_capcut_projects(window, cx);
    }

    fn scan_capcut_projects(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.capcut_scan_epoch = self.capcut_scan_epoch.wrapping_add(1);
        let epoch = self.capcut_scan_epoch;
        self.capcut_scanning = true;
        let custom_root = self.capcut_custom_root.clone();
        cx.notify();

        cx.spawn_in(window, async move |this, cx| {
            let (searched_roots, first_existing_root, projects) = cx
                .background_executor()
                .spawn(async move {
                    let (searched, projects) = if let Some(root) = custom_root {
                        let projects = backend::discover_capcut_projects_in_root(&root);
                        (vec![root], projects)
                    } else {
                        let res = backend::discover_local_capcut_projects();
                        (res.searched_roots, res.projects)
                    };
                    let first_existing = searched.iter().find(|p| p.is_dir()).cloned();
                    (searched, first_existing, projects)
                })
                .await;

            let _ = this.update(cx, |this, cx| {
                if this.capcut_scan_epoch == epoch {
                    this.capcut_scanning = false;
                    this.capcut_searched_roots = searched_roots;
                    this.capcut_first_existing_root = first_existing_root;
                    this.capcut_projects = projects;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn on_browse_capcut_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let start_dir = self
            .capcut_custom_root
            .clone()
            .or_else(|| self.capcut_searched_roots.first().cloned());

        cx.spawn_in(window, async move |this, cx| {
            let valid_dir = cx
                .background_executor()
                .spawn(async move { start_dir.filter(|p| p.is_dir()) })
                .await;
            let mut dialog = rfd::AsyncFileDialog::new().set_title(
                "Select CapCut Projects Folder (com.lveditor.draft) or Single Project Folder",
            );
            if let Some(dir) = valid_dir {
                dialog = dialog.set_directory(dir);
            }
            let Some(handle) = dialog.pick_folder().await else {
                return;
            };
            let picked = handle.path().to_path_buf();
            let check_path = picked.clone();
            let is_single_project = cx
                .background_executor()
                .spawn(async move { backend::is_capcut_project_dir(&check_path) })
                .await;

            let _ = this.update_in(cx, |this, window, cx| {
                if this.busy {
                    return;
                }
                if is_single_project {
                    this.show_capcut_overlay = false;
                    this.open_project_path(picked, window, cx);
                } else {
                    this.capcut_custom_root = Some(picked);
                    this.scan_capcut_projects(window, cx);
                }
            });
        })
        .detach();
    }

    fn on_select_capcut_project(
        &mut self,
        entry: backend::CapCutProjectEntry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        if entry.is_encrypted {
            self.error_msg = Some(format!(
                "CapCut project '{}' appears to be encrypted and cannot be read directly.",
                entry.name
            ));
            self.show_capcut_overlay = false;
            cx.notify();
            return;
        }
        self.show_capcut_overlay = false;
        self.open_project_path(entry.draft_dir, window, cx);
    }

    pub fn trigger_load_demo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.on_load_demo(window, cx);
    }

    pub fn trigger_convert(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.on_convert(window, cx);
    }

    pub fn trigger_close_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if (self.loaded.is_none() && self.loaded_production.is_none()) || self.busy {
            return;
        }
        let settings = self.current_settings(cx);
        self.project_epoch = self.project_epoch.wrapping_add(1);
        self.analysis_epoch = self.analysis_epoch.wrapping_add(1);
        self.downgrade_preview_epoch = self.downgrade_preview_epoch.wrapping_add(1);
        self.downgrade_preview_loading = false;
        self.downgrade_preview = None;
        self.analyzing_effects = false;
        self.loaded = None;
        self.loaded_production = None;
        self.selected_seq_ids.clear();
        self.seq_sort_order = SequenceSortOrder::ProjectOrder;
        self.decisions.clear();
        self.effect_plan_defaults.clear();
        self.last_custom_matched.clear();
        self.effect_selects.clear();
        self.effect_subscriptions.clear();
        self.effect_filter = EffectFilter::All;
        self.report_severity_filter = None;
        self.show_report_log = false;
        self.show_media_link_overlay = false;
        self.show_capcut_overlay = false;
        self.media_link_tab = MediaLinkTab::HiRes;
        self.media_link_cache = None;
        self.media_status_filter = MediaStatusFilter::All;
        self.media_timeline_filter = MediaTimelineFilter::All;
        self.media_relink_status.clear();
        self.media_proxy_relink_status.clear();
        self.media_rule_stats.clear();
        self.media_verify_epoch = self.media_verify_epoch.wrapping_add(1);
        self.media_verifying = false;
        self.media_folder_scan_epoch = self.media_folder_scan_epoch.wrapping_add(1);
        self.media_folder_scanning = false;
        self.media_relink_feedback = None;
        self.expanded_info.clear();
        self.include_bins = settings.default_include_bins;
        self.include_unused_media = settings.default_include_unused_media;
        self.include_markers = settings.default_include_markers;
        self.include_clip_colors = settings.default_include_clip_colors;
        self.include_lumetri = settings.default_include_lumetri;
        self.inject_fx_markers = settings.default_inject_fx_markers;
        self.flatten_nested_and_multicam = settings.default_flatten_nested;
        self.extract_bundle_media = settings.default_extract_bundle_media;
        self.target_format = settings.default_target_format;
        self.target_select.update(cx, |state, cx| {
            state.set_selected_value(&settings.default_target_format, window, cx);
        });
        let default_pr = nle_pipeline::PREMIERE_DEFAULT_PROJECT_VERSION;
        self.premiere_target_version = default_pr;
        self.rebuild_premiere_version_select(None, default_pr, window, cx);
        let default_prod = nle_pipeline::PREMIERE_LAST_DENSE_VERSION;
        self.production_target_version = default_prod;
        self.rebuild_production_version_select(None, default_prod, window, cx);
        self.output_name_input
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.seq_search_input
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.effect_search_input
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.media_search_input
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.rebuild_media_timeline_select(window, cx);
        self.clear_relink_rows(window, cx);
        self.report = None;
        self.error_msg = None;
        self.status_toast = None;
        self.active_page = ActivePage::Converter;
        self.settings_view
            .update(cx, |v, cx| v.set_has_loaded_project(false, cx));
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    pub fn trigger_load_preset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.loaded.is_some() {
            self.on_load_preset(window, cx);
        }
    }

    pub fn trigger_save_preset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.loaded.is_some() {
            self.on_save_preset(window, cx);
        }
    }

    pub fn trigger_select_all_sequences(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(loaded) = &self.loaded else {
            return;
        };
        self.selected_seq_ids = loaded
            .inspection
            .sequences
            .iter()
            .map(|s| s.id.clone())
            .collect();
        self.reanalyze_effects(window, cx);
    }

    pub fn trigger_select_non_empty_sequences(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(loaded) = &self.loaded else {
            return;
        };
        self.selected_seq_ids = non_empty_sequence_ids(&loaded.inspection.sequences);
        self.reanalyze_effects(window, cx);
    }

    pub fn trigger_deselect_all_sequences(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.loaded.is_none() {
            return;
        }
        self.selected_seq_ids.clear();
        self.reanalyze_effects(window, cx);
    }

    pub fn trigger_apply_recommended_effects(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.loaded.is_some() {
            self.apply_bulk_effect_action(BulkEffectMode::Recommended, window, cx);
        }
    }

    pub fn trigger_reveal_output(&mut self, cx: &mut Context<Self>) {
        if let Some(rep) = &self.report {
            cx.reveal_path(Path::new(&rep.output_path));
        }
    }

    pub fn trigger_copy_conversion_log(&mut self, cx: &mut Context<Self>) {
        let Some(rep) = &self.report else {
            return;
        };
        if rep.messages.is_empty() {
            return;
        }
        let log_text = format_conversion_log(rep);
        cx.write_to_clipboard(ClipboardItem::new_string(log_text));
        self.set_toast("Copied conversion log to clipboard", cx);
    }

    fn apply_loaded_project(
        &mut self,
        mut payload: LoadedProject,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let settings = self.current_settings(cx);
        let custom_matched =
            apply_custom_mapping_rules(&mut payload.effect_plan, &settings.custom_mapping_rules);
        self.project_epoch = self.project_epoch.wrapping_add(1);
        self.analysis_epoch = self.analysis_epoch.wrapping_add(1);
        self.downgrade_preview_epoch = self.downgrade_preview_epoch.wrapping_add(1);
        self.downgrade_preview_loading = false;
        self.downgrade_preview = None;
        self.analyzing_effects = false;
        let seq_set: HashSet<String> = payload
            .inspection
            .sequences
            .iter()
            .map(|s| s.id.clone())
            .collect();
        let target_fmt = payload.effect_plan.target_format;

        let mut default_actions = BTreeMap::new();
        for fx in &payload.effect_plan.effects {
            let action = if fx.fidelity == MappingFidelity::NativeAutomatic
                || custom_matched.contains(&fx.key)
            {
                fx.default_action.clone()
            } else {
                match settings.default_effect_policy {
                    DefaultEffectPolicy::Recommended => fx.default_action.clone(),
                    DefaultEffectPolicy::MarkerOnly => MappingAction::PlaceMarkerOnly,
                    DefaultEffectPolicy::SkipAll => MappingAction::Skip,
                }
            };
            default_actions.insert(fx.key.clone(), action);
        }

        self.target_format = target_fmt;
        self.loaded_production = None;
        self.selected_seq_ids = seq_set;
        self.seq_sort_order = SequenceSortOrder::ProjectOrder;
        self.effect_plan_defaults = default_actions.clone();
        self.last_custom_matched = custom_matched;
        self.decisions = default_actions;
        self.include_bins = settings.default_include_bins;
        self.include_unused_media = settings.default_include_unused_media;
        self.include_markers = settings.default_include_markers;
        self.include_clip_colors = settings.default_include_clip_colors;
        self.include_lumetri = settings.default_include_lumetri;
        self.inject_fx_markers = settings.default_inject_fx_markers;
        self.flatten_nested_and_multicam = settings.default_flatten_nested;
        self.extract_bundle_media = settings.default_extract_bundle_media;
        self.effect_filter = EffectFilter::All;
        self.report_severity_filter = None;
        self.show_report_log = false;
        self.show_media_link_overlay = false;
        self.show_capcut_overlay = false;
        self.media_link_tab = MediaLinkTab::HiRes;
        self.media_link_cache = None;
        self.media_status_filter = MediaStatusFilter::All;
        self.media_timeline_filter = MediaTimelineFilter::All;
        self.media_relink_status.clear();
        self.media_proxy_relink_status.clear();
        self.media_rule_stats.clear();
        self.media_verify_epoch = self.media_verify_epoch.wrapping_add(1);
        self.media_verifying = false;
        self.media_folder_scan_epoch = self.media_folder_scan_epoch.wrapping_add(1);
        self.media_folder_scanning = false;
        self.media_relink_feedback = None;
        self.expanded_info.clear();
        self.report = None;
        self.error_msg = None;
        self.status_toast = None;
        self.active_page = ActivePage::Converter;
        let project_name = payload.inspection.name.clone();
        self.loaded = Some(payload);

        self.output_name_input
            .update(cx, |input, cx| input.set_value(project_name, window, cx));
        self.seq_search_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.effect_search_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.media_search_input
            .update(cx, |input, cx| input.set_value("", window, cx));

        // Reset relink rows when switching projects, then auto-fill defaults if enabled
        self.clear_relink_rows(window, cx);
        if settings.auto_fill_relink
            && let Some(first) = self.relink_rows.first_mut()
            && !settings.default_relink_from.trim().is_empty()
        {
            first.target = RelinkTarget::All;
            let first_from = first.from.clone();
            let first_to = first.to.clone();
            let rf = settings.default_relink_from.clone();
            let rt = settings.default_relink_to.clone();
            first_from.update(cx, |input, cx| input.set_value(rf, window, cx));
            first_to.update(cx, |input, cx| input.set_value(rt, window, cx));
        }

        self.settings_view
            .update(cx, |v, cx| v.set_has_loaded_project(true, cx));

        self.target_select.update(cx, |state, cx| {
            state.set_selected_value(&target_fmt, window, cx);
        });
        self.sync_default_premiere_target_version(window, cx);
        self.rebuild_effect_selects(window, cx);
        self.rebuild_media_timeline_select(window, cx);
        self.refresh_downgrade_preview(window, cx);
        self.refresh_media_relink_status(cx);
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn apply_loaded_production(
        &mut self,
        production: LoadedPremiereProduction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.project_epoch = self.project_epoch.wrapping_add(1);
        self.analysis_epoch = self.analysis_epoch.wrapping_add(1);
        self.downgrade_preview_epoch = self.downgrade_preview_epoch.wrapping_add(1);
        self.downgrade_preview_loading = false;
        self.downgrade_preview = None;
        self.analyzing_effects = false;
        self.loaded = None;
        self.selected_seq_ids.clear();
        self.seq_sort_order = SequenceSortOrder::ProjectOrder;
        self.decisions.clear();
        self.effect_plan_defaults.clear();
        self.last_custom_matched.clear();
        self.effect_selects.clear();
        self.effect_subscriptions.clear();
        self.report = None;
        self.report_severity_filter = None;
        self.show_report_log = false;
        self.show_media_link_overlay = false;
        self.show_capcut_overlay = false;
        self.media_link_tab = MediaLinkTab::HiRes;
        self.media_link_cache = None;
        self.media_status_filter = MediaStatusFilter::All;
        self.media_timeline_filter = MediaTimelineFilter::All;
        self.media_relink_status.clear();
        self.media_proxy_relink_status.clear();
        self.media_rule_stats.clear();
        self.media_verify_epoch = self.media_verify_epoch.wrapping_add(1);
        self.media_verifying = false;
        self.media_folder_scan_epoch = self.media_folder_scan_epoch.wrapping_add(1);
        self.media_folder_scanning = false;
        self.media_relink_feedback = None;
        self.expanded_info.clear();
        self.seq_search_input
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.effect_search_input
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.media_search_input
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.rebuild_media_timeline_select(window, cx);
        self.clear_relink_rows(window, cx);
        self.error_msg = None;
        self.status_toast = None;
        self.active_page = ActivePage::Converter;

        let target_ver = production
            .version_info
            .suggested_downgrade_version
            .unwrap_or(nle_pipeline::PREMIERE_FIRST_PRODUCTION_VERSION);
        let current_ver = Some(production.version_info.project_version);
        self.production_target_version = target_ver;
        self.rebuild_production_version_select(current_ver, target_ver, window, cx);
        self.loaded_production = Some(production);
        self.settings_view
            .update(cx, |v, cx| v.set_has_loaded_project(false, cx));
        self.refresh_downgrade_preview(window, cx);
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn rebuild_premiere_version_select(
        &mut self,
        current_version: Option<u32>,
        selected_version: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items = premiere_version_items(current_version);
        let row = items
            .iter()
            .position(|item| item.version == selected_version)
            .unwrap_or(0);
        let select = cx.new(|cx| {
            SelectState::new(items, Some(IndexPath::default().row(row)), window, cx)
        });
        let sub = cx.subscribe_in(
            &select,
            window,
            |this, _select, event: &SelectEvent<Vec<PremiereVersionItem>>, window, cx| {
                if this.busy {
                    return;
                }
                if let SelectEvent::Confirm(Some(new_ver)) = event
                    && *new_ver != this.premiere_target_version
                {
                    this.premiere_target_version = *new_ver;
                    this.refresh_downgrade_preview(window, cx);
                    cx.notify();
                }
            },
        );
        self.premiere_version_select = select;
        self._premiere_ver_subscription = sub;
    }

    fn rebuild_production_version_select(
        &mut self,
        current_version: Option<u32>,
        selected_version: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items = premiere_production_version_items(current_version);
        let row = items
            .iter()
            .position(|item| item.version == selected_version)
            .unwrap_or(0);
        let select = cx.new(|cx| {
            SelectState::new(items, Some(IndexPath::default().row(row)), window, cx)
        });
        let sub = cx.subscribe_in(
            &select,
            window,
            |this, _select, event: &SelectEvent<Vec<PremiereVersionItem>>, window, cx| {
                if this.busy {
                    return;
                }
                if let SelectEvent::Confirm(Some(new_ver)) = event
                    && *new_ver != this.production_target_version
                {
                    this.production_target_version = *new_ver;
                    this.refresh_downgrade_preview(window, cx);
                    cx.notify();
                }
            },
        );
        self.production_version_select = select;
        self._production_ver_subscription = sub;
    }

    fn apply_loaded_input(
        &mut self,
        input: LoadedInput,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match input {
            LoadedInput::Project(payload) => self.apply_loaded_project(*payload, window, cx),
            LoadedInput::PremiereProduction(prod) => {
                self.apply_loaded_production(prod, window, cx)
            }
        }
    }

    fn sync_default_premiere_target_version(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current_version = self.loaded.as_ref().and_then(|loaded| {
            (loaded.inspection.source_format == NleFormat::PremierePro)
                .then_some(loaded.premiere_source_version)
                .flatten()
        });
        let desired = if let Some(src_v) = current_version {
            nle_pipeline::previous_premiere_release(src_v)
                .map(|r| r.project_version)
                .unwrap_or(nle_pipeline::PREMIERE_DEFAULT_PROJECT_VERSION)
        } else {
            nle_pipeline::PREMIERE_DEFAULT_PROJECT_VERSION
        };
        self.premiere_target_version = desired;
        self.rebuild_premiere_version_select(current_version, desired, window, cx);
    }

    /// True when the loaded project is a disk `.prproj` being downgraded to an older Premiere Pro
    /// version — handled via lossless XML-preserving downgrade instead of IR round-trip.
    fn is_direct_premiere_downgrade(&self) -> bool {
        let Some(loaded) = self.loaded.as_ref() else {
            return false;
        };
        loaded.inspection.source_format == NleFormat::PremierePro
            && self.target_format == NleFormat::PremierePro
            && loaded.source_path_buf.is_some()
            && loaded
                .premiere_source_version
                .is_some_and(|src_v| self.premiere_target_version < src_v)
    }

    fn refresh_downgrade_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.downgrade_preview_epoch = self.downgrade_preview_epoch.wrapping_add(1);
        let epoch = self.downgrade_preview_epoch;

        // Case 1: Premiere Production folder or .prodset loaded
        if let Some(prod) = self.loaded_production.as_ref() {
            let target_ver = self.production_target_version;
            if target_ver >= prod.version_info.project_version
                || target_ver < nle_pipeline::PREMIERE_FIRST_PRODUCTION_VERSION
            {
                self.downgrade_preview_loading = false;
                self.downgrade_preview = None;
                cx.notify();
                return;
            }
            let src_path = prod.source_path.clone();
            self.downgrade_preview_loading = true;
            cx.notify();
            cx.spawn_in(window, async move |this, cx| {
                let res = cx
                    .background_executor()
                    .spawn(async move {
                        backend::preview_premiere_downgrade_path(&src_path, target_ver)
                    })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    if this.downgrade_preview_epoch != epoch {
                        return;
                    }
                    this.downgrade_preview_loading = false;
                    this.downgrade_preview = res.ok();
                    cx.notify();
                });
            })
            .detach();
            return;
        }

        // Case 2: Direct lossless .prproj downgrade (scan raw XML on disk)
        if self.is_direct_premiere_downgrade()
            && let Some(loaded) = self.loaded.as_ref()
            && let Some(src_path) = loaded.source_path_buf.clone()
        {
            let target_ver = self.premiere_target_version;
            self.downgrade_preview_loading = true;
            cx.notify();
            cx.spawn_in(window, async move |this, cx| {
                let res = cx
                    .background_executor()
                    .spawn(async move {
                        backend::preview_premiere_downgrade_path(&src_path, target_ver)
                    })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    if this.downgrade_preview_epoch != epoch {
                        return;
                    }
                    this.downgrade_preview_loading = false;
                    this.downgrade_preview = res.ok();
                    cx.notify();
                });
            })
            .detach();
            return;
        }

        // Case 3: Cross-NLE (or demo) export targeting an older Premiere Pro release (< v45)
        if let Some(loaded) = self.loaded.as_ref()
            && self.target_format == NleFormat::PremierePro
            && self.premiere_target_version < nle_pipeline::PREMIERE_DEFAULT_PROJECT_VERSION
        {
            let target_ver = self.premiere_target_version;
            let project_clone = loaded.project.clone();
            self.downgrade_preview_loading = true;
            cx.notify();
            cx.spawn_in(window, async move |this, cx| {
                let preview = cx
                    .background_executor()
                    .spawn(async move {
                        backend::preview_project_premiere_compatibility(&project_clone, target_ver)
                    })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    if this.downgrade_preview_epoch != epoch {
                        return;
                    }
                    this.downgrade_preview_loading = false;
                    this.downgrade_preview = Some(preview);
                    cx.notify();
                });
            })
            .detach();
            return;
        }

        self.downgrade_preview_loading = false;
        self.downgrade_preview = None;
        cx.notify();
    }

    fn reanalyze_effects(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.analysis_epoch = self.analysis_epoch.wrapping_add(1);
        let epoch = self.analysis_epoch;
        let Some(loaded) = self.loaded.as_ref() else {
            self.analyzing_effects = false;
            return;
        };
        if self.selected_seq_ids.is_empty() && !loaded.project.sequences.is_empty() {
            let empty_plan = nle_effects::EffectMappingPlan {
                source_format: loaded.project.source_format,
                target_format: self.target_format,
                selected_sequence_ids: Vec::new(),
                effects: Vec::new(),
                native_auto_count: 0,
                needs_user_review_count: 0,
                unmapped_count: 0,
            };
            self.analyzing_effects = false;
            self.apply_reanalyzed_effect_plan(empty_plan, window, cx);
            return;
        }

        self.analyzing_effects = true;
        let project_clone = loaded.project.clone();
        let seqs: Vec<String> = self.selected_seq_ids.iter().cloned().collect();
        let target_format = self.target_format;
        cx.notify();

        cx.spawn_in(window, async move |this, cx| {
            let new_plan = cx
                .background_executor()
                .spawn(async move { analyze_project_effects(&project_clone, &seqs, target_format) })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.analysis_epoch != epoch {
                    return;
                }
                this.analyzing_effects = false;
                this.apply_reanalyzed_effect_plan(new_plan, window, cx);
            });
        })
        .detach();
    }

    fn apply_reanalyzed_effect_plan(
        &mut self,
        mut new_plan: nle_effects::EffectMappingPlan,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let settings = self.current_settings(cx);
        let custom_matched =
            apply_custom_mapping_rules(&mut new_plan, &settings.custom_mapping_rules);
        if self.loaded.is_none() {
            return;
        }

        // Preserve existing user decisions whenever the saved action is still valid for the new plan
        // (e.g. toggling a sequence checkbox no longer wipes customized mappings), while adopting
        // newly added, edited, or removed custom rules for effects still at their previous default.
        let (next_actions, next_defaults) = resolve_reanalyzed_effect_decisions(
            &new_plan,
            &custom_matched,
            settings.default_effect_policy,
            &self.decisions,
            &self.effect_plan_defaults,
            &self.last_custom_matched,
        );

        self.decisions = next_actions;
        self.effect_plan_defaults = next_defaults;
        self.last_custom_matched = custom_matched;
        if let Some(loaded) = self.loaded.as_mut() {
            loaded.effect_plan = new_plan;
        }
        self.rebuild_effect_selects(window, cx);
        cx.notify();
    }

    fn apply_bulk_effect_action(
        &mut self,
        mode: BulkEffectMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.analyzing_effects {
            return;
        }
        let Some(loaded) = self.loaded.as_ref() else {
            return;
        };
        for fx in &loaded.effect_plan.effects {
            let action = if fx.fidelity == MappingFidelity::NativeAutomatic {
                fx.default_action.clone()
            } else {
                match mode {
                    BulkEffectMode::Recommended => fx.default_action.clone(),
                    BulkEffectMode::MarkerOnly => MappingAction::PlaceMarkerOnly,
                    BulkEffectMode::SkipAll => MappingAction::Skip,
                }
            };
            let items = effect_action_items(fx);
            let resolved_action = find_matching_effect_action_index(&items, &action)
                .map(|idx| items[idx].action.clone())
                .unwrap_or(action);
            if let Some(sel) = self.effect_selects.get(&fx.key) {
                sel.update(cx, |state, cx| {
                    state.set_selected_value(&resolved_action, window, cx);
                });
            }
            self.decisions.insert(fx.key.clone(), resolved_action);
        }
        cx.notify();
    }

    fn rebuild_effect_selects(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.effect_selects.clear();
        self.effect_subscriptions.clear();

        let Some(loaded) = self.loaded.as_ref() else {
            return;
        };

        for fx in &loaded.effect_plan.effects {
            let items = effect_action_items(fx);
            let current = self.decisions.get(&fx.key).unwrap_or(&fx.default_action);
            let selected_row = find_matching_effect_action_index(&items, current).unwrap_or(0);

            let select_entity = cx.new(|cx| {
                SelectState::new(
                    items,
                    Some(IndexPath::default().row(selected_row)),
                    window,
                    cx,
                )
            });

            let key = fx.key.clone();
            let sub = cx.subscribe_in(
                &select_entity,
                window,
                move |this, _select, event: &SelectEvent<Vec<EffectActionItem>>, _window, cx| {
                    if let SelectEvent::Confirm(Some(action)) = event {
                        this.decisions.insert(key.clone(), action.clone());
                        cx.notify();
                    }
                },
            );

            self.effect_selects.insert(fx.key.clone(), select_entity);
            self.effect_subscriptions.push(sub);
        }
    }

    fn open_project_path(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.open_project_path_with_toast(path, None, window, cx);
    }

    fn open_project_path_with_toast(
        &mut self,
        path: PathBuf,
        post_toast: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.busy_label = Some("Inspecting project...".into());
        self.error_msg = None;
        let requested_target = self.current_settings(cx).default_target_format;
        let remembered_path = path.clone();
        cx.notify();

        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { backend::load_and_inspect_input(&path, requested_target) })
                .await;

            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                this.busy_label = None;
                match result {
                    Ok(payload) => {
                        this.record_opened_project_path(&remembered_path, cx);
                        this.apply_loaded_input(payload, window, cx);
                        if let Some(msg) = post_toast {
                            this.set_toast(msg, cx);
                        }
                    }
                    Err(err) => {
                        this.error_msg = Some(err);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn on_open_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.busy_label = Some("Opening project...".into());
        self.error_msg = None;
        let settings = self.current_settings(cx);
        let requested_target = settings.default_target_format;
        let last_dir = settings.last_dir_path();
        cx.notify();

        #[cfg(target_os = "macos")]
        let macos_prompt = {
            let _ = &last_dir;
            cx.prompt_for_paths(PathPromptOptions {
                files: true,
                directories: true,
                multiple: false,
                prompt: Some("Open Project".into()),
            })
        };

        cx.spawn_in(window, async move |this, cx| {
            #[cfg(target_os = "macos")]
            let picked_path: Option<PathBuf> = macos_prompt
                .await
                .ok()
                .and_then(|res| res.ok())
                .flatten()
                .and_then(|paths| paths.into_iter().next());

            #[cfg(not(target_os = "macos"))]
            let picked_path: Option<PathBuf> = {
                let mut dialog = rfd::AsyncFileDialog::new()
                    .set_title("Open NLE Project")
                    .add_filter(
                        "NLE Projects",
                        &[
                            "prproj",
                            "prodset",
                            "drp",
                            "drt",
                            "fcpbundle",
                            "fcpxml",
                            "fcpxmld",
                            "avp",
                            "avb",
                            "kdenlive",
                            "fcproj",
                            "osp",
                            "otio",
                            "otiod",
                            "otioz",
                            "xml",
                            "edl",
                            "aaf",
                            "nleproject",
                            "nleprojz",
                            "json",
                        ],
                    )
                    .add_filter("Premiere Pro Project / Production", &["prproj", "prodset"])
                    .add_filter("DaVinci Resolve Project", &["drp", "drt"])
                    .add_filter(
                        "Final Cut Pro Library / XML",
                        &["fcpbundle", "fcpxml", "fcpxmld"],
                    )
                    .add_filter("Avid Media Composer Project / Bin", &["avp", "avb"])
                    .add_filter("Kdenlive Project", &["kdenlive"])
                    .add_filter("FilmCraft Project", &["fcproj"])
                    .add_filter("OpenShot Project", &["osp"])
                    .add_filter("CapCut Draft (draft_info.json)", &["json"])
                    .add_filter("OpenTimelineIO", &["otio", "otiod", "otioz"])
                    .add_filter("FCP7 XML (XMEML)", &["xml"])
                    .add_filter("CMX 3600 EDL", &["edl"])
                    .add_filter("AAF (Advanced Authoring Format)", &["aaf"])
                    .add_filter("Universal NLE Project", &["nleproject", "nleprojz"]);
                let valid_dir = cx
                    .background_executor()
                    .spawn(async move { last_dir.filter(|p| p.is_dir()) })
                    .await;
                if let Some(dir) = valid_dir {
                    dialog = dialog.set_directory(dir);
                }
                dialog.pick_file().await.map(|h| h.path().to_path_buf())
            };

            let Some(path) = picked_path else {
                let _ = this.update(cx, |this, cx| {
                    this.busy = false;
                    this.busy_label = None;
                    cx.notify();
                });
                return;
            };

            let remembered_path = path.clone();
            let result = cx
                .background_executor()
                .spawn(async move { backend::load_and_inspect_input(&path, requested_target) })
                .await;

            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                this.busy_label = None;
                match result {
                    Ok(payload) => {
                        this.record_opened_project_path(&remembered_path, cx);
                        this.apply_loaded_input(payload, window, cx);
                    }
                    Err(err) => {
                        this.error_msg = Some(err);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn on_open_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.busy_label = Some("Opening project bundle...".into());
        self.error_msg = None;
        let settings = self.current_settings(cx);
        let requested_target = settings.default_target_format;
        let last_dir = settings.last_dir_path();
        cx.notify();

        cx.spawn_in(window, async move |this, cx| {
            let valid_dir = cx
                .background_executor()
                .spawn(async move { last_dir.filter(|p| p.is_dir()) })
                .await;
            let mut dialog = rfd::AsyncFileDialog::new()
                .set_title("Open Project Folder / Bundle (Premiere Production, Avid Project, CapCut Draft, .fcpbundle, .fcpxmld, .otiod)");
            if let Some(dir) = valid_dir {
                dialog = dialog.set_directory(dir);
            }
            let picked = dialog.pick_folder().await;

            let Some(handle) = picked else {
                let _ = this.update(cx, |this, cx| {
                    this.busy = false;
                    this.busy_label = None;
                    cx.notify();
                });
                return;
            };

            let path = handle.path().to_path_buf();
            let remembered_path = path.clone();
            let result = cx
                .background_executor()
                .spawn(async move { backend::load_and_inspect_input(&path, requested_target) })
                .await;

            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                this.busy_label = None;
                match result {
                    Ok(payload) => {
                        this.record_opened_project_path(&remembered_path, cx);
                        this.apply_loaded_input(payload, window, cx);
                    }
                    Err(err) => {
                        this.error_msg = Some(err);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn on_load_demo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.busy_label = Some("Loading demo project...".into());
        self.error_msg = None;
        let requested_target = self.current_settings(cx).default_target_format;
        cx.notify();

        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { backend::load_demo_project(requested_target) })
                .await;

            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                this.busy_label = None;
                match result {
                    Ok(payload) => this.apply_loaded_project(payload, window, cx),
                    Err(err) => {
                        this.error_msg = Some(err);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn on_convert(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if self.loaded_production.is_some() {
            self.on_downgrade_production(window, cx);
            return;
        }
        if self.is_direct_premiere_downgrade() {
            self.on_direct_premiere_downgrade(window, cx);
            return;
        }
        if self.analyzing_effects {
            return;
        }
        let Some(loaded) = self.loaded.as_ref() else {
            return;
        };
        if self.selected_seq_ids.is_empty() {
            self.error_msg = Some("Select at least one sequence to convert.".into());
            cx.notify();
            return;
        }

        let target_format = self.target_format;
        let ext = target_format.default_extension();
        let edited_name = self.output_name_input.read(cx).value().trim().to_string();
        let effective_name = if edited_name.is_empty() {
            loaded.inspection.name.clone()
        } else {
            edited_name
        };
        let safe_stem: String = effective_name
            .chars()
            .map(|c| if "\\/:*?\"<>|".contains(c) { '_' } else { c })
            .collect();
        let safe_stem = safe_stem.trim();
        let default_name = format!(
            "{}.{}",
            if safe_stem.is_empty() {
                "Converted_Project"
            } else {
                safe_stem
            },
            ext
        );
        let filter_name = target_format.display_name();

        let relink_rules = self.active_relink_rules(cx);
        let extract_bundle_media = self.extract_bundle_media;
        let source_archive_path = loaded.source_path_buf.clone();

        let premiere_target_version =
            (target_format == NleFormat::PremierePro).then_some(self.premiere_target_version);

        let settings = self.current_settings(cx);
        let options = ConversionOptions {
            target_format,
            project_name: Some(effective_name),
            selected_sequence_ids: self.selected_seq_ids.iter().cloned().collect(),
            include_bins: self.include_bins,
            include_unused_media: self.include_unused_media,
            include_markers: self.include_markers,
            include_clip_colors: self.include_clip_colors,
            include_lumetri_grades: self.include_lumetri,
            inject_effect_review_markers: self.inject_fx_markers,
            flatten_nested_and_multicam: self.flatten_nested_and_multicam,
            relink_rules,
            premiere_target_version,
            fcp_note_mapping: settings.default_fcp_note_mapping,
        };
        let decisions = UserEffectDecisions {
            actions: self.decisions.clone(),
        };

        self.busy = true;
        self.busy_label = Some("Choose save location...".into());
        self.error_msg = None;
        self.status_toast = None;
        let last_dir = settings.last_dir_path();
        let auto_reveal = settings.auto_reveal_output;
        cx.notify();

        cx.spawn_in(window, async move |this, cx| {
            let expected_exts: &[&str] = match target_format {
                NleFormat::NleProject => &["nleproject", "nleprojz"],
                NleFormat::DaVinciResolve => &["drp"],
                _ => &[ext],
            };
            let valid_dir = cx
                .background_executor()
                .spawn(async move { last_dir.filter(|p| p.is_dir()) })
                .await;
            let mut dialog = rfd::AsyncFileDialog::new()
                .set_title("Save Converted Project")
                .set_file_name(&default_name)
                .add_filter(filter_name, expected_exts);
            if let Some(dir) = valid_dir {
                dialog = dialog.set_directory(dir);
            }
            let saved = dialog.save_file().await;

            let Some(handle) = saved else {
                let _ = this.update(cx, |this, cx| {
                    this.busy = false;
                    this.busy_label = None;
                    cx.notify();
                });
                return;
            };

            let chosen_path = handle.path().to_path_buf();
            let output_path = ensure_file_extension(chosen_path.clone(), expected_exts, ext);
            let check_src = source_archive_path.clone();
            let check_out = output_path.clone();
            let check_chosen = chosen_path.clone();
            let (same_as_source, appended_ext_exists) = cx
                .background_executor()
                .spawn(async move {
                    let same = check_src
                        .as_deref()
                        .is_some_and(|src| nle_pipeline::paths_refer_to_same_file(src, &check_out));
                    let clobber = check_out != check_chosen && check_out.exists();
                    (same, clobber)
                })
                .await;
            if same_as_source {
                let _ = this.update(cx, |this, cx| {
                    this.busy = false;
                    this.busy_label = None;
                    this.error_msg = Some(
                        "Cannot overwrite the currently open source project file in place. Choose a different output filename."
                            .into(),
                    );
                    cx.notify();
                });
                return;
            }
            if appended_ext_exists {
                let _ = this.update(cx, |this, cx| {
                    this.busy = false;
                    this.busy_label = None;
                    this.error_msg = Some(format!(
                        "Refusing to overwrite existing file '{}' after appending extension '.{ext}'. Choose the file explicitly or pick a different name.",
                        output_path.display()
                    ));
                    cx.notify();
                });
                return;
            }
            let remembered_path = output_path.clone();

            // Clone `Project` only after the user confirms a save destination, and hand
            // ownership directly to `run_conversion_owned` to avoid a second deep clone.
            let project_opt = this
                .update(cx, |this, cx| {
                    this.busy_label = Some("Converting project...".into());
                    cx.notify();
                    this.loaded.as_ref().map(|l| l.project.clone())
                })
                .ok()
                .flatten();

            let Some(owned_project) = project_opt else {
                let _ = this.update(cx, |this, cx| {
                    this.busy = false;
                    this.busy_label = None;
                    cx.notify();
                });
                return;
            };

            let result = cx
                .background_executor()
                .spawn(async move {
                    backend::run_conversion_owned(
                        owned_project,
                        &output_path,
                        options,
                        &decisions,
                        source_archive_path.as_deref(),
                        extract_bundle_media,
                    )
                })
                .await;

            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                this.busy_label = None;
                match result {
                    Ok(report) => {
                        this.remember_directory(&remembered_path, cx);
                        if auto_reveal {
                            cx.reveal_path(Path::new(&report.output_path));
                        }
                        this.report_severity_filter = None;
                        this.show_report_log = false;
                        this.report = Some(report);
                    }
                    Err(err) => {
                        this.error_msg = Some(err);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn on_direct_premiere_downgrade(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(loaded) = self.loaded.as_ref() else {
            return;
        };
        let Some(src_path) = loaded.source_path_buf.clone() else {
            return;
        };
        let target_ver = self.premiere_target_version;
        let inspection_clone = loaded.inspection.clone();
        let edited_name = self.output_name_input.read(cx).value().trim().to_string();
        let base_name = if edited_name.is_empty() {
            loaded.inspection.name.clone()
        } else {
            edited_name
        };
        let safe_stem: String = base_name
            .chars()
            .map(|c| if "\\/:*?\"<>|".contains(c) { '_' } else { c })
            .collect();
        let safe_stem = safe_stem.trim();
        let release_tag = nle_pipeline::release_for_project_version(target_ver)
            .map(|r| r.name.to_string())
            .unwrap_or_else(|| format!("v{target_ver}"));
        let default_name = format!(
            "{}_Premiere_{}.prproj",
            if safe_stem.is_empty() {
                "Project"
            } else {
                safe_stem
            },
            release_tag
        );

        self.busy = true;
        self.busy_label = Some("Choose save location...".into());
        self.error_msg = None;
        self.status_toast = None;
        let settings = self.current_settings(cx);
        let default_dir = src_path
            .parent()
            .map(Path::to_path_buf)
            .or_else(|| settings.last_dir_path());
        let auto_reveal = settings.auto_reveal_output;
        cx.notify();

        cx.spawn_in(window, async move |this, cx| {
            let valid_dir = cx
                .background_executor()
                .spawn(async move { default_dir.filter(|p| p.is_dir()) })
                .await;
            let mut dialog = rfd::AsyncFileDialog::new()
                .set_title("Save Downgraded Premiere Pro Project")
                .set_file_name(&default_name)
                .add_filter("Adobe Premiere Pro Project", &["prproj"]);
            if let Some(dir) = valid_dir {
                dialog = dialog.set_directory(dir);
            }
            let saved = dialog.save_file().await;

            let Some(handle) = saved else {
                let _ = this.update(cx, |this, cx| {
                    this.busy = false;
                    this.busy_label = None;
                    cx.notify();
                });
                return;
            };

            let chosen_path = handle.path().to_path_buf();
            let output_path = ensure_file_extension(chosen_path.clone(), &["prproj"], "prproj");
            let check_src = src_path.clone();
            let check_out = output_path.clone();
            let check_chosen = chosen_path.clone();
            let (same_as_source, appended_ext_exists) = cx
                .background_executor()
                .spawn(async move {
                    let same = nle_pipeline::paths_refer_to_same_file(&check_src, &check_out);
                    let clobber = check_out != check_chosen && check_out.exists();
                    (same, clobber)
                })
                .await;
            if same_as_source {
                let _ = this.update(cx, |this, cx| {
                    this.busy = false;
                    this.busy_label = None;
                    this.error_msg = Some(
                        "Cannot overwrite the currently open source project file in place. Choose a different output filename."
                            .into(),
                    );
                    cx.notify();
                });
                return;
            }
            if appended_ext_exists {
                let _ = this.update(cx, |this, cx| {
                    this.busy = false;
                    this.busy_label = None;
                    this.error_msg = Some(format!(
                        "Refusing to overwrite existing file '{}' after appending '.prproj'. Choose the file explicitly or pick a different name.",
                        output_path.display()
                    ));
                    cx.notify();
                });
                return;
            }

            let _ = this.update(cx, |this, cx| {
                this.busy_label = Some(format!(
                    "Downgrading to {}...",
                    nle_pipeline::format_premiere_version(target_ver)
                )
                .into());
                cx.notify();
            });

            let remembered_path = output_path.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    backend::run_direct_premiere_downgrade(
                        &src_path,
                        &output_path,
                        target_ver,
                        true,
                        Some(&inspection_clone),
                    )
                })
                .await;

            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                this.busy_label = None;
                match result {
                    Ok(report) => {
                        this.remember_directory(&remembered_path, cx);
                        if auto_reveal {
                            cx.reveal_path(Path::new(&report.output_path));
                        }
                        this.report_severity_filter = None;
                        this.show_report_log = false;
                        this.report = Some(report);
                    }
                    Err(err) => {
                        this.error_msg = Some(err);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn on_downgrade_production(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(prod) = self.loaded_production.clone() else {
            return;
        };
        let target_ver = self.production_target_version;
        if target_ver >= prod.version_info.project_version {
            self.error_msg = Some(format!(
                "Select a Premiere Pro version older than {} to downgrade.",
                prod.version_info.release_label
            ));
            cx.notify();
            return;
        }

        self.busy = true;
        self.busy_label = Some("Choose destination...".into());
        self.error_msg = None;
        self.status_toast = None;
        let settings = self.current_settings(cx);
        let auto_reveal = settings.auto_reveal_output;
        let src_path = prod.source_path.clone();
        let is_folder = prod.is_folder;
        cx.notify();

        cx.spawn_in(window, async move |this, cx| {
            let output_opt: Option<(PathBuf, PathBuf)> = if is_folder {
                let default_parent = src_path.parent().map(Path::to_path_buf);
                let valid_dir = cx
                    .background_executor()
                    .spawn(async move { default_parent.filter(|p| p.is_dir()) })
                    .await;
                let mut dialog = rfd::AsyncFileDialog::new()
                    .set_title("Choose Parent Folder for Downgraded Premiere Production");
                if let Some(dir) = valid_dir {
                    dialog = dialog.set_directory(dir);
                }
                if let Some(h) = dialog.pick_folder().await {
                    let parent = h.path().to_path_buf();
                    let src_for_dir = src_path.clone();
                    let candidate = cx
                        .background_executor()
                        .spawn(async move {
                            let suggested = nle_pipeline::default_downgraded_production_dir(
                                &src_for_dir,
                                Some(target_ver),
                            );
                            let folder_name = suggested
                                .file_name()
                                .map(|n| n.to_os_string())
                                .unwrap_or_else(|| "Production_downgraded".into());
                            let mut candidate = parent.join(&folder_name);
                            if candidate.symlink_metadata().is_ok() {
                                let base = folder_name.to_string_lossy();
                                for n in 1u32.. {
                                    let next = parent.join(format!("{base}-{n}"));
                                    if next.symlink_metadata().is_err() {
                                        candidate = next;
                                        break;
                                    }
                                }
                            }
                            candidate
                        })
                        .await;
                    Some((candidate.clone(), candidate))
                } else {
                    None
                }
            } else {
                let suggested =
                    nle_pipeline::default_downgraded_prodset_path(&src_path, Some(target_ver));
                let default_name = suggested
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("Production_downgraded.prodset")
                    .to_string();
                let default_dir = src_path.parent().map(Path::to_path_buf);
                let valid_dir = cx
                    .background_executor()
                    .spawn(async move { default_dir.filter(|p| p.is_dir()) })
                    .await;
                let mut dialog = rfd::AsyncFileDialog::new()
                    .set_title("Save Downgraded Production Settings (.prodset)")
                    .set_file_name(&default_name)
                    .add_filter("Premiere Production Settings", &["prodset"]);
                if let Some(dir) = valid_dir {
                    dialog = dialog.set_directory(dir);
                }
                dialog.save_file().await.map(|h| {
                    let chosen = h.path().to_path_buf();
                    let out = ensure_file_extension(chosen.clone(), &["prodset"], "prodset");
                    (chosen, out)
                })
            };

            let Some((chosen_path, output_path)) = output_opt else {
                let _ = this.update(cx, |this, cx| {
                    this.busy = false;
                    this.busy_label = None;
                    cx.notify();
                });
                return;
            };

            let src_check = src_path.clone();
            let out_check = output_path.clone();
            let chosen_check = chosen_path.clone();
            let (same_file, appended_ext_exists) = cx
                .background_executor()
                .spawn(async move {
                    let same = nle_pipeline::paths_refer_to_same_file(&src_check, &out_check);
                    let appended_exists =
                        !is_folder && out_check != chosen_check && out_check.symlink_metadata().is_ok();
                    (same, appended_exists)
                })
                .await;

            if same_file {
                let _ = this.update(cx, |this, cx| {
                    this.busy = false;
                    this.busy_label = None;
                    this.error_msg = Some(
                        "Cannot overwrite the source Production in place. Choose a different destination."
                            .into(),
                    );
                    cx.notify();
                });
                return;
            }
            if appended_ext_exists {
                let _ = this.update(cx, |this, cx| {
                    this.busy = false;
                    this.busy_label = None;
                    this.error_msg = Some(format!(
                        "Refusing to overwrite existing '{}' after adding the '.prodset' extension. Select that file explicitly in the Save dialog if you intend to replace it.",
                        output_path.display()
                    ));
                    cx.notify();
                });
                return;
            }

            let _ = this.update(cx, |this, cx| {
                this.busy_label = Some(format!(
                    "Downgrading Production to {}...",
                    nle_pipeline::format_premiere_version(target_ver)
                )
                .into());
                cx.notify();
            });

            let remembered_path = output_path.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    backend::run_direct_premiere_downgrade(
                        &src_path,
                        &output_path,
                        target_ver,
                        !is_folder,
                        None,
                    )
                })
                .await;

            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                this.busy_label = None;
                match result {
                    Ok(report) => {
                        this.remember_directory(&remembered_path, cx);
                        if auto_reveal {
                            cx.reveal_path(Path::new(&report.output_path));
                        }
                        this.report_severity_filter = None;
                        this.show_report_log = false;
                        this.report = Some(report);
                    }
                    Err(err) => {
                        this.error_msg = Some(err);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn on_save_preset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.analyzing_effects {
            return;
        }
        let Some(loaded) = self.loaded.as_ref() else {
            return;
        };
        let preset = EffectMappingPreset {
            name: format!("{} Mapping Preset", loaded.inspection.name),
            source_format: loaded.inspection.source_format,
            target_format: self.target_format,
            decisions: UserEffectDecisions {
                actions: self.decisions.clone(),
            },
        };

        let epoch = self.project_epoch;
        let last_dir = self.current_settings(cx).last_dir_path();
        cx.spawn_in(window, async move |this, cx| {
            let valid_dir = cx
                .background_executor()
                .spawn(async move { last_dir.filter(|p| p.is_dir()) })
                .await;
            let mut dialog = rfd::AsyncFileDialog::new()
                .set_title("Save Effect Mapping Preset")
                .set_file_name("nle-effect-preset.json")
                .add_filter("Effect Preset JSON", &["json"]);
            if let Some(dir) = valid_dir {
                dialog = dialog.set_directory(dir);
            }
            let saved = dialog.save_file().await;

            let Some(handle) = saved else {
                return;
            };
            let chosen_path = handle.path().to_path_buf();
            let path = ensure_file_extension(chosen_path.clone(), &["json"], "json");
            let appended_check = path.clone();
            let chosen_check = chosen_path.clone();
            let appended_exists = cx
                .background_executor()
                .spawn(async move {
                    appended_check != chosen_check && appended_check.symlink_metadata().is_ok()
                })
                .await;
            if appended_exists {
                let _ = this.update(cx, |this, cx| {
                    if this.project_epoch != epoch {
                        return;
                    }
                    this.error_msg = Some(format!(
                        "Refusing to overwrite existing '{}' after adding the '.json' extension. Select that file explicitly in the Save dialog if you intend to replace it.",
                        path.display()
                    ));
                    cx.notify();
                });
                return;
            }
            let remembered_path = path.clone();
            let path_display = path.to_string_lossy().into_owned();
            let result = cx
                .background_executor()
                .spawn(async move { backend::save_effect_preset(&path, &preset) })
                .await;

            let _ = this.update(cx, |this, cx| {
                if this.project_epoch != epoch {
                    return;
                }
                match result {
                    Ok(()) => {
                        this.remember_directory(&remembered_path, cx);
                        this.set_toast(
                            format!("Saved effect mapping preset to {path_display}"),
                            cx,
                        );
                    }
                    Err(err) => {
                        this.error_msg = Some(err);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn on_load_preset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.analyzing_effects || self.loaded.is_none() {
            return;
        }
        let epoch = self.project_epoch;
        let analysis_epoch = self.analysis_epoch;
        let last_dir = self.current_settings(cx).last_dir_path();
        cx.spawn_in(window, async move |this, cx| {
            let valid_dir = cx
                .background_executor()
                .spawn(async move { last_dir.filter(|p| p.is_dir()) })
                .await;
            let mut dialog = rfd::AsyncFileDialog::new()
                .set_title("Load Effect Mapping Preset")
                .add_filter("Effect Preset JSON", &["json"]);
            if let Some(dir) = valid_dir {
                dialog = dialog.set_directory(dir);
            }
            let picked = dialog.pick_file().await;

            let Some(handle) = picked else {
                return;
            };
            let path = handle.path().to_path_buf();
            let remembered_path = path.clone();
            let result = cx
                .background_executor()
                .spawn(async move { backend::load_effect_preset(&path) })
                .await;

            let _ = this.update_in(cx, |this, window, cx| {
                if this.project_epoch != epoch
                    || this.analysis_epoch != analysis_epoch
                    || this.analyzing_effects
                {
                    return;
                }
                match result {
                    Ok(preset) => {
                        this.remember_directory(&remembered_path, cx);
                        let Some(loaded) = this.loaded.as_ref() else {
                            return;
                        };
                        let total_detected = loaded.effect_plan.effects.len();
                        let mut matched = 0usize;
                        let mut incompatible = 0usize;
                        for fx in &loaded.effect_plan.effects {
                            let Some(raw_action) = preset.decisions.actions.get(&fx.key) else {
                                continue;
                            };
                            let valid_items = effect_action_items(fx);
                            let resolved_action = valid_items
                                .iter()
                                .find(|item| &item.action == raw_action)
                                .or_else(|| {
                                    // Allow MapToEquivalent match by target_effect_id regardless of add_review_marker
                                    if let MappingAction::MapToEquivalent { target_effect_id, .. } =
                                        raw_action
                                    {
                                        valid_items.iter().find(|item| {
                                            matches!(
                                                &item.action,
                                                MappingAction::MapToEquivalent {
                                                    target_effect_id: tid,
                                                    ..
                                                } if tid == target_effect_id
                                            )
                                        })
                                    } else {
                                        None
                                    }
                                })
                                .map(|item| item.action.clone());
                            if let Some(valid_action) = resolved_action {
                                matched += 1;
                                if let Some(sel) = this.effect_selects.get(&fx.key) {
                                    sel.update(cx, |state, cx| {
                                        state.set_selected_value(&valid_action, window, cx);
                                    });
                                }
                                this.decisions.insert(fx.key.clone(), valid_action);
                            } else {
                                incompatible += 1;
                            }
                        }
                        let target_note = if preset.target_format != this.target_format {
                            format!(
                                " (preset targets {}, current target is {}; {} incompatible skipped)",
                                preset.target_format.short_name(),
                                this.target_format.short_name(),
                                incompatible
                            )
                        } else if incompatible > 0 {
                            format!(" ({incompatible} incompatible skipped)")
                        } else {
                            String::new()
                        };
                        this.set_toast(
                            format!(
                                "Loaded preset '{}' ({matched} of {total_detected} detected effects matched){target_note}",
                                preset.name
                            ),
                            cx,
                        );
                    }
                    Err(err) => {
                        this.error_msg = Some(err);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn render_topbar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let show_hints = self.current_settings(cx).show_shortcut_hints;
        let in_settings = self.active_page == ActivePage::Settings;
        let right_pad = if cfg!(target_os = "macos") {
            px(12.)
        } else {
            px(8.)
        };

        TitleBar::new()
            .h(px(40.))
            .bg(rgb(theme::SURFACE))
            .border_color(rgb(theme::BORDER))
            .when(cfg!(target_os = "macos") && window.is_fullscreen(), |tb| {
                tb.pl(px(14.))
            })
            .child(
                h_flex()
                    .id("topbar-brand")
                    .items_center()
                    .gap(px(8.))
                    .child(
                        img(assets::APP_ICON_ASSET)
                            .w(px(20.))
                            .h(px(20.))
                            .rounded(px(5.)),
                    )
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::TEXT))
                            .child("Aagedal NLE Project Converter"),
                    ),
            )
            .child(
                h_flex()
                    .items_center()
                    .gap(px(6.))
                    .pr(right_pad)
                    .when(
                        !in_settings
                            && (self.loaded.is_some() || self.loaded_production.is_some()),
                        |row| {
                            row.child(
                                Button::new("topbar-open")
                                    .small()
                                    .icon(IconName::FolderOpen)
                                    .label("Open Project...")
                                    .disabled(self.busy)
                                    .when(show_hints, |btn| {
                                        btn.when_some(
                                            shortcut_hint_badge(OPEN_PROJECT_KEYSTROKE, false),
                                            |btn, kbd| btn.child(kbd),
                                        )
                                    })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.on_open_file(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("topbar-open-capcut")
                                    .small()
                                    .label("CapCut...")
                                    .tooltip("Auto-detect and open a local CapCut desktop project")
                                    .disabled(self.busy)
                                    .selected(self.show_capcut_overlay)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.trigger_open_capcut_overlay(window, cx);
                                    })),
                            )
                        },
                    )
                    .when(in_settings, |row| {
                        row.child(
                            Button::new("topbar-back-converter")
                                .small()
                                .primary()
                                .icon(IconName::ArrowLeft)
                                .label("Back to Converter")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.close_settings(window, cx);
                                })),
                        )
                    })
                    .child(
                        Button::new("topbar-settings")
                            .small()
                            .icon(IconName::Settings)
                            .label("Settings")
                            .selected(in_settings)
                            .when(show_hints && !in_settings, |btn| {
                                btn.when_some(
                                    shortcut_hint_badge(SETTINGS_KEYSTROKE, false),
                                    |btn, kbd| btn.child(kbd),
                                )
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.toggle_settings_in_window(window, cx);
                            })),
                    )
                    .child(
                        Button::new("topbar-terminology")
                            .small()
                            .label("Glossary")
                            .tooltip("NLE Terminology Guide (Sequence vs. Timeline vs. Project)")
                            .on_click(|_, _, cx| {
                                open_terminology_window(cx);
                            }),
                    )
                    .child(
                        Button::new("topbar-about")
                            .small()
                            .icon(IconName::Info)
                            .tooltip("About Aagedal NLE Project Converter")
                            .on_click(|_, _, cx| {
                                open_about_window(cx);
                            }),
                    ),
            )
    }

    fn toggle_info(&mut self, key: &str, cx: &mut Context<Self>) {
        if !self.expanded_info.remove(key) {
            self.expanded_info.insert(key.to_string());
        }
        cx.notify();
    }

    fn is_info_open(&self, key: &str) -> bool {
        self.expanded_info.contains(key)
    }

    fn render_info_callout(&self, text: impl Into<SharedString>) -> Div {
        div()
            .w_full()
            .min_w_0()
            .px(px(12.))
            .py(px(8.))
            .rounded(px(8.))
            .bg(rgb(theme::SURFACE_2))
            .border_1()
            .border_color(rgb(theme::BORDER))
            .text_xs()
            .text_color(rgb(theme::MUTED))
            .child(text.into())
    }

    fn render_banners(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = Vec::new();

        if self.busy {
            let label = self
                .busy_label
                .clone()
                .unwrap_or_else(|| "Working...".into());
            out.push(
                h_flex()
                    .w_full()
                    .items_center()
                    .gap(px(10.))
                    .px(px(16.))
                    .py(px(11.))
                    .rounded(px(10.))
                    .bg(theme::color_alpha(theme::ACCENT, 0.16))
                    .border_1()
                    .border_color(theme::color_alpha(theme::ACCENT, 0.45))
                    .text_color(rgb(theme::ACCENT_TEXT))
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .child(
                        div()
                            .w(px(8.))
                            .h(px(8.))
                            .flex_shrink_0()
                            .rounded_full()
                            .bg(rgb(theme::ACCENT_HOVER)),
                    )
                    .child(div().flex_1().min_w_0().child(label))
                    .into_any_element(),
            );
        }

        if let Some(err) = &self.error_msg {
            out.push(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .px(px(16.))
                    .py(px(12.))
                    .rounded(px(10.))
                    .bg(theme::color_alpha(theme::RED, 0.16))
                    .border_1()
                    .border_color(theme::color_alpha(theme::RED, 0.45))
                    .text_color(rgb(theme::RED_BANNER_TEXT))
                    .text_sm()
                    .child(div().flex_1().min_w_0().child(err.clone()))
                    .child(
                        Button::new("dismiss-err")
                            .small()
                            .label("Dismiss")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.error_msg = None;
                                cx.notify();
                            })),
                    )
                    .into_any_element(),
            );
        }

        if let Some(msg) = &self.status_toast {
            out.push(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .px(px(16.))
                    .py(px(12.))
                    .rounded(px(10.))
                    .bg(theme::color_alpha(theme::GREEN, 0.16))
                    .border_1()
                    .border_color(theme::color_alpha(theme::GREEN, 0.45))
                    .text_color(rgb(theme::GREEN_BANNER_TEXT))
                    .text_sm()
                    .child(div().flex_1().min_w_0().child(msg.clone()))
                    .child(
                        Button::new("dismiss-toast")
                            .small()
                            .label("OK")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.status_toast = None;
                                cx.notify();
                            })),
                    )
                    .into_any_element(),
            );
        }

        out
    }

    fn render_hero(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mono = cx.theme().mono_font_family.clone();
        let settings = self.current_settings(cx);
        let recent_projects = settings.recent_projects;
        let show_hints = settings.show_shortcut_hints;

        let recent_card = (!recent_projects.is_empty()).then(|| {
            let rows = recent_projects.iter().enumerate().map(|(idx, raw_path)| {
                let path_buf = PathBuf::from(raw_path);
                let file_name = path_buf
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or(raw_path)
                    .to_string();
                let fmt_badge = path_buf
                    .extension()
                    .and_then(|s| s.to_str())
                    .and_then(NleFormat::from_extension)
                    .map(|f| f.short_name())
                    .unwrap_or_else(|| {
                        if raw_path.contains("com.lveditor.draft")
                            || file_name.eq_ignore_ascii_case("draft_info.json")
                            || file_name.eq_ignore_ascii_case("draft_content.json")
                        {
                            "CapCut"
                        } else {
                            "Project"
                        }
                    });
                let click_path = path_buf.clone();

                h_flex()
                    .id(("recent-proj", idx))
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .px(px(12.))
                    .py(px(9.))
                    .rounded(px(9.))
                    .bg(rgb(theme::SURFACE_2))
                    .border_1()
                    .border_color(rgb(theme::BORDER))
                    .cursor_pointer()
                    .hover(|s| {
                        s.bg(rgb(theme::SURFACE_HOVER))
                            .border_color(rgb(theme::BORDER_STRONG))
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_project_path(click_path.clone(), window, cx);
                    }))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(theme::TEXT))
                                    .child(file_name),
                            )
                            .child(
                                div()
                                    .font_family(mono.clone())
                                    .text_xs()
                                    .text_color(rgb(theme::MUTED))
                                    .child(raw_path.clone()),
                            ),
                    )
                    .child(theme::pill(fmt_badge, PillTone::Neutral))
            });

            v_flex()
                .w_full()
                .max_w(px(620.))
                .bg(rgb(theme::SURFACE))
                .border_1()
                .border_color(rgb(theme::BORDER))
                .rounded(px(14.))
                .px(px(22.))
                .py(px(16.))
                .gap(px(10.))
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme::MUTED))
                                .child("RECENT PROJECTS"),
                        )
                        .child(
                            Button::new("recent-clear")
                                .small()
                                .label("Clear")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.clear_recent_projects(cx);
                                })),
                        ),
                )
                .child(v_flex().w_full().gap(px(6.)).children(rows))
        });

        v_flex()
            .w_full()
            .items_center()
            .gap(px(18.))
            .pt(px(56.))
            .child(
                v_flex()
                    .id("hero-dropzone")
                    .w_full()
                    .max_w(px(620.))
                    .bg(rgb(theme::SURFACE))
                    .border_1()
                    .border_dashed()
                    .border_color(rgb(theme::BORDER_STRONG))
                    .rounded(px(16.))
                    .px(px(40.))
                    .py(px(52.))
                    .items_center()
                    .gap(px(14.))
                    .hover(|s| s.border_color(theme::color_alpha(theme::ACCENT, 0.7)))
                    .drag_over::<ExternalPaths>(|style, _, _, _| {
                        style
                            .border_color(rgb(theme::ACCENT_HOVER))
                            .bg(theme::color_alpha(theme::ACCENT, 0.10))
                    })
                    .child(
                        v_flex()
                            .id("hero-dropzone-trigger")
                            .w_full()
                            .items_center()
                            .gap(px(14.))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.on_open_file(window, cx);
                            }))
                            .child(
                                div()
                                    .w(px(48.))
                                    .h(px(48.))
                                    .rounded(px(12.))
                                    .bg(rgb(theme::SURFACE_2))
                                    .border_1()
                                    .border_color(rgb(theme::BORDER))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_color(rgb(theme::MUTED))
                                    .child(Icon::new(IconName::FolderOpen)),
                            )
                            .child(
                                div()
                                    .text_size(px(20.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme::TEXT))
                                    .text_center()
                                    .child("Drop a project file or bundle here"),
                            )
                            .child(
                                div()
                                    .max_w(px(500.))
                                    .text_xs()
                                    .text_color(rgb(theme::MUTED))
                                    .text_center()
                                    .child(
                                        "Premiere Pro (+ Productions) · DaVinci Resolve · Final Cut Pro · Avid · CapCut · Kdenlive · FilmCraft · OpenShot · OTIO · XML · EDL · AAF",
                                    ),
                            ),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .justify_center()
                            .flex_wrap()
                            .gap(px(10.))
                            .pt(px(10.))
                            .child(
                                Button::new("hero-open")
                                    .primary()
                                    .icon(IconName::FolderOpen)
                                    .label("Open Project...")
                                    .disabled(self.busy)
                                    .when(show_hints, |btn| {
                                        btn.when_some(
                                            shortcut_hint_badge(OPEN_PROJECT_KEYSTROKE, true),
                                            |btn, kbd| btn.child(kbd),
                                        )
                                    })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.on_open_file(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("hero-open-capcut")
                                    .icon(IconName::LayoutDashboard)
                                    .label("Open CapCut Project...")
                                    .disabled(self.busy)
                                    .when(show_hints, |btn| {
                                        btn.when_some(
                                            shortcut_hint_badge(OPEN_CAPCUT_KEYSTROKE, false),
                                            |btn, kbd| btn.child(kbd),
                                        )
                                    })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.trigger_open_capcut_overlay(window, cx);
                                    })),
                            ),
                    ),
            )
            .when_some(recent_card, |col, card| col.child(card))
    }

    fn stat_box(
        &self,
        value: impl Into<SharedString>,
        label: &'static str,
        mono: &SharedString,
    ) -> Div {
        v_flex()
            .flex_1()
            .min_w(px(96.))
            .bg(rgb(theme::SURFACE_2))
            .border_1()
            .border_color(rgb(theme::BORDER))
            .rounded(px(8.))
            .p(px(10.))
            .gap(px(2.))
            .child(
                div()
                    .font_family(mono.clone())
                    .text_size(px(18.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(theme::TEXT))
                    .child(value.into()),
            )
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(rgb(theme::MUTED))
                    .child(label.to_uppercase()),
            )
    }

    fn render_report_panel(&self, rep: &ConversionReport, cx: &mut Context<Self>) -> Div {
        let out_path_reveal = rep.output_path.clone();
        let mono = cx.theme().mono_font_family.clone();
        let warn_count = rep
            .messages
            .iter()
            .filter(|m| m.severity == Severity::Warning)
            .count();
        let err_count = rep
            .messages
            .iter()
            .filter(|m| m.severity == Severity::Error)
            .count();
        let sev_filter = self.report_severity_filter;
        let show_log = self.show_report_log;

        let log_btn_label: SharedString = if show_log {
            "Hide Log".into()
        } else if err_count > 0 && warn_count > 0 {
            format!("Show Log ({err_count} err, {warn_count} warn)").into()
        } else if err_count > 0 {
            format!(
                "Show Log ({err_count} error{})",
                if err_count == 1 { "" } else { "s" }
            )
            .into()
        } else if warn_count > 0 {
            format!(
                "Show Log ({warn_count} warning{})",
                if warn_count == 1 { "" } else { "s" }
            )
            .into()
        } else {
            "Show Log".into()
        };

        v_flex()
            .w_full()
            .bg(rgb(theme::SURFACE))
            .border_1()
            .border_color(theme::color_alpha(theme::GREEN, 0.65))
            .rounded(px(12.))
            .overflow_hidden()
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(12.))
                    .px(px(18.))
                    .py(px(14.))
                    .bg(theme::color_alpha(theme::GREEN, 0.12))
                    .border_b_1()
                    .border_color(theme::color_alpha(theme::GREEN, 0.24))
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap(px(12.))
                            .child(
                                div()
                                    .w(px(28.))
                                    .h(px(28.))
                                    .flex_shrink_0()
                                    .rounded_full()
                                    .bg(theme::color_alpha(theme::GREEN, 0.24))
                                    .border_1()
                                    .border_color(theme::color_alpha(theme::GREEN, 0.55))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_color(rgb(theme::GREEN_TEXT))
                                    .child(Icon::new(IconName::Check).small()),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .text_size(px(17.))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(rgb(theme::GREEN_BANNER_TEXT))
                                            .child("Conversion Complete"),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .font_family(mono.clone())
                                            .text_xs()
                                            .text_color(rgb(theme::MUTED))
                                            .child(rep.output_path.clone()),
                                    ),
                            ),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .gap(px(8.))
                            .flex_shrink_0()
                            .when(!rep.messages.is_empty(), |row| {
                                row.child(
                                    Button::new("report-toggle-log")
                                        .small()
                                        .icon(IconName::SquareTerminal)
                                        .selected(show_log)
                                        .label(log_btn_label)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.show_report_log = !this.show_report_log;
                                            cx.notify();
                                        })),
                                )
                            })
                            .child(
                                Button::new("report-reveal")
                                    .primary()
                                    .small()
                                    .label(reveal_label())
                                    .on_click(move |_, _, cx| {
                                        cx.reveal_path(Path::new(&out_path_reveal));
                                    }),
                            )
                            .child(Button::new("report-hide").small().label("Hide").on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.report = None;
                                    this.report_severity_filter = None;
                                    this.show_report_log = false;
                                    cx.notify();
                                }),
                            )),
                    ),
            )
            .child(
                v_flex()
                    .w_full()
                    .px(px(18.))
                    .py(px(14.))
                    .gap(px(12.))
                    .child(
                        h_flex()
                            .flex_wrap()
                            .gap(px(8.))
                            .child(self.stat_box(
                                rep.sequences_converted.to_string(),
                                "Sequences",
                                &mono,
                            ))
                            .child(self.stat_box(
                                rep.video_clips_converted.to_string(),
                                "Video Clips",
                                &mono,
                            ))
                            .child(self.stat_box(
                                rep.audio_clips_converted.to_string(),
                                "Audio Clips",
                                &mono,
                            ))
                            .child(self.stat_box(rep.bins_created.to_string(), "Bins", &mono))
                            .child(self.stat_box(
                                rep.grades_attached.to_string(),
                                if rep.target_format == NleFormat::DaVinciResolve {
                                    "DRX Grades"
                                } else {
                                    "Color Grades"
                                },
                                &mono,
                            ))
                            .child(self.stat_box(
                                rep.markers_written.to_string(),
                                "Markers",
                                &mono,
                            ))
                            .child(self.stat_box(
                                rep.effect_markers_injected.to_string(),
                                "FX Markers",
                                &mono,
                            )),
                    )
                    .when(show_log && !rep.messages.is_empty(), |panel| {
                        let filtered_entries: Vec<_> = rep
                            .messages
                            .iter()
                            .filter(|m| sev_filter.is_none_or(|s| m.severity == s))
                            .enumerate()
                            .map(|(idx, m)| {
                                let color = match m.severity {
                                    Severity::Info => rgb(theme::INFO_LOG),
                                    Severity::Warning => rgb(theme::AMBER_TEXT),
                                    Severity::Error => rgb(theme::RED_TEXT),
                                };
                                let prefix = match (&m.sequence, &m.clip) {
                                    (Some(s), Some(c)) => format!("[{s} · {c}] "),
                                    (Some(s), None) => format!("[{s}] "),
                                    _ => String::new(),
                                };
                                div()
                                    .id(("log-entry", idx))
                                    .py(px(3.))
                                    .border_b_1()
                                    .border_color(theme::color_alpha(0xffffff, 0.04))
                                    .font_family(mono.clone())
                                    .text_xs()
                                    .text_color(color)
                                    .child(format!("{}{} ({})", prefix, m.message, m.code))
                            })
                            .collect();

                        panel
                            .child(
                                h_flex()
                                    .w_full()
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(8.))
                                    .child(
                                        h_flex()
                                            .flex_wrap()
                                            .gap(px(6.))
                                            .when(warn_count > 0 || err_count > 0, |row| {
                                                row.child(
                                                    div()
                                                        .id("log-filter-all")
                                                        .cursor_pointer()
                                                        .rounded(px(999.))
                                                        .border_1()
                                                        .border_color(if sev_filter.is_none() {
                                                            theme::color_alpha(theme::ACCENT, 1.0)
                                                        } else {
                                                            theme::color_alpha(0xffffff, 0.0)
                                                        })
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.report_severity_filter = None;
                                                            cx.notify();
                                                        }))
                                                        .child(theme::pill(
                                                            format!("All ({})", rep.messages.len()),
                                                            PillTone::Neutral,
                                                        )),
                                                )
                                                .when(warn_count > 0, |row| {
                                                    row.child(
                                                        div()
                                                            .id("log-filter-warn")
                                                            .cursor_pointer()
                                                            .rounded(px(999.))
                                                            .border_1()
                                                            .border_color(
                                                                if sev_filter
                                                                    == Some(Severity::Warning)
                                                                {
                                                                    theme::color_alpha(
                                                                        theme::AMBER,
                                                                        1.0,
                                                                    )
                                                                } else {
                                                                    theme::color_alpha(
                                                                        0xffffff, 0.0,
                                                                    )
                                                                },
                                                            )
                                                            .on_click(cx.listener(
                                                                |this, _, _, cx| {
                                                                    this.report_severity_filter =
                                                                        if this
                                                                            .report_severity_filter
                                                                            == Some(
                                                                                Severity::Warning,
                                                                            )
                                                                        {
                                                                            None
                                                                        } else {
                                                                            Some(Severity::Warning)
                                                                        };
                                                                    cx.notify();
                                                                },
                                                            ))
                                                            .child(theme::pill(
                                                                format!("Warnings ({warn_count})"),
                                                                PillTone::Amber,
                                                            )),
                                                    )
                                                })
                                                .when(err_count > 0, |row| {
                                                    row.child(
                                                        div()
                                                            .id("log-filter-err")
                                                            .cursor_pointer()
                                                            .rounded(px(999.))
                                                            .border_1()
                                                            .border_color(
                                                                if sev_filter
                                                                    == Some(Severity::Error)
                                                                {
                                                                    theme::color_alpha(
                                                                        theme::RED,
                                                                        1.0,
                                                                    )
                                                                } else {
                                                                    theme::color_alpha(
                                                                        0xffffff, 0.0,
                                                                    )
                                                                },
                                                            )
                                                            .on_click(cx.listener(
                                                                |this, _, _, cx| {
                                                                    this.report_severity_filter =
                                                                        if this
                                                                            .report_severity_filter
                                                                            == Some(Severity::Error)
                                                                        {
                                                                            None
                                                                        } else {
                                                                            Some(Severity::Error)
                                                                        };
                                                                    cx.notify();
                                                                },
                                                            ))
                                                            .child(theme::pill(
                                                                format!("Errors ({err_count})"),
                                                                PillTone::Red,
                                                            )),
                                                    )
                                                })
                                            })
                                            .when(warn_count == 0 && err_count == 0, |row| {
                                                row.child(
                                                    div()
                                                        .text_xs()
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(rgb(theme::MUTED))
                                                        .child(format!(
                                                            "Conversion Log ({} entries)",
                                                            rep.messages.len()
                                                        )),
                                                )
                                            }),
                                    )
                                    .child(
                                        Button::new("report-copy-log")
                                            .small()
                                            .label("Copy Log")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.trigger_copy_conversion_log(cx);
                                            })),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .max_h(px(220.))
                                    .bg(rgb(theme::BG))
                                    .border_1()
                                    .border_color(rgb(theme::BORDER))
                                    .rounded(px(8.))
                                    .px(px(12.))
                                    .py(px(10.))
                                    .child(
                                        v_flex()
                                            .id("report-log-scroll")
                                            .max_h(px(198.))
                                            .overflow_y_scrollbar()
                                            .children(filtered_entries),
                                    ),
                            )
                    }),
            )
    }

    fn render_sticky_convert_bar(
        &self,
        loaded: &LoadedProject,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let insp = &loaded.inspection;
        let mono = cx.theme().mono_font_family.clone();

        let direct_downgrade = self.is_direct_premiere_downgrade();
        let convert_label: SharedString = if self.busy {
            self.busy_label
                .clone()
                .unwrap_or_else(|| "Converting...".into())
        } else if direct_downgrade {
            "Downgrade & Save...".into()
        } else {
            "Convert & Save...".into()
        };

        let same_format = insp.source_format == self.target_format;
        let source_badge = if let Some(ver) = &insp.source_version {
            if ver
                .to_ascii_lowercase()
                .starts_with(&insp.source_format.short_name().to_ascii_lowercase())
            {
                ver.clone()
            } else {
                format!("{} · {}", insp.source_format.short_name(), ver)
            }
        } else {
            insp.source_format.display_name().to_string()
        };

        div()
            .w_full()
            .bg(rgb(theme::SURFACE))
            .border_b_1()
            .border_color(rgb(theme::BORDER))
            .px(px(22.))
            .py(px(12.))
            .child(
                v_flex()
                    .w_full()
                    .max_w(px(1320.))
                    .mx_auto()
                    .gap(px(8.))
                    .child(
                        h_flex()
                            .w_full()
                            .items_start()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(12.))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w(px(260.))
                                    .gap(px(6.))
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .flex_wrap()
                                            .gap(px(8.))
                                            .child(
                                                h_flex()
                                                    .items_center()
                                                    .gap(px(8.))
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(rgb(theme::MUTED))
                                                            .child("Export name:"),
                                                    )
                                                    .child(
                                                        div()
                                                            .w(px(220.))
                                                            .child(
                                                                Input::new(&self.output_name_input)
                                                                    .small(),
                                                            ),
                                                    ),
                                            )
                                            .child(theme::pill(source_badge, PillTone::Purple))
                                            .when(same_format && !direct_downgrade, |row| {
                                                row.child(theme::pill(
                                                    "Same as Source Format",
                                                    PillTone::Amber,
                                                ))
                                            }),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .items_start()
                                    .flex_wrap()
                                    .gap(px(8.))
                                    .child(
                                        v_flex()
                                            .gap(px(6.))
                                            .child(
                                                h_flex()
                                                    .items_center()
                                                    .gap(px(8.))
                                                    .child(
                                                        div()
                                                            .w(px(68.))
                                                            .text_right()
                                                            .text_xs()
                                                            .text_color(rgb(theme::MUTED))
                                                            .child("Convert to:"),
                                                    )
                                                    .child(
                                                        div().w(px(260.)).child(
                                                            Select::new(&self.target_select)
                                                                .disabled(self.busy),
                                                        ),
                                                    ),
                                            )
                                            .when(self.target_format == NleFormat::PremierePro, |col| {
                                                col.child(
                                                    h_flex()
                                                        .items_center()
                                                        .gap(px(8.))
                                                        .child(
                                                            div()
                                                                .w(px(68.))
                                                                .text_right()
                                                                .text_xs()
                                                                .text_color(rgb(theme::MUTED))
                                                                .child("Version:"),
                                                        )
                                                        .child(
                                                            div().w(px(260.)).child(
                                                                Select::new(
                                                                    &self.premiere_version_select,
                                                                )
                                                                .disabled(self.busy),
                                                            ),
                                                        ),
                                                )
                                            }),
                                    )
                                    .child(
                                        Button::new("convert-btn")
                                            .primary()
                                            .label(convert_label)
                                            .disabled(
                                                self.busy
                                                    || (!direct_downgrade
                                                        && (self.analyzing_effects
                                                            || self.selected_seq_ids.is_empty())),
                                            )
                                            .when(self.current_settings(cx).show_shortcut_hints, |btn| {
                                                btn.when_some(
                                                    shortcut_hint_badge(CONVERT_KEYSTROKE, true),
                                                    |btn, kbd| btn.child(kbd),
                                                )
                                            })
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.on_convert(window, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("close-project-btn")
                                            .label("Close")
                                            .tooltip("Close current project and return to start screen")
                                            .disabled(self.busy)
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.trigger_close_project(window, cx);
                                            })),
                                    ),
                            ),
                    )
                    .when_some(insp.source_path.clone(), |col, path| {
                        col.child(
                            div()
                                .w_full()
                                .min_w_0()
                                .font_family(mono.clone())
                                .text_xs()
                                .text_color(rgb(theme::MUTED))
                                .child(path),
                        )
                    }),
            )
    }

    fn render_workspace(&self, loaded: &LoadedProject, cx: &mut Context<Self>) -> impl IntoElement {
        let insp = &loaded.inspection;
        let plan = &loaded.effect_plan;
        let mono = cx.theme().mono_font_family.clone();

        // LEFT COLUMN
        let seq_query = self
            .seq_search_input
            .read(cx)
            .value()
            .trim()
            .to_ascii_lowercase();
        let visible_seq_indices = visible_sequence_indices(
            &insp.sequences,
            &loaded.project.sequences,
            &seq_query,
            self.seq_sort_order,
        );
        let filtered_seqs: Vec<_> = visible_seq_indices
            .into_iter()
            .map(|idx| (idx, &insp.sequences[idx]))
            .collect();

        let open_seq_set: HashSet<String> =
            loaded.project.open_sequence_ids().into_iter().collect();
        let active_seq_id = loaded.project.active_sequence_id().map(str::to_string);

        let sequence_rows = filtered_seqs.into_iter().map(|(idx, seq)| {
            let sid = seq.id.clone();
            let is_selected = self.selected_seq_ids.contains(&sid);
            let format_spec = format_timeline_spec(seq);
            let scan_word = if seq.interlaced {
                "interlaced"
            } else {
                "progressive"
            };
            let format_tooltip = match seq.color_space.as_deref().filter(|s| !s.trim().is_empty()) {
                Some(raw_cs) => format!(
                    "{}×{} · {} fps ({scan_word}) · {raw_cs}",
                    seq.width, seq.height, seq.fps_label
                ),
                None => format!(
                    "{}×{} · {} fps ({scan_word})",
                    seq.width, seq.height, seq.fps_label
                ),
            };

            let mut stats_parts: Vec<String> = vec![
                format!("V:{} ({})", seq.video_track_count, seq.video_clip_count),
                format!("A:{} ({})", seq.audio_track_count, seq.audio_clip_count),
            ];
            let mut stats_tooltip_parts: Vec<String> = vec![
                format!(
                    "{} video track(s), {} clip(s)",
                    seq.video_track_count, seq.video_clip_count
                ),
                format!(
                    "{} audio track(s), {} clip(s)",
                    seq.audio_track_count, seq.audio_clip_count
                ),
            ];
            if seq.effect_count > 0 {
                stats_parts.push(format!("{} fx", seq.effect_count));
                stats_tooltip_parts.push(format!("{} effect(s)", seq.effect_count));
            }
            if seq.marker_count > 0 {
                stats_parts.push(format!("{} mk", seq.marker_count));
                stats_tooltip_parts.push(format!("{} marker(s)", seq.marker_count));
            }
            if seq.transition_count > 0 {
                stats_parts.push(format!("{} tr", seq.transition_count));
                stats_tooltip_parts.push(format!("{} transition(s)", seq.transition_count));
            }
            if seq.retimed_clip_count > 0 {
                stats_parts.push(format!("{} spd", seq.retimed_clip_count));
                stats_tooltip_parts.push(format!("{} retimed clip(s)", seq.retimed_clip_count));
            }
            if seq.nested_clip_count > 0 {
                stats_parts.push(format!("{} nest", seq.nested_clip_count));
                stats_tooltip_parts.push(format!("{} nested clip(s)", seq.nested_clip_count));
            }
            if seq.title_clip_count > 0 {
                stats_parts.push(format!("{} txt", seq.title_clip_count));
                stats_tooltip_parts.push(format!("{} title(s)", seq.title_clip_count));
            }
            if seq.adjustment_layer_count > 0 {
                stats_parts.push(format!("{} adj", seq.adjustment_layer_count));
                stats_tooltip_parts
                    .push(format!("{} adjustment layer(s)", seq.adjustment_layer_count));
            }
            if seq.subtitle_cue_count > 0 {
                stats_parts.push(format!(
                    "ST:{} ({})",
                    seq.subtitle_track_count, seq.subtitle_cue_count
                ));
                stats_tooltip_parts.push(format!(
                    "{} subtitle track(s), {} cue(s)",
                    seq.subtitle_track_count, seq.subtitle_cue_count
                ));
            }
            let stats_line = stats_parts.join(" · ");
            let stats_tooltip = stats_tooltip_parts.join(" · ");

            let kind_badge = match seq.kind {
                SequenceKind::CompoundClip => {
                    Some(theme::pill("Compound", PillTone::Cyan).flex_shrink_0())
                }
                SequenceKind::MulticamClip => {
                    Some(theme::pill("Multicam", PillTone::Purple).flex_shrink_0())
                }
                SequenceKind::Timeline => None,
            };
            let is_open_in_source = open_seq_set.contains(&sid)
                || active_seq_id.as_deref() == Some(sid.as_str());
            let open_badge = is_open_in_source.then(|| {
                theme::pill("Open", PillTone::Green)
                    .id(("seq-open-badge", idx))
                    .flex_shrink_0()
                    .tooltip(|window, cx| {
                        Tooltip::new(
                            "Open in source project — transferred as the active timeline/sequence when converting",
                        )
                        .build(window, cx)
                    })
            });

            let sid_text = sid.clone();
            let full_seq_name = seq.name.clone();
            let duration_tc = seq.duration_tc.clone();
            h_flex()
                .id(("seq-row", idx))
                .w_full()
                .overflow_hidden()
                .items_start()
                .gap(px(10.))
                .px(px(12.))
                .py(px(8.))
                .rounded(px(9.))
                .bg(rgb(theme::SURFACE_2))
                .border_1()
                .border_color(rgb(theme::BORDER))
                .hover(|s| s.border_color(rgb(theme::BORDER_STRONG)))
                .child(
                    div().pt(px(2.)).child(
                        Checkbox::new(("seq-chk", idx))
                            .checked(is_selected)
                            .on_click(cx.listener(move |this, checked: &bool, window, cx| {
                                if *checked {
                                    this.selected_seq_ids.insert(sid.clone());
                                } else {
                                    this.selected_seq_ids.remove(&sid);
                                }
                                this.reanalyze_effects(window, cx);
                            })),
                    ),
                )
                .child(
                    v_flex()
                        .id(("seq-info", idx))
                        .flex_1()
                        .min_w_0()
                        .gap(px(3.))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if this.selected_seq_ids.contains(&sid_text) {
                                this.selected_seq_ids.remove(&sid_text);
                            } else {
                                this.selected_seq_ids.insert(sid_text.clone());
                            }
                            this.reanalyze_effects(window, cx);
                        }))
                        .child(
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .items_center()
                                .justify_between()
                                .gap(px(8.))
                                .child(
                                    h_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .items_center()
                                        .gap(px(6.))
                                        .child(
                                            div()
                                                .id(("seq-name", idx))
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .text_sm()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(theme::TEXT))
                                                .tooltip(move |window, cx| {
                                                    Tooltip::new(full_seq_name.clone())
                                                        .build(window, cx)
                                                })
                                                .child(seq.name.clone()),
                                        )
                                        .when_some(open_badge, |row, badge| row.child(badge))
                                        .when_some(kind_badge, |row, badge| row.child(badge)),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .font_family(mono.clone())
                                        .text_size(px(11.))
                                        .text_color(rgb(theme::MUTED))
                                        .child(duration_tc),
                                ),
                        )
                        .child(
                            div()
                                .id(("seq-spec", idx))
                                .w_full()
                                .min_w_0()
                                .truncate()
                                .font_family(mono.clone())
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::color_alpha(theme::TEXT, 0.86))
                                .tooltip(move |window, cx| {
                                    Tooltip::new(format_tooltip.clone()).build(window, cx)
                                })
                                .child(format_spec),
                        )
                        .child(
                            div()
                                .id(("seq-stats", idx))
                                .w_full()
                                .min_w_0()
                                .truncate()
                                .font_family(mono.clone())
                                .text_size(px(11.))
                                .text_color(rgb(theme::MUTED))
                                .tooltip(move |window, cx| {
                                    Tooltip::new(stats_tooltip.clone()).build(window, cx)
                                })
                                .child(stats_line),
                        ),
                )
        });

        let overview_panel = v_flex()
            .w_full()
            .bg(rgb(theme::SURFACE))
            .border_1()
            .border_color(rgb(theme::BORDER))
            .rounded(px(12.))
            .px(px(18.))
            .py(px(16.))
            .gap(px(12.))
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .gap(px(4.))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::TEXT))
                            .child("Project Overview"),
                    )
                    .when(insp.media_count > 0, |row| {
                        let missing_info_open = self.is_info_open("missing_media");
                        row.child(
                            Button::new("info-missing-media")
                                .xsmall()
                                .ghost()
                                .icon(IconName::Info)
                                .selected(missing_info_open)
                                .tooltip("About media linking & offline conversion")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.toggle_info("missing_media", cx);
                                })),
                        )
                    }),
            )
            .child(
                h_flex()
                    .gap(px(8.))
                    .child(self.stat_box(
                        insp.sequences.len().to_string(),
                        sequence_term_plural(loaded.project.source_format),
                        &mono,
                    ))
                    .child(self.stat_box(insp.bin_count.to_string(), "Bins", &mono))
                    .child(self.stat_box(insp.media_count.to_string(), "Media", &mono)),
            )
            .when(insp.media_count > 0, |panel| {
                let (linked_count, missing_count, _relinked_verified) =
                    self.effective_media_counts(loaded);
                let (proxy_linked, proxy_missing, _proxy_relinked) =
                    self.effective_proxy_counts(loaded);
                let missing_info_open = self.is_info_open("missing_media");
                let status_line = |label: &'static str, missing: usize, linked: usize| {
                    h_flex()
                        .items_center()
                        .gap(px(4.))
                        .text_size(px(11.5))
                        .line_height(px(15.))
                        .whitespace_nowrap()
                        .child(
                            div()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(theme::MUTED))
                                .child(label),
                        )
                        .child(
                            div()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if missing > 0 {
                                    rgb(theme::AMBER_TEXT)
                                } else {
                                    rgb(theme::MUTED)
                                })
                                .child(format!("{missing} missing")),
                        )
                        .child(div().text_color(rgb(theme::BORDER_STRONG)).child("|"))
                        .child(
                            div()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if linked > 0 {
                                    rgb(theme::GREEN_TEXT)
                                } else {
                                    rgb(theme::MUTED)
                                })
                                .child(format!("{linked} linked")),
                        )
                };
                panel
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(2.))
                                    .child(status_line("HighRes:", missing_count, linked_count))
                                    .when(insp.proxy_count > 0, |col| {
                                        col.child(status_line("Proxy:", proxy_missing, proxy_linked))
                                    }),
                            )
                            .child(
                                Button::new("open-media-link")
                                    .small()
                                    .icon(IconName::FolderOpen)
                                    .label("Media Linking...")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.media_link_cache = None;
                                        this.show_media_link_overlay = true;
                                        window.focus(&this.focus_handle, cx);
                                        cx.notify();
                                    })),
                            ),
                    )
                    .when(missing_info_open, |panel| {
                        panel.child(self.render_info_callout(
                            "Open Media Linking to search a folder for missing HiRes or Proxy media separately, inspect per-rule match status, filter by timeline, or locate individual files. Offline conversion also works without local media.",
                        ))
                    })
            })
            .when(loaded.otioz_embedded_media_count > 0, |panel| {
                panel.child(
                    div()
                        .w_full()
                        .px(px(10.))
                        .py(px(8.))
                        .rounded(px(8.))
                        .bg(theme::color_alpha(theme::CYAN, 0.12))
                        .border_1()
                        .border_color(theme::color_alpha(theme::CYAN, 0.35))
                        .text_xs()
                        .text_color(rgb(theme::CYAN_TEXT))
                        .child(format!(
                            "{} media file(s) are embedded inside this .otioz archive. Keep \"Extract embedded .otioz bundle media\" enabled below to unpack and link them next to the exported project.",
                            loaded.otioz_embedded_media_count
                        )),
                )
            })
            .child({
                let term_info_open = self.is_info_open("seq_terminology");
                let src_term_plural = sequence_term_plural(loaded.project.source_format);
                let src_term_plural_lower = src_term_plural.to_ascii_lowercase();
                let src_term = sequence_term(loaded.project.source_format);
                let tgt_term = sequence_term(self.target_format);
                let total_seq_count = insp.sequences.len();
                let non_empty_count = insp
                    .sequences
                    .iter()
                    .filter(|s| s.duration_frames > 0)
                    .count();
                let sort_order = self.seq_sort_order;
                let term_tooltip = format!(
                    "NLE terminology: {src_term} ({}) → {tgt_term} ({})",
                    loaded.project.source_format.display_name(),
                    self.target_format.display_name(),
                );
                v_flex()
                    .w_full()
                    .gap(px(8.))
                    .child(
                        h_flex()
                            .pt(px(4.))
                            .items_center()
                            .gap(px(4.))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme::TEXT))
                                    .child(format!(
                                        "{src_term_plural} to Convert ({}/{})",
                                        self.selected_seq_ids.len(),
                                        total_seq_count
                                    )),
                            )
                            .child(
                                Button::new("info-seq-terminology")
                                    .xsmall()
                                    .ghost()
                                    .icon(IconName::Info)
                                    .selected(term_info_open)
                                    .tooltip(term_tooltip)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_info("seq_terminology", cx);
                                    })),
                            ),
                    )
                    .when(term_info_open, |col| {
                        let callout_text = sequence_pair_callout(
                            loaded.project.source_format,
                            self.target_format,
                        );
                        col.child(
                            v_flex()
                                .w_full()
                                .gap(px(6.))
                                .child(self.render_info_callout(callout_text))
                                .child(
                                    h_flex().justify_end().child(
                                        Button::new("open-glossary-from-callout")
                                            .xsmall()
                                            .label("Open Full NLE Terminology Guide...")
                                            .on_click(|_, _, cx| {
                                                open_terminology_window(cx);
                                            }),
                                    ),
                                ),
                        )
                    })
                    .when(total_seq_count > 1, |col| {
                        col.child(
                            h_flex()
                                .w_full()
                                .items_center()
                                .justify_between()
                                .gap(px(6.))
                                .child(
                                    h_flex()
                                        .items_center()
                                        .gap(px(4.))
                                        .child(
                                            Button::new("seq-select-all")
                                                .small()
                                                .label("All")
                                                .tooltip(format!(
                                                    "Select all {total_seq_count} {src_term_plural_lower}"
                                                ))
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.trigger_select_all_sequences(window, cx);
                                                })),
                                        )
                                        .child(
                                            Button::new("seq-select-non-empty")
                                                .small()
                                                .label("Non-Empty")
                                                .tooltip(format!(
                                                    "Select only {src_term_plural_lower} with duration > 0 ({non_empty_count}/{total_seq_count})"
                                                ))
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.trigger_select_non_empty_sequences(
                                                        window, cx,
                                                    );
                                                })),
                                        )
                                        .child(
                                            Button::new("seq-select-none")
                                                .small()
                                                .label("None")
                                                .tooltip(format!(
                                                    "Deselect all {src_term_plural_lower}"
                                                ))
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.trigger_deselect_all_sequences(
                                                        window, cx,
                                                    );
                                                })),
                                        ),
                                )
                                .child(
                                    h_flex()
                                        .items_center()
                                        .gap(px(5.))
                                        .flex_shrink_0()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(theme::MUTED))
                                                .child("Sort"),
                                        )
                                        .child(
                                            Button::new("seq-sort-duration")
                                                .small()
                                                .selected(
                                                    sort_order != SequenceSortOrder::ProjectOrder,
                                                )
                                                .label(sort_order.button_label())
                                                .tooltip(sort_order.tooltip())
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.seq_sort_order =
                                                        this.seq_sort_order.next();
                                                    cx.notify();
                                                })),
                                        ),
                                ),
                        )
                    })
            })
            .when(insp.sequences.len() > 5, |panel| {
                panel.child(Input::new(&self.seq_search_input).small())
            })
            .child(v_flex().gap(px(8.)).children(sequence_rows));

        let auto_flat_target = matches!(
            self.target_format,
            NleFormat::OpenTimelineIo | NleFormat::Fcp7Xml | NleFormat::Edl | NleFormat::OpenShot
        );
        let limited_edl = self.target_format == NleFormat::Edl;
        let bins_label = if limited_edl {
            "Preserve nested project bins (not supported in EDL)"
        } else {
            "Preserve nested project bins (Media Pool folders)"
        };
        let unused_label = if limited_edl {
            "Preserve unplaced project bin media (not supported in EDL)"
        } else {
            "Preserve unplaced project bin media"
        };
        let grades_label = if limited_edl {
            "Translate color grades (not supported in EDL)"
        } else {
            "Translate color grades (Lumetri Basic + Color Wheels ↔ Resolve Primaries)"
        };
        let flatten_label = if auto_flat_target {
            "Flatten nested sequences, compound & multicam clips (auto for this target)"
        } else {
            "Flatten nested sequences, compound & multicam clips to source media"
        };

        let options_panel = v_flex()
            .w_full()
            .bg(rgb(theme::SURFACE))
            .border_1()
            .border_color(rgb(theme::BORDER))
            .rounded(px(12.))
            .px(px(18.))
            .py(px(16.))
            .gap(px(10.))
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme::TEXT))
                    .child("Conversion Options"),
            )
            .child(
                Checkbox::new("opt-bins")
                    .checked(self.include_bins && !limited_edl)
                    .disabled(limited_edl)
                    .label(bins_label)
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.include_bins = *checked;
                        cx.notify();
                    })),
            )
            .child(
                Checkbox::new("opt-unused-media")
                    .checked(self.include_unused_media && !limited_edl)
                    .disabled(limited_edl)
                    .label(unused_label)
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.include_unused_media = *checked;
                        cx.notify();
                    })),
            )
            .child(
                Checkbox::new("opt-lumetri")
                    .checked(self.include_lumetri && !limited_edl)
                    .disabled(limited_edl)
                    .label(grades_label)
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.include_lumetri = *checked;
                        cx.notify();
                    })),
            )
            .child(
                Checkbox::new("opt-markers")
                    .checked(self.include_markers)
                    .label("Preserve sequence timeline markers")
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.include_markers = *checked;
                        cx.notify();
                    })),
            )
            .child(
                Checkbox::new("opt-colors")
                    .checked(self.include_clip_colors)
                    .label("Preserve clip label colors across NLEs")
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.include_clip_colors = *checked;
                        cx.notify();
                    })),
            )
            .child(
                Checkbox::new("opt-fx-markers")
                    .checked(self.inject_fx_markers)
                    .label("Inject color-coded timeline markers for mapped/unmapped effects")
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.inject_fx_markers = *checked;
                        cx.notify();
                    })),
            )
            .child(
                Checkbox::new("opt-flatten-nested")
                    .checked(self.flatten_nested_and_multicam || auto_flat_target)
                    .disabled(auto_flat_target)
                    .label(flatten_label)
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.flatten_nested_and_multicam = *checked;
                        cx.notify();
                    })),
            )
            .when(loaded.otioz_embedded_media_count > 0, |panel| {
                panel.child(
                    Checkbox::new("opt-extract-otioz")
                        .checked(self.extract_bundle_media)
                        .label(format!(
                            "Extract {} embedded .otioz bundle media file(s) alongside output",
                            loaded.otioz_embedded_media_count
                        ))
                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                            this.extract_bundle_media = *checked;
                            cx.notify();
                        })),
                )
            })
            .when(limited_edl, |panel| {
                let selected_timelines = insp
                    .sequences
                    .iter()
                    .filter(|s| {
                        self.selected_seq_ids.contains(&s.id) && s.kind == SequenceKind::Timeline
                    })
                    .count();
                let edl_file_count = if selected_timelines > 0 {
                    selected_timelines
                } else {
                    self.selected_seq_ids.len()
                };
                panel.when(edl_file_count > 1, |panel| {
                    panel.child(
                        div()
                            .w_full()
                            .px(px(10.))
                            .py(px(8.))
                            .rounded(px(8.))
                            .bg(theme::color_alpha(theme::CYAN, 0.12))
                            .border_1()
                            .border_color(theme::color_alpha(theme::CYAN, 0.35))
                            .text_xs()
                            .text_color(rgb(theme::CYAN_TEXT))
                            .child(format!(
                                "CMX 3600 EDL stores one timeline per file — {edl_file_count} separate .edl files (<name>_<timeline>.edl) will be saved."
                            )),
                    )
                })
            });

        let left_column = v_flex()
            .w(px(380.))
            .flex_shrink_0()
            .gap(px(16.))
            .child(overview_panel)
            .child(options_panel);

        // RIGHT COLUMN: Interactive Effect Mapping Review
        let active_filter = self.effect_filter;
        let effect_query = self
            .effect_search_input
            .read(cx)
            .value()
            .trim()
            .to_ascii_lowercase();
        let filtered_effects: Vec<_> = plan
            .effects
            .iter()
            .filter(|fx| match active_filter {
                EffectFilter::All => true,
                EffectFilter::NeedsReview => fx.fidelity == MappingFidelity::AskUserSuggested,
                EffectFilter::Unmapped => fx.fidelity == MappingFidelity::Unmapped,
                EffectFilter::Native => fx.fidelity == MappingFidelity::NativeAutomatic,
            })
            .filter(|fx| {
                effect_query.is_empty()
                    || fx.display_name.to_ascii_lowercase().contains(&effect_query)
                    || fx.match_name.to_ascii_lowercase().contains(&effect_query)
            })
            .collect();

        let fx_body: AnyElement = if plan.effects.is_empty() {
            div()
                .w_full()
                .p(px(24.))
                .rounded(px(10.))
                .bg(rgb(theme::SURFACE_2))
                .text_center()
                .text_sm()
                .text_color(rgb(theme::MUTED))
                .child(
                    "No non-default or app-exclusive effects detected in the selected sequences.",
                )
                .into_any_element()
        } else if filtered_effects.is_empty() {
            div()
                .w_full()
                .p(px(24.))
                .rounded(px(10.))
                .bg(rgb(theme::SURFACE_2))
                .text_center()
                .text_sm()
                .text_color(rgb(theme::MUTED))
                .child("No effects match the selected filter — click \"All\" above to show every detected effect.")
                .into_any_element()
        } else {
            let cards = filtered_effects.iter().enumerate().map(|(idx, fx)| {
                let (accent_border, badge_tone, badge_txt) = match fx.fidelity {
                    MappingFidelity::AskUserSuggested => (
                        rgb(theme::AMBER),
                        PillTone::Amber,
                        "Ask User · Equivalent Available",
                    ),
                    MappingFidelity::Unmapped => {
                        (rgb(theme::RED), PillTone::Red, "Unmapped / Plugin")
                    }
                    MappingFidelity::NativeAutomatic => {
                        (rgb(theme::GREEN), PillTone::Green, "Native Auto-Convert")
                    }
                };

                let match_line = if fx.has_keyframes {
                    format!("{} · Animated (keyframes)", fx.match_name)
                } else {
                    fx.match_name.clone()
                };

                let sample_line = if fx.sample_clips.is_empty() {
                    None
                } else {
                    Some(format!("Clips: {}", fx.sample_clips.join(", ")))
                };

                let select_el = self
                    .effect_selects
                    .get(&fx.key)
                    .map(|state| Select::new(state).into_any_element());
                let has_notes = !fx.notes.trim().is_empty();
                let fx_note_key = format!("fx_note_{}", fx.key);
                let fx_note_open = self.is_info_open(&fx_note_key);
                let fx_note_click_key = fx_note_key.clone();

                v_flex()
                    .id(("fx-card", idx))
                    .w_full()
                    .bg(rgb(theme::SURFACE_2))
                    .border_1()
                    .border_color(rgb(theme::BORDER))
                    .rounded(px(10.))
                    .overflow_hidden()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .w_full()
                            .child(div().w(px(3.)).flex_shrink_0().bg(accent_border))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .px(px(15.))
                                    .py(px(14.))
                                    .gap(px(8.))
                                    .child(
                                        h_flex()
                                            .items_start()
                                            .justify_between()
                                            .flex_wrap()
                                            .gap(px(10.))
                                            .child(
                                                v_flex()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .gap(px(2.))
                                                    .child(
                                                        h_flex()
                                                            .items_center()
                                                            .flex_wrap()
                                                            .gap(px(6.))
                                                            .child(
                                                                div()
                                                                    .text_sm()
                                                                    .font_weight(
                                                                        FontWeight::SEMIBOLD,
                                                                    )
                                                                    .text_color(rgb(theme::TEXT))
                                                                    .child(fx.display_name.clone()),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_xs()
                                                                    .text_color(rgb(theme::MUTED))
                                                                    .child(format!(
                                                                        "×{} clips",
                                                                        fx.clip_count
                                                                    )),
                                                            )
                                                            .when(has_notes, |row| {
                                                                row.child(
                                                                    Button::new((
                                                                        "fx-note-info",
                                                                        idx,
                                                                    ))
                                                                    .xsmall()
                                                                    .ghost()
                                                                    .icon(IconName::Info)
                                                                    .selected(fx_note_open)
                                                                    .tooltip("Effect details")
                                                                    .on_click(cx.listener(
                                                                        move |this, _, _, cx| {
                                                                            this.toggle_info(
                                                                                &fx_note_click_key,
                                                                                cx,
                                                                            );
                                                                        },
                                                                    )),
                                                                )
                                                            }),
                                                    )
                                                    .child(
                                                        div()
                                                            .font_family(mono.clone())
                                                            .text_xs()
                                                            .text_color(rgb(theme::MUTED))
                                                            .child(match_line),
                                                    ),
                                            )
                                            .child(theme::pill(badge_txt, badge_tone)),
                                    )
                                    .when(has_notes && fx_note_open, |card| {
                                        card.child(
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .text_xs()
                                                .text_color(rgb(theme::MUTED))
                                                .child(fx.notes.clone()),
                                        )
                                    })
                                    .when_some(select_el, |card, el| {
                                        let show_save_default =
                                            fx.fidelity != MappingFidelity::NativeAutomatic;
                                        let save_fx_key = fx.key.clone();
                                        let save_fx_name = fx.display_name.clone();
                                        let save_fx_match = fx.match_name.clone();
                                        let save_is_tr = fx.category == EffectCategory::Transition;
                                        let save_src_fmt = loaded.project.source_format;
                                        let save_tgt_fmt = self.target_format;
                                        card.child(
                                            h_flex()
                                                .w_full()
                                                .items_center()
                                                .gap(px(8.))
                                                .child(div().flex_1().min_w_0().child(el))
                                                .when(show_save_default, |row| {
                                                    row.child(
                                                        Button::new(("fx-save-default", idx))
                                                            .small()
                                                            .label("Save Default")
                                                            .tooltip(
                                                                "Save this choice as your default mapping in Settings",
                                                            )
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    let Some(action) = this
                                                                        .decisions
                                                                        .get(&save_fx_key)
                                                                        .cloned()
                                                                    else {
                                                                        return;
                                                                    };
                                                                    let pat = if save_fx_match
                                                                        .trim()
                                                                        .is_empty()
                                                                    {
                                                                        save_fx_name.clone()
                                                                    } else {
                                                                        save_fx_match.clone()
                                                                    };
                                                                    let ts = std::time::SystemTime::now()
                                                                        .duration_since(
                                                                            std::time::UNIX_EPOCH,
                                                                        )
                                                                        .map(|d| d.as_millis())
                                                                        .unwrap_or(0);
                                                                    let action_for_defaults =
                                                                        action.clone();
                                                                    let rule = CustomMappingRule {
                                                                        id: format!(
                                                                            "rule-{ts}-{}",
                                                                            save_fx_key.len()
                                                                        ),
                                                                        source_nle: save_src_fmt,
                                                                        target_nle: save_tgt_fmt,
                                                                        is_transition: save_is_tr,
                                                                        source_pattern: pat,
                                                                        action,
                                                                        note: String::new(),
                                                                    };
                                                                    if cx.has_global::<AppSettingsGlobal>() {
                                                                        let updated = {
                                                                            let g = cx.global_mut::<AppSettingsGlobal>();
                                                                            g.0.upsert_custom_mapping_rule(rule);
                                                                            g.0.clone()
                                                                        };
                                                                        Self::persist_settings_coalesced(
                                                                            updated, cx,
                                                                        );
                                                                    }
                                                                    this.effect_plan_defaults
                                                                        .insert(
                                                                            save_fx_key.clone(),
                                                                            action_for_defaults,
                                                                        );
                                                                    this.last_custom_matched
                                                                        .insert(save_fx_key.clone());
                                                                    this.set_toast(
                                                                        format!(
                                                                            "Saved default mapping for '{}'",
                                                                            save_fx_name
                                                                        ),
                                                                        cx,
                                                                    );
                                                                },
                                                            )),
                                                    )
                                                }),
                                        )
                                    })
                                    .when_some(sample_line, |card, line| {
                                        card.child(
                                            div()
                                                .font_family(mono.clone())
                                                .text_xs()
                                                .text_color(rgb(theme::MUTED))
                                                .child(line),
                                        )
                                    }),
                            ),
                    )
            });

            v_flex()
                .w_full()
                .gap(px(10.))
                .children(cards)
                .into_any_element()
        };

        let installed_plugin_summary = self
            .cross_plugins
            .as_deref()
            .filter(|plugins| !plugins.is_empty())
            .map(|cross_plugins| {
                let names: Vec<&str> = cross_plugins
                    .iter()
                    .take(4)
                    .map(|p| p.name.as_str())
                    .collect();
                let more = if cross_plugins.len() > 4 {
                    format!(" +{} more", cross_plugins.len() - 4)
                } else {
                    String::new()
                };
                (
                    cross_plugins.len(),
                    format!("{}{more}", names.join(", ")),
                )
            });
        let fx_info_open = self.is_info_open("fx_mapping_help");

        let right_column = v_flex()
            .flex_1()
            .min_w_0()
            .bg(rgb(theme::SURFACE))
            .border_1()
            .border_color(rgb(theme::BORDER))
            .rounded(px(12.))
            .px(px(18.))
            .py(px(16.))
            .gap(px(14.))
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .flex_wrap()
                            .gap(px(6.))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme::TEXT))
                                    .child("Effect Translation & Mapping"),
                            )
                            .child(
                                Button::new("info-fx-mapping")
                                    .xsmall()
                                    .ghost()
                                    .icon(IconName::Info)
                                    .selected(fx_info_open)
                                    .tooltip("About effect translation & local plugin detection")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_info("fx_mapping_help", cx);
                                    })),
                            )
                            .when_some(installed_plugin_summary.as_ref(), |row, (count, _)| {
                                row.child(
                                    div()
                                        .id("workspace-plugins-banner")
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.open_settings_section(
                                                SettingsSection::Plugins,
                                                window,
                                                cx,
                                            );
                                        }))
                                        .child(theme::pill(
                                            format!("{count} local plugins →"),
                                            PillTone::Cyan,
                                        )),
                                )
                            }),
                    )
                    .child(
                        h_flex()
                            .gap(px(8.))
                            .flex_shrink_0()
                            .child(
                                Button::new("open-default-mappings")
                                    .small()
                                    .label("Default Mappings...")
                                    .tooltip("Configure default effect and transition mappings in Settings")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_settings_section(
                                            SettingsSection::EffectMappings,
                                            window,
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                Button::new("load-preset")
                                    .small()
                                    .label("Load Preset")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.on_load_preset(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("save-preset")
                                    .small()
                                    .label("Save Preset")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.on_save_preset(window, cx);
                                    })),
                            ),
                    ),
            )
            .when(fx_info_open, |col| {
                let plugin_note = installed_plugin_summary
                    .as_ref()
                    .map(|(count, names)| {
                        format!(
                            " Detected {count} cross-NLE plugin(s) installed on this machine: {names}."
                        )
                    })
                    .unwrap_or_default();
                col.child(self.render_info_callout(format!(
                    "App-exclusive effects and third-party plugins are detected automatically — matching plugins installed for the target NLE are matched and attached directly where supported.{plugin_note}"
                )))
            })
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(8.))
                    .child(
                        h_flex()
                            .flex_wrap()
                            .gap(px(6.))
                            .child(
                                div()
                                    .id("fx-filter-all")
                                    .cursor_pointer()
                                    .rounded(px(999.))
                                    .border_1()
                                    .border_color(if active_filter == EffectFilter::All {
                                        theme::color_alpha(theme::ACCENT, 1.0)
                                    } else {
                                        theme::color_alpha(0xffffff, 0.0)
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.effect_filter = EffectFilter::All;
                                        cx.notify();
                                    }))
                                    .child(theme::pill(
                                        format!("All ({})", plan.effects.len()),
                                        PillTone::Neutral,
                                    )),
                            )
                            .child(
                                div()
                                    .id("fx-filter-review")
                                    .cursor_pointer()
                                    .rounded(px(999.))
                                    .border_1()
                                    .border_color(if active_filter == EffectFilter::NeedsReview {
                                        theme::color_alpha(theme::AMBER, 1.0)
                                    } else {
                                        theme::color_alpha(0xffffff, 0.0)
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.effect_filter =
                                            if this.effect_filter == EffectFilter::NeedsReview {
                                                EffectFilter::All
                                            } else {
                                                EffectFilter::NeedsReview
                                            };
                                        cx.notify();
                                    }))
                                    .child(theme::pill(
                                        format!(
                                            "{} Ask User / Suggested",
                                            plan.needs_user_review_count
                                        ),
                                        PillTone::Amber,
                                    )),
                            )
                            .child(
                                div()
                                    .id("fx-filter-unmapped")
                                    .cursor_pointer()
                                    .rounded(px(999.))
                                    .border_1()
                                    .border_color(if active_filter == EffectFilter::Unmapped {
                                        theme::color_alpha(theme::RED, 1.0)
                                    } else {
                                        theme::color_alpha(0xffffff, 0.0)
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.effect_filter =
                                            if this.effect_filter == EffectFilter::Unmapped {
                                                EffectFilter::All
                                            } else {
                                                EffectFilter::Unmapped
                                            };
                                        cx.notify();
                                    }))
                                    .child(theme::pill(
                                        format!("{} Unmapped / 3rd Party", plan.unmapped_count),
                                        PillTone::Red,
                                    )),
                            )
                            .child(
                                div()
                                    .id("fx-filter-native")
                                    .cursor_pointer()
                                    .rounded(px(999.))
                                    .border_1()
                                    .border_color(if active_filter == EffectFilter::Native {
                                        theme::color_alpha(theme::GREEN, 1.0)
                                    } else {
                                        theme::color_alpha(0xffffff, 0.0)
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.effect_filter =
                                            if this.effect_filter == EffectFilter::Native {
                                                EffectFilter::All
                                            } else {
                                                EffectFilter::Native
                                            };
                                        cx.notify();
                                    }))
                                    .child(theme::pill(
                                        format!("{} Native Auto-Convert", plan.native_auto_count),
                                        PillTone::Green,
                                    )),
                            ),
                    )
                    .when(!plan.effects.is_empty(), |row| {
                        row.child(
                            h_flex()
                                .gap(px(6.))
                                .child(
                                    Button::new("fx-bulk-recommended")
                                        .small()
                                        .label("Recommended")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.apply_bulk_effect_action(
                                                BulkEffectMode::Recommended,
                                                window,
                                                cx,
                                            );
                                        })),
                                )
                                .child(
                                    Button::new("fx-bulk-markers")
                                        .small()
                                        .label("All → Markers")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.apply_bulk_effect_action(
                                                BulkEffectMode::MarkerOnly,
                                                window,
                                                cx,
                                            );
                                        })),
                                )
                                .child(
                                    Button::new("fx-bulk-skip")
                                        .small()
                                        .label("Skip All")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.apply_bulk_effect_action(
                                                BulkEffectMode::SkipAll,
                                                window,
                                                cx,
                                            );
                                        })),
                                ),
                        )
                    }),
            )
            .when(plan.effects.len() > 5, |col| {
                col.child(Input::new(&self.effect_search_input).small())
            })
            .child(fx_body);

        v_flex()
            .w_full()
            .gap(px(18.))
            .when_some(self.report.as_ref(), |el, rep| {
                el.child(self.render_report_panel(rep, cx))
            })
            .when_some(self.render_downgrade_preview_card(cx), |el, card| {
                el.child(card)
            })
            .child(
                h_flex()
                    .w_full()
                    .items_start()
                    .gap(px(18.))
                    .child(left_column)
                    .child(right_column),
            )
    }

    fn render_downgrade_preview_card(&self, cx: &mut Context<Self>) -> Option<Div> {
        let mono = cx.theme().mono_font_family.clone();
        if self.downgrade_preview_loading && self.downgrade_preview.is_none() {
            return Some(
                h_flex()
                    .w_full()
                    .items_center()
                    .gap(px(10.))
                    .bg(rgb(theme::SURFACE))
                    .border_1()
                    .border_color(rgb(theme::BORDER))
                    .rounded(px(12.))
                    .px(px(18.))
                    .py(px(12.))
                    .text_xs()
                    .text_color(rgb(theme::MUTED))
                    .child("Scanning project for Premiere Pro version compatibility..."),
            );
        }

        let preview = self.downgrade_preview.as_ref()?;
        let border_color = if preview.loss_count > 0 {
            theme::color_alpha(theme::RED, 0.45)
        } else if preview.partial_count > 0 {
            theme::color_alpha(theme::AMBER, 0.45)
        } else {
            theme::color_alpha(theme::GREEN, 0.40)
        };

        let header_title = if preview.kind == "ir_export" {
            format!("Premiere Compatibility · → {}", preview.target_release)
        } else {
            format!(
                "Downgrade Preview · {} → {}",
                preview.source_release, preview.target_release
            )
        };

        let card_info_open = self.is_info_open("downgrade_preview_help");
        let card_info_text = if preview.kind == "ir_export" {
            format!(
                "Exporting to {} runs sparse-to-dense XML adaptation when targeting Premiere Pro 2025 (v43) or older. Click any row's info icon for feature details.",
                preview.target_release
            )
        } else {
            let sparse_note = if preview.sparse_reconstruction_needed {
                " Premiere Pro 2026+ sparse VideoComponentParam bounds (LowerBound/UpperBound) are reconstructed automatically so older versions open the project without reporting damage."
            } else {
                ""
            };
            format!(
                "Direct lossless downgrade saves a native copy preserving 100% of original XML, plugins, bins, effects, and workspaces without IR translation.{sparse_note} Click any row's info icon for details."
            )
        };

        let rows: Vec<_> = preview
            .items
            .iter()
            .enumerate()
            .map(|(idx, item)| {
                let (tone, badge_label) = match item.impact {
                    nle_pipeline::DowngradeImpact::Loss => (PillTone::Red, "Will Be Lost"),
                    nle_pipeline::DowngradeImpact::Partial => (PillTone::Amber, "Partial"),
                    nle_pipeline::DowngradeImpact::AutoHandled => (PillTone::Green, "Auto-Handled"),
                };
                let title_with_count = if item.count > 0 {
                    format!("{} · {}×", item.feature, item.count)
                } else {
                    item.feature.clone()
                };
                let examples_inline = (!item.examples.is_empty()).then(|| item.examples.join(", "));
                let item_key = format!("dg_item_{}", item.code);
                let item_info_open = self.is_info_open(&item_key);
                let click_key = item_key.clone();

                v_flex()
                    .id(("dg-preview-item", idx))
                    .w_full()
                    .bg(rgb(theme::SURFACE_2))
                    .border_1()
                    .border_color(rgb(theme::BORDER))
                    .rounded(px(8.))
                    .px(px(12.))
                    .py(px(8.))
                    .gap(px(6.))
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.))
                            .child(
                                h_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .items_center()
                                    .flex_wrap()
                                    .gap(px(8.))
                                    .child(theme::pill(badge_label, tone))
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(theme::TEXT))
                                            .child(title_with_count),
                                    )
                                    .when_some(examples_inline, |row, ex| {
                                        row.child(
                                            div()
                                                .min_w_0()
                                                .font_family(mono.clone())
                                                .text_xs()
                                                .text_color(rgb(theme::MUTED))
                                                .child(ex),
                                        )
                                    }),
                            )
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .flex_shrink_0()
                                    .child(theme::pill(
                                        format!("Requires {}+", item.introduced_in_release),
                                        PillTone::Neutral,
                                    ))
                                    .child(
                                        Button::new(("dg-item-info", idx))
                                            .xsmall()
                                            .ghost()
                                            .icon(IconName::Info)
                                            .selected(item_info_open)
                                            .tooltip("Show details")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.toggle_info(&click_key, cx);
                                            })),
                                    ),
                            ),
                    )
                    .when(item_info_open, |col| {
                        col.child(
                            div()
                                .w_full()
                                .min_w_0()
                                .text_xs()
                                .text_color(rgb(theme::MUTED))
                                .child(item.detail.clone()),
                        )
                    })
            })
            .collect();

        let no_issues = preview.loss_count == 0 && preview.partial_count == 0;
        let scanning_note = self
            .downgrade_preview_loading
            .then_some("Updating...");

        Some(
            v_flex()
                .w_full()
                .bg(rgb(theme::SURFACE))
                .border_1()
                .border_color(border_color)
                .rounded(px(12.))
                .px(px(18.))
                .py(px(14.))
                .gap(px(10.))
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap(px(8.))
                        .child(
                            h_flex()
                                .items_center()
                                .flex_wrap()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(theme::TEXT))
                                        .child(header_title),
                                )
                                .child(
                                    Button::new("info-downgrade-preview")
                                        .xsmall()
                                        .ghost()
                                        .icon(IconName::Info)
                                        .selected(card_info_open)
                                        .tooltip("About lossless Premiere Pro downgrading")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.toggle_info("downgrade_preview_help", cx);
                                        })),
                                )
                                .when_some(scanning_note, |row, note| {
                                    row.child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(theme::MUTED))
                                            .child(note),
                                    )
                                }),
                        )
                        .child(
                            h_flex()
                                .items_center()
                                .flex_wrap()
                                .gap(px(6.))
                                .when(preview.loss_count > 0, |row| {
                                    row.child(theme::pill(
                                        format!("{} May Be Lost", preview.loss_count),
                                        PillTone::Red,
                                    ))
                                })
                                .when(preview.partial_count > 0, |row| {
                                    row.child(theme::pill(
                                        format!("{} Partial", preview.partial_count),
                                        PillTone::Amber,
                                    ))
                                })
                                .when(preview.auto_handled_count > 0, |row| {
                                    row.child(theme::pill(
                                        format!("{} Auto-Handled", preview.auto_handled_count),
                                        PillTone::Green,
                                    ))
                                })
                                .when(no_issues, |row| {
                                    row.child(theme::pill(
                                        "No Known Feature Loss",
                                        PillTone::Green,
                                    ))
                                }),
                        ),
                )
                .when(card_info_open, |card| {
                    card.child(self.render_info_callout(card_info_text))
                })
                .when(!preview.items.is_empty(), |card| {
                    card.child(v_flex().w_full().gap(px(6.)).children(rows))
                }),
        )
    }

    fn render_production_workspace(
        &self,
        prod: &LoadedPremiereProduction,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mono = cx.theme().mono_font_family.clone();
        let can_downgrade = self.production_target_version < prod.version_info.project_version
            && self.production_target_version >= nle_pipeline::PREMIERE_FIRST_PRODUCTION_VERSION;
        let btn_label: SharedString = if self.busy {
            self.busy_label
                .clone()
                .unwrap_or_else(|| "Downgrading...".into())
        } else if prod.is_folder {
            "Downgrade Production...".into()
        } else {
            "Downgrade .prodset...".into()
        };

        v_flex()
            .w_full()
            .max_w(px(760.))
            .mx_auto()
            .gap(px(18.))
            .when_some(self.report.as_ref(), |el, rep| {
                el.child(self.render_report_panel(rep, cx))
            })
            .child(
                v_flex()
                    .w_full()
                    .bg(rgb(theme::SURFACE))
                    .border_1()
                    .border_color(rgb(theme::BORDER))
                    .rounded(px(14.))
                    .px(px(24.))
                    .py(px(22.))
                    .gap(px(16.))
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(12.))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(6.))
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .flex_wrap()
                                            .gap(px(8.))
                                            .child(
                                                div()
                                                    .text_size(px(18.))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(rgb(theme::TEXT))
                                                    .child(prod.name.clone()),
                                            )
                                            .child(theme::pill(
                                                if prod.is_folder {
                                                    "Premiere Pro Production"
                                                } else {
                                                    "Production Settings (.prodset)"
                                                },
                                                PillTone::Purple,
                                            ))
                                            .child(theme::pill(
                                                prod.version_info.release_label.clone(),
                                                PillTone::Neutral,
                                            ))
                                            .child(
                                                Button::new("info-production-help")
                                                    .xsmall()
                                                    .ghost()
                                                    .icon(IconName::Info)
                                                    .selected(self.is_info_open("production_help"))
                                                    .tooltip("How Production downgrading works")
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.toggle_info("production_help", cx);
                                                    })),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .font_family(mono.clone())
                                            .text_xs()
                                            .text_color(rgb(theme::MUTED))
                                            .child(prod.source_path.to_string_lossy().into_owned()),
                                    ),
                            )
                            .child(
                                Button::new("close-production-btn")
                                    .label("Close")
                                    .disabled(self.busy)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.trigger_close_project(window, cx);
                                    })),
                            ),
                    )
                    .when(self.is_info_open("production_help"), |card| {
                        card.child(self.render_info_callout(if prod.is_folder {
                            "Creates a complete copy of the Production folder, renames and re-encodes the .prodset settings (UTF-16LE for Premiere 2025 and older), downgrades every newer .prproj inside (reconstructing Premiere 2026 sparse parameter bounds), and leaves your original Production untouched."
                        } else {
                            "Rewrites mProjectVersion and mMinCompatibleProjectVersion in-place without re-escaping embedded XML and converts encoding (UTF-16LE for Premiere 2025 and older, UTF-8 for 2026+)."
                        }))
                    })
                    .when(prod.is_folder, |card| {
                        card.child(
                            h_flex()
                                .gap(px(8.))
                                .child(self.stat_box(
                                    prod.prproj_count.to_string(),
                                    "Projects (.prproj)",
                                    &mono,
                                ))
                                .child(self.stat_box(
                                    format!("v{}", prod.version_info.project_version),
                                    "Source Schema",
                                    &mono,
                                ))
                                .child(self.stat_box(
                                    prod.version_info
                                        .min_compatible_project_version
                                        .map(|v| format!("v{v}"))
                                        .unwrap_or_else(|| "—".into()),
                                    "Min Compatible",
                                    &mono,
                                )),
                        )
                    })
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(12.))
                            .pt(px(4.))
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(theme::TEXT))
                                            .child("Target Premiere Pro Version:"),
                                    )
                                    .child(
                                        div().w(px(210.)).child(
                                            Select::new(&self.production_version_select)
                                                .disabled(self.busy),
                                        ),
                                    ),
                            )
                            .child(
                                Button::new("downgrade-production-btn")
                                    .primary()
                                    .label(btn_label)
                                    .disabled(self.busy || !can_downgrade)
                                    .when(self.current_settings(cx).show_shortcut_hints, |btn| {
                                        btn.when_some(
                                            shortcut_hint_badge(CONVERT_KEYSTROKE, true),
                                            |btn, kbd| btn.child(kbd),
                                        )
                                    })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.on_downgrade_production(window, cx);
                                    })),
                            ),
                    )
                    .when(!can_downgrade, |card| {
                        card.child(
                            div()
                                .text_xs()
                                .text_color(rgb(theme::AMBER_TEXT))
                                .child(format!(
                                    "Choose a target release older than {} (Premiere Pro 2020.1 / v38 is the oldest release that supports Productions).",
                                    prod.version_info.release_label
                                )),
                        )
                    }),
            )
            .when_some(self.render_downgrade_preview_card(cx), |col, card| {
                col.child(card)
            })
    }

    fn ensure_media_link_cache(&mut self, cx: &App) {
        let Some(loaded) = self.loaded.as_ref() else {
            self.media_link_cache = None;
            return;
        };
        let tab = self.media_link_tab;
        let is_proxy = tab.is_proxy();
        let default_target = tab.default_target();
        let active_rules = self.active_relink_rules(cx);
        let rules_key: Vec<(String, String, RelinkTarget)> = active_rules
            .iter()
            .map(|r| (r.from_prefix.clone(), r.to_prefix.clone(), r.target))
            .collect();
        let search_query = self
            .media_search_input
            .read(cx)
            .value()
            .trim()
            .to_ascii_lowercase();
        let selected_seq_ids = if self.media_timeline_filter == MediaTimelineFilter::SelectedTimelines
        {
            let mut ids: Vec<String> = self.selected_seq_ids.iter().cloned().collect();
            ids.sort();
            ids
        } else {
            Vec::new()
        };
        let key = MediaLinkCacheKey {
            project_epoch: self.project_epoch,
            verify_epoch: self.media_verify_epoch,
            media_verifying: self.media_verifying,
            tab,
            status_filter: self.media_status_filter,
            timeline_filter: self.media_timeline_filter.clone(),
            selected_seq_ids,
            search_query,
            rules: rules_key,
        };
        if self
            .media_link_cache
            .as_ref()
            .is_some_and(|cache| cache.key == key)
        {
            return;
        }

        let insp = &loaded.inspection;
        let (total_linked, total_missing, relinked_verified) = if is_proxy {
            self.effective_proxy_counts(loaded)
        } else {
            self.effective_media_counts(loaded)
        };
        let tab_active_rules: Vec<PathRelinkRule> = active_rules
            .into_iter()
            .filter(|r| r.target.applies_to(is_proxy))
            .collect();
        let (relink_matched, relink_total) = backend::count_matching_relink_rules_for_target(
            &loaded.project,
            &tab_active_rules,
            is_proxy,
        );

        let mut scoped_total = 0usize;
        let mut scoped_linked = 0usize;
        let mut rows = Vec::new();
        let mut item_sizes = Vec::new();

        for (media_idx, m) in insp.media_preview.iter().enumerate() {
            if !self.media_matches_timeline_filter(loaded, &m.id) {
                continue;
            }
            if is_proxy
                && !m
                    .proxy_path
                    .as_deref()
                    .is_some_and(|p| !p.trim().is_empty())
            {
                continue;
            }
            scoped_total += 1;
            let (hires_rw, hires_exists) = self.media_effective_status(m);
            let proxy_status = self.proxy_effective_status(m);
            let (orig_path_str, orig_exists, rewritten_opt, exists) = if is_proxy {
                let p = m.proxy_path.as_deref().unwrap_or("");
                let (rw, ex) = proxy_status.unwrap_or((None, false));
                (p, m.proxy_exists_on_disk, rw, ex)
            } else {
                (m.path.as_str(), m.exists_on_disk, hires_rw, hires_exists)
            };
            if exists {
                scoped_linked += 1;
            }

            let matches_status = match key.status_filter {
                MediaStatusFilter::All => true,
                MediaStatusFilter::Linked => exists,
                MediaStatusFilter::Missing => !exists,
            };
            if !matches_status {
                continue;
            }
            if !key.search_query.is_empty()
                && !m.name.to_ascii_lowercase().contains(&key.search_query)
                && !orig_path_str
                    .to_ascii_lowercase()
                    .contains(&key.search_query)
                && !rewritten_opt.is_some_and(|p| p.to_ascii_lowercase().contains(&key.search_query))
            {
                continue;
            }

            let row_height = if rewritten_opt.is_some() {
                px(88.)
            } else {
                px(68.)
            };
            let (status_label, status_tone) = if exists {
                if rewritten_opt.is_some() && !orig_exists {
                    ("Relinked", PillTone::Cyan)
                } else {
                    ("Linked", PillTone::Green)
                }
            } else if rewritten_opt.is_some() {
                ("Not Found", PillTone::Red)
            } else {
                ("Missing", PillTone::Amber)
            };

            let companion_badge: Option<(SharedString, PillTone, SharedString)> = if is_proxy {
                let (lbl, tone) = if hires_exists {
                    (SharedString::from("HiRes ✓"), PillTone::Green)
                } else {
                    (SharedString::from("HiRes ✗"), PillTone::Neutral)
                };
                let tip = if m.path.is_empty() {
                    SharedString::from("HiRes path: (none)")
                } else if let Some(rw) = hires_rw {
                    SharedString::from(format!("HiRes path (relinked): {rw}"))
                } else {
                    SharedString::from(format!("HiRes path: {}", m.path))
                };
                Some((lbl, tone, tip))
            } else if let Some((prw, pex)) = proxy_status {
                let (lbl, tone) = if pex {
                    (SharedString::from("Proxy ✓"), PillTone::Green)
                } else {
                    (SharedString::from("Proxy ✗"), PillTone::Neutral)
                };
                let ppath = prw.or(m.proxy_path.as_deref()).unwrap_or("(none)");
                let tip = if prw.is_some() {
                    SharedString::from(format!("Attached proxy (relinked): {ppath}"))
                } else {
                    SharedString::from(format!("Attached proxy: {ppath}"))
                };
                Some((lbl, tone, tip))
            } else {
                None
            };

            let seq_names = loaded
                .media_sequence_names
                .get(&m.id)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let usage_label = match seq_names.len() {
                0 => SharedString::from("Unused"),
                1 => SharedString::from("1 timeline"),
                n => SharedString::from(format!("{n} timelines")),
            };
            let usage_tooltip = if seq_names.is_empty() {
                SharedString::from("Not used in any timeline (bin media only)")
            } else {
                SharedString::from(format!("Used in: {}", seq_names.join(", ")))
            };
            let usage_tone = if seq_names.is_empty() {
                PillTone::Neutral
            } else {
                PillTone::Purple
            };

            let orig_path_display = if orig_path_str.is_empty() {
                SharedString::from("(no recorded path)")
            } else {
                SharedString::from(orig_path_str.to_string())
            };
            let rewritten_display = rewritten_opt.map(|rewritten| {
                let display_line = if exists {
                    SharedString::from(format!("✓ → {rewritten}"))
                } else {
                    SharedString::from(format!("✗ → {rewritten} (not found on disk)"))
                };
                (display_line, SharedString::from(rewritten.to_string()), exists)
            });

            rows.push(CachedMediaLinkRow {
                media_idx,
                row_height,
                status_label,
                status_tone,
                name: SharedString::from(m.name.clone()),
                companion_badge,
                res_fps: SharedString::from(format!("{} · {} fps", m.resolution, m.fps_label)),
                usage_label,
                usage_tooltip,
                usage_tone,
                orig_path_display,
                rewritten_display,
                can_locate: !orig_path_str.is_empty(),
                locate_name: m.name.clone(),
                locate_old_path: orig_path_str.to_string(),
                locate_tip: if is_proxy {
                    "Locate this proxy file on disk (auto-creates a Proxy-only folder prefix rule)"
                } else {
                    "Locate this HiRes file on disk (auto-creates a HiRes-only folder prefix rule)"
                },
                default_target,
            });
            item_sizes.push(size(px(0.), row_height));
        }

        let scoped_missing = scoped_total.saturating_sub(scoped_linked);
        self.media_link_cache = Some(MediaLinkCache {
            key,
            total_linked,
            total_missing,
            relinked_verified,
            relink_matched,
            relink_total,
            scoped_total,
            scoped_linked,
            scoped_missing,
            rows: Rc::new(rows),
            item_sizes: Rc::new(item_sizes),
        });
    }

    fn render_media_link_row(
        &self,
        row: &CachedMediaLinkRow,
        mono: &SharedString,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let media_idx = row.media_idx;
        let full_name = row.name.clone();
        let full_orig_path = row.orig_path_display.clone();
        let usage_tooltip = row.usage_tooltip.clone();

        div()
            .w_full()
            .h(row.row_height)
            .pb(px(6.))
            .child(
                h_flex()
                    .w_full()
                    .h_full()
                    .overflow_hidden()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .px(px(12.))
                    .py(px(8.))
                    .rounded(px(9.))
                    .bg(rgb(theme::SURFACE_2))
                    .border_1()
                    .border_color(rgb(theme::BORDER))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(3.))
                            .child(
                                h_flex()
                                    .w_full()
                                    .min_w_0()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(
                                        theme::pill(row.status_label, row.status_tone)
                                            .flex_shrink_0(),
                                    )
                                    .child(
                                        div()
                                            .id(("media-link-name", media_idx))
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_sm()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(theme::TEXT))
                                            .tooltip(move |window, cx| {
                                                Tooltip::new(full_name.clone()).build(window, cx)
                                            })
                                            .child(row.name.clone()),
                                    )
                                    .when_some(
                                        row.companion_badge.clone(),
                                        |el, (lbl, tone, tip)| {
                                            el.child(
                                                div()
                                                    .id(("media-link-companion", media_idx))
                                                    .flex_shrink_0()
                                                    .tooltip(move |window, cx| {
                                                        Tooltip::new(tip.clone()).build(window, cx)
                                                    })
                                                    .child(theme::pill(lbl, tone)),
                                            )
                                        },
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .font_family(mono.clone())
                                            .text_xs()
                                            .text_color(rgb(theme::MUTED))
                                            .child(row.res_fps.clone()),
                                    )
                                    .child(
                                        div()
                                            .id(("media-link-usage", media_idx))
                                            .flex_shrink_0()
                                            .tooltip(move |window, cx| {
                                                Tooltip::new(usage_tooltip.clone())
                                                    .build(window, cx)
                                            })
                                            .child(theme::pill(
                                                row.usage_label.clone(),
                                                row.usage_tone,
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .id(("media-link-path", media_idx))
                                    .w_full()
                                    .min_w_0()
                                    .truncate()
                                    .font_family(mono.clone())
                                    .text_xs()
                                    .text_color(rgb(theme::MUTED))
                                    .tooltip(move |window, cx| {
                                        Tooltip::new(full_orig_path.clone()).build(window, cx)
                                    })
                                    .child(row.orig_path_display.clone()),
                            )
                            .when_some(
                                row.rewritten_display.clone(),
                                |col, (display_line, full_rewritten, exists)| {
                                    let color = if exists {
                                        rgb(theme::GREEN_TEXT)
                                    } else {
                                        rgb(theme::RED_TEXT)
                                    };
                                    col.child(
                                        div()
                                            .id(("media-link-rewritten", media_idx))
                                            .w_full()
                                            .min_w_0()
                                            .truncate()
                                            .font_family(mono.clone())
                                            .text_xs()
                                            .text_color(color)
                                            .tooltip(move |window, cx| {
                                                Tooltip::new(full_rewritten.clone())
                                                    .build(window, cx)
                                            })
                                            .child(display_line),
                                    )
                                },
                            ),
                    )
                    .when(row.can_locate, |el| {
                        let locate_name = row.locate_name.clone();
                        let locate_old_path = row.locate_old_path.clone();
                        let default_target = row.default_target;
                        el.child(
                            Button::new(("media-locate", media_idx))
                                .small()
                                .label("Locate...")
                                .tooltip(row.locate_tip)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.on_locate_media_file(
                                        locate_name.clone(),
                                        locate_old_path.clone(),
                                        default_target,
                                        window,
                                        cx,
                                    );
                                })),
                        )
                    }),
            )
            .into_any_element()
    }

    fn render_media_link_overlay(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_media_link_cache(cx);
        let loaded = self
            .loaded
            .as_ref()
            .expect("media link overlay requires a loaded project");
        let insp = &loaded.inspection;
        let mono = cx.theme().mono_font_family.clone();
        let tab = self.media_link_tab;
        let is_proxy = tab.is_proxy();
        let default_target = tab.default_target();
        let cache = self
            .media_link_cache
            .as_ref()
            .expect("media link cache populated");
        let total_linked = cache.total_linked;
        let total_missing = cache.total_missing;
        let relinked_verified = cache.relinked_verified;
        let relink_matched = cache.relink_matched;
        let relink_total = cache.relink_total;
        let scoped_total = cache.scoped_total;
        let scoped_linked = cache.scoped_linked;
        let scoped_missing = cache.scoped_missing;
        let cached_rows = Rc::clone(&cache.rows);
        let item_sizes = Rc::clone(&cache.item_sizes);
        let media_query_empty = cache.key.search_query.is_empty();
        let has_tab_active_rules = cache
            .key
            .rules
            .iter()
            .any(|(_, _, t)| t.applies_to(is_proxy));

        let visible_rule_indices: Vec<usize> = self
            .relink_rows
            .iter()
            .enumerate()
            .filter_map(|(idx, r)| r.target.applies_to(is_proxy).then_some(idx))
            .collect();
        let relink_has_input = visible_rule_indices.len() > 1
            || visible_rule_indices.iter().any(|&idx| {
                let r = &self.relink_rows[idx];
                !r.from.read(cx).value().trim().is_empty()
                    || !r.to.read(cx).value().trim().is_empty()
            });
        let detected_prefix = if is_proxy {
            loaded.detected_proxy_prefix.clone()
        } else {
            loaded.detected_prefix.clone()
        };
        let show_remove = self.relink_rows.len() > 1;
        let rules_info_open = self.is_info_open("media_link_rules_help");
        let status_filter = self.media_status_filter;

        let relink_input_rows: Vec<AnyElement> = visible_rule_indices
            .iter()
            .map(|&idx| {
                let row = &self.relink_rows[idx];
                let rf = &row.from;
                let rt = &row.to;
                let row_target = row.target;
                let from_nonempty = !rf.read(cx).value().trim().is_empty();
                let to_nonempty = !rt.read(cx).value().trim().is_empty();
                let rule_complete = from_nonempty && to_nonempty;
                let scope_tone = match row_target {
                    RelinkTarget::HiRes => PillTone::Neutral,
                    RelinkTarget::Proxy => PillTone::Purple,
                    RelinkTarget::All => PillTone::Cyan,
                };
                let scope_tip = match row_target {
                    RelinkTarget::HiRes => {
                        "Applies to HiRes media only — click to cycle scope (HiRes → Proxy → Both)"
                    }
                    RelinkTarget::Proxy => {
                        "Applies to Proxy media only — click to cycle scope (Proxy → Both → HiRes)"
                    }
                    RelinkTarget::All => {
                        "Applies to both HiRes & Proxy media — click to cycle scope (Both → HiRes → Proxy)"
                    }
                };
                let row_badge: AnyElement = if !rule_complete {
                    div()
                        .w(px(92.))
                        .flex_shrink_0()
                        .text_center()
                        .text_xs()
                        .text_color(rgb(theme::MUTED))
                        .child(if from_nonempty || to_nonempty {
                            "Incomplete"
                        } else {
                            "—"
                        })
                        .into_any_element()
                } else if self.media_verifying {
                    div()
                        .w(px(92.))
                        .flex_shrink_0()
                        .flex()
                        .justify_center()
                        .child(theme::pill("Checking...", PillTone::Neutral))
                        .into_any_element()
                } else {
                    let stats = self
                        .media_rule_stats
                        .get(idx)
                        .cloned()
                        .unwrap_or_default();
                    let (tab_matched, tab_verified) = stats.for_tab(is_proxy);
                    let tab_kind_label = if is_proxy { "proxy" } else { "HiRes" };
                    let (label, tone, tip) = if tab_matched == 0 {
                        (
                            "No match".to_string(),
                            PillTone::Red,
                            format!(
                                "No {tab_kind_label} paths match this From prefix"
                            ),
                        )
                    } else if tab_verified == tab_matched {
                        (
                            format!("{tab_verified} found"),
                            PillTone::Green,
                            format!(
                                "All {tab_verified} matched {tab_kind_label} file(s) verified on disk"
                            ),
                        )
                    } else if tab_verified > 0 {
                        let missing_n = tab_matched.saturating_sub(tab_verified);
                        (
                            format!("{tab_verified}/{tab_matched} found"),
                            PillTone::Cyan,
                            format!(
                                "{tab_verified} of {tab_matched} matched {tab_kind_label} file(s) found on disk ({missing_n} not found at target)"
                            ),
                        )
                    } else {
                        (
                            format!("0/{tab_matched} found"),
                            PillTone::Red,
                            format!(
                                "Rule matched {tab_matched} {tab_kind_label} path(s), but 0 files exist at the target location on disk"
                            ),
                        )
                    };
                    div()
                        .id(("relink-rule-status", idx))
                        .w(px(92.))
                        .flex_shrink_0()
                        .flex()
                        .justify_center()
                        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                        .child(theme::pill(label, tone))
                        .into_any_element()
                };

                h_flex()
                    .id(("relink-row", idx))
                    .w_full()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .id(("relink-scope", idx))
                            .w(px(58.))
                            .flex_shrink_0()
                            .flex()
                            .justify_center()
                            .cursor_pointer()
                            .tooltip(move |window, cx| Tooltip::new(scope_tip).build(window, cx))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.cycle_relink_row_target(idx, cx);
                            }))
                            .child(theme::pill(row_target.label(), scope_tone)),
                    )
                    .child(div().flex_1().min_w_0().child(Input::new(rf).small()))
                    .child(div().flex_1().min_w_0().child(Input::new(rt).small()))
                    .child(
                        Button::new(("relink-browse", idx))
                            .small()
                            .icon(IconName::FolderOpen)
                            .tooltip("Choose destination folder for To prefix")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.on_browse_relink_to(idx, window, cx);
                            })),
                    )
                    .child(row_badge)
                    .when(show_remove, |row_el| {
                        row_el.child(
                            Button::new(("relink-remove", idx))
                                .small()
                                .label("×")
                                .tooltip("Remove relink rule")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.remove_relink_row(idx, window, cx);
                                })),
                        )
                    })
                    .into_any_element()
            })
            .collect();

        let list_body: AnyElement = if cached_rows.is_empty() {
            let empty_msg = if is_proxy && insp.proxy_count == 0 {
                "No proxy media paths are recorded in this project."
            } else if is_proxy {
                "No proxy media files match the current filters."
            } else {
                "No HiRes media files match the current filters."
            };
            v_flex()
                .w_full()
                .flex_1()
                .items_center()
                .justify_center()
                .gap(px(8.))
                .p(px(28.))
                .rounded(px(10.))
                .bg(rgb(theme::BG))
                .border_1()
                .border_color(rgb(theme::BORDER))
                .child(div().text_sm().text_color(rgb(theme::MUTED)).child(empty_msg))
                .when(
                    (!is_proxy || insp.proxy_count > 0)
                        && (status_filter != MediaStatusFilter::All
                            || !media_query_empty
                            || self.media_timeline_filter != MediaTimelineFilter::All),
                    |col| {
                        col.child(
                            Button::new("media-link-reset-filters")
                                .small()
                                .label("Reset Filters")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.media_status_filter = MediaStatusFilter::All;
                                    this.media_timeline_filter = MediaTimelineFilter::All;
                                    this.media_list_scroll_handle
                                        .scroll_to_item(0, ScrollStrategy::Top);
                                    this.media_timeline_select.update(cx, |s, cx| {
                                        s.set_selected_value(&MediaTimelineFilter::All, window, cx);
                                    });
                                    this.media_search_input.update(cx, |i, cx| {
                                        i.set_value("", window, cx);
                                    });
                                    cx.notify();
                                })),
                        )
                    },
                )
                .into_any_element()
        } else {
            let mono_for_list = mono.clone();
            div()
                .relative()
                .w_full()
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .rounded(px(10.))
                .bg(rgb(theme::BG))
                .border_1()
                .border_color(rgb(theme::BORDER))
                .child(
                    v_virtual_list(
                        cx.entity().clone(),
                        "media-link-list-scroll",
                        item_sizes,
                        move |this, visible_range, _window, cx| {
                            visible_range
                                .filter_map(|row_ix| {
                                    let row = cached_rows.get(row_ix)?;
                                    Some(this.render_media_link_row(row, &mono_for_list, cx))
                                })
                                .collect()
                        },
                    )
                    .size_full()
                    .pt(px(10.))
                    .pb(px(4.))
                    .pl(px(10.))
                    .pr(px(16.))
                    .track_scroll(&self.media_list_scroll_handle),
                )
                .child(
                    div().absolute().inset_0().child(
                        Scrollbar::vertical(&self.media_list_scroll_handle)
                            .id("media-link-list-scrollbar")
                            .mode(ScrollbarMode::Always)
                            .viewport_from_layout(),
                    ),
                )
                .into_any_element()
        };

        div()
            .id("media-link-view")
            .flex_1()
            .min_h_0()
            .w_full()
            .bg(rgb(theme::BG))
            .flex()
            .justify_center()
            .p(px(18.))
            .child(
                v_flex()
                    .id("media-link-modal")
                    .w_full()
                    .max_w(px(1060.))
                    .h_full()
                    .bg(rgb(theme::SURFACE))
                    .border_1()
                    .border_color(rgb(theme::BORDER_STRONG))
                    .rounded(px(14.))
                    .overflow_hidden()
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .gap(px(12.))
                            .px(px(20.))
                            .py(px(14.))
                            .bg(rgb(theme::SURFACE_2))
                            .border_b_1()
                            .border_color(rgb(theme::BORDER))
                            .child(
                                h_flex()
                                    .items_center()
                                    .flex_wrap()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .text_size(px(16.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(theme::TEXT))
                                            .child("Media Link"),
                                    )
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .p(px(2.))
                                            .rounded(px(8.))
                                            .bg(rgb(theme::BG))
                                            .border_1()
                                            .border_color(rgb(theme::BORDER))
                                            .gap(px(2.))
                                            .child(
                                                div()
                                                    .id("media-tab-hires")
                                                    .cursor_pointer()
                                                    .px(px(10.))
                                                    .py(px(4.))
                                                    .rounded(px(6.))
                                                    .text_xs()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .bg(if !is_proxy {
                                                        theme::color_alpha(theme::ACCENT, 0.24)
                                                    } else {
                                                        theme::color_alpha(0x000000, 0.0)
                                                    })
                                                    .text_color(if !is_proxy {
                                                        rgb(theme::TEXT)
                                                    } else {
                                                        rgb(theme::MUTED)
                                                    })
                                                    .tooltip(|window, cx| {
                                                        Tooltip::new(
                                                            "Relink full-resolution / camera original media paths",
                                                        )
                                                        .build(window, cx)
                                                    })
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        if this.media_link_tab != MediaLinkTab::HiRes {
                                                            this.media_link_tab = MediaLinkTab::HiRes;
                                                            this.media_list_scroll_handle
                                                                .scroll_to_item(0, ScrollStrategy::Top);
                                                            cx.notify();
                                                        }
                                                    }))
                                                    .child(format!("HiRes ({})", insp.media_count)),
                                            )
                                            .child(
                                                div()
                                                    .id("media-tab-proxies")
                                                    .cursor_pointer()
                                                    .px(px(10.))
                                                    .py(px(4.))
                                                    .rounded(px(6.))
                                                    .text_xs()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .bg(if is_proxy {
                                                        theme::color_alpha(theme::ACCENT, 0.24)
                                                    } else {
                                                        theme::color_alpha(0x000000, 0.0)
                                                    })
                                                    .text_color(if is_proxy {
                                                        rgb(theme::TEXT)
                                                    } else {
                                                        rgb(theme::MUTED)
                                                    })
                                                    .tooltip(|window, cx| {
                                                        Tooltip::new(
                                                            "Relink attached proxy media paths (kept as proxies on export)",
                                                        )
                                                        .build(window, cx)
                                                    })
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        if this.media_link_tab != MediaLinkTab::Proxies {
                                                            this.media_link_tab = MediaLinkTab::Proxies;
                                                            this.media_list_scroll_handle
                                                                .scroll_to_item(0, ScrollStrategy::Top);
                                                            cx.notify();
                                                        }
                                                    }))
                                                    .child(format!("Proxies ({})", insp.proxy_count)),
                                            ),
                                    )
                                    .child(theme::pill(
                                        format!("{total_linked} Linked"),
                                        PillTone::Green,
                                    ))
                                    .when(relinked_verified > 0, |row| {
                                        row.child(theme::pill(
                                            format!("{relinked_verified} Relinked"),
                                            PillTone::Cyan,
                                        ))
                                    })
                                    .when(total_missing > 0, |row| {
                                        row.child(theme::pill(
                                            format!("{total_missing} Missing"),
                                            PillTone::Amber,
                                        ))
                                    })
                                    .when(self.media_folder_scanning || self.media_verifying, |row| {
                                        row.child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(theme::CYAN_TEXT))
                                                .child(if self.media_folder_scanning {
                                                    "Searching folder..."
                                                } else {
                                                    "Verifying paths..."
                                                }),
                                        )
                                    }),
                            )
                            .child(
                                Button::new("media-link-close")
                                    .primary()
                                    .small()
                                    .label("Done")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.show_media_link_overlay = false;
                                        window.focus(&this.focus_handle, cx);
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .px(px(20.))
                            .py(px(16.))
                            .gap(px(14.))
                            .child(
                                v_flex()
                                    .w_full()
                                    .bg(rgb(theme::BG))
                                    .border_1()
                                    .border_color(rgb(theme::BORDER))
                                    .rounded(px(10.))
                                    .px(px(14.))
                                    .py(px(12.))
                                    .gap(px(8.))
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .items_center()
                                            .justify_between()
                                            .flex_wrap()
                                            .gap(px(8.))
                                            .child(
                                                h_flex()
                                                    .items_center()
                                                    .gap(px(4.))
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(rgb(theme::TEXT))
                                                            .child(if is_proxy {
                                                                "Proxy Path Prefix Rules"
                                                            } else {
                                                                "HiRes Path Prefix Rules"
                                                            }),
                                                    )
                                                    .child(
                                                        Button::new("info-relink")
                                                            .xsmall()
                                                            .ghost()
                                                            .icon(IconName::Info)
                                                            .selected(rules_info_open)
                                                            .tooltip("How HiRes & Proxy path relinking works")
                                                            .on_click(cx.listener(
                                                                |this, _, _, cx| {
                                                                    this.toggle_info(
                                                                        "media_link_rules_help",
                                                                        cx,
                                                                    );
                                                                },
                                                            )),
                                                    ),
                                            )
                                            .child(
                                                h_flex()
                                                    .items_center()
                                                    .flex_wrap()
                                                    .gap(px(6.))
                                                    .child(
                                                        Button::new("relink-search-folder")
                                                            .primary()
                                                            .small()
                                                            .icon(IconName::FolderOpen)
                                                            .disabled(
                                                                self.media_folder_scanning
                                                                    || total_missing == 0,
                                                            )
                                                            .label(if self.media_folder_scanning {
                                                                "Searching..."
                                                            } else {
                                                                "Search Folder..."
                                                            })
                                                            .tooltip(if total_missing == 0 {
                                                                if is_proxy {
                                                                    "All proxy media is already linked (or no proxies in project)"
                                                                } else {
                                                                    "All HiRes project media is already linked on disk"
                                                                }
                                                            } else if is_proxy {
                                                                "Recursively search a folder for missing proxy files (leaves HiRes paths untouched)"
                                                            } else {
                                                                "Recursively search a folder for missing HiRes media files (leaves proxy paths untouched)"
                                                            })
                                                            .on_click(cx.listener(
                                                                |this, _, window, cx| {
                                                                    this.on_search_folder_for_media(
                                                                        window, cx,
                                                                    );
                                                                },
                                                            )),
                                                    )
                                                    .when_some(
                                                        detected_prefix,
                                                        |row, prefix| {
                                                            let prefix_click = prefix.clone();
                                                            row.child(
                                                                Button::new("relink-use-detected")
                                                                    .small()
                                                                    .label("Use Detected Prefix")
                                                                    .tooltip(format!(
                                                                        "Fill From prefix with: {prefix}"
                                                                    ))
                                                                    .on_click(cx.listener(
                                                                        move |this, _, window, cx| {
                                                                            this.apply_detected_relink_prefix(
                                                                                prefix_click.clone(),
                                                                                default_target,
                                                                                window,
                                                                                cx,
                                                                            );
                                                                        },
                                                                    )),
                                                            )
                                                        },
                                                    )
                                                    .child(
                                                        Button::new("relink-add")
                                                            .small()
                                                            .label("+ Rule")
                                                            .on_click(cx.listener(
                                                                move |this, _, window, cx| {
                                                                    this.add_relink_row(
                                                                        String::new(),
                                                                        String::new(),
                                                                        default_target,
                                                                        window,
                                                                        cx,
                                                                    );
                                                                },
                                                            )),
                                                    )
                                                    .when(relink_has_input, |row| {
                                                        row.child(
                                                            Button::new("relink-clear")
                                                                .small()
                                                                .label("Clear")
                                                                .on_click(cx.listener(
                                                                    move |this, _, window, cx| {
                                                                        this.clear_relink_rows_for_tab(
                                                                            tab, window, cx,
                                                                        );
                                                                    },
                                                                )),
                                                        )
                                                    }),
                                            ),
                                    )
                                    .when(rules_info_open, |panel| {
                                        panel.child(self.render_info_callout(
                                            "HiRes and Proxy relinking are kept separate so relinking local proxy files never overwrites HiRes paths (and proxies remain attached as proxies in exported projects). Click a rule's Scope badge to switch between HiRes, Proxy, or Both.",
                                        ))
                                    })
                                    .when_some(
                                        self.media_relink_feedback.clone(),
                                        |panel, (tone, msg)| {
                                            let (bg, border, text) = match tone {
                                                PillTone::Green => (
                                                    theme::color_alpha(theme::GREEN, 0.14),
                                                    theme::color_alpha(theme::GREEN, 0.42),
                                                    rgb(theme::GREEN_TEXT),
                                                ),
                                                PillTone::Cyan => (
                                                    theme::color_alpha(theme::CYAN, 0.14),
                                                    theme::color_alpha(theme::CYAN, 0.42),
                                                    rgb(theme::CYAN_TEXT),
                                                ),
                                                PillTone::Amber => (
                                                    theme::color_alpha(theme::AMBER, 0.14),
                                                    theme::color_alpha(theme::AMBER, 0.42),
                                                    rgb(theme::AMBER_TEXT),
                                                ),
                                                PillTone::Red => (
                                                    theme::color_alpha(theme::RED, 0.14),
                                                    theme::color_alpha(theme::RED, 0.42),
                                                    rgb(theme::RED_TEXT),
                                                ),
                                                PillTone::Purple => (
                                                    theme::color_alpha(theme::ACCENT, 0.14),
                                                    theme::color_alpha(theme::ACCENT, 0.42),
                                                    rgb(theme::ACCENT_TEXT),
                                                ),
                                                PillTone::Neutral => (
                                                    rgb(theme::SURFACE_2).into(),
                                                    rgb(theme::BORDER).into(),
                                                    rgb(theme::MUTED),
                                                ),
                                            };
                                            panel.child(
                                                h_flex()
                                                    .w_full()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap(px(8.))
                                                    .px(px(10.))
                                                    .py(px(7.))
                                                    .rounded(px(7.))
                                                    .bg(bg)
                                                    .border_1()
                                                    .border_color(border)
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .text_xs()
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(text)
                                                            .child(msg),
                                                    )
                                                    .when(!self.media_folder_scanning, |row| {
                                                        row.child(
                                                            Button::new("relink-feedback-dismiss")
                                                                .xsmall()
                                                                .ghost()
                                                                .label("×")
                                                                .on_click(cx.listener(
                                                                    |this, _, _, cx| {
                                                                        this.media_relink_feedback =
                                                                            None;
                                                                        cx.notify();
                                                                    },
                                                                )),
                                                        )
                                                    }),
                                            )
                                        },
                                    )
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .gap(px(6.))
                                            .child(
                                                div()
                                                    .w(px(58.))
                                                    .flex_shrink_0()
                                                    .text_center()
                                                    .text_size(px(11.))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(rgb(theme::MUTED))
                                                    .child("Scope"),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .text_size(px(11.))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(rgb(theme::MUTED))
                                                    .child("From prefix"),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .text_size(px(11.))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(rgb(theme::MUTED))
                                                    .child("To prefix"),
                                            )
                                            .child(div().w(px(28.)))
                                            .child(
                                                div()
                                                    .w(px(92.))
                                                    .flex_shrink_0()
                                                    .text_center()
                                                    .text_size(px(11.))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(rgb(theme::MUTED))
                                                    .child("Match"),
                                            )
                                            .when(show_remove, |row| row.child(div().w(px(28.)))),
                                    )
                                    .child(if relink_input_rows.is_empty() {
                                        div()
                                            .w_full()
                                            .py(px(6.))
                                            .text_xs()
                                            .text_color(rgb(theme::MUTED))
                                            .child(if is_proxy {
                                                "No proxy relink rules yet — click Search Folder... or + Rule to relink proxy media."
                                            } else {
                                                "No HiRes relink rules yet — click Search Folder... or + Rule to relink HiRes media."
                                            })
                                            .into_any_element()
                                    } else {
                                        v_flex()
                                            .id("relink-rules-scroll")
                                            .w_full()
                                            .max_h(px(156.))
                                            .gap(px(6.))
                                            .overflow_y_scrollbar()
                                            .children(relink_input_rows)
                                            .into_any_element()
                                    })
                                    .when(has_tab_active_rules, |panel| {
                                        let total_rule_matched: usize = visible_rule_indices
                                            .iter()
                                            .filter_map(|&idx| self.media_rule_stats.get(idx))
                                            .map(|s| s.for_tab(is_proxy).0)
                                            .sum();
                                        let total_rule_verified: usize = visible_rule_indices
                                            .iter()
                                            .filter_map(|&idx| self.media_rule_stats.get(idx))
                                            .map(|s| s.for_tab(is_proxy).1)
                                            .sum();
                                        let path_kind = if is_proxy { "proxy" } else { "HiRes media" };
                                        let (color, label) = if self.media_verifying {
                                            (
                                                rgb(theme::MUTED),
                                                format!(
                                                    "Checking {relink_matched} of {relink_total} {path_kind} path(s) on disk..."
                                                ),
                                            )
                                        } else if relink_matched == 0 {
                                            (
                                                rgb(theme::RED_TEXT),
                                                format!(
                                                    "No match — 0 of {relink_total} {path_kind} paths match active rules"
                                                ),
                                            )
                                        } else if total_rule_verified == total_rule_matched
                                            && total_rule_matched > 0
                                        {
                                            (
                                                rgb(theme::GREEN_TEXT),
                                                format!(
                                                    "Match found — all {total_rule_verified} of {total_rule_matched} rewritten path(s) verified on disk"
                                                ),
                                            )
                                        } else if total_rule_verified > 0 {
                                            let missing_n = total_rule_matched
                                                .saturating_sub(total_rule_verified);
                                            (
                                                rgb(theme::CYAN_TEXT),
                                                format!(
                                                    "Partial match — {total_rule_verified} of {total_rule_matched} rewritten path(s) found on disk ({missing_n} not found)"
                                                ),
                                            )
                                        } else {
                                            (
                                                rgb(theme::RED_TEXT),
                                                format!(
                                                    "No files found at target — {total_rule_matched} path(s) matched rules, but 0 exist on disk"
                                                ),
                                            )
                                        };
                                        panel.child(div().text_xs().text_color(color).child(label))
                                    }),
                            )
                            .child(
                                h_flex()
                                    .w_full()
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(10.))
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .flex_wrap()
                                            .gap(px(6.))
                                            .child(
                                                div()
                                                    .id("media-filter-all")
                                                    .cursor_pointer()
                                                    .rounded(px(999.))
                                                    .border_1()
                                                    .border_color(
                                                        if status_filter == MediaStatusFilter::All {
                                                            theme::color_alpha(theme::ACCENT, 1.0)
                                                        } else {
                                                            theme::color_alpha(0xffffff, 0.0)
                                                        },
                                                    )
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.media_status_filter =
                                                            MediaStatusFilter::All;
                                                        cx.notify();
                                                    }))
                                                    .child(theme::pill(
                                                        format!("All ({scoped_total})"),
                                                        PillTone::Neutral,
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .id("media-filter-linked")
                                                    .cursor_pointer()
                                                    .rounded(px(999.))
                                                    .border_1()
                                                    .border_color(
                                                        if status_filter
                                                            == MediaStatusFilter::Linked
                                                        {
                                                            theme::color_alpha(theme::GREEN, 1.0)
                                                        } else {
                                                            theme::color_alpha(0xffffff, 0.0)
                                                        },
                                                    )
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.media_status_filter =
                                                            if this.media_status_filter
                                                                == MediaStatusFilter::Linked
                                                            {
                                                                MediaStatusFilter::All
                                                            } else {
                                                                MediaStatusFilter::Linked
                                                            };
                                                        cx.notify();
                                                    }))
                                                    .child(theme::pill(
                                                        format!("Linked ({scoped_linked})"),
                                                        PillTone::Green,
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .id("media-filter-missing")
                                                    .cursor_pointer()
                                                    .rounded(px(999.))
                                                    .border_1()
                                                    .border_color(
                                                        if status_filter
                                                            == MediaStatusFilter::Missing
                                                        {
                                                            theme::color_alpha(theme::AMBER, 1.0)
                                                        } else {
                                                            theme::color_alpha(0xffffff, 0.0)
                                                        },
                                                    )
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.media_status_filter =
                                                            if this.media_status_filter
                                                                == MediaStatusFilter::Missing
                                                            {
                                                                MediaStatusFilter::All
                                                            } else {
                                                                MediaStatusFilter::Missing
                                                            };
                                                        cx.notify();
                                                    }))
                                                    .child(theme::pill(
                                                        format!("Missing ({scoped_missing})"),
                                                        PillTone::Amber,
                                                    )),
                                            ),
                                    )
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .flex_wrap()
                                            .gap(px(8.))
                                            .child(
                                                h_flex()
                                                    .items_center()
                                                    .gap(px(6.))
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(rgb(theme::MUTED))
                                                            .child("Timeline:"),
                                                    )
                                                    .child(
                                                        div().w(px(230.)).child(
                                                            Select::new(
                                                                &self.media_timeline_select,
                                                            )
                                                            .small(),
                                                        ),
                                                    ),
                                            )
                                            .child(
                                                div().w(px(200.)).child(
                                                    Input::new(&self.media_search_input).small(),
                                                ),
                                            ),
                                    ),
                            )
                            .child(list_body),
                    ),
            )
    }

    fn render_capcut_overlay(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let mono = cx.theme().mono_font_family.clone();
        let query = self
            .capcut_search_input
            .read(cx)
            .value()
            .trim()
            .to_ascii_lowercase();
        let total_count = self.capcut_projects.len();
        let filtered: Vec<backend::CapCutProjectEntry> = self
            .capcut_projects
            .iter()
            .filter(|entry| {
                if query.is_empty() {
                    return true;
                }
                entry.name.to_ascii_lowercase().contains(&query)
                    || entry
                        .draft_dir
                        .to_string_lossy()
                        .to_ascii_lowercase()
                        .contains(&query)
            })
            .cloned()
            .collect();
        let has_custom_root = self.capcut_custom_root.is_some();

        let status_pill: AnyElement = if self.capcut_scanning {
            theme::pill("Scanning...", PillTone::Cyan).into_any_element()
        } else if total_count == 0 {
            theme::pill("None Found", PillTone::Amber).into_any_element()
        } else {
            theme::pill(
                format!(
                    "{total_count} Local Project{}",
                    if total_count == 1 { "" } else { "s" }
                ),
                PillTone::Green,
            )
            .into_any_element()
        };

        let root_summary: String = if let Some(custom) = &self.capcut_custom_root {
            format!("Custom folder: {}", custom.display())
        } else if let Some(first_existing) = &self.capcut_first_existing_root {
            format!("Detected in: {}", first_existing.display())
        } else if let Some(first) = self.capcut_searched_roots.first() {
            format!("Default location: {}", first.display())
        } else {
            "Scanning local CapCut draft locations".to_string()
        };

        let body: AnyElement = if self.capcut_scanning {
            v_flex()
                .flex_1()
                .w_full()
                .items_center()
                .justify_center()
                .gap(px(10.))
                .py(px(48.))
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(theme::TEXT))
                        .child("Scanning local CapCut projects..."),
                )
                .child(
                    div()
                        .font_family(mono.clone())
                        .text_xs()
                        .text_color(rgb(theme::MUTED))
                        .child(root_summary.clone()),
                )
                .into_any_element()
        } else if total_count == 0 {
            let searched_list = self.capcut_searched_roots.iter().map(|p| {
                div()
                    .font_family(mono.clone())
                    .text_xs()
                    .text_color(rgb(theme::MUTED))
                    .child(p.to_string_lossy().into_owned())
            });
            v_flex()
                .flex_1()
                .w_full()
                .items_center()
                .justify_center()
                .gap(px(12.))
                .px(px(28.))
                .py(px(40.))
                .child(
                    div()
                        .w(px(44.))
                        .h(px(44.))
                        .rounded(px(12.))
                        .bg(rgb(theme::SURFACE_2))
                        .border_1()
                        .border_color(rgb(theme::BORDER))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(rgb(theme::MUTED))
                        .child(Icon::new(IconName::FolderOpen)),
                )
                .child(
                    div()
                        .text_size(px(15.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::TEXT))
                        .child("No local CapCut projects found"),
                )
                .child(
                    div()
                        .max_w(px(520.))
                        .text_xs()
                        .text_color(rgb(theme::MUTED))
                        .text_center()
                        .child(
                            "CapCut desktop automatically saves local drafts even on the Free plan. \
                             Browse to your CapCut drafts directory (com.lveditor.draft) or pick an individual project folder directly.",
                        ),
                )
                .when(!self.capcut_searched_roots.is_empty(), |col| {
                    col.child(
                        v_flex()
                            .w_full()
                            .max_w(px(580.))
                            .bg(rgb(theme::BG))
                            .border_1()
                            .border_color(rgb(theme::BORDER))
                            .rounded(px(8.))
                            .px(px(12.))
                            .py(px(10.))
                            .gap(px(4.))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme::MUTED))
                                    .child("CHECKED LOCATIONS"),
                            )
                            .children(searched_list),
                    )
                })
                .child(
                    h_flex()
                        .gap(px(8.))
                        .pt(px(6.))
                        .child(
                            Button::new("capcut-empty-browse")
                                .primary()
                                .icon(IconName::FolderOpen)
                                .label("Browse CapCut Folder...")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.on_browse_capcut_folder(window, cx);
                                })),
                        )
                        .when(has_custom_root, |row| {
                            row.child(
                                Button::new("capcut-empty-reset")
                                    .label("Reset to Default")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.capcut_custom_root = None;
                                        this.scan_capcut_projects(window, cx);
                                    })),
                            )
                        }),
                )
                .into_any_element()
        } else if filtered.is_empty() {
            v_flex()
                .flex_1()
                .w_full()
                .items_center()
                .justify_center()
                .py(px(40.))
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(theme::MUTED))
                        .child("No CapCut projects match your filter."),
                )
                .into_any_element()
        } else {
            let rows = filtered.into_iter().enumerate().map(|(idx, entry)| {
                let is_encrypted = entry.is_encrypted;
                let duration_str = format_capcut_duration_us(entry.duration_us);
                let modified_str = format_capcut_modified_us(entry.modified_us);
                let res_str = match (entry.width, entry.height) {
                    (Some(w), Some(h)) if w > 0 && h > 0 => Some(format!("{w}×{h}")),
                    _ => None,
                };
                let path_display = entry.draft_dir.to_string_lossy().into_owned();
                let cover_el: AnyElement = if let Some(cover) = &entry.cover_path {
                    div()
                        .w(px(88.))
                        .h(px(50.))
                        .flex_shrink_0()
                        .rounded(px(6.))
                        .overflow_hidden()
                        .bg(rgb(theme::BG))
                        .border_1()
                        .border_color(rgb(theme::BORDER))
                        .child(img(cover.clone()).w_full().h_full().object_fit(ObjectFit::Cover))
                        .into_any_element()
                } else {
                    div()
                        .w(px(88.))
                        .h(px(50.))
                        .flex_shrink_0()
                        .rounded(px(6.))
                        .bg(rgb(theme::BG))
                        .border_1()
                        .border_color(rgb(theme::BORDER))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(rgb(theme::MUTED))
                        .child(Icon::new(IconName::LayoutDashboard))
                        .into_any_element()
                };

                let entry_for_row = entry.clone();
                let entry_for_btn = entry.clone();

                h_flex()
                    .id(("capcut-proj-row", idx))
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap(px(14.))
                    .px(px(14.))
                    .py(px(11.))
                    .rounded(px(10.))
                    .bg(rgb(theme::SURFACE_2))
                    .border_1()
                    .border_color(rgb(theme::BORDER))
                    .when(!is_encrypted, |row| {
                        row.cursor_pointer()
                            .hover(|s| {
                                s.bg(rgb(theme::SURFACE_HOVER))
                                    .border_color(rgb(theme::BORDER_STRONG))
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.on_select_capcut_project(entry_for_row.clone(), window, cx);
                            }))
                    })
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap(px(12.))
                            .child(cover_el)
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(4.))
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .flex_wrap()
                                            .gap(px(6.))
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(rgb(theme::TEXT))
                                                    .child(entry.name.clone()),
                                            )
                                            .when_some(res_str, |r, res| {
                                                r.child(theme::pill(res, PillTone::Neutral))
                                            })
                                            .when(!duration_str.is_empty(), |r| {
                                                r.child(theme::pill(duration_str, PillTone::Cyan))
                                            })
                                            .child(if is_encrypted {
                                                theme::pill("Encrypted", PillTone::Amber)
                                            } else {
                                                theme::pill("Ready", PillTone::Green)
                                            }),
                                    )
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .gap(px(10.))
                                            .when(!modified_str.is_empty(), |r| {
                                                r.child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(rgb(theme::MUTED))
                                                        .child(format!("Modified {modified_str}")),
                                                )
                                            })
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .font_family(mono.clone())
                                                    .text_xs()
                                                    .text_color(rgb(theme::MUTED))
                                                    .child(path_display),
                                            ),
                                    ),
                            ),
                    )
                    .child(
                        Button::new(("capcut-import-btn", idx))
                            .small()
                            .when(!is_encrypted, |btn| btn.primary())
                            .disabled(is_encrypted || self.busy)
                            .label(if is_encrypted { "Encrypted" } else { "Import" })
                            .when(is_encrypted, |btn| {
                                btn.tooltip(
                                    "This CapCut draft is encrypted and cannot be imported directly.",
                                )
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.on_select_capcut_project(entry_for_btn.clone(), window, cx);
                            })),
                    )
            });

            div()
                .id("capcut-project-list")
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_y_scrollbar()
                .child(
                    v_flex()
                        .w_full()
                        .p(px(14.))
                        .gap(px(8.))
                        .children(rows),
                )
                .into_any_element()
        };

        div()
            .id("capcut-overlay-view")
            .flex_1()
            .min_h_0()
            .w_full()
            .bg(rgb(theme::BG))
            .flex()
            .justify_center()
            .p(px(18.))
            .child(
                v_flex()
                    .id("capcut-overlay-modal")
                    .w_full()
                    .max_w(px(920.))
                    .h_full()
                    .bg(rgb(theme::SURFACE))
                    .border_1()
                    .border_color(rgb(theme::BORDER_STRONG))
                    .rounded(px(14.))
                    .overflow_hidden()
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .gap(px(12.))
                            .px(px(20.))
                            .py(px(14.))
                            .bg(rgb(theme::SURFACE_2))
                            .border_b_1()
                            .border_color(rgb(theme::BORDER))
                            .child(
                                h_flex()
                                    .items_center()
                                    .flex_wrap()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .text_size(px(16.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(theme::TEXT))
                                            .child("Open CapCut Project"),
                                    )
                                    .child(status_pill),
                            )
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        Button::new("capcut-refresh")
                                            .small()
                                            .icon(IconName::RotateCw)
                                            .label("Refresh")
                                            .disabled(self.capcut_scanning)
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.scan_capcut_projects(window, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("capcut-browse")
                                            .small()
                                            .icon(IconName::FolderOpen)
                                            .label("Browse Folder...")
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.on_browse_capcut_folder(window, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("capcut-close")
                                            .small()
                                            .label("Close")
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.show_capcut_overlay = false;
                                                window.focus(&this.focus_handle, cx);
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(10.))
                            .px(px(20.))
                            .py(px(10.))
                            .border_b_1()
                            .border_color(rgb(theme::BORDER))
                            .bg(rgb(theme::BG))
                            .child(
                                h_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .font_family(mono)
                                            .text_xs()
                                            .text_color(rgb(theme::MUTED))
                                            .child(root_summary),
                                    )
                                    .when(has_custom_root, |row| {
                                        row.child(
                                            Button::new("capcut-reset-root")
                                                .small()
                                                .label("Default Folder")
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.capcut_custom_root = None;
                                                    this.scan_capcut_projects(window, cx);
                                                })),
                                        )
                                    }),
                            )
                            .when(total_count > 0, |row| {
                                row.child(
                                    div()
                                        .w(px(220.))
                                        .child(Input::new(&self.capcut_search_input).small()),
                                )
                            }),
                    )
                    .child(body),
            )
    }
}

impl Render for ConverterApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.needs_reanalyze_on_render {
            self.needs_reanalyze_on_render = false;
            if self.loaded.is_some() {
                cx.spawn_in(window, async move |this, cx| {
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.reanalyze_effects(window, cx);
                    });
                })
                .detach();
            }
        }
        let media_link_active = self.show_media_link_overlay
            && self.active_page == ActivePage::Converter
            && self.loaded.is_some();
        let capcut_overlay_active =
            self.show_capcut_overlay && self.active_page == ActivePage::Converter;

        let body_content: AnyElement = if capcut_overlay_active {
            self.render_capcut_overlay(cx).into_any_element()
        } else if media_link_active {
            self.render_media_link_overlay(cx).into_any_element()
        } else {
            let banners = self.render_banners(cx);
            let sticky_bar: Option<AnyElement> =
                if self.active_page == ActivePage::Converter {
                    self.loaded
                        .as_ref()
                        .map(|loaded| self.render_sticky_convert_bar(loaded, cx).into_any_element())
                } else {
                    None
                };

            let main_body: AnyElement = match self.active_page {
                ActivePage::Settings => self.settings_view.clone().into_any_element(),
                ActivePage::Converter => match (&self.loaded, &self.loaded_production) {
                    (Some(loaded), _) => self.render_workspace(loaded, cx).into_any_element(),
                    (None, Some(prod)) => {
                        self.render_production_workspace(prod, cx).into_any_element()
                    }
                    (None, None) => self.render_hero(cx).into_any_element(),
                },
            };

            v_flex()
                .flex_1()
                .min_h_0()
                .w_full()
                .border_2()
                .border_color(theme::color_alpha(0xffffff, 0.0))
                .drag_over::<ExternalPaths>(|style, _, _, _| {
                    style
                        .border_color(rgb(theme::ACCENT_HOVER))
                        .bg(theme::color_alpha(theme::ACCENT, 0.06))
                })
                .when_some(sticky_bar, |shell, bar| shell.child(bar))
                .child(
                    div()
                        .id("main-scroll")
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .overflow_y_scrollbar()
                        .child(
                            v_flex()
                                .w_full()
                                .max_w(px(1320.))
                                .mx_auto()
                                .px(px(22.))
                                .pt(px(20.))
                                .pb(px(32.))
                                .gap(px(16.))
                                .children(banners)
                                .child(main_body),
                        ),
                )
                .into_any_element()
        };

        v_flex()
            .id("app-shell")
            .relative()
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(rgb(theme::BG))
            .text_color(rgb(theme::TEXT))
            .on_action(cx.listener(|this, _: &OpenSettings, window, cx| {
                this.toggle_settings_in_window(window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenShortcuts, window, cx| {
                this.open_settings_section(SettingsSection::Shortcuts, window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenProject, window, cx| {
                this.on_open_file(window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenProjectFolder, window, cx| {
                this.on_open_folder(window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenCapCutProjects, window, cx| {
                this.trigger_open_capcut_overlay(window, cx);
            }))
            .on_action(cx.listener(|this, _: &LoadDemoProject, window, cx| {
                this.on_load_demo(window, cx);
            }))
            .on_action(cx.listener(|this, _: &ConvertProject, window, cx| {
                if this.active_page == ActivePage::Converter
                    && !this.show_media_link_overlay
                    && !this.show_capcut_overlay
                {
                    this.on_convert(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &CloseProject, window, cx| {
                if this.active_page == ActivePage::Converter
                    && !this.show_media_link_overlay
                    && !this.show_capcut_overlay
                {
                    this.trigger_close_project(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &LoadEffectPreset, window, cx| {
                if this.active_page == ActivePage::Converter
                    && !this.show_media_link_overlay
                    && !this.show_capcut_overlay
                {
                    this.trigger_load_preset(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &SaveEffectPreset, window, cx| {
                if this.active_page == ActivePage::Converter
                    && !this.show_media_link_overlay
                    && !this.show_capcut_overlay
                {
                    this.trigger_save_preset(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &SelectAllSequences, window, cx| {
                if this.active_page == ActivePage::Converter
                    && !this.show_media_link_overlay
                    && !this.show_capcut_overlay
                {
                    this.trigger_select_all_sequences(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &SelectNonEmptySequences, window, cx| {
                if this.active_page == ActivePage::Converter
                    && !this.show_media_link_overlay
                    && !this.show_capcut_overlay
                {
                    this.trigger_select_non_empty_sequences(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &DeselectAllSequences, window, cx| {
                if this.active_page == ActivePage::Converter
                    && !this.show_media_link_overlay
                    && !this.show_capcut_overlay
                {
                    this.trigger_deselect_all_sequences(window, cx);
                }
            }))
            .on_action(
                cx.listener(|this, _: &ApplyRecommendedEffects, window, cx| {
                    if this.active_page == ActivePage::Converter
                        && !this.show_media_link_overlay
                        && !this.show_capcut_overlay
                    {
                        this.trigger_apply_recommended_effects(window, cx);
                    }
                }),
            )
            .on_action(cx.listener(|this, _: &RevealOutput, _, cx| {
                if this.active_page == ActivePage::Converter
                    && !this.show_media_link_overlay
                    && !this.show_capcut_overlay
                {
                    this.trigger_reveal_output(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &CopyConversionLog, _, cx| {
                if this.active_page == ActivePage::Converter
                    && !this.show_media_link_overlay
                    && !this.show_capcut_overlay
                {
                    this.trigger_copy_conversion_log(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &DismissOverlay, window, cx| {
                if this.show_capcut_overlay {
                    this.show_capcut_overlay = false;
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                } else if this.show_media_link_overlay {
                    this.show_media_link_overlay = false;
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                } else if this.active_page == ActivePage::Settings {
                    this.close_settings(window, cx);
                } else if this.error_msg.is_some() || this.status_toast.is_some() {
                    this.error_msg = None;
                    this.status_toast = None;
                    cx.notify();
                }
            }))
            .on_action(|_: &CloseWindow, window, _| window.remove_window())
            .on_action(|_: &MinimizeWindow, window, _| window.minimize_window())
            .on_action(|_: &ZoomWindow, window, _| window.zoom_window())
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                if this.busy {
                    return;
                }
                let list = paths.paths();
                if let Some(first) = list.first() {
                    let post_toast = if list.len() > 1 {
                        Some(format!(
                            "Dropped {} items — opening first project (one project at a time).",
                            list.len()
                        ))
                    } else {
                        None
                    };
                    this.open_project_path_with_toast(first.clone(), post_toast, window, cx);
                }
            }))
            .child(self.render_topbar(window, cx))
            .child(body_content)
    }
}

fn format_capcut_duration_us(duration_us: u64) -> String {
    if duration_us == 0 {
        return String::new();
    }
    let total_secs = duration_us.saturating_add(500_000) / 1_000_000;
    let hours = total_secs / 3600;
    let mins = (total_secs % 3600) / 60;
    let secs = total_secs % 60;
    if hours > 0 {
        format!("{hours:02}:{mins:02}:{secs:02}")
    } else {
        format!("{mins:02}:{secs:02}")
    }
}

fn format_capcut_modified_us(modified_us: u64) -> String {
    if modified_us == 0 {
        return String::new();
    }
    let modified_secs = modified_us / 1_000_000;
    let now_secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if now_secs >= modified_secs {
        let diff = now_secs - modified_secs;
        if diff < 60 {
            return "just now".to_string();
        }
        if diff < 3600 {
            return format!("{}m ago", diff / 60);
        }
        if diff < 86_400 {
            return format!("{}h ago", diff / 3600);
        }
        if diff < 7 * 86_400 {
            return format!("{}d ago", diff / 86_400);
        }
    }
    // Fallback to UTC YYYY-MM-DD (Howard Hinnant civil-from-days algorithm).
    let days = (modified_secs / 86_400) as i64;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    format!("{year:04}-{m:02}-{d:02}")
}

fn ensure_file_extension(path: PathBuf, expected_exts: &[&str], default_ext: &str) -> PathBuf {
    let matches_expected = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|cur| expected_exts.iter().any(|exp| cur.eq_ignore_ascii_case(exp)));
    if matches_expected {
        return path;
    }
    let mut os = path.into_os_string();
    os.push(".");
    os.push(default_ext);
    PathBuf::from(os)
}

#[cfg(test)]
mod tests {
    use super::{
        DefaultEffectPolicy, SequenceSortOrder, compact_color_space_label, effect_action_items,
        ensure_file_extension, find_matching_effect_action_index, format_capcut_duration_us,
        format_capcut_modified_us, format_timeline_spec, non_empty_sequence_ids,
        resolve_reanalyzed_effect_decisions, visible_sequence_indices,
    };
    use nle_core::{EffectCategory, NleFormat, Rational, Sequence, SequenceKind, SequenceSummary, TrackKind};
    use nle_effects::{
        DetectedEffectGroup, EffectMappingPlan, MappingAction, MappingFidelity, TargetEffectOption,
    };
    use std::collections::{BTreeMap, HashSet};
    use std::path::PathBuf;

    #[test]
    fn capcut_duration_and_date_formatters() {
        assert_eq!(format_capcut_duration_us(0), "");
        assert_eq!(format_capcut_duration_us(423_433_333), "07:03");
        assert_eq!(format_capcut_duration_us(3_661_000_000), "01:01:01");
        assert_eq!(format_capcut_modified_us(0), "");
        assert_eq!(format_capcut_modified_us(1_700_000_000_000_000), "2023-11-14");
    }

    #[test]
    fn ensure_file_extension_appends_to_dotted_filenames() {
        assert_eq!(
            ensure_file_extension(PathBuf::from("/tmp/Episode_v1.2"), &["drp", "drt"], "drp"),
            PathBuf::from("/tmp/Episode_v1.2.drp")
        );
        assert_eq!(
            ensure_file_extension(PathBuf::from("/tmp/Episode_v1.2.DRP"), &["drp", "drt"], "drp"),
            PathBuf::from("/tmp/Episode_v1.2.DRP")
        );
        assert_eq!(
            ensure_file_extension(PathBuf::from("/tmp/Preset_v2.1"), &["json"], "json"),
            PathBuf::from("/tmp/Preset_v2.1.json")
        );
    }

    #[test]
    fn timeline_spec_formats_resolution_fps_scan_and_color_space() {
        let base_seq = SequenceSummary {
            id: "s1".into(),
            name: "Main Cut".into(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            fps_label: "50".into(),
            interlaced: false,
            duration_tc: "00:01:00:00".into(),
            duration_frames: 3000,
            video_track_count: 2,
            audio_track_count: 2,
            video_clip_count: 10,
            audio_clip_count: 10,
            marker_count: 0,
            effect_count: 0,
            transition_count: 0,
            retimed_clip_count: 0,
            speed_ramp_clip_count: 0,
            nested_clip_count: 0,
            audio_bus_count: 0,
            subtitle_track_count: 0,
            subtitle_cue_count: 0,
            title_clip_count: 0,
            adjustment_layer_count: 0,
            color_space: Some("BT.709,8-bit,Display-Referred".into()),
        };
        assert_eq!(format_timeline_spec(&base_seq), "1920x1080@50p – Rec.709");

        let interlaced_seq = SequenceSummary {
            fps_label: "25".into(),
            interlaced: true,
            color_space: Some("1-1-1 (Rec. 709)".into()),
            ..base_seq.clone()
        };
        assert_eq!(
            format_timeline_spec(&interlaced_seq),
            "1920x1080@25i – Rec.709"
        );

        let hdr_seq = SequenceSummary {
            width: 3840,
            height: 2160,
            fps_label: "23.976".into(),
            interlaced: false,
            color_space: Some("BT.2100 HLG,10-bit,Display-Referred".into()),
            ..base_seq.clone()
        };
        assert_eq!(
            format_timeline_spec(&hdr_seq),
            "3840x2160@23.976p – Rec.2100 HLG"
        );

        let no_cs_seq = SequenceSummary {
            color_space: None,
            ..base_seq
        };
        assert_eq!(format_timeline_spec(&no_cs_seq), "1920x1080@50p");

        assert_eq!(compact_color_space_label("9-16-9 (Rec. 2020 PQ)"), "Rec.2020 PQ");
        assert_eq!(compact_color_space_label("ACEScct"), "ACEScct");
    }

    fn sample_effect_group(
        key: &str,
        default_action: MappingAction,
        targets: Vec<TargetEffectOption>,
    ) -> DetectedEffectGroup {
        DetectedEffectGroup {
            key: key.to_string(),
            match_name: key.to_string(),
            display_name: key.to_string(),
            category: EffectCategory::Transition,
            media_kind: TrackKind::Video,
            clip_count: 1,
            sample_clips: Vec::new(),
            has_keyframes: false,
            fidelity: MappingFidelity::AskUserSuggested,
            notes: String::new(),
            available_targets: targets,
            default_action,
        }
    }

    #[test]
    fn effect_action_items_inherits_add_review_marker_false_from_default_action() {
        let custom_action = MappingAction::MapToEquivalent {
            target_effect_id: "Push Right (Motion Blur)".into(),
            target_display_name: "Push Right (Motion Blur)".into(),
            add_review_marker: false,
        };
        let fx = sample_effect_group(
            "AE.Impact_Whip",
            custom_action.clone(),
            vec![TargetEffectOption {
                id: "Push Right (Motion Blur)".into(),
                display_name: "Push Right (Motion Blur)".into(),
                target_nle: NleFormat::DaVinciResolve,
                category: EffectCategory::Transition,
                studio_only: false,
                notes: String::new(),
            }],
        );
        let items = effect_action_items(&fx);
        assert_eq!(items[0].action, custom_action);
        assert_eq!(find_matching_effect_action_index(&items, &custom_action), Some(0));

        // Even if queried with add_review_marker: true, matching by (id, display_name) finds index 0.
        let marker_true = MappingAction::MapToEquivalent {
            target_effect_id: "Push Right (Motion Blur)".into(),
            target_display_name: "Push Right (Motion Blur)".into(),
            add_review_marker: true,
        };
        assert_eq!(find_matching_effect_action_index(&items, &marker_true), Some(0));
    }

    #[test]
    fn reanalyzed_decisions_adopt_added_and_removed_custom_rules_but_keep_manual_overrides() {
        let builtin_action = MappingAction::MapToEquivalent {
            target_effect_id: "resolve.ofx.gaussian_blur".into(),
            target_display_name: "Resolve FX Blur → Gaussian Blur".into(),
            add_review_marker: true,
        };
        let custom_action = MappingAction::MapToEquivalent {
            target_effect_id: "resolve.ofx.lens_blur".into(),
            target_display_name: "Resolve FX Blur → Lens Blur".into(),
            add_review_marker: false,
        };
        let targets = vec![
            TargetEffectOption {
                id: "resolve.ofx.lens_blur".into(),
                display_name: "Resolve FX Blur → Lens Blur".into(),
                target_nle: NleFormat::DaVinciResolve,
                category: EffectCategory::Blur,
                studio_only: false,
                notes: String::new(),
            },
            TargetEffectOption {
                id: "resolve.ofx.gaussian_blur".into(),
                display_name: "Resolve FX Blur → Gaussian Blur".into(),
                target_nle: NleFormat::DaVinciResolve,
                category: EffectCategory::Blur,
                studio_only: false,
                notes: String::new(),
            },
        ];

        // 1. Custom rule overrides an untouched built-in equivalent default
        let plan_with_custom = EffectMappingPlan {
            source_format: NleFormat::PremierePro,
            target_format: NleFormat::DaVinciResolve,
            selected_sequence_ids: vec!["s1".into()],
            effects: vec![sample_effect_group("blur", custom_action.clone(), targets.clone())],
            native_auto_count: 0,
            needs_user_review_count: 1,
            unmapped_count: 0,
        };
        let mut prev_decisions = BTreeMap::from([("blur".to_string(), builtin_action.clone())]);
        let mut prev_defaults = BTreeMap::from([("blur".to_string(), builtin_action.clone())]);
        let mut custom_matched = HashSet::from(["blur".to_string()]);
        let (next_actions, next_defaults) = resolve_reanalyzed_effect_decisions(
            &plan_with_custom,
            &custom_matched,
            DefaultEffectPolicy::Recommended,
            &prev_decisions,
            &prev_defaults,
            &HashSet::new(),
        );
        assert_eq!(next_actions.get("blur"), Some(&custom_action));
        assert_eq!(next_defaults.get("blur"), Some(&custom_action));

        // 2. Custom rule overrides an untouched SkipAll policy default
        let skip_prev = BTreeMap::from([("blur".to_string(), MappingAction::Skip)]);
        let (next_skip_actions, _) = resolve_reanalyzed_effect_decisions(
            &plan_with_custom,
            &custom_matched,
            DefaultEffectPolicy::SkipAll,
            &skip_prev,
            &skip_prev,
            &HashSet::new(),
        );
        assert_eq!(next_skip_actions.get("blur"), Some(&custom_action));

        // 3. Deleting the custom rule resets an untouched custom decision back to built-in default
        let plan_without_custom = EffectMappingPlan {
            source_format: NleFormat::PremierePro,
            target_format: NleFormat::DaVinciResolve,
            selected_sequence_ids: vec!["s1".into()],
            effects: vec![sample_effect_group("blur", builtin_action.clone(), targets)],
            native_auto_count: 0,
            needs_user_review_count: 1,
            unmapped_count: 0,
        };
        prev_decisions = next_actions;
        prev_defaults = next_defaults;
        let (after_delete, _) = resolve_reanalyzed_effect_decisions(
            &plan_without_custom,
            &HashSet::new(),
            DefaultEffectPolicy::Recommended,
            &prev_decisions,
            &prev_defaults,
            &custom_matched,
        );
        assert_eq!(after_delete.get("blur"), Some(&builtin_action));

        // 4. Manual user override (Skip while default was custom_action) is preserved
        let manual_decisions = BTreeMap::from([("blur".to_string(), MappingAction::Skip)]);
        let (after_manual, _) = resolve_reanalyzed_effect_decisions(
            &plan_with_custom,
            &custom_matched,
            DefaultEffectPolicy::Recommended,
            &manual_decisions,
            &prev_defaults,
            &custom_matched,
        );
        assert_eq!(after_manual.get("blur"), Some(&MappingAction::Skip));
        custom_matched.clear();
        let (after_manual_delete, _) = resolve_reanalyzed_effect_decisions(
            &plan_without_custom,
            &custom_matched,
            DefaultEffectPolicy::Recommended,
            &manual_decisions,
            &prev_defaults,
            &HashSet::from(["blur".to_string()]),
        );
        assert_eq!(after_manual_delete.get("blur"), Some(&MappingAction::Skip));

        // 5. Switching target format from EDL (PlaceMarkerOnly default) back to Resolve
        //    must adopt NativeConvert for untouched Motion/Lumetri effects instead of sticking on PlaceMarkerOnly.
        let mut motion_native = sample_effect_group(
            "ae.adbe motion",
            MappingAction::NativeConvert,
            Vec::new(),
        );
        motion_native.fidelity = MappingFidelity::NativeAutomatic;
        let resolve_plan = EffectMappingPlan {
            source_format: NleFormat::PremierePro,
            target_format: NleFormat::DaVinciResolve,
            selected_sequence_ids: vec!["s1".into()],
            effects: vec![motion_native],
            native_auto_count: 1,
            needs_user_review_count: 0,
            unmapped_count: 0,
        };
        let edl_defaults = BTreeMap::from([(
            "ae.adbe motion".to_string(),
            MappingAction::PlaceMarkerOnly,
        )]);
        let (back_to_resolve, _) = resolve_reanalyzed_effect_decisions(
            &resolve_plan,
            &HashSet::new(),
            DefaultEffectPolicy::Recommended,
            &edl_defaults,
            &edl_defaults,
            &HashSet::new(),
        );
        assert_eq!(
            back_to_resolve.get("ae.adbe motion"),
            Some(&MappingAction::NativeConvert)
        );
    }

    fn sample_sequence_summary(
        id: &str,
        name: &str,
        fps_label: &str,
        duration_frames: i64,
    ) -> SequenceSummary {
        SequenceSummary {
            id: id.into(),
            name: name.into(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            fps_label: fps_label.into(),
            interlaced: false,
            duration_tc: "00:00:00:00".into(),
            duration_frames,
            video_track_count: 1,
            audio_track_count: 1,
            video_clip_count: if duration_frames > 0 { 1 } else { 0 },
            audio_clip_count: 0,
            marker_count: 0,
            effect_count: 0,
            transition_count: 0,
            retimed_clip_count: 0,
            speed_ramp_clip_count: 0,
            nested_clip_count: 0,
            audio_bus_count: 0,
            subtitle_track_count: 0,
            subtitle_cue_count: 0,
            title_clip_count: 0,
            adjustment_layer_count: 0,
            color_space: None,
        }
    }

    #[test]
    fn non_empty_sequence_ids_selects_only_positive_duration_sequences() {
        let seqs = vec![
            sample_sequence_summary("empty-a", "Empty Scratch", "25", 0),
            sample_sequence_summary("short", "Sting", "25", 12),
            sample_sequence_summary("empty-b", "Unused Template", "24", 0),
            sample_sequence_summary("main", "Main Edit", "24", 2400),
        ];
        assert_eq!(
            non_empty_sequence_ids(&seqs),
            HashSet::from(["short".to_string(), "main".to_string()])
        );

        let all_empty = vec![
            sample_sequence_summary("e1", "Empty 1", "25", 0),
            sample_sequence_summary("e2", "Empty 2", "25", 0),
        ];
        assert!(non_empty_sequence_ids(&all_empty).is_empty());
    }

    #[test]
    fn sequence_sort_order_cycles_and_sorts_by_true_duration_across_frame_rates() {
        assert_eq!(
            SequenceSortOrder::ProjectOrder.next(),
            SequenceSortOrder::DurationDesc
        );
        assert_eq!(
            SequenceSortOrder::DurationDesc.next(),
            SequenceSortOrder::DurationAsc
        );
        assert_eq!(
            SequenceSortOrder::DurationAsc.next(),
            SequenceSortOrder::ProjectOrder
        );

        // 0: 0s @ 25fps
        // 1: 100s @ 24fps (2400 frames — fewer frames than #2, but LONGER in seconds!)
        // 2: 60s @ 50fps (3000 frames)
        // 3: 0s @ 25fps (ties with #0, must keep project order 0 before 3)
        // 4: 60s @ 25fps (1500 frames — ties with #2 at 60s, must keep project order 2 before 4)
        let summaries = vec![
            sample_sequence_summary("s0", "Empty First", "25", 0),
            sample_sequence_summary("s1", "Master Cut", "24", 2400),
            sample_sequence_summary("s2", "Reel 50p", "50", 3000),
            sample_sequence_summary("s3", "Empty Second", "25", 0),
            sample_sequence_summary("s4", "Reel 25p", "25", 1500),
        ];
        let sample_seq = |id: &str, name: &str, frame_rate: Rational| Sequence {
            id: id.into(),
            name: name.into(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            frame_rate,
            duration_frames: 0,
            start_tc_frame: 0,
            mark_in: None,
            mark_out: None,
            video_tracks: Vec::new(),
            audio_tracks: Vec::new(),
            subtitle_tracks: Vec::new(),
            audio_buses: Vec::new(),
            markers: Vec::new(),
            metadata: BTreeMap::new(),
        };
        let project_seqs = vec![
            sample_seq("s0", "Empty First", Rational::FPS_25),
            sample_seq("s1", "Master Cut", Rational::FPS_24),
            sample_seq("s2", "Reel 50p", Rational::FPS_50),
            sample_seq("s3", "Empty Second", Rational::FPS_25),
            sample_seq("s4", "Reel 25p", Rational::FPS_25),
        ];

        assert_eq!(
            visible_sequence_indices(&summaries, &project_seqs, "", SequenceSortOrder::ProjectOrder),
            vec![0, 1, 2, 3, 4]
        );
        assert_eq!(
            visible_sequence_indices(&summaries, &project_seqs, "", SequenceSortOrder::DurationDesc),
            vec![1, 2, 4, 0, 3]
        );
        assert_eq!(
            visible_sequence_indices(&summaries, &project_seqs, "", SequenceSortOrder::DurationAsc),
            vec![0, 3, 2, 4, 1]
        );

        // Search filter combines cleanly with duration sorting and fps_label fallback
        assert_eq!(
            visible_sequence_indices(&summaries, &[], "reel", SequenceSortOrder::DurationDesc),
            vec![2, 4]
        );
        assert_eq!(
            visible_sequence_indices(&summaries, &[], "empty", SequenceSortOrder::DurationAsc),
            vec![0, 3]
        );
    }
}

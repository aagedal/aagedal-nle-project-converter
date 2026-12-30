mod capcut;
mod conversion;
mod guard;
mod header;
mod helpers;
mod media_link_overlay;
mod media_links;
mod project;
mod relink;
mod report;
mod sidebar;
mod sidebar_project;
mod state;
#[cfg(test)]
mod tests;
mod widgets;
mod workspace;

use crate::actions::{
    ApplyRecommendedEffects, CloseProject, CloseWindow, ConvertProject, CopyConversionLog,
    DeselectAllSequences, DismissOverlay, LoadDemoProject, LoadEffectPreset, MinimizeWindow,
    OpenCapCutProjects, OpenProject, OpenProjectFolder, OpenSettings, OpenShortcuts, RevealOutput,
    SaveEffectPreset, SelectAllSequences, SelectNonEmptySequences, ZoomWindow,
};
use crate::backend::{self, LoadedPremiereProduction, LoadedProject};
use crate::settings::{AppAppearance, AppSettings, AppSettingsGlobal};
use crate::settings_view::{SettingsSection, SettingsView, SettingsViewEvent};
use crate::theme::{self, PillTone};
use gpui_kit::{
    component::{
        IndexPath, h_flex,
        input::InputState,
        scroll::ScrollableElement as _,
        select::{SelectEvent, SelectState},
        v_flex,
    },
    prelude::FluentBuilder as _,
    *,
};
use media_links::MediaLinkListView;
use nle_core::{ConversionReport, NleFormat, RelinkTarget, Severity};
use nle_effects::{CrossNlePluginSummary, InstalledPluginRegistry, MappingAction};
use state::{
    ActivePage, EffectFilter, MediaCountsCacheEntry, MediaLinkCache, MediaLinkTab,
    MediaStatusFilter, MediaTimelineFilter, RelinkRow, SequenceSortOrder,
};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use widgets::{
    EffectActionItem, MainHeaderPane, MediaTimelineItem, PremiereVersionItem, SidebarPane,
    TargetFormatItem, premiere_production_version_items, premiere_version_items, target_items,
};

pub struct ConverterApp {
    focus_handle: FocusHandle,
    active_page: ActivePage,
    sidebar_open: bool,
    options_expanded: bool,
    window_drag_pending: bool,
    app_notify_epoch: u64,
    sidebar_view: Entity<SidebarPane>,
    header_view: Entity<MainHeaderPane>,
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
    media_list_view: Entity<MediaLinkListView>,
    media_link_cache: Option<MediaLinkCache>,
    media_counts_cache: std::cell::Cell<Option<MediaCountsCacheEntry>>,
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
    _appearance_subscription: Subscription,
    _premiere_ver_subscription: Subscription,
    _production_ver_subscription: Subscription,
    _media_timeline_subscription: Subscription,
    effect_subscriptions: Vec<Subscription>,

    // Status & Report
    busy: bool,
    analyzing_effects: bool,
    /// Convert was requested while effect analysis was running; start it when analysis ends.
    convert_after_analysis: bool,
    busy_label: Option<SharedString>,
    /// The current busy operation can be abandoned safely (project loading/inspection).
    busy_cancellable: bool,
    /// Bumped to invalidate the result of an in-flight cancellable operation.
    busy_op_epoch: u64,
    /// A "Discard unsaved changes?" prompt is showing.
    discard_prompt_open: bool,
    /// Set while running an action the user already confirmed discarding work for.
    skip_discard_check: bool,
    /// The user confirmed closing the window; let the next close request through.
    close_confirmed: bool,
    error_msg: Option<String>,
    status_toast: Option<String>,
    toast_seq: u64,
    project_epoch: u64,
    analysis_epoch: u64,
    plugins_epoch: u64,
    downgrade_preview_epoch: u64,
    downgrade_preview_loading: bool,
    downgrade_preview: Option<nle_pipeline::PremiereDowngradePreview>,
    /// Why the compatibility scan failed, shown instead of silently hiding the card.
    downgrade_preview_error: Option<String>,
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

        // Sync appearance with actual window appearance on open, and track live OS changes.
        theme::apply_appearance(initial_settings.appearance, None, cx);
        let appearance_sub = cx.observe_window_appearance(window, |this, window, cx| {
            let pref = this.current_settings(cx).appearance;
            if pref == AppAppearance::System {
                theme::apply_appearance(pref, Some(window.appearance()), cx);
            }
        });
        // Keep sunken sidebar material synced with fullscreen state (opaque in fullscreen, glass when windowed).
        theme::set_fullscreen(window.is_fullscreen());
        let bounds_sub = cx.observe_window_bounds(window, |_, window, cx| {
            if theme::set_fullscreen(window.is_fullscreen()) {
                cx.notify();
            }
        });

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
        let media_search_obs = cx.observe(&media_search_input, |this, _, cx| {
            this.media_list_view
                .update(cx, |list, cx| list.scroll_to_top(cx));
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
                    this.media_list_view
                        .update(cx, |list, cx| list.scroll_to_top(cx));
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

        let app_entity = cx.entity().clone();
        let app_weak = app_entity.downgrade();
        // Ask before the red close button throws away unsaved effect decisions / relink rules.
        let close_guard = app_weak.clone();
        window.on_window_should_close(cx, move |window, cx| {
            close_guard
                .update(cx, |app, cx| app.should_close_window(window, cx))
                .unwrap_or(true)
        });
        let self_obs = cx.observe(&app_entity, |this, _, _| {
            this.app_notify_epoch = this.app_notify_epoch.wrapping_add(1);
        });
        let sidebar_view = cx.new(|cx| {
            let obs = cx.observe(&app_entity, |_, _, cx| cx.notify());
            SidebarPane {
                app: app_weak.clone(),
                _app_obs: obs,
            }
        });
        let header_view = cx.new(|cx| {
            let obs = cx.observe(&app_entity, |_, _, cx| cx.notify());
            MainHeaderPane {
                app: app_weak.clone(),
                _app_obs: obs,
            }
        });
        let media_list_view = cx.new(|_| MediaLinkListView::new(app_weak));

        Self {
            focus_handle,
            active_page: ActivePage::Converter,
            sidebar_open: true,
            options_expanded: true,
            window_drag_pending: false,
            app_notify_epoch: 0,
            sidebar_view,
            header_view,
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
            media_list_view,
            media_link_cache: None,
            media_counts_cache: std::cell::Cell::new(None),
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
                self_obs,
                bounds_sub,
                target_sub,
                settings_sub,
                seq_search_obs,
                effect_search_obs,
                media_search_obs,
                capcut_search_obs,
            ],
            _appearance_subscription: appearance_sub,
            _premiere_ver_subscription: premiere_ver_sub,
            _production_ver_subscription: production_ver_sub,
            _media_timeline_subscription: media_timeline_sub,
            effect_subscriptions: Vec::new(),
            busy: false,
            analyzing_effects: false,
            convert_after_analysis: false,
            busy_label: None,
            busy_cancellable: false,
            busy_op_epoch: 0,
            discard_prompt_open: false,
            skip_discard_check: false,
            close_confirmed: false,
            error_msg: None,
            status_toast: None,
            toast_seq: 0,
            project_epoch: 0,
            analysis_epoch: 0,
            plugins_epoch: 0,
            downgrade_preview_epoch: 0,
            downgrade_preview_loading: false,
            downgrade_preview: None,
            downgrade_preview_error: None,
            report: None,
            cross_plugins: None,
        }
    }

    fn cycle_appearance(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let next = self.current_settings(cx).appearance.next();
        if cx.has_global::<AppSettingsGlobal>() {
            let updated = {
                let g = cx.global_mut::<AppSettingsGlobal>();
                g.0.appearance = next;
                g.0.clone()
            };
            Self::persist_settings_coalesced(updated, cx);
        }
        theme::apply_appearance(next, None, cx);
        cx.notify();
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
            .py(px(9.))
            .rounded(px(theme::RADIUS_SM))
            .bg(theme::surface_subtle())
            .text_xs()
            .text_color(theme::muted())
            .child(text.into())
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

        // Banners (busy / error / toast) live above the scroll area so they stay visible no
        // matter how far the workspace is scrolled.
        let pinned_banners = self.render_banners(cx);

        let plane_body: AnyElement = if capcut_overlay_active {
            self.render_capcut_overlay(cx).into_any_element()
        } else if media_link_active {
            self.render_media_link_overlay(cx).into_any_element()
        } else {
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

            div()
                .id("main-scroll")
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_y_scrollbar()
                .child(
                    v_flex()
                        .w_full()
                        .px(px(28.))
                        .pt(px(22.))
                        .pb(px(36.))
                        .gap(px(16.))
                        .child(main_body),
                )
                .into_any_element()
        };

        let mut header_style = StyleRefinement {
            flex_shrink: Some(0.),
            ..Default::default()
        };
        header_style.size.width = Some(relative(1.).into());
        header_style.size.height = Some(px(theme::HEADER_HEIGHT).into());

        let main_plane = v_flex()
            .id("quiet-main-plane")
            .flex_1()
            .min_w_0()
            .h_full()
            .bg(theme::canvas())
            .when(self.sidebar_open, |el| {
                el.border_l_1().border_color(theme::border())
            })
            .when(!self.busy, |el| {
                el.drag_over::<ExternalPaths>(|style, _, _, _| style.bg(theme::accent_soft()))
            })
            .child(self.header_view.clone().cached(header_style))
            .when(!pinned_banners.is_empty(), |el| {
                el.child(
                    v_flex()
                        .flex_shrink_0()
                        .w_full()
                        .px(px(28.))
                        .pt(px(12.))
                        .gap(px(8.))
                        .children(pinned_banners),
                )
            })
            .child(plane_body);

        h_flex()
            .id("app-shell")
            .relative()
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(theme::sidebar_bg())
            .text_color(theme::text())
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
                if this.active_page != ActivePage::Converter {
                    this.set_toast("Close Settings to convert.", cx);
                } else if this.show_capcut_overlay {
                    this.set_toast("Pick a CapCut draft first, then convert.", cx);
                } else {
                    // Relinking is the last step before converting: leave the overlay and go.
                    if this.show_media_link_overlay {
                        this.show_media_link_overlay = false;
                        window.focus(&this.focus_handle, cx);
                    }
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
            .on_action(cx.listener(|this, _: &CloseWindow, window, cx| {
                if this.should_close_window(window, cx) {
                    window.remove_window();
                }
            }))
            .on_action(|_: &MinimizeWindow, window, _| window.minimize_window())
            .on_action(|_: &ZoomWindow, window, _| window.zoom_window())
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                if this.busy {
                    this.set_toast(
                        "Busy — wait for the current operation to finish, then drop again.",
                        cx,
                    );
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
            .when(self.sidebar_open, |shell| {
                let mut sidebar_style = StyleRefinement {
                    flex_shrink: Some(0.),
                    ..Default::default()
                };
                sidebar_style.size.width = Some(px(theme::SIDEBAR_WIDTH).into());
                sidebar_style.size.height = Some(relative(1.).into());
                shell.child(self.sidebar_view.clone().cached(sidebar_style))
            })
            .child(main_plane)
    }
}


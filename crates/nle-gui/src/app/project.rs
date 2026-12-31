use super::ConverterApp;
use super::helpers::{
    find_matching_effect_action_index, format_conversion_log, resolve_reanalyzed_effect_decisions,
};
use super::state::{
    ActivePage, BulkEffectMode, EffectFilter, MediaLinkTab, MediaStatusFilter, MediaTimelineFilter,
    SequenceSortOrder, non_empty_sequence_ids,
};
use super::widgets::{
    EffectActionItem, PremiereVersionItem, effect_action_items, premiere_production_version_items,
    premiere_version_items,
};
use crate::backend::{self, LoadedInput, LoadedPremiereProduction, LoadedProject};
use crate::settings::DefaultEffectPolicy;
use gpui_kit::{
    component::{
        IndexPath,
        select::{SelectEvent, SelectState},
    },
    *,
};
use nle_core::{NleFormat, RelinkTarget};
use nle_effects::{
    MappingAction, MappingFidelity, analyze_project_effects, apply_custom_mapping_rules,
};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

impl ConverterApp {
    pub fn trigger_open_path(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_project_path(path, window, cx);
    }

    pub fn trigger_open_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.on_open_file(window, cx);
    }

    pub fn trigger_open_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.on_open_folder(window, cx);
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
        if self.needs_discard_confirmation(cx) {
            self.confirm_discard_then("Close Project", window, cx, |this, window, cx| {
                this.trigger_close_project(window, cx)
            });
            return;
        }
        let settings = self.current_settings(cx);
        self.project_epoch = self.project_epoch.wrapping_add(1);
        self.analysis_epoch = self.analysis_epoch.wrapping_add(1);
        self.downgrade_preview_epoch = self.downgrade_preview_epoch.wrapping_add(1);
        self.downgrade_preview_loading = false;
        self.downgrade_preview = None;
        self.downgrade_preview_error = None;
        self.analyzing_effects = false;
        self.convert_after_analysis = false;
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
        self.media_list_view.update(cx, |list, cx| list.clear(cx));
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

    pub(super) fn apply_loaded_project(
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
        self.downgrade_preview_error = None;
        self.analyzing_effects = false;
        self.convert_after_analysis = false;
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
        self.media_list_view.update(cx, |list, cx| list.clear(cx));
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
        if self.active_page == ActivePage::Settings {
            self.settings_view
                .update(cx, |view, cx| view.flush_pending_settings(cx));
        }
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

    pub(super) fn apply_loaded_production(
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
        self.downgrade_preview_error = None;
        self.analyzing_effects = false;
        self.convert_after_analysis = false;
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
        self.media_list_view.update(cx, |list, cx| list.clear(cx));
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
        if self.active_page == ActivePage::Settings {
            self.settings_view
                .update(cx, |view, cx| view.flush_pending_settings(cx));
        }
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

    pub(super) fn rebuild_premiere_version_select(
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
        let select =
            cx.new(|cx| SelectState::new(items, Some(IndexPath::default().row(row)), window, cx));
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

    pub(super) fn rebuild_production_version_select(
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
        let select =
            cx.new(|cx| SelectState::new(items, Some(IndexPath::default().row(row)), window, cx));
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

    pub(super) fn apply_loaded_input(
        &mut self,
        input: LoadedInput,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match input {
            LoadedInput::Project(payload) => self.apply_loaded_project(*payload, window, cx),
            LoadedInput::PremiereProduction(prod) => {
                self.apply_loaded_production(*prod, window, cx)
            }
        }
    }

    pub(super) fn sync_default_premiere_target_version(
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
    pub(super) fn is_direct_premiere_downgrade(&self) -> bool {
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

    pub(super) fn refresh_downgrade_preview(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
                self.downgrade_preview_error = None;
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
                    match res {
                        Ok(preview) => {
                            this.downgrade_preview = Some(preview);
                            this.downgrade_preview_error = None;
                        }
                        Err(err) => {
                            this.downgrade_preview = None;
                            this.downgrade_preview_error = Some(err);
                        }
                    }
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
                    match res {
                        Ok(preview) => {
                            this.downgrade_preview = Some(preview);
                            this.downgrade_preview_error = None;
                        }
                        Err(err) => {
                            this.downgrade_preview = None;
                            this.downgrade_preview_error = Some(err);
                        }
                    }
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
                    this.downgrade_preview_error = None;
                    cx.notify();
                });
            })
            .detach();
            return;
        }

        self.downgrade_preview_loading = false;
        self.downgrade_preview = None;
        self.downgrade_preview_error = None;
        cx.notify();
    }

    pub(super) fn reanalyze_effects(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A selection change fixes the "select a sequence" error; don't leave it on screen.
        if !self.selected_seq_ids.is_empty()
            && self.error_msg.as_deref() == Some(super::conversion::NO_SEQUENCE_SELECTED_MSG)
        {
            self.error_msg = None;
        }
        self.analysis_epoch = self.analysis_epoch.wrapping_add(1);
        let epoch = self.analysis_epoch;
        let Some(loaded) = self.loaded.as_ref() else {
            self.analyzing_effects = false;
            self.convert_after_analysis = false;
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
            self.convert_after_analysis = false;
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
                if std::mem::take(&mut this.convert_after_analysis) {
                    this.on_convert(window, cx);
                }
            });
        })
        .detach();
    }

    pub(super) fn apply_reanalyzed_effect_plan(
        &mut self,
        mut new_plan: nle_effects::EffectMappingPlan,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let settings = self.current_settings(cx);
        let custom_matched =
            apply_custom_mapping_rules(&mut new_plan, &settings.custom_mapping_rules);
        let Some(loaded) = self.loaded.as_ref() else {
            return;
        };
        let same_target = loaded.effect_plan.target_format == new_plan.target_format;

        // Preserve existing user decisions whenever the saved action is still valid for the new plan
        // (e.g. toggling a sequence checkbox or temporarily deselecting all sequences no longer
        // wipes customized mappings), while adopting newly added, edited, or removed custom rules
        // for effects still at their previous default.
        let (next_actions, next_defaults) = resolve_reanalyzed_effect_decisions(
            &new_plan,
            &custom_matched,
            settings.default_effect_policy,
            &self.decisions,
            &self.effect_plan_defaults,
            &self.last_custom_matched,
            same_target,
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

    pub(super) fn apply_bulk_effect_action(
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

    pub(super) fn rebuild_effect_selects(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    /// Mark the current busy operation as safely abandonable (it only reads) and return the
    /// epoch its result must still match to be applied.
    pub(super) fn begin_cancellable_op(&mut self) -> u64 {
        self.busy_cancellable = true;
        self.busy_op_epoch = self.busy_op_epoch.wrapping_add(1);
        self.busy_op_epoch
    }

    /// Abandon a cancellable busy operation; its result will be ignored when it arrives.
    pub(super) fn cancel_busy_op(&mut self, cx: &mut Context<Self>) {
        if !self.busy_cancellable {
            return;
        }
        self.busy_op_epoch = self.busy_op_epoch.wrapping_add(1);
        self.busy_cancellable = false;
        self.busy = false;
        self.busy_label = None;
        cx.notify();
    }

    pub(super) fn open_project_path(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_project_path_with_toast(path, None, window, cx);
    }

    pub(super) fn open_project_path_with_toast(
        &mut self,
        path: PathBuf,
        post_toast: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        if self.needs_discard_confirmation(cx) {
            self.confirm_discard_then("Open Project", window, cx, move |this, window, cx| {
                this.open_project_path_with_toast(path, post_toast, window, cx)
            });
            return;
        }
        self.busy = true;
        self.busy_label = Some("Inspecting project...".into());
        self.error_msg = None;
        let requested_target = self.current_settings(cx).default_target_format;
        let remembered_path = path.clone();
        cx.notify();

        let op = self.begin_cancellable_op();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { backend::load_and_inspect_input(&path, requested_target) })
                .await;

            let _ = this.update_in(cx, |this, window, cx| {
                if this.busy_op_epoch != op {
                    return; // cancelled by the user
                }
                this.busy_cancellable = false;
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

    pub(super) fn on_open_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if self.needs_discard_confirmation(cx) {
            self.confirm_discard_then("Open Project", window, cx, |this, window, cx| {
                this.on_open_file(window, cx)
            });
            return;
        }
        self.busy = true;
        self.busy_label = Some("Opening project...".into());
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
            let dialog = open_project_dialog(valid_dir);
            // macOS can offer files and folders in one panel (Avid project folders, Premiere
            // Productions, CapCut drafts, bundles); other platforms need "Open Folder" for those.
            #[cfg(target_os = "macos")]
            let picked = dialog.pick_file_or_folder().await;
            #[cfg(not(target_os = "macos"))]
            let picked = dialog.pick_file().await;
            let picked_path: Option<PathBuf> = picked.map(|h| h.path().to_path_buf());

            let Some(path) = picked_path else {
                let _ = this.update(cx, |this, cx| {
                    this.busy = false;
                    this.busy_label = None;
                    cx.notify();
                });
                return;
            };

            let remembered_path = path.clone();
            let op = this
                .update(cx, |this, cx| {
                    let op = this.begin_cancellable_op();
                    this.busy_label = Some("Inspecting project...".into());
                    cx.notify();
                    op
                })
                .unwrap_or_default();
            let result = cx
                .background_executor()
                .spawn(async move { backend::load_and_inspect_input(&path, requested_target) })
                .await;

            let _ = this.update_in(cx, |this, window, cx| {
                if this.busy_op_epoch != op {
                    return; // cancelled by the user
                }
                this.busy_cancellable = false;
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

    pub(super) fn on_open_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if self.needs_discard_confirmation(cx) {
            self.confirm_discard_then("Open Project", window, cx, |this, window, cx| {
                this.on_open_folder(window, cx)
            });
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
            let op = this
                .update(cx, |this, cx| {
                    let op = this.begin_cancellable_op();
                    this.busy_label = Some("Inspecting project...".into());
                    cx.notify();
                    op
                })
                .unwrap_or_default();
            let result = cx
                .background_executor()
                .spawn(async move { backend::load_and_inspect_input(&path, requested_target) })
                .await;

            let _ = this.update_in(cx, |this, window, cx| {
                if this.busy_op_epoch != op {
                    return; // cancelled by the user
                }
                this.busy_cancellable = false;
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

    pub(super) fn on_load_demo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if self.needs_discard_confirmation(cx) {
            self.confirm_discard_then("Open Demo", window, cx, |this, window, cx| {
                this.on_load_demo(window, cx)
            });
            return;
        }
        self.busy = true;
        self.busy_label = Some("Loading demo project...".into());
        self.error_msg = None;
        let requested_target = self.current_settings(cx).default_target_format;
        cx.notify();

        let op = self.begin_cancellable_op();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { backend::load_demo_project(requested_target) })
                .await;

            let _ = this.update_in(cx, |this, window, cx| {
                if this.busy_op_epoch != op {
                    return; // cancelled by the user
                }
                this.busy_cancellable = false;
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
}

/// The "Open Project" file dialog: every readable project format, starting in `start_dir`.
fn open_project_dialog(start_dir: Option<PathBuf>) -> rfd::AsyncFileDialog {
    let dialog = rfd::AsyncFileDialog::new()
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
                "mlt",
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
        .add_filter("Shotcut / MLT Project", &["mlt"])
        .add_filter("CapCut Draft (draft_info.json)", &["json"])
        .add_filter("OpenTimelineIO", &["otio", "otiod", "otioz"])
        .add_filter("FCP7 XML (XMEML)", &["xml"])
        .add_filter("CMX 3600 EDL", &["edl"])
        .add_filter("AAF (Advanced Authoring Format)", &["aaf"])
        .add_filter("Universal NLE Project", &["nleproject", "nleprojz"]);
    match start_dir {
        Some(dir) => dialog.set_directory(dir),
        None => dialog,
    }
}

use super::ConverterApp;
use super::state::{MediaLinkTab, MediaStatusFilter, MediaTimelineFilter, RelinkRow};
use super::widgets::MediaTimelineItem;
use crate::backend::{self, LoadedProject};
use crate::settings::AppSettingsGlobal;
use crate::theme::PillTone;
use gpui_kit::{
    component::{
        IndexPath,
        input::InputState,
        select::{SelectEvent, SelectState},
    },
    *,
};
use nle_core::{PathRelinkRule, RelinkTarget};
use std::path::{Path, PathBuf};

impl ConverterApp {
    pub(super) fn on_browse_relink_to(
        &mut self,
        idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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

    pub(super) fn add_relink_row(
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

    pub(super) fn insert_relink_row(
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

    pub(super) fn cycle_relink_row_target(&mut self, idx: usize, cx: &mut Context<Self>) {
        if let Some(row) = self.relink_rows.get_mut(idx) {
            row.target = match row.target {
                RelinkTarget::HiRes => RelinkTarget::Proxy,
                RelinkTarget::Proxy => RelinkTarget::All,
                RelinkTarget::All => RelinkTarget::HiRes,
            };
            self.refresh_media_relink_status(cx);
        }
    }

    pub(super) fn remove_relink_row(
        &mut self,
        idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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

    pub(super) fn clear_relink_rows(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    pub(super) fn clear_relink_rows_for_tab(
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

    pub(super) fn apply_detected_relink_prefix(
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

    pub(super) fn row_relink_rules(&self, cx: &App) -> Vec<Option<PathRelinkRule>> {
        self.relink_rows
            .iter()
            .map(|r| {
                let from_prefix = r.from.read(cx).value().to_string();
                let to_prefix = r.to.read(cx).value().to_string();
                if from_prefix.trim().is_empty() || to_prefix.trim().is_empty() {
                    None
                } else {
                    Some(PathRelinkRule::with_target(
                        from_prefix,
                        to_prefix,
                        r.target,
                    ))
                }
            })
            .collect()
    }

    pub(super) fn active_relink_rules(&self, cx: &App) -> Vec<PathRelinkRule> {
        self.row_relink_rules(cx).into_iter().flatten().collect()
    }

    pub(super) fn rebuild_media_timeline_select(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
        let select = cx.new(|cx| SelectState::new(items, Some(IndexPath::default()), window, cx));
        let sub = cx.subscribe_in(
            &select,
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
        self.media_timeline_select = select;
        self._media_timeline_subscription = sub;
    }

    pub(super) fn refresh_media_relink_status(&mut self, cx: &mut Context<Self>) {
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

    pub(super) fn media_effective_status(
        &self,
        media: &nle_core::MediaSummary,
    ) -> (Option<&str>, bool) {
        if let Some((rewritten, exists)) = self.media_relink_status.get(&media.id) {
            (rewritten.as_deref(), *exists)
        } else {
            (None, media.exists_on_disk)
        }
    }

    pub(super) fn proxy_effective_status(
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

    /// Returns cached `((hires_linked, hires_missing, hires_relinked), (proxy_linked, proxy_missing, proxy_relinked))`.
    pub(super) fn cached_effective_media_counts(
        &self,
        loaded: &LoadedProject,
    ) -> ((usize, usize, usize), (usize, usize, usize)) {
        if let Some((proj_ep, verify_ep, verifying, hires, proxy)) = self.media_counts_cache.get()
            && proj_ep == self.project_epoch
            && verify_ep == self.media_verify_epoch
            && verifying == self.media_verifying
        {
            return (hires, proxy);
        }
        let hires = self.effective_media_counts(loaded);
        let proxy = self.effective_proxy_counts(loaded);
        self.media_counts_cache.set(Some((
            self.project_epoch,
            self.media_verify_epoch,
            self.media_verifying,
            hires,
            proxy,
        )));
        (hires, proxy)
    }

    pub(super) fn reset_media_link_filters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.media_status_filter = MediaStatusFilter::All;
        self.media_timeline_filter = MediaTimelineFilter::All;
        self.media_list_view
            .update(cx, |list, cx| list.scroll_to_top(cx));
        self.media_timeline_select.update(cx, |s, cx| {
            s.set_selected_value(&MediaTimelineFilter::All, window, cx);
        });
        self.media_search_input.update(cx, |i, cx| {
            i.set_value("", window, cx);
        });
        cx.notify();
    }

    /// Returns `(linked_count, missing_count, relinked_verified_count)` across all project HiRes media.
    pub(super) fn effective_media_counts(&self, loaded: &LoadedProject) -> (usize, usize, usize) {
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
    pub(super) fn effective_proxy_counts(&self, loaded: &LoadedProject) -> (usize, usize, usize) {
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

    pub(super) fn media_matches_timeline_filter(
        &self,
        loaded: &LoadedProject,
        media_id: &str,
    ) -> bool {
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

    pub(super) fn merge_inferred_relink_rules(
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
                let usable_empty_idx = self
                    .relink_rows
                    .iter()
                    .position(|r| {
                        r.from.read(cx).value().trim().is_empty()
                            && r.to.read(cx).value().trim().is_empty()
                    })
                    .filter(|&empty_idx| shadow_idx.is_none_or(|s| empty_idx < s));
                if let Some(empty_idx) = usable_empty_idx {
                    self.relink_rows[empty_idx].target = rule.target;
                    let rf = self.relink_rows[empty_idx].from.clone();
                    let rt = self.relink_rows[empty_idx].to.clone();
                    rf.update(cx, |i, cx| {
                        i.set_value(rule.from_prefix.clone(), window, cx)
                    });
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

    pub(super) fn on_search_folder_for_media(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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

    pub(super) fn on_locate_media_file(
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
                let added = this.merge_inferred_relink_rules(vec![rule], window, cx);
                this.media_relink_feedback = Some((
                    PillTone::Green,
                    if added == 0 {
                        format!(
                            "Located {kind_label} \"{media_name}\" — already covered by an existing relink rule."
                        )
                    } else if is_folder_rule {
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
}

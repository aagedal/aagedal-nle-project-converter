use super::ConverterApp;
use super::helpers::ensure_file_extension;
use super::widgets::effect_action_items;
use crate::backend;
use gpui_kit::*;
use nle_core::{ConversionOptions, NleFormat};
use nle_effects::{EffectMappingPreset, MappingAction, UserEffectDecisions};
use std::path::{Path, PathBuf};

/// Shown when Convert is triggered with no sequence ticked; cleared once one is selected.
pub(super) const NO_SEQUENCE_SELECTED_MSG: &str = "Select at least one sequence to convert.";

impl ConverterApp {
    pub(super) fn on_convert(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
            // Don't swallow the request: convert as soon as the effect plan is ready.
            if !self.convert_after_analysis {
                self.convert_after_analysis = true;
                cx.notify();
            }
            return;
        }
        let Some(loaded) = self.loaded.as_ref() else {
            return;
        };
        if self.selected_seq_ids.is_empty() {
            self.error_msg = Some(NO_SEQUENCE_SELECTED_MSG.into());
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

    pub(super) fn on_direct_premiere_downgrade(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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

    pub(super) fn on_downgrade_production(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    pub(super) fn on_save_preset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if self.analyzing_effects {
            self.set_toast(
                "Effect analysis is still running — save the preset when it finishes.",
                cx,
            );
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

    pub(super) fn on_load_preset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.loaded.is_none() {
            return;
        }
        if self.analyzing_effects {
            self.set_toast(
                "Effect analysis is still running — load the preset when it finishes.",
                cx,
            );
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
                        let normalized_preset_actions: std::collections::HashMap<
                            String,
                            &MappingAction,
                        > = preset
                            .decisions
                            .actions
                            .iter()
                            .map(|(k, v)| (k.trim().to_ascii_lowercase(), v))
                            .collect();
                        let total_detected = loaded.effect_plan.effects.len();
                        let mut matched = 0usize;
                        let mut incompatible = 0usize;
                        for fx in &loaded.effect_plan.effects {
                            let Some(raw_action) = preset
                                .decisions
                                .actions
                                .get(&fx.key)
                                .or_else(|| normalized_preset_actions.get(&fx.key).copied())
                            else {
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
                                                } if tid.eq_ignore_ascii_case(target_effect_id)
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
}

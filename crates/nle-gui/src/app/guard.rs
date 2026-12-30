//! Confirmation before discarding work: closing the project, opening another one over it,
//! closing the window, or quitting.

use super::ConverterApp;
use gpui_kit::*;
use nle_effects::MappingAction;
use std::collections::BTreeMap;

impl ConverterApp {
    /// Describes what closing/replacing the current project would throw away, or `None` when
    /// nothing would be lost (no project, nothing changed, or the settings were already used for
    /// a conversion).
    pub(super) fn unsaved_work_detail(&self, cx: &App) -> Option<String> {
        if self.busy {
            return Some("An operation is still running and will be abandoned.".into());
        }
        if self.loaded.is_none() || self.report.is_some() {
            return None;
        }
        let changed_effects =
            count_customized_decisions(&self.decisions, &self.effect_plan_defaults);
        // A relink rule auto-filled from Settings comes back on the next open, so it isn't work.
        let settings = self.current_settings(cx);
        let relink_rules = self
            .active_relink_rules(cx)
            .into_iter()
            .filter(|r| {
                !(r.from_prefix == settings.default_relink_from
                    && r.to_prefix == settings.default_relink_to)
            })
            .count();
        unsaved_work_message(changed_effects, relink_rules)
    }

    /// True when an action that discards the project should ask first.
    pub(super) fn needs_discard_confirmation(&self, cx: &App) -> bool {
        !self.skip_discard_check && self.unsaved_work_detail(cx).is_some()
    }

    /// Run `on_confirm` right away when nothing would be lost; otherwise ask with a native
    /// warning dialog and run it only if the user picks `confirm_label`.
    ///
    /// While `on_confirm` runs after a confirmation, `needs_discard_confirmation` returns false,
    /// so entry points can simply re-invoke themselves.
    pub(super) fn confirm_discard_then(
        &mut self,
        confirm_label: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
        on_confirm: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let detail = if self.skip_discard_check {
            None
        } else {
            self.unsaved_work_detail(cx)
        };
        let Some(detail) = detail else {
            on_confirm(self, window, cx);
            return;
        };
        // GPUI does not support re-entrant prompts; ignore repeats while one is showing.
        if self.discard_prompt_open {
            return;
        }
        self.discard_prompt_open = true;
        let answer = window.prompt(
            PromptLevel::Warning,
            "Discard unsaved changes?",
            Some(&detail),
            &[confirm_label, "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let confirmed = answer.await.ok() == Some(0);
            let _ = this.update_in(cx, |this, window, cx| {
                this.discard_prompt_open = false;
                if confirmed {
                    this.skip_discard_check = true;
                    on_confirm(this, window, cx);
                    this.skip_discard_check = false;
                }
            });
        })
        .detach();
    }

    /// Window close request (red button or Cmd-W). Returns whether the window may close now.
    pub(super) fn should_close_window(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.close_confirmed || !self.needs_discard_confirmation(cx) {
            return true;
        }
        self.confirm_discard_then("Close Window", window, cx, |this, window, _| {
            this.close_confirmed = true;
            window.remove_window();
        });
        false
    }

    /// Quit request (Cmd-Q / app menu). Asks first when work would be lost.
    pub fn request_quit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm_discard_then("Quit", window, cx, |this, _, cx| {
            this.enqueue_pending_settings_for_quit(cx);
            let _ = crate::settings::flush_queued_settings_save();
            cx.quit();
        });
    }
}

/// Number of effects whose chosen action differs from the plan's default.
pub(super) fn count_customized_decisions(
    decisions: &BTreeMap<String, MappingAction>,
    defaults: &BTreeMap<String, MappingAction>,
) -> usize {
    decisions
        .iter()
        .filter(|(key, action)| defaults.get(*key) != Some(*action))
        .count()
}

/// The detail line for the "Discard unsaved changes?" prompt, or `None` if nothing would be lost.
pub(super) fn unsaved_work_message(changed_effects: usize, relink_rules: usize) -> Option<String> {
    let plural = |n: usize| if n == 1 { "" } else { "s" };
    let mut parts = Vec::new();
    if changed_effects > 0 {
        parts.push(format!(
            "{changed_effects} customized effect mapping{}",
            plural(changed_effects)
        ));
    }
    if relink_rules > 0 {
        parts.push(format!(
            "{relink_rules} media relink rule{}",
            plural(relink_rules)
        ));
    }
    (!parts.is_empty()).then(|| {
        format!(
            "This discards {} not yet used for a conversion or saved as a preset.",
            parts.join(" and ")
        )
    })
}

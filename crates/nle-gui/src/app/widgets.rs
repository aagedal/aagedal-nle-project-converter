use super::ConverterApp;
use super::state::MediaTimelineFilter;
use crate::backend::SUPPORTED_TARGETS;
use gpui_kit::{component::select::SelectItem, *};
use nle_core::NleFormat;
use nle_effects::{DetectedEffectGroup, MappingAction, MappingFidelity};

/// Cached sunken sidebar host view.
///
/// Embedded via `Entity::cached` so scrolling the media list (or any other child
/// viewport) skips re-rendering, laying out, and repainting the sidebar.
pub(super) struct SidebarPane {
    pub(super) app: WeakEntity<ConverterApp>,
    pub(super) _app_obs: Subscription,
}

impl Render for SidebarPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(app) = self.app.upgrade() {
            app.update(cx, |this, cx| {
                this.render_sidebar(window, cx).into_any_element()
            })
        } else {
            div().into_any_element()
        }
    }
}

/// Cached unified main-plane header view.
pub(super) struct MainHeaderPane {
    pub(super) app: WeakEntity<ConverterApp>,
    pub(super) _app_obs: Subscription,
}

impl Render for MainHeaderPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(app) = self.app.upgrade() {
            app.update(cx, |this, cx| {
                this.render_main_header(window, cx).into_any_element()
            })
        } else {
            div().into_any_element()
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct MediaTimelineItem {
    pub(super) filter: MediaTimelineFilter,
    pub(super) label: SharedString,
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
pub(super) struct TargetFormatItem {
    pub(super) format: NleFormat,
    pub(super) label: &'static str,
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
pub(super) struct PremiereVersionItem {
    pub(super) version: u32,
    pub(super) label: SharedString,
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

pub(super) fn premiere_version_items(current_version: Option<u32>) -> Vec<PremiereVersionItem> {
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

pub(super) fn premiere_production_version_items(
    current_version: Option<u32>,
) -> Vec<PremiereVersionItem> {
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
pub(super) struct EffectActionItem {
    pub(super) action: MappingAction,
    pub(super) label: SharedString,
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

pub(super) fn target_items() -> Vec<TargetFormatItem> {
    SUPPORTED_TARGETS
        .iter()
        .map(|&(format, label)| TargetFormatItem { format, label })
        .collect()
}

pub(super) fn effect_action_items(fx: &DetectedEffectGroup) -> Vec<EffectActionItem> {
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

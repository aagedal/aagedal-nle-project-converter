use crate::theme::PillTone;
use gpui_kit::{component::input::InputState, *};
use nle_core::RelinkTarget;
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ActivePage {
    Converter,
    Settings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BulkEffectMode {
    Recommended,
    MarkerOnly,
    SkipAll,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum EffectFilter {
    All,
    NeedsReview,
    Unmapped,
    Native,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum SequenceSortOrder {
    #[default]
    ProjectOrder,
    DurationDesc,
    DurationAsc,
}

impl SequenceSortOrder {
    pub(super) const fn next(self) -> Self {
        match self {
            Self::ProjectOrder => Self::DurationDesc,
            Self::DurationDesc => Self::DurationAsc,
            Self::DurationAsc => Self::ProjectOrder,
        }
    }

    pub(super) const fn button_label(self) -> &'static str {
        match self {
            Self::ProjectOrder => "Duration ↕",
            Self::DurationDesc => "Duration ↓",
            Self::DurationAsc => "Duration ↑",
        }
    }

    pub(super) const fn tooltip(self) -> &'static str {
        match self {
            Self::ProjectOrder => "Sort by duration (click for longest first)",
            Self::DurationDesc => "Sorted by longest duration first (click for shortest first)",
            Self::DurationAsc => "Sorted by shortest duration first (click for project order)",
        }
    }
}

pub(super) fn sequence_frame_rate(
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

pub(super) fn compare_sequence_durations(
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

pub(super) fn visible_sequence_indices(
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
                SequenceSortOrder::DurationDesc => compare_sequence_durations(
                    seq_b.duration_frames,
                    fps_b,
                    seq_a.duration_frames,
                    fps_a,
                ),
                SequenceSortOrder::DurationAsc => compare_sequence_durations(
                    seq_a.duration_frames,
                    fps_a,
                    seq_b.duration_frames,
                    fps_b,
                ),
            };
            dur_ord.then_with(|| a.cmp(&b))
        });
    }

    indices
}

pub(super) fn non_empty_sequence_ids(sequences: &[nle_core::SequenceSummary]) -> HashSet<String> {
    sequences
        .iter()
        .filter(|s| s.duration_frames > 0)
        .map(|s| s.id.clone())
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MediaStatusFilter {
    All,
    Linked,
    Missing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MediaLinkTab {
    HiRes,
    Proxies,
}

impl MediaLinkTab {
    pub(super) const fn is_proxy(self) -> bool {
        matches!(self, Self::Proxies)
    }

    pub(super) const fn default_target(self) -> RelinkTarget {
        match self {
            Self::HiRes => RelinkTarget::HiRes,
            Self::Proxies => RelinkTarget::Proxy,
        }
    }
}

#[derive(Clone)]
pub(super) struct RelinkRow {
    pub(super) from: Entity<InputState>,
    pub(super) to: Entity<InputState>,
    pub(super) target: RelinkTarget,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum MediaTimelineFilter {
    All,
    SelectedTimelines,
    Timeline(String),
    Unused,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct MediaLinkCacheKey {
    pub(super) project_epoch: u64,
    pub(super) verify_epoch: u64,
    pub(super) media_verifying: bool,
    pub(super) tab: MediaLinkTab,
    pub(super) status_filter: MediaStatusFilter,
    pub(super) timeline_filter: MediaTimelineFilter,
    pub(super) selected_seq_ids: Vec<String>,
    pub(super) search_query: String,
    pub(super) rules: Vec<(String, String, RelinkTarget)>,
}

#[derive(Clone)]
pub(super) struct CachedMediaLinkRow {
    pub(super) media_idx: usize,
    pub(super) row_height: Pixels,
    pub(super) status_label: &'static str,
    pub(super) status_tone: PillTone,
    pub(super) name: SharedString,
    pub(super) companion_badge: Option<(SharedString, PillTone)>,
    pub(super) res_fps: SharedString,
    pub(super) usage_label: SharedString,
    pub(super) usage_tone: PillTone,
    pub(super) orig_path_display: SharedString,
    pub(super) rewritten_display: Option<(SharedString, bool)>,
    pub(super) row_tooltip: SharedString,
    pub(super) can_locate: bool,
    pub(super) locate_name: String,
    pub(super) locate_old_path: String,
    pub(super) default_target: RelinkTarget,
}

pub(super) struct MediaLinkCache {
    pub(super) checked_app_epoch: u64,
    pub(super) key: MediaLinkCacheKey,
    pub(super) total_linked: usize,
    pub(super) total_missing: usize,
    pub(super) relinked_verified: usize,
    pub(super) relink_matched: usize,
    pub(super) relink_total: usize,
    pub(super) scoped_total: usize,
    pub(super) scoped_linked: usize,
    pub(super) scoped_missing: usize,
}

pub(super) type MediaCountsCacheEntry =
    (u64, u64, bool, (usize, usize, usize), (usize, usize, usize));

use crate::model::{ClipSourceKind, NleFormat, Project, SequenceKind};
use crate::time::frames_to_timecode;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Info,
    Warning,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConversionMessage {
    pub severity: Severity,
    pub code: String,
    pub sequence: Option<String>,
    pub clip: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PathRelinkRule {
    pub from_prefix: String,
    pub to_prefix: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConversionOptions {
    pub target_format: NleFormat,
    pub project_name: Option<String>,
    pub selected_sequence_ids: Vec<String>,
    pub include_bins: bool,
    #[serde(default = "default_true")]
    pub include_unused_media: bool,
    pub include_markers: bool,
    pub include_clip_colors: bool,
    pub include_lumetri_grades: bool,
    pub inject_effect_review_markers: bool,
    /// When true, flatten nested sequences, compound clips, and multicam cuts into underlying source media clips.
    #[serde(default)]
    pub flatten_nested_and_multicam: bool,
    pub relink_rules: Vec<PathRelinkRule>,
}

fn default_true() -> bool {
    true
}

impl Default for ConversionOptions {
    fn default() -> Self {
        Self {
            target_format: NleFormat::DaVinciResolve,
            project_name: None,
            selected_sequence_ids: Vec::new(),
            include_bins: true,
            include_unused_media: true,
            include_markers: true,
            include_clip_colors: true,
            include_lumetri_grades: true,
            inject_effect_review_markers: true,
            flatten_nested_and_multicam: false,
            relink_rules: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConversionReport {
    pub output_path: String,
    pub source_format: NleFormat,
    pub target_format: NleFormat,
    pub sequences_converted: usize,
    pub video_clips_converted: usize,
    pub audio_clips_converted: usize,
    pub media_assets_linked: usize,
    pub bins_created: usize,
    pub markers_written: usize,
    pub grades_attached: usize,
    pub effect_markers_injected: usize,
    pub messages: Vec<ConversionMessage>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SequenceSummary {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub kind: SequenceKind,
    pub width: u32,
    pub height: u32,
    pub fps_label: String,
    pub duration_tc: String,
    pub duration_frames: i64,
    pub video_track_count: usize,
    pub audio_track_count: usize,
    pub video_clip_count: usize,
    pub audio_clip_count: usize,
    pub marker_count: usize,
    pub effect_count: usize,
    #[serde(default)]
    pub transition_count: usize,
    #[serde(default)]
    pub retimed_clip_count: usize,
    #[serde(default)]
    pub speed_ramp_clip_count: usize,
    #[serde(default)]
    pub nested_clip_count: usize,
    #[serde(default)]
    pub audio_bus_count: usize,
    #[serde(default)]
    pub subtitle_track_count: usize,
    #[serde(default)]
    pub subtitle_cue_count: usize,
    #[serde(default)]
    pub title_clip_count: usize,
    #[serde(default)]
    pub adjustment_layer_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaSummary {
    pub id: String,
    pub name: String,
    pub path: String,
    pub resolution: String,
    pub fps_label: String,
    pub exists_on_disk: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectInspection {
    pub name: String,
    pub source_format: NleFormat,
    pub source_path: Option<String>,
    pub working_color_space: Option<String>,
    pub output_color_space: Option<String>,
    pub bin_count: usize,
    pub media_count: usize,
    pub missing_media_count: usize,
    pub sequences: Vec<SequenceSummary>,
    pub media_preview: Vec<MediaSummary>,
}

impl ProjectInspection {
    pub fn from_project(project: &Project) -> Self {
        let sequences = project
            .sequences
            .iter()
            .map(|seq| {
                let dur = seq.computed_duration_frames();
                let video_clip_count: usize = seq.video_tracks.iter().map(|t| t.clips.len()).sum();
                let audio_clip_count: usize = seq.audio_tracks.iter().map(|t| t.clips.len()).sum();
                let effect_count: usize = seq
                    .video_tracks
                    .iter()
                    .chain(seq.audio_tracks.iter())
                    .flat_map(|t| t.clips.iter())
                    .map(|c| {
                        c.effects.iter().filter(|e| !e.is_intrinsic).count()
                            + c.lumetri_effects.len()
                    })
                    .sum();
                let transition_count: usize = seq
                    .video_tracks
                    .iter()
                    .chain(seq.audio_tracks.iter())
                    .map(|t| t.transitions.len())
                    .sum();
                let retimed_clip_count: usize = seq
                    .video_tracks
                    .iter()
                    .flat_map(|t| t.clips.iter())
                    .filter(|c| {
                        (c.speed_percent - 100.0).abs() > 0.01
                            || c.reversed
                            || c.speed_keyframes.len() > 2
                    })
                    .count();
                let speed_ramp_clip_count: usize = seq
                    .video_tracks
                    .iter()
                    .flat_map(|t| t.clips.iter())
                    .filter(|c| c.speed_keyframes.len() > 2)
                    .count();
                let nested_clip_count: usize = seq
                    .video_tracks
                    .iter()
                    .flat_map(|t| t.clips.iter())
                    .filter(|c| c.source_kind.is_nested_container())
                    .count();
                let title_clip_count: usize = seq
                    .video_tracks
                    .iter()
                    .flat_map(|t| t.clips.iter())
                    .filter(|c| c.source_kind == ClipSourceKind::Title)
                    .count();
                let adjustment_layer_count: usize = seq
                    .video_tracks
                    .iter()
                    .flat_map(|t| t.clips.iter())
                    .filter(|c| c.source_kind == ClipSourceKind::AdjustmentLayer)
                    .count();
                let subtitle_track_count = seq.subtitle_tracks.len();
                let subtitle_cue_count: usize =
                    seq.subtitle_tracks.iter().map(|t| t.cues.len()).sum();
                let audio_bus_count = seq.audio_buses.len();
                SequenceSummary {
                    id: seq.id.clone(),
                    name: seq.name.clone(),
                    kind: seq.kind,
                    width: seq.width,
                    height: seq.height,
                    fps_label: seq.frame_rate.label(),
                    duration_tc: frames_to_timecode(dur, seq.frame_rate),
                    duration_frames: dur,
                    video_track_count: seq.video_tracks.len(),
                    audio_track_count: seq.audio_tracks.len(),
                    video_clip_count,
                    audio_clip_count,
                    marker_count: seq.markers.len(),
                    effect_count,
                    transition_count,
                    retimed_clip_count,
                    speed_ramp_clip_count,
                    nested_clip_count,
                    audio_bus_count,
                    subtitle_track_count,
                    subtitle_cue_count,
                    title_clip_count,
                    adjustment_layer_count,
                }
            })
            .collect();

        let mut missing_media_count = 0usize;
        let media_preview: Vec<MediaSummary> = project
            .media_assets
            .iter()
            .map(|asset| {
                let exists = !asset.path.is_empty() && Path::new(&asset.path).exists();
                if !exists {
                    missing_media_count += 1;
                }
                MediaSummary {
                    id: asset.id.clone(),
                    name: asset.name.clone(),
                    path: asset.path.clone(),
                    resolution: if asset.width > 0 && asset.height > 0 {
                        format!("{}×{}", asset.width, asset.height)
                    } else {
                        "Audio / Unknown".to_string()
                    },
                    fps_label: asset.frame_rate.label(),
                    exists_on_disk: exists,
                }
            })
            .collect();

        Self {
            name: project.name.clone(),
            source_format: project.source_format,
            source_path: project.source_path.clone(),
            working_color_space: project.color_config.working_space.clone(),
            output_color_space: project.color_config.output_space.clone(),
            bin_count: project.bins.len(),
            media_count: project.media_assets.len(),
            missing_media_count,
            sequences,
            media_preview,
        }
    }
}

/// Pre-normalized relink rule so prefix normalization happens once per rule rather than once per clip/asset.
struct NormalizedRelinkRule<'a> {
    base_len: usize,
    base_lower: String,
    is_root: bool,
    to_raw: &'a str,
    to_clean: &'a str,
    to_uses_backslash: bool,
}

impl<'a> NormalizedRelinkRule<'a> {
    fn from_rule(rule: &'a PathRelinkRule) -> Option<Self> {
        let from_trimmed = rule.from_prefix.trim();
        if from_trimmed.is_empty() {
            return None;
        }
        let norm_from = from_trimmed.replace('\\', "/");
        let base = norm_from.trim_end_matches('/');
        let is_root = base.is_empty();
        let base_lower = base.to_ascii_lowercase();
        let to_raw = rule.to_prefix.trim();
        let to_uses_backslash = to_raw.contains('\\') && !to_raw.contains('/');
        let to_clean = to_raw.trim_end_matches(['/', '\\']);
        Some(Self {
            base_len: base.len(),
            base_lower,
            is_root,
            to_raw,
            to_clean,
            to_uses_backslash,
        })
    }

    fn match_tail<'p>(&self, norm_path: &'p str, norm_path_lower: &str) -> Option<&'p str> {
        if self.is_root {
            return norm_path.starts_with('/').then_some(norm_path);
        }
        if !norm_path_lower.starts_with(&self.base_lower) {
            return None;
        }
        let rest = &norm_path[self.base_len..];
        if rest.is_empty() || rest.starts_with('/') {
            Some(rest)
        } else {
            None
        }
    }

    fn format_rewritten(&self, tail: &str) -> String {
        let formatted_tail = if self.to_uses_backslash {
            std::borrow::Cow::Owned(tail.replace('/', "\\"))
        } else {
            std::borrow::Cow::Borrowed(tail)
        };
        if self.to_clean.is_empty() {
            if !formatted_tail.is_empty() {
                formatted_tail.into_owned()
            } else {
                self.to_raw.to_string()
            }
        } else {
            format!("{}{}", self.to_clean, formatted_tail)
        }
    }
}

/// Preview how `path` would be rewritten by the first matching rule in `rules`.
/// Returns `Some(rewritten_path)` if any rule matches, or `None` otherwise.
pub fn preview_relink_path(path: &str, rules: &[PathRelinkRule]) -> Option<String> {
    if path.is_empty() || rules.is_empty() {
        return None;
    }
    let norm_path = path.replace('\\', "/");
    let norm_path_lower = norm_path.to_ascii_lowercase();
    for rule in rules {
        let Some(nr) = NormalizedRelinkRule::from_rule(rule) else {
            continue;
        };
        if let Some(tail) = nr.match_tail(&norm_path, &norm_path_lower) {
            return Some(nr.format_rewritten(tail));
        }
    }
    None
}

/// Apply path prefix relinking rules to all media references in a project clone.
/// Matches prefixes case-insensitively on directory boundaries with normalized `/` / `\`
/// separators so Windows and POSIX paths relink reliably across platforms.
pub fn apply_relink_rules(project: &mut Project, rules: &[PathRelinkRule]) {
    let normalized: Vec<NormalizedRelinkRule<'_>> = rules
        .iter()
        .filter_map(NormalizedRelinkRule::from_rule)
        .collect();
    if normalized.is_empty() {
        return;
    }
    let rewrite = |path: &mut String| {
        if path.is_empty() {
            return;
        }
        let norm_path = path.replace('\\', "/");
        let norm_path_lower = norm_path.to_ascii_lowercase();
        for nr in &normalized {
            if let Some(tail) = nr.match_tail(&norm_path, &norm_path_lower) {
                *path = nr.format_rewritten(tail);
                break;
            }
        }
    };
    for asset in &mut project.media_assets {
        rewrite(&mut asset.path);
        if let Some(ref mut proxy) = asset.proxy_path {
            rewrite(proxy);
        }
    }
    for bin in &mut project.bins {
        for p in &mut bin.media_paths {
            rewrite(p);
        }
    }
    for seq in &mut project.sequences {
        for track in seq
            .video_tracks
            .iter_mut()
            .chain(seq.audio_tracks.iter_mut())
        {
            for clip in &mut track.clips {
                rewrite(&mut clip.media_path);
            }
        }
    }
}

/// Count how many non-empty media asset paths in `project` match at least one active relink rule
/// using the same directory-boundary, separator-, and case-normalized prefix matching as `apply_relink_rules`.
/// Returns `(matched_count, total_non_empty_paths)`.
pub fn count_matching_relink_rules(project: &Project, rules: &[PathRelinkRule]) -> (usize, usize) {
    let total = project
        .media_assets
        .iter()
        .filter(|a| !a.path.is_empty())
        .count();
    let normalized: Vec<NormalizedRelinkRule<'_>> = rules
        .iter()
        .filter_map(NormalizedRelinkRule::from_rule)
        .collect();
    if normalized.is_empty() {
        return (0, total);
    }
    let matched = project
        .media_assets
        .iter()
        .filter(|a| {
            if a.path.is_empty() {
                return false;
            }
            let norm = a.path.replace('\\', "/");
            let norm_lower = norm.to_ascii_lowercase();
            normalized
                .iter()
                .any(|nr| nr.match_tail(&norm, &norm_lower).is_some())
        })
        .count();
    (matched, total)
}

/// Suggest the most useful common directory prefix from an already-computed `ProjectInspection`
/// without performing any filesystem `stat()` calls.
pub fn detect_common_media_prefix_from_inspection(inspection: &ProjectInspection) -> Option<String> {
    let non_empty: Vec<&str> = inspection
        .media_preview
        .iter()
        .map(|m| m.path.as_str())
        .filter(|p| !p.trim().is_empty())
        .collect();
    if non_empty.is_empty() {
        return None;
    }
    let missing: Vec<&str> = inspection
        .media_preview
        .iter()
        .filter(|m| !m.exists_on_disk && !m.path.trim().is_empty())
        .map(|m| m.path.as_str())
        .collect();
    let candidates = if missing.is_empty() {
        &non_empty
    } else {
        &missing
    };
    detect_common_prefix_from_paths(candidates)
}

/// Suggest the most useful common directory prefix across a project's missing media paths
/// (or all media paths if none are missing), preserving POSIX `/` vs Windows `\` style.
pub fn detect_common_media_prefix(project: &Project) -> Option<String> {
    let non_empty: Vec<&str> = project
        .media_assets
        .iter()
        .map(|a| a.path.as_str())
        .filter(|p| !p.trim().is_empty())
        .collect();
    if non_empty.is_empty() {
        return None;
    }

    let missing: Vec<&str> = non_empty
        .iter()
        .copied()
        .filter(|p| !Path::new(p).exists())
        .collect();
    let candidates = if missing.is_empty() {
        &non_empty
    } else {
        &missing
    };
    detect_common_prefix_from_paths(candidates)
}

fn detect_common_prefix_from_paths(candidates: &[&str]) -> Option<String> {

    let dir_of = |raw: &str| -> (bool, bool, Vec<String>) {
        let uses_bs = raw.contains('\\') && !raw.contains('/');
        let norm = raw.replace('\\', "/");
        let is_posix_abs = norm.starts_with('/');
        let trimmed = norm.trim_end_matches('/');
        let parent = match trimmed.rfind('/') {
            Some(idx) if idx > 0 => &trimmed[..idx],
            _ => "",
        };
        let segs: Vec<String> = parent
            .split('/')
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .collect();
        (uses_bs, is_posix_abs, segs)
    };

    let parsed: Vec<(bool, bool, Vec<String>)> = candidates.iter().map(|p| dir_of(p)).collect();
    let first = parsed.iter().find(|(_, _, segs)| !segs.is_empty())?;
    let uses_bs = parsed.iter().filter(|(b, _, _)| *b).count() * 2 > parsed.len();
    let is_posix_abs = first.1 && !uses_bs;

    let mut common_len = first.2.len();
    for (_, _, segs) in &parsed {
        if segs.is_empty() {
            common_len = 0;
            break;
        }
        let mut i = 0;
        let max_i = common_len.min(segs.len());
        while i < max_i && first.2[i].eq_ignore_ascii_case(&segs[i]) {
            i += 1;
        }
        common_len = i;
    }

    let chosen_segs: Vec<String> = if common_len > 0 {
        first.2[..common_len].to_vec()
    } else {
        // Fallback when media spans multiple drives/roots: pick the most common root prefix (up to 2 segments).
        let mut counts: std::collections::HashMap<String, (usize, Vec<String>, bool, bool)> =
            std::collections::HashMap::new();
        for (bs, abs, segs) in &parsed {
            if segs.is_empty() {
                continue;
            }
            let take = segs.len().min(2);
            let slice = segs[..take].to_vec();
            let key = slice
                .iter()
                .map(|s| s.to_ascii_lowercase())
                .collect::<Vec<_>>()
                .join("/");
            let entry = counts.entry(key).or_insert_with(|| (0, slice, *bs, *abs));
            entry.0 += 1;
        }
        let best = counts.into_values().max_by_key(|(c, _, _, _)| *c)?;
        let sep = if best.2 { "\\" } else { "/" };
        let joined = best.1.join(sep);
        return if best.3 && !best.2 {
            Some(format!("/{joined}"))
        } else {
            Some(joined)
        };
    };

    if chosen_segs.is_empty() {
        return None;
    }
    let sep = if uses_bs { "\\" } else { "/" };
    let joined = chosen_segs.join(sep);
    if is_posix_abs {
        Some(format!("/{joined}"))
    } else {
        Some(joined)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{AlphaMode, DataLevels, MediaAsset, MediaKind};
    use crate::time::Rational;
    use std::collections::BTreeMap;

    #[test]
    fn relink_rules_handle_mixed_separators_and_case() {
        let mut project = Project {
            media_assets: vec![MediaAsset {
                id: "m1".into(),
                name: "Clip.mov".into(),
                path: "D:/Media/Shoot/Clip.mov".into(),
                proxy_path: None,
                audio_track_mappings: Vec::new(),
                media_kind: MediaKind::Video,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                duration_frames: 100,
                source_tc_frame: 0,
                source_tc_string: "00:00:00:00".into(),
                audio_channels: 2,
                audio_sample_rate: 48000,
                color_space: None,
                video_codec: None,
                audio_codec: None,
                alpha_mode: AlphaMode::Default,
                data_levels: DataLevels::Auto,
                pixel_aspect_ratio: None,
                rotation_deg: None,
                metadata: BTreeMap::new(),
                custom_metadata: BTreeMap::new(),
            }],
            ..Default::default()
        };

        apply_relink_rules(
            &mut project,
            &[PathRelinkRule {
                from_prefix: r"d:\Media".into(),
                to_prefix: "/Volumes/RAID/Media".into(),
            }],
        );
        assert_eq!(
            project.media_assets[0].path,
            "/Volumes/RAID/Media/Shoot/Clip.mov"
        );

        apply_relink_rules(
            &mut project,
            &[PathRelinkRule {
                from_prefix: "/Volumes/RAID/Media".into(),
                to_prefix: r"E:\Edit\Media".into(),
            }],
        );
        assert_eq!(
            project.media_assets[0].path,
            r"E:\Edit\Media\Shoot\Clip.mov"
        );

        // Must NOT partially match sibling directories sharing a string prefix
        let mut sibling = Project {
            media_assets: vec![MediaAsset {
                path: "/Volumes/MediaBackup/Clip.mov".into(),
                proxy_path: None,
                audio_track_mappings: Vec::new(),
                ..project.media_assets[0].clone()
            }],
            ..Default::default()
        };
        let rules = [PathRelinkRule {
            from_prefix: "/Volumes/Media/".into(),
            to_prefix: "/Volumes/RAID".into(),
        }];
        assert_eq!(count_matching_relink_rules(&sibling, &rules), (0, 1));
        apply_relink_rules(&mut sibling, &rules);
        assert_eq!(
            sibling.media_assets[0].path,
            "/Volumes/MediaBackup/Clip.mov"
        );

        // Mismatched trailing slashes should join cleanly with a single separator
        sibling.media_assets[0].path = "/Volumes/Media/Clip.mov".into();
        apply_relink_rules(&mut sibling, &rules);
        assert_eq!(sibling.media_assets[0].path, "/Volumes/RAID/Clip.mov");
    }

    #[test]
    fn detects_common_media_prefix_for_posix_and_windows_paths() {
        let mk_asset = |id: &str, path: &str| MediaAsset {
            id: id.into(),
            name: id.into(),
            path: path.into(),
            proxy_path: None,
            audio_track_mappings: Vec::new(),
            media_kind: MediaKind::Video,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 100,
            source_tc_frame: 0,
            source_tc_string: "00:00:00:00".into(),
            audio_channels: 2,
            audio_sample_rate: 48_000,
            color_space: None,
            video_codec: None,
            audio_codec: None,
            alpha_mode: AlphaMode::Default,
            data_levels: DataLevels::Auto,
            pixel_aspect_ratio: None,
            rotation_deg: None,
            metadata: BTreeMap::new(),
            custom_metadata: BTreeMap::new(),
        };

        let win_proj = Project {
            media_assets: vec![
                mk_asset("a", r"D:\Project_Alpha\CamA\Clip01.mov"),
                mk_asset("b", r"D:\Project_Alpha\CamB\Clip02.mov"),
            ],
            ..Default::default()
        };
        assert_eq!(
            detect_common_media_prefix(&win_proj).as_deref(),
            Some(r"D:\Project_Alpha")
        );

        let posix_proj = Project {
            media_assets: vec![
                mk_asset("a", "/Volumes/NonExistentRaid/Day1/A001.mov"),
                mk_asset("b", "/Volumes/NonExistentRaid/Day2/B002.mov"),
            ],
            ..Default::default()
        };
        assert_eq!(
            detect_common_media_prefix(&posix_proj).as_deref(),
            Some("/Volumes/NonExistentRaid")
        );

        let (matched, total) = count_matching_relink_rules(
            &posix_proj,
            &[PathRelinkRule {
                from_prefix: "/volumes/nonexistentraid".into(),
                to_prefix: "/Volumes/Local".into(),
            }],
        );
        assert_eq!((matched, total), (2, 2));
    }
}

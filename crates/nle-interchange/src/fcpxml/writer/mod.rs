mod audio;
mod clips;
mod effects;
mod resources;
mod sequence;

use clips::sanitize_xml_id;
use crate::fcpxml::time::xml_escape;
use nle_core::{
    ClipSourceKind, ConversionMessage, ConversionOptions, ConversionReport, NleError, NleFormat,
    NleResult, Project, ProjectWriter, Sequence, SequenceKind, flatten_nested_and_multicam_clips,
};
use resources::ResourceRegistry;
use sequence::{write_multicam_media_resource, write_sequence_element};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::path::Path;

pub(super) const FCP_CROSS_DISSOLVE_UID: &str = "FxPlug:4731E73A-8DAC-4113-9A30-AE85B1761265";
pub(super) const FCP_FADE_TO_COLOR_UID: &str = "FxPlug:F779C565-486D-4633-8035-0374B4DB8F5C";
pub(super) const FCP_WIPE_UID: &str = "FxPlug:857E2FBA-98DB-411B-A88C-CE6ABC1F65D8";
pub(super) const FCP_SLIDE_UID: &str = "FxPlug:6AAB0D54-FCD8-4EBD-A62D-D352A5ED1648";
pub(super) const FCP_PUSH_UID: &str = ".../Transitions.localized/Movements.localized/Push.localized/Push.motr";
pub(super) const FCP_CROSS_ZOOM_UID: &str =
    ".../Transitions.localized/Blurs.localized/Cross Zoom.localized/Cross Zoom.motr";
pub(super) const FCP_FOCUS_UID: &str =
    ".../Transitions.localized/Blurs.localized/Focus.localized/Focus.motr";
pub(super) const FCP_FLOW_UID: &str = "FFFlowTransition";
pub(super) const FCP_AUDIO_CROSSFADE_UID: &str = "FFAudioTransition";
pub(super) const FCP_BASIC_TITLE_UID: &str =
    ".../Titles.localized/Bumper:Opener.localized/Basic Title.localized/Basic Title.moti";
pub(super) const FCP_ADJUSTMENT_CLIP_UID: &str = "FFAdjustmentEffect";
pub(super) const FCP_SOLID_COLOR_UID: &str =
    ".../Generators.localized/Solids.localized/Custom.localized/Custom.motn";


pub struct FcpXmlWriter;

impl ProjectWriter for FcpXmlWriter {
    fn format(&self) -> NleFormat {
        NleFormat::FinalCutPro
    }

    fn write_file(
        &self,
        project: &Project,
        output_path: &Path,
        options: &ConversionOptions,
    ) -> NleResult<ConversionReport> {
        write_fcpxml_file(project, output_path, options)
    }
}

/// Write a Final Cut Pro `.fcpxml` (v1.11) file directly from the canonical `Project` IR.
///
/// Supports multiple sequences, per-asset/per-sequence `<format>` resources, accurate `tcStart`
/// and source timecode `start`, connected video lanes (`V2+`), connected audio lanes (`A1+`) with
/// linked-audio deduplication, primary spine transitions, transforms, crop, opacity, retiming
/// (`<timeMap>`), compound clips (`<ref-clip>`), multicam clips (`<mc-clip>`), and markers.
pub fn write_fcpxml_file(
    project: &Project,
    output_path: &Path,
    options: &ConversionOptions,
) -> NleResult<ConversionReport> {
    let mut pre_messages: Vec<ConversionMessage> = Vec::new();
    let project_cow: Cow<'_, Project> = if options.flatten_nested_and_multicam {
        let mut cloned = project.clone();
        let flat = flatten_nested_and_multicam_clips(&mut cloned);
        pre_messages.extend(flat.messages);
        Cow::Owned(cloned)
    } else {
        Cow::Borrowed(project)
    };
    let project = project_cow.as_ref();

    let selected = collect_target_sequences(project, options);
    let has_media_pool_only =
        selected.is_empty() && options.include_unused_media && !project.media_assets.is_empty();
    if selected.is_empty() && !has_media_pool_only {
        return Err(NleError::InvalidFormat(
            "No sequences selected for FCPXML export".into(),
        ));
    }

    let mut res = ResourceRegistry::new(project);

    // 1. Pre-register formats for all selected sequences
    for seq in &selected {
        res.ensure_format(seq.width, seq.height, seq.frame_rate);
    }

    // 2. Pre-scan which asset keys appear on audio tracks or video tracks
    for seq in &selected {
        for track in &seq.video_tracks {
            for clip in &track.clips {
                if clip.source_kind == ClipSourceKind::Media {
                    res.note_clip_usage(clip, true, 0);
                }
            }
        }
        for track in &seq.audio_tracks {
            for clip in &track.clips {
                if clip.source_kind == ClipSourceKind::Media {
                    res.note_clip_usage(clip, false, track.audio_channels);
                }
            }
        }
    }

    // 3. Register all media assets referenced by selected sequences (plus unused project assets if requested)
    for seq in &selected {
        for track in seq.video_tracks.iter().chain(seq.audio_tracks.iter()) {
            for clip in &track.clips {
                match clip.source_kind {
                    ClipSourceKind::Media => {
                        res.ensure_asset_for_clip(clip);
                    }
                    ClipSourceKind::Title => {
                        res.ensure_basic_title_effect();
                    }
                    ClipSourceKind::AdjustmentLayer => {
                        res.ensure_adjustment_layer_effect();
                    }
                    ClipSourceKind::SolidColor => {
                        res.ensure_solid_color_effect();
                    }
                    _ => {}
                }
                for eff in &clip.effects {
                    res.ensure_clip_filter_effect(eff);
                }
                if options.include_lumetri_grades {
                    for lum in &clip.lumetri_effects {
                        let has_curves = super::color::lumetri_has_rgb_curves(lum);
                        let has_hsl = super::color::lumetri_has_hue_sat_curves(lum);
                        if super::color::lumetri_has_basic_adjustments(lum)
                            || (!has_curves && !has_hsl && !lum.masks.is_empty())
                        {
                            res.ensure_color_adjustments_effect();
                        }
                        if has_curves {
                            res.ensure_color_curves_effect();
                        }
                        if has_hsl {
                            res.ensure_hue_sat_curves_effect();
                        }
                    }
                }
            }
        }
        if let Some(v1) = seq.video_tracks.first() {
            for tr in &v1.transitions {
                res.ensure_transition_effect(tr);
            }
        }
        if let Some(a1) = seq.audio_tracks.first()
            && !a1.transitions.is_empty()
        {
            res.ensure_audio_transition_effect();
        }
    }
    // Warn if any actively referenced timeline asset uses a container Final Cut Pro cannot import
    let mut warned_unsupported: HashSet<String> = HashSet::new();
    for asset_rec in res.assets.values() {
        if is_fcp_unsupported_media_ext(&asset_rec.path)
            && warned_unsupported.insert(asset_rec.path.clone())
        {
            pre_messages.push(ConversionMessage {
                severity: nle_core::Severity::Warning,
                code: "FCP_UNSUPPORTED_MEDIA_FORMAT".into(),
                sequence: None,
                clip: Some(asset_rec.name.clone()),
                message: format!(
                    "Final Cut Pro cannot natively import '{}' ({}); rewrap to .mov/.mp4 before importing.",
                    asset_rec.name, asset_rec.path
                ),
            });
        }
    }
    if options.include_unused_media {
        let mut skipped_unsupported: HashSet<String> = HashSet::new();
        for asset in &project.media_assets {
            let check_path = if !asset.path.is_empty() {
                asset.path.as_str()
            } else {
                asset.name.as_str()
            };
            if is_fcp_unsupported_media_ext(check_path) {
                if !warned_unsupported.contains(check_path)
                    && skipped_unsupported.insert(check_path.to_string())
                {
                    pre_messages.push(ConversionMessage {
                        severity: nle_core::Severity::Info,
                        code: "FCP_SKIPPED_UNSUPPORTED_UNUSED_MEDIA".into(),
                        sequence: None,
                        clip: Some(asset.name.clone()),
                        message: format!(
                            "Skipped unused media asset '{}' because Final Cut Pro rejects its container format during FCPXML import.",
                            asset.name
                        ),
                    });
                }
                continue;
            }
            res.ensure_asset_from_media_asset(asset);
        }
    }

    // 4. Pre-assign <media id="..."> resource IDs for compound, multicam, and referenced nested sequences
    let mut referenced_seq_ids: HashSet<&str> = HashSet::new();
    for seq in &selected {
        for track in seq.video_tracks.iter().chain(seq.audio_tracks.iter()) {
            for clip in &track.clips {
                if clip.source_kind.is_nested_container() && !clip.media_id.is_empty() {
                    referenced_seq_ids.insert(clip.media_id.as_str());
                }
            }
        }
    }
    let media_resource_seqs: Vec<&Sequence> = selected
        .iter()
        .copied()
        .filter(|s| {
            matches!(
                s.kind,
                SequenceKind::CompoundClip | SequenceKind::MulticamClip
            ) || referenced_seq_ids.contains(s.id.as_str())
        })
        .collect();
    for seq in &media_resource_seqs {
        res.register_media_sequence(seq);
    }

    // Order <media> definitions dependencies-first so nested <ref-clip>/<mc-clip> references resolve in single pass
    let ordered_media_seqs = topo_order_sequences(&media_resource_seqs);

    // 5. Render <resources>
    let mut xml = String::new();
    xml.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    xml.push_str("<!DOCTYPE fcpxml>\n");
    xml.push_str("<fcpxml version=\"1.11\">\n");
    xml.push_str("  <resources>\n");

    res.write_formats_xml(&mut xml);
    res.write_assets_xml(&mut xml);

    // Emit compound, nested-sequence, & multicam <media> definitions inside <resources>
    let mut dummy_stats = WriteStats::default();
    for seq in &ordered_media_seqs {
        if let Some(mid) = res.media_seq_ids.get(&seq.id).cloned() {
            if seq.kind == SequenceKind::MulticamClip {
                write_multicam_media_resource(seq, &mid, &res, options, &mut xml, &mut dummy_stats);
            } else {
                xml.push_str(&format!(
                    "    <media id=\"{mid}\" name=\"{}\">\n",
                    xml_escape(&seq.name)
                ));
                write_sequence_element(seq, &res, options, 6, &mut xml, &mut dummy_stats);
                xml.push_str("    </media>\n");
            }
        }
    }

    res.write_effects_xml(&mut xml);
    xml.push_str("  </resources>\n");

    // 6. Render <library><event><project>...</project></event></library>
    let proj_name = options
        .project_name
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or(&project.name);

    xml.push_str("  <library>\n");
    xml.push_str(&format!("    <event name=\"{}\">\n", xml_escape(proj_name)));

    let mut stats = WriteStats {
        used_text_style_ids: std::mem::take(&mut dummy_stats.used_text_style_ids),
        ..WriteStats::default()
    };
    let timeline_seqs: Vec<&Sequence> = selected
        .iter()
        .copied()
        .filter(|s| s.kind == SequenceKind::Timeline)
        .collect();
    let export_timelines = if timeline_seqs.is_empty() {
        selected.clone()
    } else {
        timeline_seqs
    };

    for seq in &export_timelines {
        xml.push_str(&format!(
            "      <project name=\"{}\">\n",
            xml_escape(&seq.name)
        ));
        write_sequence_element(seq, &res, options, 8, &mut xml, &mut stats);
        xml.push_str("      </project>\n");
        stats.sequences_converted += 1;
    }

    // Emit browser <asset-clip> entries inside <event> for unplaced/annotated media so FCP's
    // Event Browser shows the clips along with their editable <note>, <rating>, <keyword>, and <metadata>.
    res.write_event_browser_clips_xml(options, &mut xml);

    xml.push_str("    </event>\n");
    xml.push_str("  </library>\n");
    xml.push_str("</fcpxml>\n");

    nle_core::atomic_write_bytes(output_path, xml.as_bytes())?;

    Ok(ConversionReport {
        output_path: output_path.to_string_lossy().into_owned(),
        source_format: project.source_format,
        target_format: NleFormat::FinalCutPro,
        sequences_converted: stats.sequences_converted,
        video_clips_converted: stats.video_clips_converted,
        audio_clips_converted: stats.audio_clips_converted,
        media_assets_linked: res.assets.len(),
        bins_created: 1,
        markers_written: stats.markers_written,
        grades_attached: stats.grades_attached,
        effect_markers_injected: 0,
        messages: pre_messages,
    })
}


/// Returns true for media container extensions that Final Cut Pro rejects with
/// "Inappropriate file type or format" during FCPXML import (e.g. MPEG Transport Streams `.ts`).
pub(super) fn is_fcp_unsupported_media_ext(path: &str) -> bool {
    let clean = path
        .split('?')
        .next()
        .unwrap_or(path)
        .trim_end_matches('/');
    let Some(ext) = Path::new(clean).extension().and_then(|s| s.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "ts" | "m2ts" | "mts" | "mkv" | "webm" | "flv" | "wmv" | "avi" | "vob" | "ogv" | "ogg" | "opus" | "wma"
    )
}

#[derive(Default)]
pub(super) struct WriteStats {
    pub(super) sequences_converted: usize,
    pub(super) video_clips_converted: usize,
    pub(super) audio_clips_converted: usize,
    pub(super) markers_written: usize,
    pub(super) grades_attached: usize,
    pub(super) used_text_style_ids: HashSet<String>,
}

impl WriteStats {
    pub(super) fn alloc_text_style_id(&mut self, prefix: &str, raw_id: &str) -> String {
        let base = format!("{prefix}_{}", sanitize_xml_id(raw_id));
        if self.used_text_style_ids.insert(base.clone()) {
            return base;
        }
        let mut suffix = 2usize;
        loop {
            let candidate = format!("{base}_{suffix}");
            if self.used_text_style_ids.insert(candidate.clone()) {
                return candidate;
            }
            suffix += 1;
        }
    }
}

pub(super) fn collect_target_sequences<'a>(
    project: &'a Project,
    options: &ConversionOptions,
) -> Vec<&'a Sequence> {
    let by_id: HashMap<&str, &'a Sequence> = project
        .sequences
        .iter()
        .map(|s| (s.id.as_str(), s))
        .collect();

    let mut chosen: HashSet<&str> = if options.selected_sequence_ids.is_empty() {
        project.sequences.iter().map(|s| s.id.as_str()).collect()
    } else {
        options
            .selected_sequence_ids
            .iter()
            .map(|s| s.as_str())
            .filter(|id| by_id.contains_key(id))
            .collect()
    };

    // Transitive closure for compound/multicam/nested sequences
    let mut queue: Vec<&str> = chosen.iter().copied().collect();
    while let Some(sid) = queue.pop() {
        if let Some(seq) = by_id.get(sid) {
            for track in seq.video_tracks.iter().chain(seq.audio_tracks.iter()) {
                for clip in &track.clips {
                    if clip.source_kind.is_nested_container()
                        && !clip.media_id.is_empty()
                        && by_id.contains_key(clip.media_id.as_str())
                        && chosen.insert(clip.media_id.as_str())
                    {
                        queue.push(clip.media_id.as_str());
                    }
                }
            }
        }
    }

    project
        .sequences
        .iter()
        .filter(|s| chosen.contains(s.id.as_str()))
        .collect()
}


/// Order `<media>` resource sequences dependencies-first (cycle-safe DFS postorder).
pub(super) fn topo_order_sequences<'a>(seqs: &[&'a Sequence]) -> Vec<&'a Sequence> {
    let by_id: HashMap<&str, &'a Sequence> =
        seqs.iter().copied().map(|s| (s.id.as_str(), s)).collect();
    let mut visited: HashSet<&str> = HashSet::new();
    let mut visiting: HashSet<&str> = HashSet::new();
    let mut ordered: Vec<&'a Sequence> = Vec::with_capacity(seqs.len());

    fn visit<'a>(
        seq: &'a Sequence,
        by_id: &HashMap<&str, &'a Sequence>,
        visited: &mut HashSet<&'a str>,
        visiting: &mut HashSet<&'a str>,
        ordered: &mut Vec<&'a Sequence>,
    ) {
        if visited.contains(seq.id.as_str()) || !visiting.insert(seq.id.as_str()) {
            return;
        }
        for track in seq.video_tracks.iter().chain(seq.audio_tracks.iter()) {
            for clip in &track.clips {
                if clip.source_kind != ClipSourceKind::Media
                    && let Some(&dep) = by_id.get(clip.media_id.as_str())
                {
                    visit(dep, by_id, visited, visiting, ordered);
                }
            }
        }
        visiting.remove(seq.id.as_str());
        if visited.insert(seq.id.as_str()) {
            ordered.push(seq);
        }
    }

    for &seq in seqs {
        visit(seq, &by_id, &mut visited, &mut visiting, &mut ordered);
    }
    ordered
}


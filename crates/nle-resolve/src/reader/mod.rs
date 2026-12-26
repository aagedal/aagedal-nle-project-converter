mod effects;
mod markers;
mod media_pool;
mod timeline;
mod transitions;

#[cfg(test)]
mod tests;

use markers::parse_project_xml_state;
use media_pool::parse_media_pool_folders;
use nle_core::{
    CustomMetadataType, MediaAsset, NleError, NleFormat, NleResult, Project, ProjectReader,
    Rational, Sequence, SequenceKind, TrackKind,
};
use roxmltree::{Document, Node, ParsingOptions};
use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::BufReader;
use std::path::Path;
use timeline::{parse_resolve_subtitle_tracks, parse_resolve_tracks};
use zip::ZipArchive;

const SAFE_XML_OPTIONS: ParsingOptions = ParsingOptions {
    allow_dtd: false,
    nodes_limit: 4_000_000,
};

fn prepare_resolve_xml_safe(raw: &str) -> Option<String> {
    let sanitized = sanitize_resolve_xml(raw);
    nle_core::strip_safe_xml_doctype(&sanitized)
        .ok()
        .map(std::borrow::Cow::into_owned)
}

fn parse_resolve_xml_safe(xml: &str) -> Option<Document<'_>> {
    Document::parse_with_options(xml, SAFE_XML_OPTIONS).ok()
}

pub struct ResolveReader;

impl ProjectReader for ResolveReader {
    fn format(&self) -> NleFormat {
        NleFormat::DaVinciResolve
    }

    fn read_file(&self, path: &Path) -> NleResult<Project> {
        read_drp_file(path)
    }
}

/// Read a DaVinci Resolve `.drp` ZIP project archive directly into our canonical `Project` IR.
/// Enables inspecting Resolve projects and exporting Resolve → FCPXML / OTIO / FCP7 XML / `.prproj`.
pub fn read_drp_file(path: &Path) -> NleResult<Project> {
    const MAX_DRP_ENTRIES: usize = 100_000;
    const MAX_DRP_ENTRY_BYTES: usize = 128 * 1024 * 1024;
    const MAX_DRP_TOTAL_BYTES: usize = 512 * 1024 * 1024;

    let file = BufReader::new(File::open(path)?);
    let mut archive = ZipArchive::new(file).map_err(|e| NleError::Archive(e.to_string()))?;
    if archive.len() > MAX_DRP_ENTRIES {
        return Err(NleError::Archive(format!(
            ".drp archive contains too many entries ({})",
            archive.len()
        )));
    }

    let mut members: BTreeMap<String, String> = BTreeMap::new();
    let mut total_bytes = 0usize;
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| NleError::Archive(e.to_string()))?;
        let name = entry.name();
        let needed = name == "project.xml"
            || (name.starts_with("MediaPool/") && name.ends_with("MpFolder.xml"))
            || (name.starts_with("SeqContainer/") && name.ends_with(".xml"));
        if !needed {
            continue;
        }
        let name_owned = name.to_string();
        let remaining = MAX_DRP_TOTAL_BYTES.saturating_sub(total_bytes);
        let entry_limit = remaining.min(MAX_DRP_ENTRY_BYTES);
        let text = nle_core::read_to_string_bounded(&mut entry, entry_limit, &name_owned)?;
        total_bytes = total_bytes.saturating_add(text.len());
        members.insert(name_owned, text);
    }

    if members.is_empty() {
        return Err(NleError::InvalidFormat(format!(
            "'{}' is not a valid DaVinci Resolve project archive (missing project.xml)",
            path.display()
        )));
    }

    let fallback_name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Resolve Project")
        .to_string();

    let project_name = members
        .get("project.xml")
        .and_then(|xml| extract_simple_tag(xml, "ProjectName"))
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback_name);

    let mut proj_state = members
        .get("project.xml")
        .map(|xml| parse_project_xml_state(xml))
        .unwrap_or_default();

    let mut mp_data = parse_media_pool_folders(&members, &mut proj_state);

    let seq_dims_by_id: HashMap<String, (u32, u32)> = mp_data
        .seq_meta_by_id
        .iter()
        .map(|(id, m)| (id.clone(), (m.width, m.height)))
        .collect();

    let mut sequences = Vec::new();
    // Reversed nested/compound/multicam clips need the referenced inner sequence's duration
    // (which may appear later in `SeqContainer/*.xml`) to invert Resolve's from-end `<In>`.
    // Tuple: (seq_idx, is_video, track_idx, clip_idx, scaled_in_frames, source_dur_frames)
    let mut pending_nested_reversals: Vec<(usize, bool, usize, usize, i64, i64)> = Vec::new();
    for (member_name, xml) in &members {
        if !member_name.starts_with("SeqContainer/") {
            continue;
        }
        let Some(sanitized) = prepare_resolve_xml_safe(xml) else {
            continue;
        };
        let Some(doc) = parse_resolve_xml_safe(&sanitized) else {
            continue;
        };
        let root = doc.root_element();
        let seq_id = root
            .descendants()
            .find(|n| n.has_tag_name("Sequence"))
            .and_then(|n| n.text())
            .map(|s| s.to_string())
            .unwrap_or_else(|| {
                let container_id = root.attribute("DbId").unwrap_or("seq");
                mp_data
                    .container_to_seq_id
                    .get(container_id)
                    .cloned()
                    .unwrap_or_else(|| container_id.to_string())
            });
        let meta = mp_data.seq_meta_by_id.get(&seq_id);
        let seq_name = meta
            .map(|m| m.name.clone())
            .unwrap_or_else(|| format!("Timeline {}", sequences.len() + 1));
        let seq_kind = meta.map(|m| m.kind).unwrap_or(SequenceKind::Timeline);
        let width = meta.map(|m| m.width).unwrap_or(1920);
        let height = meta.map(|m| m.height).unwrap_or(1080);
        let fps = meta.map(|m| m.fps).unwrap_or(Rational::FPS_25);
        let start_tc_frame = meta.map(|m| m.start_tc_frame).unwrap_or(0);

        let seq_idx = sequences.len();
        let video_tracks = parse_resolve_tracks(
            root,
            "VideoTrackVec",
            TrackKind::Video,
            width,
            height,
            fps,
            start_tc_frame,
            &mp_data.mp_container_by_id,
            &seq_dims_by_id,
            &proj_state.clip_markers_by_id,
            &proj_state.clip_color_by_id,
            &mut mp_data.media_assets,
            seq_idx,
            &mut pending_nested_reversals,
        );
        let mut audio_tracks = parse_resolve_tracks(
            root,
            "AudioTrackVec",
            TrackKind::Audio,
            width,
            height,
            fps,
            start_tc_frame,
            &mp_data.mp_container_by_id,
            &seq_dims_by_id,
            &proj_state.clip_markers_by_id,
            &proj_state.clip_color_by_id,
            &mut mp_data.media_assets,
            seq_idx,
            &mut pending_nested_reversals,
        );

        let mut audio_buses = Vec::new();
        if let Some(fl) = meta.and_then(|m| m.fairlight.as_ref()) {
            audio_buses = fl.buses.clone();
            for (idx, tr) in audio_tracks.iter_mut().enumerate() {
                if let Some(&ch) = fl.track_channels.get(&idx) {
                    // Preserve explicit Adaptive multi-channel `<SubType>` widths (e.g. 4ch/10ch/12ch/16ch)
                    // when Fairlight reports fallback Stereo (2) because Fairlight FlexBus doesn't distinguish them.
                    let keep_adaptive_subtype = tr.audio_channels > 2
                        && tr.audio_channels != 6
                        && tr.audio_channels != 8
                        && ch == 2;
                    if !keep_adaptive_subtype {
                        tr.audio_channels = ch;
                    }
                }
                if let Some(bus_id) = fl.track_bus_ids.get(&idx) {
                    tr.output_bus_id = Some(bus_id.clone());
                }
                if let Some(extras) = fl.track_extra_bus_ids.get(&idx) {
                    tr.extra_output_bus_ids = extras.clone();
                }
                if let Some(sends) = fl.track_send_bus_ids.get(&idx) {
                    tr.send_bus_ids = sends.clone();
                }
            }
        }

        let subtitle_tracks = parse_resolve_subtitle_tracks(root, start_tc_frame);

        let dur = video_tracks
            .iter()
            .chain(audio_tracks.iter())
            .flat_map(|t| t.clips.iter())
            .map(|c| c.end_frame)
            .chain(
                subtitle_tracks
                    .iter()
                    .flat_map(|t| t.cues.iter())
                    .map(|c| c.end_frame),
            )
            .max()
            .unwrap_or(0);

        let markers = proj_state
            .seq_markers_by_id
            .remove(&seq_id)
            .unwrap_or_default();

        let mut seq = Sequence {
            id: seq_id,
            name: seq_name,
            kind: seq_kind,
            width,
            height,
            frame_rate: fps,
            duration_frames: dur,
            start_tc_frame,
            mark_in: meta.and_then(|m| m.mark_in),
            mark_out: meta.and_then(|m| m.mark_out),
            video_tracks,
            audio_tracks,
            subtitle_tracks,
            audio_buses,
            markers,
            metadata: BTreeMap::new(),
        };
        if let Some(m) = meta {
            seq.set_drop_frame(m.drop_frame);
            seq.set_interlaced(m.interlaced);
        }
        sequences.push(seq);
    }

    if !pending_nested_reversals.is_empty() {
        let seq_dur_by_id: HashMap<String, i64> = sequences
            .iter()
            .map(|s| (s.id.clone(), s.duration_frames))
            .collect();
        for (seq_idx, is_video, track_idx, clip_idx, scaled_in, s_dur) in pending_nested_reversals {
            if let Some(seq) = sequences.get_mut(seq_idx) {
                let tracks = if is_video {
                    &mut seq.video_tracks
                } else {
                    &mut seq.audio_tracks
                };
                if let Some(clip) = tracks
                    .get_mut(track_idx)
                    .and_then(|t| t.clips.get_mut(clip_idx))
                    && let Some(&inner_dur) = seq_dur_by_id.get(&clip.media_id)
                    && inner_dur > 0
                {
                    let s_out = inner_dur.saturating_sub(scaled_in).max(s_dur);
                    let s_in = s_out.saturating_sub(s_dur).max(0);
                    clip.source_in_frame = s_in;
                    clip.source_out_frame = s_out;
                }
            }
        }
    }

    let (custom_metadata_schema, custom_metadata_types) =
        infer_custom_metadata_schema_and_types(&mp_data.media_assets);

    let color_config = members
        .get("project.xml")
        .map(|xml| crate::state::read_project_color_config(xml))
        .unwrap_or_default();

    let mut project = Project {
        name: project_name,
        source_format: NleFormat::DaVinciResolve,
        source_path: Some(path.to_string_lossy().into_owned()),
        color_config,
        scale_to_frame_size: true,
        bins: mp_data.bins,
        media_assets: mp_data.media_assets.into_values().collect(),
        sequences,
        metadata: BTreeMap::new(),
        custom_metadata_schema,
        custom_metadata_types,
    };
    if let Some(idx) = proj_state.current_timeline_index
        && idx >= 0
        && let Some(handle_id) = proj_state.timeline_handles.get(idx as usize)
        && let Some(active_seq_id) = mp_data.timeline_handle_to_seq_id.get(handle_id)
        && project.sequences.iter().any(|s| &s.id == active_seq_id)
    {
        project.set_active_sequence_id(Some(active_seq_id));
        project.set_open_sequence_ids(std::slice::from_ref(active_seq_id));
    }
    Ok(project)
}

fn infer_custom_metadata_schema_and_types(
    media_assets: &BTreeMap<String, MediaAsset>,
) -> (
    BTreeMap<String, String>,
    BTreeMap<String, CustomMetadataType>,
) {
    let mut custom_metadata_schema = BTreeMap::new();
    let mut custom_values_by_key: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    for asset in media_assets.values() {
        for (key, val) in &asset.custom_metadata {
            custom_metadata_schema
                .entry(key.clone())
                .or_insert_with(|| key.replace(['.', '_'], " "));
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                custom_values_by_key
                    .entry(key.clone())
                    .or_default()
                    .push(trimmed);
            }
        }
    }
    let mut custom_metadata_types = BTreeMap::new();
    for (key, vals) in custom_values_by_key {
        if vals.is_empty() {
            continue;
        }
        if vals
            .iter()
            .all(|v| v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("false"))
        {
            custom_metadata_types.insert(key, CustomMetadataType::Boolean);
        } else if vals.iter().all(|v| v.parse::<i64>().is_ok()) {
            custom_metadata_types.insert(key, CustomMetadataType::Integer);
        } else if vals
            .iter()
            .all(|v| v.parse::<f64>().is_ok_and(|f| f.is_finite()))
            && vals.iter().any(|v| v.contains('.'))
        {
            custom_metadata_types.insert(key, CustomMetadataType::Real);
        }
    }
    (custom_metadata_schema, custom_metadata_types)
}

fn sanitize_resolve_xml(xml: &str) -> String {
    xml.replace("<ListMgt::", "<ListMgt__")
        .replace("</ListMgt::", "</ListMgt__")
        .replace("<Gallery::", "<Gallery__")
        .replace("</Gallery::", "</Gallery__")
}

fn extract_simple_tag(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let s = xml.find(&open)? + open.len();
    let e = xml[s..].find(&close)?;
    let raw = &xml[s..s + e];
    Some(
        raw.replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&apos;", "'")
            .replace("&amp;", "&"),
    )
}

fn child_text(node: Node<'_, '_>, tag: &str) -> Option<String> {
    node.children()
        .find(|n| n.has_tag_name(tag))
        .and_then(|n| n.text())
        .map(|s| s.to_string())
}

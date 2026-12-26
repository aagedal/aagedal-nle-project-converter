use super::bplist::{PlistValue, parse_bplist_nskeyed};
use super::color::{parse_video_format_name, parse_video_props};
use super::graph::{
    BundleAsset, BundleContainerDef, EventGraph, EventReadResult, extract_fcp_metadata_dict,
    parse_fcp_range,
};
use super::timeline::{BundleTrackBuilder, extract_bundle_markers, walk_bundle_spine_items};
use crate::fcpxml::time::FcpTime;
use nle_core::{
    Marker, MarkerScope, MediaKind, NleResult, Rational, Sequence, SequenceKind, Track, TrackKind,
};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::Path;
use uuid::Uuid;

pub(super) fn read_event_assets_and_containers(
    event_db_path: &Path,
    event_dir: &Path,
    role_map: &HashMap<String, String>,
) -> NleResult<EventReadResult> {
    let graph = EventGraph::load(event_db_path)?;

    // Map md5Seed -> resolved path & FFMediaRep metadata (e.g. com.apple.proapps.cameraName, IPTC StarRating)
    let mut rep_paths: HashMap<String, String> = HashMap::new();
    let mut proxy_rep_paths: HashMap<String, String> = HashMap::new();
    let mut meta_by_media_id: HashMap<String, BTreeMap<String, String>> = HashMap::new();
    for node in graph.nodes.values() {
        if node.ztype != "FFMediaRep" {
            continue;
        }
        let Some(pl) = &node.plist else {
            continue;
        };
        let Some(md5) = pl.get("md5Seed").and_then(PlistValue::as_str) else {
            continue;
        };
        if let Some(md) = pl.get("metadata") {
            extract_fcp_metadata_dict(md, meta_by_media_id.entry(md5.to_string()).or_default());
        }
        let rep_type = pl.get("repType").and_then(PlistValue::as_str).unwrap_or("");
        let is_original = rep_type == "originalMediaRep" || rep_type.is_empty();
        let is_proxy = rep_type == "proxyMediaRep";

        if let Some(rel) = pl
            .get("projectRelativePath")
            .and_then(PlistValue::as_str)
            .filter(|s| !s.trim().is_empty())
        {
            let full = event_dir.join(rel);
            let full_str = full.to_string_lossy().into_owned();
            if is_proxy {
                proxy_rep_paths.insert(md5.to_string(), full_str);
            } else if is_original || !rep_paths.contains_key(md5) {
                rep_paths.insert(md5.to_string(), full_str);
            }
        }
    }

    let resolve_child_media_rep = |asset_pk: i64, relation: &str| -> Option<String> {
        for rep_pk in graph.named_child_items(asset_pk, relation) {
            let Some(rep_node) = graph.nodes.get(&rep_pk) else {
                continue;
            };
            if rep_node.ztype != "FFMediaRep" {
                continue;
            }
            if let Some(rel) = rep_node
                .plist
                .as_ref()
                .and_then(|p| p.get("projectRelativePath"))
                .and_then(PlistValue::as_str)
                .filter(|s| !s.trim().is_empty())
            {
                return Some(event_dir.join(rel).to_string_lossy().into_owned());
            }
        }
        None
    };

    // Map lowercased event keyword names to their original display casing from FFMediaEventKeyword.
    let mut keyword_casing: HashMap<String, String> = HashMap::new();
    for node in graph.nodes.values() {
        if node.ztype == "FFMediaEventKeyword"
            && let Some(kw) = node
                .plist
                .as_ref()
                .and_then(|p| p.get("name"))
                .and_then(PlistValue::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        {
            keyword_casing
                .entry(kw.to_ascii_lowercase())
                .or_insert_with(|| kw.to_string());
        }
    }

    // Collect videoProps, user-editable clip metadata, source clip markers (FFAnchoredTimeMarker),
    // Favorite/Rejected ratings (FFAnchoredFavoriteMarker), Keywords (FFAnchoredKeywordMarker),
    // and selection In/Out ranges (FFAnchoredSelectionMarker) from FFAnchoredCollection nodes.
    let mut props_by_name: HashMap<String, (u32, u32, Rational, Option<String>)> = HashMap::new();
    let mut markers_by_media_id: HashMap<String, Vec<Marker>> = HashMap::new();
    let mut marks_by_media_id: HashMap<String, (Option<i64>, Option<i64>)> = HashMap::new();
    let mut referenced_media_ids: Vec<String> = Vec::new();
    for node in graph.nodes.values() {
        if node.ztype == "FFAssetRef"
            && let Some(mid) = node
                .plist
                .as_ref()
                .and_then(|p| p.get("mediaIdentifier"))
                .and_then(PlistValue::as_str)
                .filter(|s| !s.is_empty())
            && !referenced_media_ids.iter().any(|existing| existing == mid)
        {
            referenced_media_ids.push(mid.to_string());
        }
        if node.ztype != "FFAnchoredCollection" {
            continue;
        }
        let Some(pl) = &node.plist else {
            continue;
        };
        if pl
            .get("isProject")
            .and_then(PlistValue::as_bool)
            .unwrap_or(false)
            || pl
                .get("isMultiAngle")
                .and_then(PlistValue::as_bool)
                .unwrap_or(false)
        {
            continue;
        }
        let mut clip_fps = Rational::FPS_25;
        if let Some(vp) = pl.get("videoProps")
            && let Some(parsed) = parse_video_props(vp)
        {
            clip_fps = parsed.2;
            if let Some(name) = pl.get("displayName").and_then(PlistValue::as_str) {
                props_by_name.insert(name.to_string(), parsed);
            }
        }

        // Trace containedItems -> FFAnchoredMediaComponent -> media -> FFAssetRef (mediaIdentifier)
        let mut linked_media_ids: Vec<String> = Vec::new();
        let mut clip_origin: Option<FcpTime> = None;
        let mut clip_dur: Option<FcpTime> = None;
        for comp_pk in graph.named_child_items(node.pk, "containedItems") {
            if clip_origin.is_none()
                && let Some(cnode) = graph.nodes.get(&comp_pk)
                && let Some((s, d)) = cnode
                    .plist
                    .as_ref()
                    .and_then(|p| p.get("clippedRange"))
                    .and_then(PlistValue::as_str)
                    .and_then(parse_fcp_range)
            {
                clip_origin = Some(s);
                clip_dur = Some(d);
            }
            for media_pk in graph.named_child_items(comp_pk, "media") {
                if let Some(mnode) = graph.nodes.get(&media_pk)
                    && let Some(mid) = mnode
                        .plist
                        .as_ref()
                        .and_then(|p| p.get("mediaIdentifier").or_else(|| p.get("md5String")))
                        .and_then(PlistValue::as_str)
                        .filter(|s| !s.is_empty())
                    && !linked_media_ids.iter().any(|x| x == mid)
                {
                    linked_media_ids.push(mid.to_string());
                }
            }
        }
        if linked_media_ids.is_empty() {
            continue;
        }

        let origin = clip_origin
            .or_else(|| {
                pl.get("unclippedStart")
                    .and_then(PlistValue::as_str)
                    .and_then(FcpTime::parse)
            })
            .unwrap_or(FcpTime::ZERO);

        let mut extracted = BTreeMap::new();
        if let Some(md) = pl.get("metadata") {
            extract_fcp_metadata_dict(md, &mut extracted);
        }

        // Extract anchored source clip markers, ratings, keywords, and selection marks.
        let mut clip_markers: Vec<Marker> = Vec::new();
        extract_bundle_markers(
            &graph,
            node.pk,
            origin,
            FcpTime::ZERO,
            clip_fps,
            MarkerScope::Clip,
            &mut clip_markers,
        );
        let mut has_favorite = false;
        let mut has_reject = false;
        let mut clip_keywords: Vec<String> = Vec::new();
        let mut clip_selection: Option<(Option<i64>, Option<i64>)> = None;
        let clip_dur_frames = clip_dur
            .map(|d| d.to_frames(clip_fps).max(0))
            .unwrap_or(0);

        for apk in graph.named_child_items(node.pk, "anchoredItems") {
            let Some(anode) = graph.nodes.get(&apk) else {
                continue;
            };
            let Some(apl) = &anode.plist else {
                continue;
            };
            match anode.ztype.as_str() {
                "FFAnchoredFavoriteMarker" => {
                    let cat = apl
                        .get("metadata")
                        .and_then(|m| m.get("category"))
                        .and_then(PlistValue::as_str)
                        .or_else(|| apl.get("displayName").and_then(PlistValue::as_str))
                        .unwrap_or("")
                        .trim()
                        .to_ascii_lowercase();
                    if cat == "favorite" {
                        has_favorite = true;
                    } else if cat == "reject" || cat == "rejected" {
                        has_reject = true;
                    }
                }
                "FFAnchoredKeywordMarker" => {
                    if let Some(kws) = apl
                        .get("metadata")
                        .and_then(|m| m.get("keywords"))
                        .and_then(PlistValue::as_array)
                    {
                        for kw_val in kws {
                            if let Some(raw_kw) = kw_val.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                                let display_kw = keyword_casing
                                    .get(&raw_kw.to_ascii_lowercase())
                                    .cloned()
                                    .unwrap_or_else(|| raw_kw.to_string());
                                if !clip_keywords
                                    .iter()
                                    .any(|k| k.eq_ignore_ascii_case(&display_kw))
                                {
                                    clip_keywords.push(display_kw);
                                }
                            }
                        }
                    }
                }
                "FFAnchoredSelectionMarker" => {
                    if let Some(dur_t) = apl
                        .get("duration")
                        .and_then(PlistValue::as_str)
                        .and_then(FcpTime::parse)
                    {
                        let sel_start = apl
                            .get("anchorPair")
                            .and_then(PlistValue::as_str)
                            .and_then(parse_fcp_range)
                            .map(|(_, parent_anchor)| parent_anchor)
                            .unwrap_or(origin);
                        let mi = (sel_start - origin).to_frames(clip_fps).max(0);
                        let sel_dur = dur_t.to_frames(clip_fps).max(0);
                        let mo = mi + sel_dur;
                        let is_full_clip = mi == 0
                            && (clip_dur_frames == 0 || (mo - clip_dur_frames).abs() <= 1);
                        if sel_dur > 0 && !is_full_clip {
                            clip_selection = Some((Some(mi), Some(mo)));
                        }
                    }
                }
                _ => {}
            }
        }

        if has_favorite {
            extracted
                .entry("Good Take".to_string())
                .or_insert_with(|| "true".to_string());
        }
        if has_reject && !has_favorite {
            extracted
                .entry("Hide".to_string())
                .or_insert_with(|| "true".to_string());
        }
        if !clip_keywords.is_empty() {
            extracted
                .entry("Keywords".to_string())
                .or_insert_with(|| clip_keywords.join(", "));
        }

        for mid in linked_media_ids {
            if !extracted.is_empty() {
                let entry = meta_by_media_id.entry(mid.clone()).or_default();
                for (k, v) in &extracted {
                    if k == "Keywords" {
                        let existing = entry.entry(k.clone()).or_default();
                        for kw in v.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                            if !existing
                                .split(',')
                                .any(|e| e.trim().eq_ignore_ascii_case(kw))
                            {
                                if !existing.is_empty() {
                                    existing.push_str(", ");
                                }
                                existing.push_str(kw);
                            }
                        }
                    } else {
                        entry.entry(k.clone()).or_insert_with(|| v.clone());
                    }
                }
            }
            if !clip_markers.is_empty() {
                let entry = markers_by_media_id.entry(mid.clone()).or_default();
                for m in &clip_markers {
                    let dup = entry
                        .iter()
                        .any(|e| e.frame == m.frame && e.name == m.name && e.comment == m.comment);
                    if !dup {
                        entry.push(m.clone());
                    }
                }
            }
            if let Some(sel) = clip_selection {
                marks_by_media_id.entry(mid).or_insert(sel);
            }
        }
    }

    let mut out = Vec::new();
    let mut asset_pks: Vec<i64> = graph
        .nodes
        .values()
        .filter(|n| n.ztype == "FFAsset")
        .map(|n| n.pk)
        .collect();
    asset_pks.sort();

    // Lazily scan `Original Media/` at most once per event instead of per asset.
    let mut original_media_by_stem: Option<HashMap<String, String>> = None;

    for pk in asset_pks {
        let node = &graph.nodes[&pk];
        let Some(pl) = &node.plist else {
            continue;
        };
        let id = pl
            .get("mediaIdentifier")
            .or_else(|| pl.get("md5String"))
            .and_then(PlistValue::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or(&node.zident)
            .to_string();
        if id.is_empty() {
            continue;
        }
        let name = pl
            .get("displayName")
            .and_then(PlistValue::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or(&id)
            .to_string();

        let proxy_path = resolve_child_media_rep(pk, "proxyMediaRep")
            .or_else(|| proxy_rep_paths.get(&id).cloned());

        let path = resolve_child_media_rep(pk, "originalMediaRep")
            .or_else(|| rep_paths.get(&id).cloned())
            .or_else(|| {
                // Fallback: look in Original Media/ for a file whose stem matches displayName
                let cache = original_media_by_stem
                    .get_or_insert_with(|| index_original_media_stems(event_dir));
                cache.get(&name).cloned()
            })
            .or_else(|| proxy_path.clone())
            .unwrap_or_default();

        let (start, duration) = pl
            .get("mediaRange")
            .and_then(PlistValue::as_str)
            .and_then(parse_fcp_range)
            .unwrap_or((FcpTime::ZERO, FcpTime::ZERO));

        let has_audio = pl
            .get("hasAudio")
            .and_then(PlistValue::as_bool)
            .unwrap_or(false);
        let audio_sources = pl
            .get("audioSourceCount")
            .and_then(PlistValue::as_i64)
            .unwrap_or(if has_audio { 1 } else { 0 })
            .clamp(0, 64) as u32;
        let audio_sample_rate = pl
            .get("audioSampleRate")
            .and_then(PlistValue::as_f64)
            .map(|r| r.round() as u32)
            .unwrap_or(if has_audio { 48_000 } else { 0 });

        // Count channels and per-stream widths across audioSourceDict if present (a1, a2, ...)
        let mut total_audio_ch = 0u32;
        let mut audio_stream_channels: Vec<u32> = Vec::new();
        if let Some(asd) = pl.get("audioSourceDict").and_then(PlistValue::as_dict) {
            let mut entries: Vec<(u32, &str, u32)> = asd
                .iter()
                .map(|(k, src_val)| {
                    let ord = k
                        .strip_prefix('a')
                        .and_then(|n| n.parse::<u32>().ok())
                        .unwrap_or(u32::MAX);
                    let ch = src_val
                        .get("FFMediaAudioSourceChannelCountKey")
                        .and_then(PlistValue::as_i64)
                        .unwrap_or(1)
                        .clamp(1, 64) as u32;
                    (ord, k.as_str(), ch)
                })
                .collect();
            entries.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(b.1)));
            for (_, _, ch) in entries.into_iter().take(64) {
                total_audio_ch = total_audio_ch.saturating_add(ch).min(64);
                audio_stream_channels.push(ch);
            }
        }
        let per_source_ch = pl
            .get("audioChannelCount")
            .and_then(PlistValue::as_i64)
            .filter(|&c| c > 0)
            .map(|c| c.clamp(1, 64) as u32);
        let audio_channels = if !has_audio {
            0
        } else if total_audio_ch > 0 {
            total_audio_ch.min(64)
        } else if let Some(ch) = per_source_ch {
            let srcs = audio_sources.clamp(1, 64);
            audio_stream_channels = vec![ch; srcs as usize];
            ch.saturating_mul(srcs).min(64)
        } else {
            let ch = audio_sources.clamp(2, 64);
            audio_stream_channels = vec![ch];
            ch
        };

        let fmt_name = pl
            .get("videoFormatName")
            .and_then(PlistValue::as_str)
            .unwrap_or("");
        let (width, height, fps, color_space) = parse_video_format_name(fmt_name)
            .or_else(|| props_by_name.get(&name).cloned())
            .unwrap_or((1920, 1080, Rational::FPS_25, None));
        let pixel_aspect_ratio = match (width, height) {
            // Standard broadcast HD anamorphic 16:9 raster formats (AVC-Intra 50 / HDV / DVCPRO HD)
            (1440, 1080) | (960, 720) if fmt_name.contains("1440x1080") || fmt_name.contains("960x720") || path.to_ascii_lowercase().ends_with(".mxf") => {
                Some(4.0 / 3.0)
            }
            (1280, 1080) if fmt_name.contains("1280x1080") || path.to_ascii_lowercase().ends_with(".mxf") => {
                Some(1.5)
            }
            _ => None,
        };

        let is_image_ext = Path::new(&path)
            .extension()
            .and_then(|s| s.to_str())
            .map(|ext| {
                matches!(
                    ext.to_ascii_lowercase().as_str(),
                    "png"
                        | "jpg"
                        | "jpeg"
                        | "tif"
                        | "tiff"
                        | "psd"
                        | "bmp"
                        | "webp"
                        | "heic"
                        | "exr"
                )
            })
            .unwrap_or(false);
        let is_audio_only_ext = Path::new(&path)
            .extension()
            .and_then(|s| s.to_str())
            .map(|ext| {
                matches!(
                    ext.to_ascii_lowercase().as_str(),
                    "wav" | "aif" | "aiff" | "mp3" | "m4a" | "aac" | "flac" | "ogg"
                )
            })
            .unwrap_or(false);

        let has_video = !is_audio_only_ext;
        let media_kind = if is_image_ext || (has_video && duration == FcpTime::ZERO && !has_audio) {
            MediaKind::Image
        } else if has_video {
            MediaKind::Video
        } else if has_audio {
            MediaKind::Audio
        } else {
            MediaKind::Unknown
        };

        let mut asset_meta = BTreeMap::new();
        if let Some(ev_meta) = meta_by_media_id.get(&id) {
            asset_meta.extend(ev_meta.clone());
        }
        if let Some(md) = pl.get("metadata") {
            extract_fcp_metadata_dict(md, &mut asset_meta);
        }
        extract_fcp_metadata_dict(pl, &mut asset_meta);

        let mut asset_markers = markers_by_media_id.get(&id).cloned().unwrap_or_default();
        asset_markers.sort_by_key(|m| m.frame);
        let (asset_mark_in, asset_mark_out) =
            marks_by_media_id.get(&id).copied().unwrap_or((None, None));

        out.push(BundleAsset {
            id,
            name,
            path,
            proxy_path,
            media_kind,
            has_video,
            has_audio,
            width,
            height,
            fps,
            start,
            duration,
            audio_channels,
            audio_stream_channels,
            audio_sample_rate,
            color_space,
            pixel_aspect_ratio,
            mark_in: asset_mark_in,
            mark_out: asset_mark_out,
            markers: asset_markers,
            metadata: asset_meta,
        });
    }

    let local_assets: HashMap<String, BundleAsset> =
        out.iter().map(|a| (a.id.clone(), a.clone())).collect();
    let containers = extract_graph_container_defs(&graph, None, &local_assets, role_map);

    Ok(EventReadResult {
        assets: out,
        containers,
        meta_by_media_id,
        markers_by_media_id,
        marks_by_media_id,
        referenced_media_ids,
    })
}

pub(super) fn read_standalone_subdir_containers(
    db_path: &Path,
    fallback_name: &str,
    assets_by_id: &HashMap<String, BundleAsset>,
    role_map: &HashMap<String, String>,
) -> NleResult<Vec<(Vec<String>, BundleContainerDef)>> {
    let graph = EventGraph::load(db_path)?;
    // Skip regular project timelines (`isProject == true`) here; those are read in pass 2.
    let has_project_root = graph.nodes.values().any(|n| {
        n.ztype == "FFAnchoredCollection"
            && n.plist
                .as_ref()
                .and_then(|p| p.get("isProject"))
                .and_then(PlistValue::as_bool)
                .unwrap_or(false)
    });
    if has_project_root {
        return Ok(Vec::new());
    }
    Ok(extract_graph_container_defs(
        &graph,
        Some(fallback_name),
        assets_by_id,
        role_map,
    ))
}

/// Discover compound clip (`SequenceKind::CompoundClip`) and multicam clip
/// (`SequenceKind::MulticamClip`) definitions inside a CoreData `EventGraph`.
pub(super) fn extract_graph_container_defs(
    graph: &EventGraph,
    fallback_name: Option<&str>,
    assets_by_id: &HashMap<String, BundleAsset>,
    role_map: &HashMap<String, String>,
) -> Vec<(Vec<String>, BundleContainerDef)> {
    let mut defs: Vec<(Vec<String>, BundleContainerDef)> = Vec::new();
    let mut consumed_pks: HashSet<i64> = HashSet::new();

    // Map any FFAnchoredCollection PK -> parent FFAnchoredSequence identifiers (if wrapped)
    let mut parent_seq_keys: HashMap<i64, Vec<String>> = HashMap::new();
    let mut parent_seq_names: HashMap<i64, String> = HashMap::new();
    for node in graph.nodes.values() {
        if matches!(
            node.ztype.as_str(),
            "FFAnchoredSequence" | "FFCompoundClip" | "FFMulticamMedia" | "FFMediaEventProject"
        ) {
            let mut keys = Vec::new();
            if !node.zident.is_empty() {
                keys.push(node.zident.clone());
            }
            if let Some(mid) = node
                .plist
                .as_ref()
                .and_then(|p| p.get("mediaIdentifier").or_else(|| p.get("uid")))
                .and_then(PlistValue::as_str)
                .filter(|s| !s.is_empty())
            {
                keys.push(mid.to_string());
            }
            let pname = node
                .plist
                .as_ref()
                .and_then(|p| p.get("displayName"))
                .and_then(PlistValue::as_str)
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string());

            for rel in [
                "primaryObject",
                "anchoredCollection",
                "rootCollection",
                "sequence",
                "containedItems",
            ] {
                for cpk in graph.named_child_items(node.pk, rel) {
                    parent_seq_keys.entry(cpk).or_default().extend(keys.clone());
                    if let Some(ref pn) = pname {
                        parent_seq_names.entry(cpk).or_insert_with(|| pn.clone());
                    }
                }
            }
            if let Some(direct) = graph.children.get(&node.pk) {
                for &cpk in direct {
                    if graph
                        .nodes
                        .get(&cpk)
                        .is_some_and(|n| n.ztype == "FFAnchoredCollection")
                    {
                        parent_seq_keys.entry(cpk).or_default().extend(keys.clone());
                        if let Some(ref pn) = pname {
                            parent_seq_names.entry(cpk).or_insert_with(|| pn.clone());
                        }
                    }
                }
            }
        }
    }

    let mut all_pks: Vec<i64> = graph.nodes.keys().copied().collect();
    all_pks.sort();

    // Pass 1: Multicam definitions:
    // - Real FCP 11: FFAnchoredCollection with `isMultiAngle == true`, containing an
    //   FFAnchoredGapGeneratorComponent whose `anchoredItems` are per-angle FFAnchoredCollection
    //   spines (`isSpine == true`, `anchoredLane = 1, 2, ...`, `angleID = "..."`).
    // - Legacy/synthetic: FFMulticamMedia / FFAnchoredMulticam / FFAnchoredCollection with
    //   `angles` or `FFAnchoredAngle` children.
    for &pk in &all_pks {
        let Some(node) = graph.nodes.get(&pk) else {
            continue;
        };
        let is_project = node
            .plist
            .as_ref()
            .and_then(|p| p.get("isProject"))
            .and_then(PlistValue::as_bool)
            .unwrap_or(false);
        if is_project {
            continue;
        }
        let is_multi_angle = node
            .plist
            .as_ref()
            .and_then(|p| p.get("isMultiAngle"))
            .and_then(PlistValue::as_bool)
            .unwrap_or(false);
        let mut angle_entries: Vec<(i64, Option<FcpTime>)> = graph
            .named_child_items(pk, "angles")
            .into_iter()
            .map(|apk| (apk, None))
            .collect();
        let mut gap_pks_to_consume: Vec<i64> = Vec::new();
        for cpk in graph.named_child_items(pk, "containedItems") {
            let Some(cnode) = graph.nodes.get(&cpk) else {
                continue;
            };
            if cnode.ztype == "FFAnchoredAngle" && !angle_entries.iter().any(|(a, _)| *a == cpk) {
                angle_entries.push((cpk, None));
            } else if is_multi_angle && cnode.ztype == "FFAnchoredGapGeneratorComponent" {
                gap_pks_to_consume.push(cpk);
                let gap_start = cnode
                    .plist
                    .as_ref()
                    .and_then(|p| p.get("clippedRange"))
                    .and_then(PlistValue::as_str)
                    .and_then(parse_fcp_range)
                    .map(|(s, _)| s)
                    .unwrap_or(FcpTime::ZERO);
                let mut lane_angles: Vec<(i64, i64, Option<FcpTime>)> = Vec::new();
                for apk in graph.named_child_items(cpk, "anchoredItems") {
                    let Some(anode) = graph.nodes.get(&apk) else {
                        continue;
                    };
                    if anode.ztype != "FFAnchoredCollection" {
                        continue;
                    }
                    let apl = anode.plist.as_ref();
                    let lane = apl
                        .and_then(|p| p.get("anchoredLane"))
                        .and_then(PlistValue::as_i64)
                        .unwrap_or(1);
                    if lane == 999999 {
                        continue;
                    }
                    let is_spine = apl
                        .and_then(|p| p.get("isSpine"))
                        .and_then(PlistValue::as_bool)
                        .unwrap_or(false);
                    let has_angle_id = apl
                        .and_then(|p| p.get("angleID"))
                        .and_then(PlistValue::as_str)
                        .is_some_and(|s| !s.is_empty());
                    if is_spine || has_angle_id {
                        let rel_offset = apl
                            .and_then(|p| p.get("anchorPair"))
                            .and_then(PlistValue::as_str)
                            .and_then(parse_fcp_range)
                            .map(|(child_anchor, parent_anchor)| {
                                (parent_anchor - gap_start) - child_anchor
                            });
                        lane_angles.push((lane, apk, rel_offset));
                    }
                }
                lane_angles.sort_by_key(|(lane, apk, _)| (*lane, *apk));
                for (_, apk, rel_off) in lane_angles {
                    if !angle_entries.iter().any(|(a, _)| *a == apk) {
                        angle_entries.push((apk, rel_off));
                    }
                }
            }
        }
        let is_mc_node = is_multi_angle
            || matches!(
                node.ztype.as_str(),
                "FFMulticamMedia" | "FFAnchoredMulticam"
            )
            || !angle_entries.is_empty()
            || node
                .plist
                .as_ref()
                .and_then(|p| p.get("isMulticam"))
                .and_then(PlistValue::as_bool)
                .unwrap_or(false);
        if !is_mc_node || angle_entries.is_empty() {
            continue;
        }

        consumed_pks.insert(pk);
        for gpk in gap_pks_to_consume {
            consumed_pks.insert(gpk);
        }
        for &(apk, _) in &angle_entries {
            consumed_pks.insert(apk);
        }

        let pl = node.plist.as_ref();
        let name = pl
            .and_then(|p| p.get("displayName"))
            .and_then(PlistValue::as_str)
            .filter(|s| !s.is_empty())
            .or_else(|| parent_seq_names.get(&pk).map(String::as_str))
            .or(fallback_name)
            .unwrap_or("Multicam Clip")
            .to_string();

        let mut keys = parent_seq_keys.get(&pk).cloned().unwrap_or_default();
        if !node.zident.is_empty() && !keys.contains(&node.zident) {
            keys.push(node.zident.clone());
        }
        if let Some(mid) = pl
            .and_then(|p| p.get("mediaIdentifier").or_else(|| p.get("uid")))
            .and_then(PlistValue::as_str)
            .filter(|s| !s.is_empty())
            && !keys.contains(&mid.to_string())
        {
            keys.push(mid.to_string());
        }
        let seq_id = keys
            .first()
            .cloned()
            .unwrap_or_else(|| Uuid::new_v4().to_string());

        let (width, height, fps, _) = pl
            .and_then(|p| p.get("videoProps"))
            .and_then(parse_video_props)
            .unwrap_or((1920, 1080, Rational::FPS_25, None));
        let tc_start = pl
            .and_then(|p| p.get("unclippedStart"))
            .and_then(PlistValue::as_str)
            .and_then(FcpTime::parse)
            .or_else(|| {
                pl.and_then(|p| p.get("mediaRange"))
                    .and_then(PlistValue::as_str)
                    .and_then(parse_fcp_range)
                    .map(|(s, _)| s)
            })
            .unwrap_or(FcpTime::ZERO);

        let mut video_tracks = Vec::new();
        let mut audio_tracks = Vec::new();
        let mut angle_names = HashMap::new();
        let mut markers = Vec::new();
        let mut next_id = 1usize;
        let empty_containers = HashMap::new();
        let mut extra_seqs = Vec::new();

        for (idx, &(apk, rel_off)) in angle_entries.iter().enumerate() {
            let Some(anode) = graph.nodes.get(&apk) else {
                continue;
            };
            let apl = anode.plist.as_ref();
            let angle_name = apl
                .and_then(|p| p.get("displayName").or_else(|| p.get("angleName")))
                .and_then(PlistValue::as_str)
                .filter(|s| !s.is_empty())
                .or_else(|| (!anode.zname.is_empty()).then_some(anode.zname.as_str()))
                .map(|s| s.to_string())
                .unwrap_or_else(|| format!("Camera {}", idx + 1));

            for aid_opt in [
                apl.and_then(|p| p.get("angleID"))
                    .and_then(PlistValue::as_str),
                apl.and_then(|p| p.get("mediaIdentifier"))
                    .and_then(PlistValue::as_str),
                (!anode.zident.is_empty()).then_some(anode.zident.as_str()),
            ] {
                if let Some(aid) = aid_opt.filter(|s| !s.is_empty()) {
                    angle_names.insert(aid.to_string(), angle_name.clone());
                }
            }

            let angle_start = rel_off.map(|off| tc_start + off).unwrap_or(tc_start);
            let mut tb = BundleTrackBuilder::new(width, height, fps, tc_start, role_map.clone());
            walk_bundle_spine_items(
                graph,
                apk,
                angle_start,
                0,
                assets_by_id,
                &empty_containers,
                &mut tb,
                &mut markers,
                &mut extra_seqs,
                &mut next_id,
            );
            let (mut vt, at, _st, _buses) = tb.finish();
            let v_clips = if !vt.is_empty() {
                vt.remove(0).clips
            } else {
                Vec::new()
            };
            video_tracks.push(Track {
                index: idx + 1,
                kind: TrackKind::Video,
                name: angle_name.clone(),
                enabled: true,
                locked: false,
                muted: false,
                solo: false,
                audio_channels: 0,
                output_bus_id: None,
                extra_output_bus_ids: Vec::new(),
                send_bus_ids: Vec::new(),
                volume_db: 0.0,
                pan: 0.0,
                clips: v_clips,
                transitions: Vec::new(),
                markers: Vec::new(),
            });
            for mut a_track in at {
                if a_track.clips.is_empty() {
                    continue;
                }
                a_track.index = audio_tracks.len() + 1;
                a_track.name = angle_name.clone();
                audio_tracks.push(a_track);
            }
        }

        let mut seq = Sequence {
            id: seq_id,
            name,
            kind: SequenceKind::MulticamClip,
            width,
            height,
            frame_rate: fps,
            duration_frames: 0,
            start_tc_frame: tc_start.to_frames(fps).max(0),
            mark_in: None,
            mark_out: None,
            video_tracks,
            audio_tracks,
            subtitle_tracks: Vec::new(),
            audio_buses: Vec::new(),
            markers,
            metadata: BTreeMap::new(),
        };
        seq.duration_frames = seq.computed_duration_frames();
        defs.push((keys, BundleContainerDef::Multicam { seq, angle_names }));
    }

    // Pass 2: Compound clip definitions (FFAnchoredCollection with isCompoundClip==true or nested timeline items)
    let mut existing_containers: HashMap<String, BundleContainerDef> = HashMap::new();
    for (keys, def) in &defs {
        for k in keys {
            existing_containers.insert(k.clone(), def.clone());
        }
        existing_containers.insert(def.sequence().id.clone(), def.clone());
    }

    // Determine which FFAnchoredCollection nodes are children of another container's containedItems/anchoredItems
    let mut nested_collection_pks: HashSet<i64> = HashSet::new();
    for node in graph.nodes.values() {
        if matches!(
            node.ztype.as_str(),
            "FFAnchoredCollection"
                | "FFAnchoredAngle"
                | "FFAnchoredClip"
                | "FFAnchoredGapGeneratorComponent"
        ) {
            for cpk in graph.named_child_items(node.pk, "containedItems") {
                nested_collection_pks.insert(cpk);
            }
            for cpk in graph.named_child_items(node.pk, "anchoredItems") {
                nested_collection_pks.insert(cpk);
            }
        }
    }

    for &pk in &all_pks {
        if consumed_pks.contains(&pk) || nested_collection_pks.contains(&pk) {
            continue;
        }
        let Some(node) = graph.nodes.get(&pk) else {
            continue;
        };
        if node.ztype != "FFAnchoredCollection" {
            continue;
        }
        let pl = node.plist.as_ref();
        if pl
            .and_then(|p| p.get("isProject"))
            .and_then(PlistValue::as_bool)
            .unwrap_or(false)
            || pl
                .and_then(|p| p.get("isMultiAngle"))
                .and_then(PlistValue::as_bool)
                .unwrap_or(false)
            || pl
                .and_then(|p| p.get("isSpine"))
                .and_then(PlistValue::as_bool)
                .unwrap_or(false)
        {
            continue;
        }
        let contained = graph.named_child_items(pk, "containedItems");
        let has_timeline_children = contained.iter().any(|cpk| {
            graph.nodes.get(cpk).is_some_and(|n| {
                matches!(
                    n.ztype.as_str(),
                    "FFAnchoredCollection"
                        | "FFAnchoredAngle"
                        | "FFAnchoredClip"
                        | "FFAnchoredGapGeneratorComponent"
                        | "FFAnchoredTransition"
                        | "FFAnchoredMulticamComponent"
                )
            })
        });
        let explicit_compound = pl
            .and_then(|p| p.get("isCompoundClip"))
            .and_then(PlistValue::as_bool)
            .unwrap_or(false);
        if !explicit_compound && !has_timeline_children {
            continue;
        }

        let name = pl
            .and_then(|p| p.get("displayName"))
            .and_then(PlistValue::as_str)
            .filter(|s| !s.is_empty())
            .or_else(|| parent_seq_names.get(&pk).map(String::as_str))
            .or(fallback_name)
            .unwrap_or("Compound Clip")
            .to_string();

        let mut keys = parent_seq_keys.get(&pk).cloned().unwrap_or_default();
        if !node.zident.is_empty() && !keys.contains(&node.zident) {
            keys.push(node.zident.clone());
        }
        if let Some(mid) = pl
            .and_then(|p| p.get("mediaIdentifier").or_else(|| p.get("uid")))
            .and_then(PlistValue::as_str)
            .filter(|s| !s.is_empty())
            && !keys.contains(&mid.to_string())
        {
            keys.push(mid.to_string());
        }
        let seq_id = keys
            .first()
            .cloned()
            .unwrap_or_else(|| Uuid::new_v4().to_string());

        let (width, height, fps, _) = pl
            .and_then(|p| p.get("videoProps"))
            .and_then(parse_video_props)
            .unwrap_or((1920, 1080, Rational::FPS_25, None));
        let tc_start = pl
            .and_then(|p| p.get("unclippedStart"))
            .and_then(PlistValue::as_str)
            .and_then(FcpTime::parse)
            .or_else(|| {
                pl.and_then(|p| p.get("mediaRange"))
                    .and_then(PlistValue::as_str)
                    .and_then(parse_fcp_range)
                    .map(|(s, _)| s)
            })
            .unwrap_or(FcpTime::ZERO);

        let mut tb = BundleTrackBuilder::new(width, height, fps, tc_start, role_map.clone());
        let mut markers = Vec::new();
        let mut extra_seqs = Vec::new();
        let mut next_id = 1usize;
        extract_bundle_markers(
            graph,
            pk,
            tc_start,
            tc_start,
            fps,
            MarkerScope::Sequence,
            &mut markers,
        );
        walk_bundle_spine_items(
            graph,
            pk,
            tc_start,
            0,
            assets_by_id,
            &existing_containers,
            &mut tb,
            &mut markers,
            &mut extra_seqs,
            &mut next_id,
        );
        let (video_tracks, audio_tracks, subtitle_tracks, audio_buses) = tb.finish();
        let mut seq = Sequence {
            id: seq_id,
            name,
            kind: SequenceKind::CompoundClip,
            width,
            height,
            frame_rate: fps,
            duration_frames: 0,
            start_tc_frame: tc_start.to_frames(fps).max(0),
            mark_in: None,
            mark_out: None,
            video_tracks,
            audio_tracks,
            subtitle_tracks,
            audio_buses,
            markers,
            metadata: BTreeMap::new(),
        };
        seq.duration_frames = seq.computed_duration_frames();
        let def = BundleContainerDef::Compound(seq);
        for k in &keys {
            existing_containers.insert(k.clone(), def.clone());
        }
        existing_containers.insert(def.sequence().id.clone(), def.clone());
        defs.push((keys, def));
    }

    defs
}

pub(super) fn index_original_media_stems(event_dir: &Path) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let om = event_dir.join("Original Media");
    let Ok(entries) = fs::read_dir(om) else {
        return map;
    };
    for e in entries.filter_map(|e| e.ok()) {
        let p = e.path();
        if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
            map.entry(stem.to_string())
                .or_insert_with(|| p.to_string_lossy().into_owned());
        }
    }
    map
}

// ── Library Role Set Loader (`CurrentVersion.flexolibrary`) ──────────────

/// Parse `FFLibrary.roleSetData` inside `<bundle>/CurrentVersion.flexolibrary` into a
/// `roleUID -> canonical FCP role string` map (e.g. `"music.music-1"`, `"effects.effects-1"`,
/// `"dialogue.dialogue-2"`, `"Custom Sound Role"`).
pub(super) fn read_library_role_map(bundle_path: &Path, canon_bundle_root: &Path) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let lib_db_path = bundle_path.join("CurrentVersion.flexolibrary");
    if !lib_db_path.is_file() {
        return map;
    }
    if !fs::canonicalize(&lib_db_path).is_ok_and(|cp| cp.starts_with(canon_bundle_root)) {
        return map;
    }
    let Ok(graph) = EventGraph::load(&lib_db_path) else {
        return map;
    };
    for node in graph.nodes.values() {
        if node.ztype != "FFLibrary" {
            continue;
        }
        let Some(role_bytes) = node
            .plist
            .as_ref()
            .and_then(|p| p.get("roleSetData"))
            .and_then(PlistValue::as_bytes)
        else {
            continue;
        };
        let Some(PlistValue::Array(main_roles)) = parse_bplist_nskeyed(role_bytes) else {
            continue;
        };
        for role_val in main_roles {
            let Some(main_name) = role_val
                .get("name")
                .and_then(PlistValue::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            if let Some(uid) = role_val
                .get("uuid")
                .and_then(PlistValue::as_str)
                .filter(|s| !s.is_empty())
            {
                map.insert(uid.to_string(), main_name.to_string());
            }
            if let Some(sub_roles) = role_val.get("subRoles").and_then(PlistValue::as_array) {
                for sub in sub_roles {
                    let Some(sub_uid) = sub
                        .get("uuid")
                        .and_then(PlistValue::as_str)
                        .filter(|s| !s.is_empty())
                    else {
                        continue;
                    };
                    let custom_name = sub
                        .get("name")
                        .and_then(PlistValue::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty());
                    let is_sys = sub
                        .get("isSystemGeneratedSubRole")
                        .and_then(PlistValue::as_bool)
                        .unwrap_or(false);
                    let sys_idx = sub
                        .get("systemGeneratedSubRoleIndex")
                        .and_then(PlistValue::as_i64)
                        .unwrap_or(0)
                        .max(0);
                    let resolved = if let Some(cn) = custom_name {
                        format!("{main_name}.{cn}")
                    } else if is_sys {
                        format!("{main_name}.{main_name}-{}", sys_idx + 1)
                    } else {
                        main_name.to_string()
                    };
                    map.insert(sub_uid.to_string(), resolved);
                }
            }
        }
    }
    map
}


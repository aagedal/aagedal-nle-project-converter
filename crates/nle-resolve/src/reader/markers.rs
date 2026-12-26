use super::{child_text, parse_resolve_xml_safe, prepare_resolve_xml_safe};
use crate::state::{
    decode_lockable_blob, decode_media_metadata_blob, decode_mp_item_lockable_blob,
};
use nle_core::{Marker, MarkerScope};
use std::collections::{BTreeMap, HashMap};

pub(super) type MediaMetadataPair = (BTreeMap<String, String>, BTreeMap<String, String>);

#[derive(Default)]
pub(super) struct ProjectXmlState {
    pub(super) seq_markers_by_id: HashMap<String, Vec<Marker>>,
    pub(super) clip_markers_by_id: HashMap<String, Vec<Marker>>,
    pub(super) mp_markers_by_id: HashMap<String, Vec<Marker>>,
    pub(super) clip_color_by_id: HashMap<String, u32>,
    pub(super) media_meta_by_info_id: HashMap<String, MediaMetadataPair>,
    pub(super) timeline_handles: Vec<String>,
    pub(super) current_timeline_index: Option<i64>,
}

/// Decode timeline handle ordering, active timeline index, sequence/clip/media-pool markers,
/// clip colors, and MediaPool metadata from `project.xml`.
pub(super) fn parse_project_xml_state(proj_xml: &str) -> ProjectXmlState {
    let mut state = ProjectXmlState::default();
    let Some(sanitized) = prepare_resolve_xml_safe(proj_xml) else {
        return state;
    };
    let Some(doc) = parse_resolve_xml_safe(&sanitized) else {
        return state;
    };

    let root_el = doc.root_element();
    if let Some(th_vec) = root_el
        .children()
        .find(|n| n.has_tag_name("TimelineHandleVec"))
    {
        for el in th_vec.children().filter(|n| n.has_tag_name("Element")) {
            if let Some(id) = el.text().map(str::trim).filter(|s| !s.is_empty()) {
                state.timeline_handles.push(id.to_string());
            }
        }
    }
    state.current_timeline_index =
        child_text(root_el, "CurrentTimelineIndex").and_then(|s| s.trim().parse::<i64>().ok());

    for node in root_el.descendants().filter(|n| n.is_element()) {
        match node.tag_name().name() {
            "Sm2SequenceLockableBlob" => {
                if let (Some(owner), Some(hex)) = (
                    child_text(node, "BlobOwner"),
                    child_text(node, "FieldsBlob"),
                ) {
                    let (markers, _) = decode_lockable_blob(&hex, MarkerScope::Sequence);
                    if !markers.is_empty() {
                        state
                            .seq_markers_by_id
                            .entry(owner)
                            .or_default()
                            .extend(markers);
                    }
                }
            }
            "Sm2TiItemLockableBlob" => {
                if let (Some(owner), Some(hex)) = (
                    child_text(node, "BlobOwner"),
                    child_text(node, "FieldsBlob"),
                ) {
                    let (markers, color) = decode_lockable_blob(&hex, MarkerScope::Clip);
                    if !markers.is_empty() {
                        state
                            .clip_markers_by_id
                            .entry(owner.clone())
                            .or_default()
                            .extend(markers);
                    }
                    if let Some(c) = color {
                        state.clip_color_by_id.insert(owner, c);
                    }
                }
            }
            "BtMetadataLockableBlob" => {
                if let (Some(owner), Some(hex)) = (
                    child_text(node, "BlobOwner"),
                    child_text(node, "FieldsBlob"),
                ) {
                    let (std_m, custom_m) = decode_media_metadata_blob(&hex);
                    if !std_m.is_empty() || !custom_m.is_empty() {
                        let entry = state.media_meta_by_info_id.entry(owner).or_default();
                        entry.0.extend(std_m);
                        entry.1.extend(custom_m);
                    }
                }
            }
            "Sm2MpItemLockableBlob" => {
                if let (Some(owner), Some(hex)) = (
                    child_text(node, "BlobOwner"),
                    child_text(node, "FieldsBlob"),
                ) {
                    let (std_m, custom_m, color, markers) = decode_mp_item_lockable_blob(&hex);
                    if !std_m.is_empty() || !custom_m.is_empty() {
                        let entry = state.media_meta_by_info_id.entry(owner.clone()).or_default();
                        entry.0.extend(std_m);
                        entry.1.extend(custom_m);
                    }
                    if !markers.is_empty() {
                        state
                            .mp_markers_by_id
                            .entry(owner.clone())
                            .or_default()
                            .extend(markers);
                    }
                    if let Some(c) = color {
                        state.clip_color_by_id.entry(owner).or_insert(c);
                    }
                }
            }
            _ => {}
        }
    }

    state
}

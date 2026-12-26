use crate::error::Diagnostic;
use crate::spec::{BinConfig, BinMode, BinSpec};
use nle_core::{ProjectBin, Sequence, SequenceKind};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use super::AssetRecord;
use super::assets::lookup_asset_index;

pub(super) fn build_project_bins(
    cfg: &BinConfig,
    records: &[AssetRecord],
    included_indices: &[usize],
    sequences: &[Sequence],
    rel_to_idx: &HashMap<String, usize>,
    diags: &mut Vec<Diagnostic>,
) -> Vec<ProjectBin> {
    let mut bins: Vec<ProjectBin> = Vec::new();
    match cfg {
        BinConfig::Mode(BinMode::None) => {}
        BinConfig::Mode(BinMode::Flat) => {
            if !included_indices.is_empty() {
                bins.push(ProjectBin {
                    id: "bin-media".into(),
                    name: "Media".into(),
                    parent_id: None,
                    media_paths: included_indices
                        .iter()
                        .map(|&i| records[i].asset.path.clone())
                        .collect(),
                    sequence_ids: Vec::new(),
                    label_name: None,
                    label_preset_index: None,
                    metadata: BTreeMap::new(),
                    custom_metadata: BTreeMap::new(),
                });
            }
            add_sequence_bins(&mut bins, sequences);
        }
        BinConfig::Mode(BinMode::MirrorFolders) => {
            let mut folder_to_id: BTreeMap<String, String> = BTreeMap::new();
            let mut root_media: Vec<String> = Vec::new();

            for &idx in included_indices {
                let rec = &records[idx];
                let parent = Path::new(&rec.rel_path)
                    .parent()
                    .map(|p| p.to_string_lossy().replace('\\', "/"))
                    .unwrap_or_default();
                if parent.is_empty() {
                    root_media.push(rec.asset.path.clone());
                    continue;
                }
                // Ensure every ancestor folder bin exists
                let mut cur_key = String::new();
                let mut parent_bin_id: Option<String> = None;
                for seg in parent.split('/').filter(|s| !s.is_empty()) {
                    if !cur_key.is_empty() {
                        cur_key.push('/');
                    }
                    cur_key.push_str(seg);
                    if let Some(existing_id) = folder_to_id.get(&cur_key) {
                        parent_bin_id = Some(existing_id.clone());
                    } else {
                        let new_id = format!("bin-dir-{}", folder_to_id.len() + 1);
                        bins.push(ProjectBin {
                            id: new_id.clone(),
                            name: seg.to_string(),
                            parent_id: parent_bin_id.clone(),
                            media_paths: Vec::new(),
                            sequence_ids: Vec::new(),
                            label_name: None,
                            label_preset_index: None,
                            metadata: BTreeMap::new(),
                            custom_metadata: BTreeMap::new(),
                        });
                        folder_to_id.insert(cur_key.clone(), new_id.clone());
                        parent_bin_id = Some(new_id);
                    }
                }
                if let Some(leaf_id) = parent_bin_id
                    && let Some(b) = bins.iter_mut().find(|b| b.id == leaf_id)
                {
                    b.media_paths.push(rec.asset.path.clone());
                }
            }

            if !root_media.is_empty() {
                bins.insert(
                    0,
                    ProjectBin {
                        id: "bin-media-root".into(),
                        name: "Media".into(),
                        parent_id: None,
                        media_paths: root_media,
                        sequence_ids: Vec::new(),
                        label_name: None,
                        label_preset_index: None,
                        metadata: BTreeMap::new(),
                        custom_metadata: BTreeMap::new(),
                    },
                );
            }
            add_sequence_bins(&mut bins, sequences);
        }
        BinConfig::Custom(custom_bins) => {
            let mut counter = 1usize;
            for bs in custom_bins {
                flatten_custom_bin(
                    bs,
                    None,
                    &mut counter,
                    records,
                    rel_to_idx,
                    sequences,
                    &mut bins,
                    diags,
                );
            }
        }
    }
    bins
}

fn add_sequence_bins(bins: &mut Vec<ProjectBin>, sequences: &[Sequence]) {
    let mc_ids: Vec<String> = sequences
        .iter()
        .filter(|s| s.kind == SequenceKind::MulticamClip)
        .map(|s| s.id.clone())
        .collect();
    if !mc_ids.is_empty() {
        bins.push(ProjectBin {
            id: "bin-multicams".into(),
            name: "Multicams".into(),
            parent_id: None,
            media_paths: Vec::new(),
            sequence_ids: mc_ids,
            label_name: None,
            label_preset_index: None,
            metadata: BTreeMap::new(),
            custom_metadata: BTreeMap::new(),
        });
    }
    let cp_ids: Vec<String> = sequences
        .iter()
        .filter(|s| s.kind == SequenceKind::CompoundClip)
        .map(|s| s.id.clone())
        .collect();
    if !cp_ids.is_empty() {
        bins.push(ProjectBin {
            id: "bin-compounds".into(),
            name: "Compounds".into(),
            parent_id: None,
            media_paths: Vec::new(),
            sequence_ids: cp_ids,
            label_name: None,
            label_preset_index: None,
            metadata: BTreeMap::new(),
            custom_metadata: BTreeMap::new(),
        });
    }
    let tl_ids: Vec<String> = sequences
        .iter()
        .filter(|s| s.kind == SequenceKind::Timeline)
        .map(|s| s.id.clone())
        .collect();
    if !tl_ids.is_empty() {
        bins.push(ProjectBin {
            id: "bin-sequences".into(),
            name: "Sequences".into(),
            parent_id: None,
            media_paths: Vec::new(),
            sequence_ids: tl_ids,
            label_name: None,
            label_preset_index: None,
            metadata: BTreeMap::new(),
            custom_metadata: BTreeMap::new(),
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn flatten_custom_bin(
    spec: &BinSpec,
    parent_id: Option<String>,
    counter: &mut usize,
    records: &[AssetRecord],
    rel_to_idx: &HashMap<String, usize>,
    sequences: &[Sequence],
    out: &mut Vec<ProjectBin>,
    diags: &mut Vec<Diagnostic>,
) {
    let id = format!("bin-custom-{counter}");
    *counter += 1;
    let mut media_paths = Vec::new();
    for m in &spec.media {
        if let Some(idx) = lookup_asset_index(records, rel_to_idx, m) {
            media_paths.push(records[idx].asset.path.clone());
        } else {
            diags.push(Diagnostic::warning(
                "BIN_MEDIA_NOT_FOUND",
                Some(format!("bins.{}", spec.name)),
                format!("Custom bin '{}' references unknown media '{m}'", spec.name),
            ));
        }
    }
    let mut sequence_ids = Vec::new();
    for sq in &spec.sequences {
        if let Some(found) = sequences
            .iter()
            .find(|s| s.id == *sq || s.name.eq_ignore_ascii_case(sq))
        {
            sequence_ids.push(found.id.clone());
        } else {
            diags.push(Diagnostic::warning(
                "BIN_SEQUENCE_NOT_FOUND",
                Some(format!("bins.{}", spec.name)),
                format!("Custom bin '{}' references unknown sequence '{sq}'", spec.name),
            ));
        }
    }
    out.push(ProjectBin {
        id: id.clone(),
        name: spec.name.clone(),
        parent_id,
        media_paths,
        sequence_ids,
        label_name: None,
        label_preset_index: None,
        metadata: BTreeMap::new(),
        custom_metadata: BTreeMap::new(),
    });
    for child in &spec.children {
        flatten_custom_bin(
            child,
            Some(id.clone()),
            counter,
            records,
            rel_to_idx,
            sequences,
            out,
            diags,
        );
    }
}

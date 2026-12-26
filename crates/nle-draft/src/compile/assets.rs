use crate::error::Diagnostic;
use crate::manifest::{MediaManifest, normalize_rel_path};
use crate::spec::DraftSpec;
use crate::transcript::{Transcript, load_transcript_file};
use nle_core::{MediaAsset, MediaKind, Rational, convert_frames, frames_to_timecode, timecode_to_frames};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use super::AssetRecord;

pub(super) fn build_asset_catalog(
    spec: &DraftSpec,
    manifest: &MediaManifest,
    media_root: &Path,
    manifest_default_fps: Rational,
    diags: &mut Vec<Diagnostic>,
) -> (Vec<AssetRecord>, HashMap<String, usize>) {
    let mut records: Vec<AssetRecord> = Vec::with_capacity(manifest.assets.len());
    let mut rel_to_idx: HashMap<String, usize> = HashMap::new();

    for (i, entry) in manifest.assets.iter().enumerate() {
        let rel = normalize_rel_path(&entry.path);
        let abs = entry.resolved_absolute_path(media_root);
        let explicit_fps = entry.parsed_fps();
        let fps = explicit_fps.unwrap_or(manifest_default_fps);
        let dur_frames = if entry.kind == MediaKind::Image {
            (fps.as_f64() * 300.0).round() as i64
        } else if explicit_fps.is_some() && entry.duration_frames > 0 {
            entry.duration_frames
        } else if entry.duration_sec > 0.0 {
            (entry.duration_sec * fps.as_f64()).round().max(1.0) as i64
        } else if entry.duration_frames > 0 {
            ((entry.duration_frames as f64 / Rational::FPS_25.as_f64()) * fps.as_f64())
                .round()
                .max(1.0) as i64
        } else {
            1
        };
        let bwf_samples = entry
            .metadata
            .get("BWF TimeReference")
            .and_then(|s| s.trim().parse::<u64>().ok())
            .filter(|&s| s > 0);
        let source_tc_frame = if explicit_fps.is_some() {
            entry.start_tc_frame
        } else if let Some(samples) = bwf_samples
            && entry.audio_sample_rate > 0
        {
            ((samples as f64 / entry.audio_sample_rate as f64) * fps.as_f64()).round() as i64
        } else if let Some(tc) = entry.start_tc.as_deref()
            && let Some(parsed) = timecode_to_frames(tc, fps)
        {
            parsed
        } else if entry.start_tc_frame != 0 {
            ((entry.start_tc_frame as f64 / Rational::FPS_25.as_f64()) * fps.as_f64()).round()
                as i64
        } else {
            0
        };
        let tc_str = if explicit_fps.is_some() {
            entry
                .start_tc
                .clone()
                .unwrap_or_else(|| frames_to_timecode(source_tc_frame, fps))
        } else {
            frames_to_timecode(source_tc_frame, fps)
        };
        let display_name = Path::new(&rel)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(&rel)
            .to_string();

        let asset = MediaAsset {
            id: format!("asset-{:04}", i + 1),
            name: display_name,
            path: abs.to_string_lossy().into_owned(),
            proxy_path: None,
            media_kind: entry.kind,
            width: entry.width,
            height: entry.height,
            frame_rate: fps,
            duration_frames: dur_frames,
            source_tc_frame,
            source_tc_string: tc_str,
            audio_channels: entry.audio_channels,
            audio_sample_rate: if entry.audio_channels > 0 && entry.audio_sample_rate == 0 {
                48_000
            } else {
                entry.audio_sample_rate
            },
            audio_stream_channels: Vec::new(),
            audio_track_mappings: Vec::new(),
            color_space: entry.color_space.clone(),
            video_codec: entry.video_codec.clone(),
            audio_codec: entry.audio_codec.clone(),
            alpha_mode: Default::default(),
            data_levels: Default::default(),
            pixel_aspect_ratio: entry.pixel_aspect_ratio,
            rotation_deg: entry.rotation_deg,
            label_name: None,
            label_preset_index: None,
            mark_in: None,
            mark_out: None,
            markers: Vec::new(),
            metadata: entry.metadata.clone(),
            custom_metadata: BTreeMap::new(),
        };

        let transcript_path = entry
            .transcript
            .as_deref()
            .map(|t| resolve_path(media_root, t));

        rel_to_idx.insert(rel.clone(), records.len());
        records.push(AssetRecord {
            rel_path: rel,
            abs_path: abs,
            entry: entry.clone(),
            asset,
            transcript_path,
        });
    }

    // Apply media_annotations
    for (ann_idx, ann) in spec.media_annotations.iter().enumerate() {
        let path_prefix = format!("media_annotations[{ann_idx}]");
        let Some(rec_idx) = lookup_asset_index(&records, &rel_to_idx, &ann.media) else {
            diags.push(Diagnostic::warning(
                "ANNOTATION_MEDIA_NOT_FOUND",
                Some(format!("{path_prefix}.media")),
                format!("Annotated media '{}' was not found in manifest", ann.media),
            ));
            continue;
        };
        let rec = &mut records[rec_idx];
        if let Some(name) = &ann.name {
            rec.asset.name = name.clone();
        }
        if let Some(tr) = &ann.transcript {
            rec.transcript_path = Some(resolve_path(media_root, tr));
        }
        if let Some(px) = &ann.proxy {
            rec.asset.proxy_path = Some(resolve_path(media_root, px).to_string_lossy().into_owned());
        }
        if let Some(fps_spec) = &ann.fps_override {
            match fps_spec.resolve() {
                Ok(Some(r)) => {
                    let old_fps = rec.asset.frame_rate;
                    rec.asset.frame_rate = r;
                    if rec.entry.duration_sec > 0.0 {
                        rec.asset.duration_frames =
                            (rec.entry.duration_sec * r.as_f64()).round().max(1.0) as i64;
                    }
                    if let Some(ref tc_str) = rec.entry.start_tc {
                        if let Some(f) = timecode_to_frames(tc_str, r) {
                            rec.asset.source_tc_frame = f;
                            rec.asset.source_tc_string = frames_to_timecode(f, r);
                            rec.entry.start_tc_frame = f;
                        } else if rec.asset.source_tc_frame > 0 {
                            let rescaled = convert_frames(rec.asset.source_tc_frame, old_fps, r);
                            rec.asset.source_tc_frame = rescaled;
                            rec.asset.source_tc_string = frames_to_timecode(rescaled, r);
                            rec.entry.start_tc_frame = rescaled;
                        }
                    } else if rec.asset.source_tc_frame > 0 {
                        let rescaled = convert_frames(rec.asset.source_tc_frame, old_fps, r);
                        rec.asset.source_tc_frame = rescaled;
                        rec.asset.source_tc_string = frames_to_timecode(rescaled, r);
                        rec.entry.start_tc_frame = rescaled;
                    }
                }
                Ok(None) => {}
                Err(e) => diags.push(Diagnostic::error(
                    "INVALID_FPS",
                    Some(format!("{path_prefix}.fps_override")),
                    e,
                )),
            }
        }
        if let Some(tc) = &ann.start_tc_override {
            match timecode_to_frames(tc, rec.asset.frame_rate) {
                Some(f) => {
                    rec.asset.source_tc_frame = f;
                    rec.asset.source_tc_string = tc.clone();
                    rec.entry.has_embedded_tc = true;
                    rec.entry.start_tc_frame = f;
                    rec.entry.start_tc = Some(tc.clone());
                }
                None => diags.push(Diagnostic::error(
                    "INVALID_TIMECODE",
                    Some(format!("{path_prefix}.start_tc_override")),
                    format!("Invalid SMPTE timecode '{tc}'"),
                )),
            }
        }
        if let Some(par) = ann.par_override {
            rec.asset.pixel_aspect_ratio = Some(par);
        }
        if let Some(gt) = ann.good_take {
            rec.asset
                .metadata
                .insert("Good Take".into(), if gt { "1" } else { "0" }.into());
        }
        if let Some(v) = &ann.scene {
            rec.asset.metadata.insert("Scene".into(), v.clone());
        }
        if let Some(v) = &ann.shot {
            rec.asset.metadata.insert("Shot".into(), v.clone());
        }
        if let Some(v) = &ann.take {
            rec.asset.metadata.insert("Take".into(), v.clone());
        }
        if let Some(v) = &ann.angle {
            rec.asset.metadata.insert("Angle".into(), v.clone());
        }
        if let Some(v) = &ann.camera {
            rec.asset.metadata.insert("Camera #".into(), v.clone());
        }
        if let Some(v) = &ann.description {
            rec.asset.metadata.insert("Description".into(), v.clone());
        }
        if let Some(v) = &ann.comments {
            rec.asset.metadata.insert("Comments".into(), v.clone());
        }
        if !ann.keywords.is_empty() {
            rec.asset
                .metadata
                .insert("Keywords".into(), ann.keywords.join(", "));
        }
        for (k, v) in &ann.metadata {
            rec.asset.metadata.insert(k.clone(), v.clone());
        }
    }
    (records, rel_to_idx)
}

pub(super) fn load_cached_transcript(
    path: &Path,
    cache: &mut HashMap<PathBuf, Transcript>,
    diag_path: &str,
    diags: &mut Vec<Diagnostic>,
) -> Option<Transcript> {
    if let Some(tr) = cache.get(path) {
        return Some(tr.clone());
    }
    match load_transcript_file(path) {
        Ok(tr) => {
            cache.insert(path.to_path_buf(), tr.clone());
            Some(tr)
        }
        Err(e) => {
            diags.push(Diagnostic::warning(
                "TRANSCRIPT_LOAD_FAILED",
                Some(diag_path.into()),
                e.to_string(),
            ));
            None
        }
    }
}

pub(super) fn lookup_asset_index(
    records: &[AssetRecord],
    rel_to_idx: &HashMap<String, usize>,
    query: &str,
) -> Option<usize> {
    let norm = normalize_rel_path(query);
    if let Some(&idx) = rel_to_idx.get(&norm) {
        return Some(idx);
    }
    if let Some((idx, _)) = records
        .iter()
        .enumerate()
        .find(|(_, r)| r.rel_path.eq_ignore_ascii_case(&norm))
    {
        return Some(idx);
    }
    // Also match absolute path if provided
    if let Some((idx, _)) = records
        .iter()
        .enumerate()
        .find(|(_, r)| r.abs_path.to_string_lossy() == query)
    {
        return Some(idx);
    }
    // Unique filename fallback
    let matches: Vec<usize> = records
        .iter()
        .enumerate()
        .filter(|(_, r)| {
            Path::new(&r.rel_path)
                .file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case(&norm))
        })
        .map(|(i, _)| i)
        .collect();
    if matches.len() == 1 {
        Some(matches[0])
    } else {
        None
    }
}

pub(super) fn resolve_path(base: &Path, raw: &str) -> PathBuf {
    let p = PathBuf::from(raw);
    if p.is_absolute() { p } else { base.join(p) }
}

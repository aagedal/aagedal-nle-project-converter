//! Pure-Rust writer for OpenShot Video Editor (`.osp`) JSON project files (v3.x / v4.x).

use super::schema::*;
use nle_core::{
    Clip, ClipSourceKind, ColorCurvePoint, ColorWheel, ConversionMessage, ConversionOptions,
    ConversionReport, EffectInstance, LumetriData, Marker, MediaAsset,
    MediaKind, NleFormat, NleResult, PointKeyframe, Project, ProjectWriter, Rational,
    ScalarKeyframe, Sequence, SequenceKind, Severity, SolidColorData, SubtitleTrack,
    TextAlignment, TitleData, Track, TrackKind, Transition, apply_relink_rules, db_to_linear,
    flatten_nested_and_multicam_clips,
};
use serde_json::{Map, Value, json};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::path::Path;

pub struct OpenShotWriter;

impl ProjectWriter for OpenShotWriter {
    fn format(&self) -> NleFormat {
        NleFormat::OpenShot
    }

    fn write_file(
        &self,
        project: &Project,
        output_path: &Path,
        options: &ConversionOptions,
    ) -> NleResult<ConversionReport> {
        write_openshot_file(project, output_path, options)
    }
}

/// Write a canonical [`Project`] IR to an OpenShot `.osp` JSON project file.
pub fn write_openshot_file(
    project: &Project,
    output_path: &Path,
    options: &ConversionOptions,
) -> NleResult<ConversionReport> {
    let (json_str, report) = encode_openshot_project(project, output_path, options)?;
    if let Some(parent) = output_path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    nle_core::atomic_write_bytes(output_path, json_str.as_bytes())?;
    Ok(report)
}

/// Encode a canonical [`Project`] IR to an OpenShot `.osp` JSON string + [`ConversionReport`].
pub fn encode_openshot_str(
    project: &Project,
    options: &ConversionOptions,
) -> NleResult<(String, ConversionReport)> {
    encode_openshot_project(project, Path::new("project.osp"), options)
}

struct IdGen {
    prefix: &'static str,
    counter: usize,
}

impl IdGen {
    fn new(prefix: &'static str) -> Self {
        Self { prefix, counter: 0 }
    }
    fn next(&mut self) -> String {
        self.counter += 1;
        format!("{}{:05}", self.prefix, self.counter)
    }
}

fn encode_openshot_project(
    project: &Project,
    output_path: &Path,
    options: &ConversionOptions,
) -> NleResult<(String, ConversionReport)> {
    let mut messages: Vec<ConversionMessage> = Vec::new();

    // Always flatten nested/multicam clips for OpenShot (single-timeline format) and apply relinking.
    let needs_flatten = project.sequences.iter().any(|s| {
        s.video_tracks
            .iter()
            .chain(s.audio_tracks.iter())
            .any(|t| t.clips.iter().any(|c| c.source_kind.is_nested_container()))
    });
    let project_cow: Cow<'_, Project> =
        if needs_flatten || options.flatten_nested_and_multicam || !options.relink_rules.is_empty()
        {
            let mut cloned = project.clone();
            if !options.relink_rules.is_empty() {
                apply_relink_rules(&mut cloned, &options.relink_rules);
            }
            if needs_flatten || options.flatten_nested_and_multicam {
                let stats = flatten_nested_and_multicam_clips(&mut cloned);
                if stats.clips_flattened > 0 {
                    messages.push(ConversionMessage {
                        severity: Severity::Info,
                        code: "OPENSHOT_FLATTENED_NESTED".into(),
                        sequence: None,
                        clip: None,
                        message: format!(
                            "Flattened {} nested/compound/multicam clip(s) ({} nested, {} compound, {} multicam) for single-timeline OpenShot .osp output.",
                            stats.clips_flattened,
                            stats.nested_clips_flattened,
                            stats.compound_clips_flattened,
                            stats.multicam_clips_flattened
                        ),
                    });
                }
            }
            Cow::Owned(cloned)
        } else {
            Cow::Borrowed(project)
        };
    let proj = project_cow.as_ref();

    // Select primary timeline sequence (`.osp` stores a single timeline per project file).
    let selected_seq = pick_primary_sequence(proj, options);
    let timeline_count = proj
        .sequences
        .iter()
        .filter(|s| s.kind == SequenceKind::Timeline)
        .count();
    if timeline_count > 1 && options.selected_sequence_ids.len() != 1 {
        messages.push(ConversionMessage {
            severity: Severity::Warning,
            code: "OPENSHOT_SINGLE_SEQUENCE".into(),
            sequence: selected_seq.map(|s| s.name.clone()),
            clip: None,
            message: format!(
                "OpenShot .osp supports one timeline per project file; exported '{}' ({} additional timeline(s) omitted). Use --sequence to pick a specific timeline.",
                selected_seq.map_or("Untitled", |s| s.name.as_str()),
                timeline_count.saturating_sub(1)
            ),
        });
    }

    let (seq_w, seq_h, seq_fps, sample_rate, interlaced, par_num, par_den) =
        if let Some(seq) = selected_seq {
            let par = seq
                .metadata
                .get("pixel_aspect_ratio")
                .and_then(|s| s.parse::<f64>().ok())
                .unwrap_or(1.0);
            let (pn, pd) = float_to_par(par);
            (
                seq.width.max(1),
                seq.height.max(1),
                if seq.frame_rate.num > 0 && seq.frame_rate.den > 0 {
                    seq.frame_rate
                } else {
                    Rational::FPS_30
                },
                seq.audio_sample_rate().unwrap_or(48_000),
                seq.is_interlaced(),
                pn,
                pd,
            )
        } else {
            (1920, 1080, Rational::FPS_30, 48_000, false, 1, 1)
        };
    let seq_fps_f = seq_fps.as_f64();
    let (profile_desc, profile_settings) =
        build_profile_json(seq_w, seq_h, seq_fps, interlaced, par_num, par_den);
    let (dar_num, dar_den) = reduce_ratio(
        i64::from(seq_w) * par_num,
        i64::from(seq_h) * par_den,
    );

    let mut file_id_gen = IdGen::new("F");
    let mut clip_id_gen = IdGen::new("C");
    let mut fx_id_gen = IdGen::new("E");
    let mut marker_id_gen = IdGen::new("M");

    // Build `files[]` registry deduplicated by path
    let mut files_json: Vec<Value> = Vec::new();
    let mut path_to_file_id: HashMap<String, String> = HashMap::new();
    let mut file_id_to_reader: HashMap<String, Value> = HashMap::new();
    let asset_by_id: HashMap<&str, &MediaAsset> = proj
        .media_assets
        .iter()
        .map(|a| (a.id.as_str(), a))
        .collect();
    let asset_by_path: HashMap<&str, &MediaAsset> = proj
        .media_assets
        .iter()
        .filter(|a| !a.path.is_empty())
        .map(|a| (a.path.as_str(), a))
        .collect();

    if options.include_unused_media {
        for asset in &proj.media_assets {
            if asset.path.is_empty() || path_to_file_id.contains_key(&asset.path) {
                continue;
            }
            let fid = file_id_gen.next();
            let fobj = build_openshot_file_json(&fid, asset, seq_fps, sample_rate);
            file_id_to_reader.insert(fid.clone(), fobj.clone());
            path_to_file_id.insert(asset.path.clone(), fid);
            files_json.push(fobj);
        }
    }

    let mut layers_json: Vec<Value> = Vec::new();
    let mut clips_json: Vec<Value> = Vec::new();
    let mut top_effects_json: Vec<Value> = Vec::new();
    let mut markers_json: Vec<Value> = Vec::new();

    let mut video_clips_converted = 0usize;
    let mut audio_clips_converted = 0usize;
    let mut grades_attached = 0usize;
    let mut markers_written = 0usize;
    let mut max_end_sec = 0.0_f64;

    if let Some(seq) = selected_seq {
        // Identify audio clips that can be cleanly merged into their linked video clip.
        let mut linked_audio_by_group: HashMap<String, Vec<(usize, usize, &Clip)>> = HashMap::new();
        for (ti, atrack) in seq.audio_tracks.iter().enumerate() {
            for (ci, aclip) in atrack.clips.iter().enumerate() {
                if let Some(ref gid) = aclip.link_group_id {
                    linked_audio_by_group
                        .entry(gid.clone())
                        .or_default()
                        .push((ti, ci, aclip));
                }
            }
        }
        let mut merged_audio_indices: HashSet<(usize, usize)> = HashSet::new();
        let mut video_to_linked_audio: HashMap<(usize, usize), &Clip> = HashMap::new();

        for (vti, vtrack) in seq.video_tracks.iter().enumerate() {
            for (vci, vclip) in vtrack.clips.iter().enumerate() {
                if let Some(ref gid) = vclip.link_group_id
                    && let Some(cands) = linked_audio_by_group.get(gid)
                {
                    // Merge if single linked audio clip matches media & exact timing
                    if cands.len() == 1 {
                        let (ati, aci, aclip) = cands[0];
                        if !merged_audio_indices.contains(&(ati, aci))
                            && aclip.media_path == vclip.media_path
                            && !vclip.media_path.is_empty()
                            && aclip.start_frame == vclip.start_frame
                            && aclip.end_frame == vclip.end_frame
                            && aclip.source_in_frame == vclip.source_in_frame
                            && aclip.source_out_frame == vclip.source_out_frame
                            && aclip.enabled == vclip.enabled
                        {
                            merged_audio_indices.insert((ati, aci));
                            video_to_linked_audio.insert((vti, vci), aclip);
                        }
                    }
                }
            }
        }

        // Determine non-empty audio tracks remaining after A/V merge
        let remaining_audio_tracks: Vec<(usize, &Track)> = seq
            .audio_tracks
            .iter()
            .enumerate()
            .filter(|(ti, t)| {
                t.clips
                    .iter()
                    .enumerate()
                    .any(|(ci, _)| !merged_audio_indices.contains(&(*ti, ci)))
            })
            .collect();

        // Layer numbering: audio tracks below video tracks (higher `number` = higher visual layer)
        let mut layer_counter = 0i64;
        let mut next_layer = |label: &str, locked: bool| -> i64 {
            layer_counter += 1;
            let num = layer_counter * 1_000_000;
            layers_json.push(json!({
                "id": format!("L{layer_counter}"),
                "label": label,
                "number": num,
                "y": 0,
                "lock": locked,
            }));
            num
        };

        // 1. Standalone audio tracks (lower layers)
        for (ti, atrack) in &remaining_audio_tracks {
            let layer_num = next_layer(&atrack.name, atrack.locked);
            for (ci, aclip) in atrack.clips.iter().enumerate() {
                if merged_audio_indices.contains(&(*ti, ci)) || !aclip.enabled {
                    continue;
                }
                let (fid, reader_val) = ensure_file_for_clip(
                    aclip,
                    &asset_by_id,
                    &asset_by_path,
                    &mut path_to_file_id,
                    &mut file_id_to_reader,
                    &mut files_json,
                    &mut file_id_gen,
                    seq_fps,
                    sample_rate,
                );
                let c_json = build_openshot_audio_clip_json(
                    &clip_id_gen.next(),
                    &fid,
                    reader_val,
                    aclip,
                    layer_num,
                    seq_fps_f,
                    &mut fx_id_gen,
                );
                let end_s = aclip.end_frame as f64 / seq_fps_f;
                if end_s > max_end_sec {
                    max_end_sec = end_s;
                }
                clips_json.push(c_json);
                audio_clips_converted += 1;
            }
        }

        // 2. Video tracks (upper layers, V1 bottom -> Vn top)
        for (vti, vtrack) in seq.video_tracks.iter().enumerate() {
            let layer_num = next_layer(&vtrack.name, vtrack.locked);

            for (vci, vclip) in vtrack.clips.iter().enumerate() {
                if !vclip.enabled {
                    continue;
                }
                if vclip.source_kind == ClipSourceKind::AdjustmentLayer {
                    messages.push(ConversionMessage {
                        severity: Severity::Warning,
                        code: "OPENSHOT_ADJUSTMENT_LAYER_UNSUPPORTED".into(),
                        sequence: Some(seq.name.clone()),
                        clip: Some(vclip.name.clone()),
                        message: "OpenShot does not support native adjustment layers; adjustment clip was skipped.".into(),
                    });
                    continue;
                }

                let linked_audio = video_to_linked_audio.get(&(vti, vci)).copied();
                let (fid, reader_val, direct_text_opt) = match vclip.source_kind {
                    ClipSourceKind::Title => {
                        let title = vclip.title_data.clone().unwrap_or_else(|| TitleData {
                            text: vclip.name.clone(),
                            ..Default::default()
                        });
                        let (r, dt) = build_qt_text_reader_for_title(
                            &title,
                            seq_w,
                            seq_h,
                            seq_fps,
                            vclip.duration_frames() as f64 / seq_fps_f,
                        );
                        let fid = file_id_gen.next();
                        let mut fobj = r.clone();
                        if let Some(m) = fobj.as_object_mut() {
                            m.insert("id".into(), Value::String(fid.clone()));
                        }
                        files_json.push(fobj);
                        (fid, r, Some(dt))
                    }
                    ClipSourceKind::SolidColor => {
                        let solid = vclip.solid_color.unwrap_or_default();
                        let (r, dt) = build_qt_text_reader_for_solid(
                            solid,
                            seq_w,
                            seq_h,
                            seq_fps,
                            vclip.duration_frames() as f64 / seq_fps_f,
                        );
                        let fid = file_id_gen.next();
                        let mut fobj = r.clone();
                        if let Some(m) = fobj.as_object_mut() {
                            m.insert("id".into(), Value::String(fid.clone()));
                        }
                        files_json.push(fobj);
                        (fid, r, Some(dt))
                    }
                    _ => {
                        let (fid, r) = ensure_file_for_clip(
                            vclip,
                            &asset_by_id,
                            &asset_by_path,
                            &mut path_to_file_id,
                            &mut file_id_to_reader,
                            &mut files_json,
                            &mut file_id_gen,
                            seq_fps,
                            sample_rate,
                        );
                        (fid, r, None)
                    }
                };

                let (c_json, had_grade) = build_openshot_video_clip_json(
                    &clip_id_gen.next(),
                    &fid,
                    reader_val,
                    direct_text_opt,
                    vclip,
                    linked_audio,
                    layer_num,
                    seq_fps_f,
                    options.include_lumetri_grades,
                    &mut fx_id_gen,
                );
                if had_grade {
                    grades_attached += 1;
                }
                let end_s = vclip.end_frame as f64 / seq_fps_f;
                if end_s > max_end_sec {
                    max_end_sec = end_s;
                }
                clips_json.push(c_json);
                video_clips_converted += 1;
                if linked_audio.is_some() {
                    audio_clips_converted += 1;
                }
            }

            // Video transitions on this track -> OpenShot top-level `Mask` effects
            for trans in &vtrack.transitions {
                let t_json = build_openshot_transition_json(
                    &fx_id_gen.next(),
                    trans,
                    layer_num,
                    seq_fps_f,
                );
                top_effects_json.push(t_json);
            }
        }

        // 3. Subtitle tracks -> OpenShot top-level `Caption` effect on top layer
        for sub_track in &seq.subtitle_tracks {
            if !sub_track.enabled
                || !sub_track
                    .cues
                    .iter()
                    .any(|c| c.enabled && !c.text.trim().is_empty())
            {
                continue;
            }
            let cap_layer = next_layer(&sub_track.name, sub_track.locked);
            let cap_end_frames = sub_track
                .cues
                .iter()
                .filter(|c| c.enabled && !c.text.trim().is_empty())
                .map(|c| c.end_frame.max(c.start_frame.max(0).saturating_add(1)))
                .max()
                .unwrap_or(seq.computed_duration_frames())
                .max(1);
            let cap_end_sec = cap_end_frames as f64 / seq_fps_f;
            if cap_end_sec > max_end_sec {
                max_end_sec = cap_end_sec;
            }
            top_effects_json.push(build_openshot_caption_effect_json(
                &fx_id_gen.next(),
                sub_track,
                cap_layer,
                cap_end_sec,
                seq_fps_f,
            ));
        }

        // Ensure at least one default layer exists (OpenShot expects non-empty layers list)
        drop(next_layer);
        if layers_json.is_empty() {
            layers_json.push(json!({
                "id": "L1",
                "label": "Track 1",
                "number": 1_000_000,
                "y": 0,
                "lock": false,
            }));
        }

        // 4. Sequence markers
        if options.include_markers {
            for m in &seq.markers {
                markers_json.push(build_openshot_marker_json(
                    &marker_id_gen.next(),
                    m,
                    seq_fps_f,
                ));
                markers_written += 1;
            }
        }
    } else {
        layers_json.push(json!({
            "id": "L1",
            "label": "Track 1",
            "number": 1_000_000,
            "y": 0,
            "lock": false,
        }));
    }

    let project_duration = max_end_sec.max(300.0);

    let root = json!({
        "id": selected_seq.map_or("T0", |s| if s.id.is_empty() { "T0" } else { s.id.as_str() }),
        "auto_optimize": Value::Null,
        "fps": { "num": seq_fps.num.max(1), "den": seq_fps.den.max(1) },
        "display_ratio": { "num": dar_num, "den": dar_den },
        "pixel_ratio": { "num": par_num, "den": par_den },
        "width": seq_w,
        "height": seq_h,
        "sample_rate": sample_rate,
        "channels": 2,
        "channel_layout": LAYOUT_STEREO,
        "interlaced_frame": interlaced,
        "settings": {},
        "clips": clips_json,
        "effects": top_effects_json,
        "files": files_json,
        "duration": project_duration,
        "scale": 15.0,
        "tick_pixels": 100,
        "playhead_position": 0,
        "profile_settings": profile_settings,
        "profile": profile_desc,
        "export_settings": Value::Null,
        "layers": layers_json,
        "markers": markers_json,
        "progress": [],
        "history": { "undo": [], "redo": [] },
        "version": {
            "openshot-qt": OPENSHOT_QT_VERSION,
            "libopenshot": LIBOPENSHOT_VERSION,
        }
    });

    let encoded = serde_json::to_string_pretty(&root)?;
    let report = ConversionReport {
        output_path: output_path.to_string_lossy().into_owned(),
        source_format: proj.source_format,
        target_format: NleFormat::OpenShot,
        sequences_converted: usize::from(selected_seq.is_some()),
        video_clips_converted,
        audio_clips_converted,
        media_assets_linked: path_to_file_id.len(),
        bins_created: 0,
        markers_written,
        grades_attached,
        effect_markers_injected: 0,
        messages,
    };

    Ok((encoded, report))
}

fn pick_primary_sequence<'a>(
    proj: &'a Project,
    options: &ConversionOptions,
) -> Option<&'a Sequence> {
    if !options.selected_sequence_ids.is_empty() {
        for sid in &options.selected_sequence_ids {
            if let Some(s) = proj.sequences.iter().find(|s| &s.id == sid) {
                return Some(s);
            }
        }
    }
    if let Some(active) = proj.active_sequence_id()
        && let Some(s) = proj.sequences.iter().find(|s| s.id == active)
    {
        return Some(s);
    }
    proj.sequences
        .iter()
        .find(|s| s.kind == SequenceKind::Timeline)
        .or_else(|| proj.sequences.first())
}

#[allow(clippy::too_many_arguments)]
fn ensure_file_for_clip(
    clip: &Clip,
    asset_by_id: &HashMap<&str, &MediaAsset>,
    asset_by_path: &HashMap<&str, &MediaAsset>,
    path_to_file_id: &mut HashMap<String, String>,
    file_id_to_reader: &mut HashMap<String, Value>,
    files_json: &mut Vec<Value>,
    file_id_gen: &mut IdGen,
    seq_fps: Rational,
    sample_rate: u32,
) -> (String, Value) {
    let asset_opt = asset_by_id
        .get(clip.media_id.as_str())
        .or_else(|| asset_by_path.get(clip.media_path.as_str()))
        .copied();
    let effective_path = if !clip.media_path.is_empty() {
        clip.media_path.as_str()
    } else {
        asset_opt.map(|a| a.path.as_str()).unwrap_or("")
    };

    if !effective_path.is_empty()
        && let Some(fid) = path_to_file_id.get(effective_path)
    {
        let reader = file_id_to_reader
            .get(fid)
            .cloned()
            .unwrap_or_else(|| json!({ "type": "FFmpegReader", "path": effective_path }));
        return (fid.clone(), reader);
    }

    let fid = file_id_gen.next();
    let fobj = if let Some(asset) = asset_opt {
        build_openshot_file_json(&fid, asset, seq_fps, sample_rate)
    } else {
        let synthetic = MediaAsset {
            id: fid.clone(),
            name: clip.name.clone(),
            path: clip.media_path.clone(),
            proxy_path: None,
            media_kind: clip.media_kind,
            width: clip.source_width,
            height: clip.source_height,
            frame_rate: clip.source_fps,
            duration_frames: clip.source_out_frame.max(clip.duration_frames()),
            source_tc_frame: 0,
            source_tc_string: "00:00:00:00".into(),
            audio_channels: if clip.media_kind == MediaKind::Image { 0 } else { 2 },
            audio_sample_rate: if clip.media_kind == MediaKind::Image {
                0
            } else {
                sample_rate
            },
            audio_stream_channels: Vec::new(),
            audio_track_mappings: Vec::new(),
            color_space: None,
            video_codec: None,
            audio_codec: None,
            alpha_mode: Default::default(),
            data_levels: Default::default(),
            pixel_aspect_ratio: None,
            rotation_deg: None,
            label_name: None,
            label_preset_index: None,
            mark_in: None,
            mark_out: None,
            markers: Vec::new(),
            metadata: Default::default(),
            custom_metadata: Default::default(),
        };
        build_openshot_file_json(&fid, &synthetic, seq_fps, sample_rate)
    };

    if !effective_path.is_empty() {
        path_to_file_id.insert(effective_path.to_string(), fid.clone());
    }
    file_id_to_reader.insert(fid.clone(), fobj.clone());
    files_json.push(fobj.clone());
    (fid, fobj)
}

fn build_openshot_file_json(
    fid: &str,
    asset: &MediaAsset,
    fallback_fps: Rational,
    fallback_sr: u32,
) -> Value {
    let fps = if asset.frame_rate.num > 0 && asset.frame_rate.den > 0 {
        asset.frame_rate
    } else {
        fallback_fps
    };
    let fps_f = fps.as_f64();
    let is_image = asset.media_kind == MediaKind::Image;
    let has_video = asset.media_kind == MediaKind::Video || is_image;
    let has_audio = asset.media_kind == MediaKind::Audio
        || (asset.media_kind == MediaKind::Video && asset.audio_channels > 0);
    let reader_type = if is_image {
        "QtImageReader"
    } else {
        "FFmpegReader"
    };
    let media_type = match asset.media_kind {
        MediaKind::Image => "image",
        MediaKind::Audio => "audio",
        _ => "video",
    };
    let dur_frames = if is_image {
        asset.duration_frames.max((3600.0 * fps_f).round() as i64)
    } else {
        asset.duration_frames.max(1)
    };
    let dur_sec = dur_frames as f64 / fps_f;
    let channels = if has_audio {
        if asset.audio_channels > 0 {
            asset.audio_channels
        } else {
            2
        }
    } else {
        0
    };
    let sr = if has_audio {
        if asset.audio_sample_rate >= 8_000 {
            asset.audio_sample_rate
        } else {
            fallback_sr
        }
    } else {
        0
    };
    let (par_n, par_d) = float_to_par(asset.pixel_aspect_ratio.unwrap_or(1.0));
    let (dar_n, dar_d) = reduce_ratio(
        i64::from(asset.width.max(1)) * par_n,
        i64::from(asset.height.max(1)) * par_d,
    );

    let mut m = Map::new();
    m.insert("id".into(), Value::String(fid.to_string()));
    m.insert("type".into(), Value::String(reader_type.into()));
    m.insert("path".into(), Value::String(asset.path.clone()));
    m.insert("name".into(), Value::String(asset.name.clone()));
    m.insert("media_type".into(), Value::String(media_type.into()));
    m.insert("has_video".into(), Value::Bool(has_video));
    m.insert("has_audio".into(), Value::Bool(has_audio));
    m.insert("has_single_image".into(), Value::Bool(is_image));
    m.insert("width".into(), Value::from(asset.width));
    m.insert("height".into(), Value::from(asset.height));
    m.insert(
        "fps".into(),
        json!({ "num": fps.num.max(1), "den": fps.den.max(1) }),
    );
    m.insert(
        "video_timebase".into(),
        json!({ "num": fps.den.max(1), "den": fps.num.max(1) }),
    );
    m.insert(
        "audio_timebase".into(),
        json!({ "num": 1, "den": sr.max(1) }),
    );
    m.insert(
        "pixel_ratio".into(),
        json!({ "num": par_n, "den": par_d }),
    );
    m.insert(
        "display_ratio".into(),
        json!({ "num": dar_n, "den": dar_d }),
    );
    m.insert("duration".into(), Value::from(dur_sec));
    m.insert("video_length".into(), Value::from(dur_frames));
    m.insert("file_size".into(), Value::from(0));
    m.insert("sample_rate".into(), Value::from(sr));
    m.insert("channels".into(), Value::from(channels));
    m.insert(
        "channel_layout".into(),
        Value::from(if has_audio {
            channels_to_openshot_layout(channels)
        } else {
            LAYOUT_MONO
        }),
    );
    m.insert(
        "vcodec".into(),
        Value::String(asset.video_codec.clone().unwrap_or_default()),
    );
    m.insert(
        "acodec".into(),
        Value::String(asset.audio_codec.clone().unwrap_or_default()),
    );
    m.insert("interlaced_frame".into(), Value::Bool(false));
    m.insert("top_field_first".into(), Value::Bool(true));

    if let Some(keywords) = asset.metadata.get("Keywords")
        && !keywords.is_empty()
    {
        m.insert("tags".into(), Value::String(keywords.clone()));
    }
    if let Some(mi) = asset.mark_in {
        m.insert("start".into(), Value::from(mi as f64 / fps_f));
    }
    if let Some(mo) = asset.mark_out {
        m.insert("end".into(), Value::from(mo as f64 / fps_f));
    }
    if let Some(ref proxy) = asset.proxy_path
        && !proxy.is_empty()
    {
        m.insert(
            "proxy_reader".into(),
            json!({
                "type": "FFmpegReader",
                "path": proxy,
                "has_video": has_video,
                "has_audio": has_audio,
                "width": asset.width,
                "height": asset.height,
                "fps": { "num": fps.num.max(1), "den": fps.den.max(1) },
                "duration": dur_sec,
            }),
        );
    }

    Value::Object(m)
}

fn build_qt_text_reader_for_title(
    title: &TitleData,
    seq_w: u32,
    seq_h: u32,
    seq_fps: Rational,
    clip_dur_sec: f64,
) -> (Value, Value) {
    let style = &title.style;
    let font_family = style
        .font_family
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or("Helvetica Neue");
    let font_style_lower = style
        .font_style
        .as_deref()
        .unwrap_or("")
        .to_ascii_lowercase();
    let font_bold = font_style_lower.contains("bold");
    let font_italic = font_style_lower.contains("italic") || font_style_lower.contains("oblique");
    let scale_from_1080 = f64::from(seq_h.max(1)) / 1080.0;
    let font_size = (style.font_size.unwrap_or(72.0) * scale_from_1080)
        .round()
        .max(12.0) as i32;
    let text_color = format_hex_rgb(style.color_rgb.unwrap_or([255, 255, 255]));
    let bg_color = if style.background_enabled {
        format_hex_argb(style.background_rgb.unwrap_or([0, 0, 0]), 255)
    } else {
        "#00000000".into()
    };
    let (align_str, gravity) = match style.alignment {
        TextAlignment::Left => ("left", GRAVITY_TOP_LEFT),
        TextAlignment::Center => ("center", GRAVITY_TOP),
        TextAlignment::Right => ("right", GRAVITY_TOP_RIGHT),
    };
    let box_w = seq_w.max(64);
    let box_h = (seq_h / 4).max(64);
    let dur = clip_dur_sec.max(3600.0);
    let vlen = (dur * seq_fps.as_f64()).round() as i64;

    let direct_text = json!({
        "version": 1,
        "text": title.text,
        "font_family": font_family,
        "font_bold": font_bold,
        "font_italic": font_italic,
        "font_size": font_size,
        "letter_spacing": 0,
        "line_spacing": 1.0,
        "color": text_color,
        "background": bg_color,
        "alignment": align_str,
        "background_padding": 12,
        "background_corner": 0,
        "stroke_width": 0,
        "stroke": "#000000",
        "border_width": 0,
        "border": "#ffffff",
        "width": box_w,
        "height": box_h,
    });

    let reader = json!({
        "type": "QtTextReader",
        "path": "",
        "media_type": "image",
        "has_video": true,
        "has_audio": false,
        "has_single_image": true,
        "width": box_w,
        "height": box_h,
        "text": title.text,
        "font": format!("{font_family},{font_size},-1,5,{},{},0,0,0,0", if font_bold { 75 } else { 50 }, if font_italic { 1 } else { 0 }),
        "text_color": text_color,
        "background_color": bg_color,
        "document_layout": true,
        "gravity": gravity,
        "fps": { "num": seq_fps.num.max(1), "den": seq_fps.den.max(1) },
        "video_timebase": { "num": seq_fps.den.max(1), "den": seq_fps.num.max(1) },
        "duration": dur,
        "video_length": vlen,
        "direct_text": direct_text,
    });

    (reader, direct_text)
}

fn build_qt_text_reader_for_solid(
    solid: SolidColorData,
    seq_w: u32,
    seq_h: u32,
    seq_fps: Rational,
    clip_dur_sec: f64,
) -> (Value, Value) {
    let alpha_u8 = (solid.alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
    let bg_color = format_hex_argb(solid.color_rgb, alpha_u8);
    let dur = clip_dur_sec.max(3600.0);
    let vlen = (dur * seq_fps.as_f64()).round() as i64;
    let direct_text = json!({
        "version": 1,
        "text": "",
        "font_family": "Helvetica Neue",
        "font_bold": false,
        "font_italic": false,
        "font_size": 12,
        "color": "#00000000",
        "background": bg_color,
        "alignment": "center",
        "width": seq_w,
        "height": seq_h,
    });
    let reader = json!({
        "type": "QtTextReader",
        "path": "",
        "media_type": "image",
        "has_video": true,
        "has_audio": false,
        "has_single_image": true,
        "width": seq_w,
        "height": seq_h,
        "text": "",
        "font": "Helvetica Neue,12",
        "text_color": "#00000000",
        "background_color": bg_color,
        "document_layout": false,
        "gravity": GRAVITY_CENTER,
        "fps": { "num": seq_fps.num.max(1), "den": seq_fps.den.max(1) },
        "video_timebase": { "num": seq_fps.den.max(1), "den": seq_fps.num.max(1) },
        "duration": dur,
        "video_length": vlen,
        "direct_text": direct_text,
    });
    (reader, direct_text)
}

#[allow(clippy::too_many_arguments)]
fn build_openshot_video_clip_json(
    cid: &str,
    fid: &str,
    reader_val: Value,
    direct_text_opt: Option<Value>,
    vclip: &Clip,
    linked_audio: Option<&Clip>,
    layer_num: i64,
    seq_fps_f: f64,
    include_lumetri_grades: bool,
    fx_id_gen: &mut IdGen,
) -> (Value, bool) {
    let pos_sec = vclip.start_frame as f64 / seq_fps_f;
    let clip_dur_sec = (vclip.duration_frames().max(1) as f64) / seq_fps_f;
    let src_fps_f = if vclip.source_fps.num > 0 && vclip.source_fps.den > 0 {
        vclip.source_fps.as_f64()
    } else {
        seq_fps_f
    };
    let src_in_sec = if vclip.source_kind.is_synthetic() {
        0.0
    } else {
        (vclip.source_in_frame.max(0) as f64) / src_fps_f
    };

    let (start_sec, end_sec, time_kf) = build_clip_timing_and_retime(
        vclip,
        src_in_sec,
        clip_dur_sec,
        seq_fps_f,
        src_fps_f,
    );

    let m = &vclip.motion;
    let sign_x = if m.flip_h { -1.0 } else { 1.0 };
    let sign_y = if m.flip_v { -1.0 } else { 1.0 };

    let scale_x_kf = build_scalar_kf(
        (m.scale / 100.0) * sign_x,
        &m.scale_keyframes,
        start_sec,
        seq_fps_f,
        |v| (v / 100.0) * sign_x,
    );
    let sy_static = m.scale_y.unwrap_or(m.scale);
    let sy_curve: &[ScalarKeyframe] = if !m.scale_y_keyframes.is_empty() {
        &m.scale_y_keyframes
    } else if m.scale_y.is_none() {
        &m.scale_keyframes
    } else {
        &[]
    };
    let scale_y_kf = build_scalar_kf(
        (sy_static / 100.0) * sign_y,
        sy_curve,
        start_sec,
        seq_fps_f,
        |v| (v / 100.0) * sign_y,
    );

    // Position: IR position_y is +UP; OpenShot location_y is +DOWN -> negate Y!
    let (loc_x_kf, loc_y_kf) = build_point_kfs(
        m.position_x,
        -m.position_y,
        &m.position_keyframes,
        start_sec,
        seq_fps_f,
        |x, y| (x, -y),
    );
    let rot_kf = build_scalar_kf(
        m.rotation,
        &m.rotation_keyframes,
        start_sec,
        seq_fps_f,
        |v| v,
    );
    let (orig_x_kf, orig_y_kf) = build_point_kfs(
        0.5 + m.anchor_x,
        0.5 + m.anchor_y,
        &m.anchor_keyframes,
        start_sec,
        seq_fps_f,
        |x, y| (0.5 + x, 0.5 + y),
    );

    // Opacity + optional video fade-in / fade-out handles
    let alpha_kf = build_opacity_kf(vclip, start_sec, clip_dur_sec, seq_fps_f);

    // Audio properties from linked audio clip (if merged)
    let (has_audio_val, volume_kf, channel_filter_val) = if let Some(aclip) = linked_audio {
        let vkf = build_volume_kf(aclip, start_sec, clip_dur_sec, seq_fps_f);
        let ch_f = if aclip.audio_source_channels.len() == 1 {
            (aclip.audio_source_channels[0].1 as i32 - 1).max(0)
        } else {
            -1
        };
        (1.0, vkf, f64::from(ch_f))
    } else {
        (0.0, OsKeyframe::constant(1.0), -1.0)
    };

    // Clip effects
    let mut effects_arr: Vec<Value> = Vec::new();

    // Crop effect
    if m.crop_left.abs() > 1e-4
        || m.crop_right.abs() > 1e-4
        || m.crop_top.abs() > 1e-4
        || m.crop_bottom.abs() > 1e-4
        || !m.crop_left_keyframes.is_empty()
        || !m.crop_right_keyframes.is_empty()
        || !m.crop_top_keyframes.is_empty()
        || !m.crop_bottom_keyframes.is_empty()
    {
        effects_arr.push(build_openshot_crop_effect(
            &fx_id_gen.next(),
            m,
            start_sec,
            seq_fps_f,
        ));
    }

    // Color grades -> OpenShot ColorGrade
    let mut had_grade = false;
    if include_lumetri_grades {
        for grade in &vclip.lumetri_effects {
            if grade.has_primary_adjustments() {
                effects_arr.push(build_openshot_color_grade_effect(&fx_id_gen.next(), grade));
                had_grade = true;
            }
        }
    }

    // Video effects
    for fx in &vclip.effects {
        if let Some(os_fx) = build_openshot_effect_from_ir(&fx_id_gen.next(), fx) {
            effects_arr.push(os_fx);
        }
    }

    // Linked audio pitch & effects
    if let Some(aclip) = linked_audio {
        if aclip.pitch_semitones.abs() > 1e-4 {
            effects_arr.push(build_openshot_pitch_shift_effect(
                &fx_id_gen.next(),
                aclip.pitch_semitones,
            ));
        }
        for fx in &aclip.effects {
            if let Some(os_fx) = build_openshot_effect_from_ir(&fx_id_gen.next(), fx) {
                effects_arr.push(os_fx);
            }
        }
    }

    // Perspective 4-corner pin
    let (c1x, c1y, c2x, c2y, c3x, c3y, c4x, c4y) = if let Some(pin) = m.corner_pin
        && !pin.is_identity()
        && [
            pin.top_left.0,
            pin.top_left.1,
            pin.top_right.0,
            pin.top_right.1,
            pin.bot_right.0,
            pin.bot_right.1,
            pin.bot_left.0,
            pin.bot_left.1,
        ]
        .iter()
        .all(|v| v.is_finite())
    {
        (
            pin.top_left.0,
            pin.top_left.1,
            1.0 + pin.top_right.0,
            pin.top_right.1,
            1.0 + pin.bot_right.0,
            1.0 + pin.bot_right.1,
            pin.bot_left.0,
            1.0 + pin.bot_left.1,
        )
    } else {
        (-1.0, -1.0, -1.0, -1.0, -1.0, -1.0, -1.0, -1.0)
    };

    let mut obj = Map::new();
    obj.insert("id".into(), Value::String(cid.to_string()));
    obj.insert("file_id".into(), Value::String(fid.to_string()));
    obj.insert("title".into(), Value::String(vclip.name.clone()));
    obj.insert("layer".into(), Value::from(layer_num));
    obj.insert("position".into(), Value::from(pos_sec));
    obj.insert("start".into(), Value::from(start_sec));
    obj.insert("end".into(), Value::from(end_sec));
    obj.insert("duration".into(), Value::from(end_sec - start_sec));
    obj.insert("gravity".into(), Value::from(GRAVITY_CENTER));
    obj.insert("scale".into(), Value::from(SCALE_FIT));
    obj.insert("location_coordinate_system".into(), Value::String("canvas".into()));
    obj.insert("anchor".into(), Value::from(0));
    obj.insert("mixing".into(), Value::from(0));
    obj.insert(
        "composite".into(),
        Value::from(blend_to_openshot_composite(vclip.blend_mode)),
    );
    obj.insert("waveform".into(), Value::Bool(false));
    obj.insert("reader_orientation_mode".into(), Value::String("reader".into()));
    obj.insert("scale_x".into(), serde_json::to_value(&scale_x_kf).unwrap());
    obj.insert("scale_y".into(), serde_json::to_value(&scale_y_kf).unwrap());
    obj.insert("location_x".into(), serde_json::to_value(&loc_x_kf).unwrap());
    obj.insert("location_y".into(), serde_json::to_value(&loc_y_kf).unwrap());
    obj.insert("rotation".into(), serde_json::to_value(&rot_kf).unwrap());
    obj.insert("origin_x".into(), serde_json::to_value(&orig_x_kf).unwrap());
    obj.insert("origin_y".into(), serde_json::to_value(&orig_y_kf).unwrap());
    obj.insert("shear_x".into(), serde_json::to_value(OsKeyframe::constant(0.0)).unwrap());
    obj.insert("shear_y".into(), serde_json::to_value(OsKeyframe::constant(0.0)).unwrap());
    obj.insert("alpha".into(), serde_json::to_value(&alpha_kf).unwrap());
    obj.insert("time".into(), serde_json::to_value(&time_kf).unwrap());
    obj.insert("volume".into(), serde_json::to_value(&volume_kf).unwrap());
    obj.insert("has_video".into(), serde_json::to_value(OsKeyframe::constant(1.0)).unwrap());
    obj.insert("has_audio".into(), serde_json::to_value(OsKeyframe::constant(has_audio_val)).unwrap());
    obj.insert(
        "channel_filter".into(),
        serde_json::to_value(OsKeyframe::constant(channel_filter_val)).unwrap(),
    );
    obj.insert(
        "channel_mapping".into(),
        serde_json::to_value(OsKeyframe::constant(-1.0)).unwrap(),
    );
    obj.insert("perspective_c1_x".into(), serde_json::to_value(OsKeyframe::constant(c1x)).unwrap());
    obj.insert("perspective_c1_y".into(), serde_json::to_value(OsKeyframe::constant(c1y)).unwrap());
    obj.insert("perspective_c2_x".into(), serde_json::to_value(OsKeyframe::constant(c2x)).unwrap());
    obj.insert("perspective_c2_y".into(), serde_json::to_value(OsKeyframe::constant(c2y)).unwrap());
    obj.insert("perspective_c3_x".into(), serde_json::to_value(OsKeyframe::constant(c3x)).unwrap());
    obj.insert("perspective_c3_y".into(), serde_json::to_value(OsKeyframe::constant(c3y)).unwrap());
    obj.insert("perspective_c4_x".into(), serde_json::to_value(OsKeyframe::constant(c4x)).unwrap());
    obj.insert("perspective_c4_y".into(), serde_json::to_value(OsKeyframe::constant(c4y)).unwrap());
    obj.insert("effects".into(), Value::Array(effects_arr));
    obj.insert("reader".into(), reader_val);
    if let Some(dt) = direct_text_opt {
        obj.insert("direct_text".into(), dt);
    }

    (Value::Object(obj), had_grade)
}

fn build_openshot_audio_clip_json(
    cid: &str,
    fid: &str,
    reader_val: Value,
    aclip: &Clip,
    layer_num: i64,
    seq_fps_f: f64,
    fx_id_gen: &mut IdGen,
) -> Value {
    let pos_sec = aclip.start_frame as f64 / seq_fps_f;
    let clip_dur_sec = (aclip.duration_frames().max(1) as f64) / seq_fps_f;
    let src_fps_f = if aclip.source_fps.num > 0 && aclip.source_fps.den > 0 {
        aclip.source_fps.as_f64()
    } else {
        seq_fps_f
    };
    let src_in_sec = (aclip.source_in_frame.max(0) as f64) / src_fps_f;

    let (start_sec, end_sec, time_kf) = build_clip_timing_and_retime(
        aclip,
        src_in_sec,
        clip_dur_sec,
        seq_fps_f,
        src_fps_f,
    );

    let volume_kf = build_volume_kf(aclip, start_sec, clip_dur_sec, seq_fps_f);
    let ch_f = if aclip.audio_source_channels.len() == 1 {
        (aclip.audio_source_channels[0].1 as i32 - 1).max(0)
    } else {
        -1
    };

    let mut effects_arr = Vec::new();
    if aclip.pitch_semitones.abs() > 1e-4 {
        effects_arr.push(build_openshot_pitch_shift_effect(
            &fx_id_gen.next(),
            aclip.pitch_semitones,
        ));
    }
    for fx in &aclip.effects {
        if let Some(os_fx) = build_openshot_effect_from_ir(&fx_id_gen.next(), fx) {
            effects_arr.push(os_fx);
        }
    }

    json!({
        "id": cid,
        "file_id": fid,
        "title": aclip.name,
        "layer": layer_num,
        "position": pos_sec,
        "start": start_sec,
        "end": end_sec,
        "duration": end_sec - start_sec,
        "gravity": GRAVITY_CENTER,
        "scale": SCALE_FIT,
        "location_coordinate_system": "canvas",
        "anchor": 0,
        "mixing": 0,
        "composite": 0,
        "waveform": false,
        "reader_orientation_mode": "reader",
        "scale_x": OsKeyframe::constant(1.0),
        "scale_y": OsKeyframe::constant(1.0),
        "location_x": OsKeyframe::constant(0.0),
        "location_y": OsKeyframe::constant(0.0),
        "rotation": OsKeyframe::constant(0.0),
        "origin_x": OsKeyframe::constant(0.5),
        "origin_y": OsKeyframe::constant(0.5),
        "shear_x": OsKeyframe::constant(0.0),
        "shear_y": OsKeyframe::constant(0.0),
        "alpha": OsKeyframe::constant(1.0),
        "time": time_kf,
        "volume": volume_kf,
        "has_video": OsKeyframe::constant(0.0),
        "has_audio": OsKeyframe::constant(1.0),
        "channel_filter": OsKeyframe::constant(f64::from(ch_f)),
        "channel_mapping": OsKeyframe::constant(-1.0),
        "effects": effects_arr,
        "reader": reader_val,
    })
}

fn build_clip_timing_and_retime(
    clip: &Clip,
    src_in_sec: f64,
    clip_dur_sec: f64,
    seq_fps_f: f64,
    src_fps_f: f64,
) -> (f64, f64, OsKeyframe) {
    // Variable speed ramp
    if clip.speed_keyframes.len() >= 2 {
        let start_sec = 0.0;
        let end_sec = clip_dur_sec;
        let pts: Vec<OsPoint> = clip
            .speed_keyframes
            .iter()
            .map(|sk| {
                let x = (sk.timeline_sec * seq_fps_f).round() + 1.0;
                let y = (sk.source_sec * seq_fps_f).round() + 1.0;
                let interp = if sk.ease_in_sec > 1e-4 || sk.ease_out_sec > 1e-4 {
                    INTERP_BEZIER
                } else {
                    INTERP_LINEAR
                };
                OsPoint::new(x, y, interp)
            })
            .collect();
        return (start_sec, end_sec, OsKeyframe::from_points(pts));
    }

    // Freeze frame (`speed_percent == 0.0`)
    if clip.speed_percent.abs() < 1e-3 {
        let hold_y = (src_in_sec * seq_fps_f).round() + 1.0;
        let end_x = (clip_dur_sec * seq_fps_f).round() + 1.0;
        return (
            0.0,
            clip_dur_sec,
            OsKeyframe::from_points(vec![
                OsPoint::new(1.0, hold_y, INTERP_LINEAR),
                OsPoint::new(end_x, hold_y, INTERP_LINEAR),
            ]),
        );
    }

    // Constant non-100% speed or reverse
    let effective_speed = if clip.reversed && clip.speed_percent > 0.0 {
        -clip.speed_percent
    } else {
        clip.speed_percent
    };
    if (effective_speed - 100.0).abs() > 0.05 || clip.reversed {
        let src_out_sec = (clip.source_out_frame.max(0) as f64) / src_fps_f;
        let (y0_sec, y1_sec) = if effective_speed < 0.0 {
            let hi = src_out_sec.max(src_in_sec + clip_dur_sec * (effective_speed.abs() / 100.0));
            let lo = src_in_sec.min(hi);
            (hi, lo)
        } else {
            let lo = src_in_sec;
            let hi = if (src_out_sec - src_in_sec).abs() > 1e-4 {
                src_out_sec
            } else {
                src_in_sec + clip_dur_sec * (effective_speed / 100.0)
            };
            (lo, hi)
        };
        let end_x = (clip_dur_sec * seq_fps_f).round() + 1.0;
        return (
            0.0,
            clip_dur_sec,
            OsKeyframe::from_points(vec![
                OsPoint::new(1.0, (y0_sec * seq_fps_f).round() + 1.0, INTERP_LINEAR),
                OsPoint::new(end_x, (y1_sec * seq_fps_f).round() + 1.0, INTERP_LINEAR),
            ]),
        );
    }

    // Normal 1x forward playback
    let start_sec = src_in_sec;
    let end_sec = start_sec + clip_dur_sec;
    (start_sec, end_sec, OsKeyframe::constant(1.0))
}

fn build_scalar_kf<F>(
    static_val: f64,
    keyframes: &[ScalarKeyframe],
    clip_start_sec: f64,
    seq_fps_f: f64,
    map_val: F,
) -> OsKeyframe
where
    F: Fn(f64) -> f64,
{
    if keyframes.len() <= 1 {
        return OsKeyframe::constant(static_val);
    }
    let pts = keyframes
        .iter()
        .map(|kf| {
            let x = ((clip_start_sec + kf.time_sec) * seq_fps_f).round() + 1.0;
            OsPoint::new(x, map_val(kf.value), ir_interp_to_openshot(kf.interpolation))
        })
        .collect();
    OsKeyframe::from_points(pts)
}

fn build_point_kfs<F>(
    static_x: f64,
    static_y: f64,
    keyframes: &[PointKeyframe],
    clip_start_sec: f64,
    seq_fps_f: f64,
    map_xy: F,
) -> (OsKeyframe, OsKeyframe)
where
    F: Fn(f64, f64) -> (f64, f64),
{
    if keyframes.len() <= 1 {
        return (
            OsKeyframe::constant(static_x),
            OsKeyframe::constant(static_y),
        );
    }
    let mut px = Vec::with_capacity(keyframes.len());
    let mut py = Vec::with_capacity(keyframes.len());
    for kf in keyframes {
        let fx = ((clip_start_sec + kf.time_sec) * seq_fps_f).round() + 1.0;
        let (vx, vy) = map_xy(kf.x, kf.y);
        let interp = ir_interp_to_openshot(kf.interpolation);
        px.push(OsPoint::new(fx, vx, interp));
        py.push(OsPoint::new(fx, vy, interp));
    }
    (OsKeyframe::from_points(px), OsKeyframe::from_points(py))
}

fn build_opacity_kf(
    clip: &Clip,
    clip_start_sec: f64,
    clip_dur_sec: f64,
    seq_fps_f: f64,
) -> OsKeyframe {
    if clip.opacity_keyframes.len() > 1 {
        return build_scalar_kf(
            (clip.opacity / 100.0).clamp(0.0, 1.0),
            &clip.opacity_keyframes,
            clip_start_sec,
            seq_fps_f,
            |v| (v / 100.0).clamp(0.0, 1.0),
        );
    }
    let base_alpha = (clip.opacity / 100.0).clamp(0.0, 1.0);
    if clip.fade_in_frames > 0 || clip.fade_out_frames > 0 {
        return build_fade_curve_kf(
            base_alpha,
            clip.fade_in_frames,
            clip.fade_out_frames,
            clip_start_sec,
            clip_dur_sec,
            seq_fps_f,
        );
    }
    OsKeyframe::constant(base_alpha)
}

fn build_volume_kf(
    clip: &Clip,
    clip_start_sec: f64,
    clip_dur_sec: f64,
    seq_fps_f: f64,
) -> OsKeyframe {
    if clip.volume_keyframes.len() > 1 {
        return build_scalar_kf(
            db_to_linear(clip.volume_db),
            &clip.volume_keyframes,
            clip_start_sec,
            seq_fps_f,
            db_to_linear,
        );
    }
    let base_amp = db_to_linear(clip.volume_db);
    if clip.fade_in_frames > 0 || clip.fade_out_frames > 0 {
        return build_fade_curve_kf(
            base_amp,
            clip.fade_in_frames,
            clip.fade_out_frames,
            clip_start_sec,
            clip_dur_sec,
            seq_fps_f,
        );
    }
    OsKeyframe::constant(base_amp)
}

fn build_fade_curve_kf(
    base_val: f64,
    fade_in_frames: i64,
    fade_out_frames: i64,
    clip_start_sec: f64,
    clip_dur_sec: f64,
    seq_fps_f: f64,
) -> OsKeyframe {
    let mut pts = Vec::new();
    let x0 = (clip_start_sec * seq_fps_f).round() + 1.0;
    let x1 = ((clip_start_sec + clip_dur_sec) * seq_fps_f).round() + 1.0;
    if x1 <= x0 + 1e-4 {
        return OsKeyframe::constant(base_val);
    }
    let fi = fade_in_frames.max(0) as f64;
    let fo = fade_out_frames.max(0) as f64;
    let fade_in_end = (x0 + fi).min(x1);
    let fade_out_start = (x1 - fo).max(x0);

    if fi > 0.0 && fo > 0.0 {
        pts.push(OsPoint::new(x0, 0.0, INTERP_BEZIER));
        if fade_in_end < fade_out_start - 1e-4 {
            pts.push(OsPoint::new(fade_in_end, base_val, INTERP_BEZIER));
            pts.push(OsPoint::new(fade_out_start, base_val, INTERP_BEZIER));
        } else {
            let mid = (x0 + (x1 - x0) * (fi / (fi + fo))).clamp(x0, x1);
            if mid > x0 + 1e-4 && mid < x1 - 1e-4 {
                pts.push(OsPoint::new(mid, base_val, INTERP_BEZIER));
            }
        }
        pts.push(OsPoint::new(x1, 0.0, INTERP_BEZIER));
    } else if fi > 0.0 {
        pts.push(OsPoint::new(x0, 0.0, INTERP_BEZIER));
        if fade_in_end > x0 + 1e-4 {
            pts.push(OsPoint::new(fade_in_end, base_val, INTERP_BEZIER));
        }
    } else if fo > 0.0 {
        if fade_out_start > x0 + 1e-4 {
            pts.push(OsPoint::new(x0, base_val, INTERP_LINEAR));
        }
        pts.push(OsPoint::new(fade_out_start, base_val, INTERP_BEZIER));
        if x1 > fade_out_start + 1e-4 {
            pts.push(OsPoint::new(x1, 0.0, INTERP_BEZIER));
        }
    }
    OsKeyframe::from_points(pts)
}

fn build_openshot_crop_effect(
    fx_id: &str,
    m: &nle_core::MotionTransform,
    clip_start_sec: f64,
    seq_fps_f: f64,
) -> Value {
    let to_frac = |v: f64| (v / 100.0).clamp(0.0, 1.0);
    json!({
        "id": fx_id,
        "type": "Crop",
        "class_name": "Crop",
        "name": "Crop",
        "has_video": true,
        "has_audio": false,
        "apply_before_clip": true,
        "left": build_scalar_kf(to_frac(m.crop_left), &m.crop_left_keyframes, clip_start_sec, seq_fps_f, to_frac),
        "right": build_scalar_kf(to_frac(m.crop_right), &m.crop_right_keyframes, clip_start_sec, seq_fps_f, to_frac),
        "top": build_scalar_kf(to_frac(m.crop_top), &m.crop_top_keyframes, clip_start_sec, seq_fps_f, to_frac),
        "bottom": build_scalar_kf(to_frac(m.crop_bottom), &m.crop_bottom_keyframes, clip_start_sec, seq_fps_f, to_frac),
        "x": OsKeyframe::constant(0.0),
        "y": OsKeyframe::constant(0.0),
        "resize": false,
    })
}

fn build_openshot_color_grade_effect(fx_id: &str, g: &LumetriData) -> Value {
    let temp = (g.temperature.unwrap_or(0.0) / 100.0).clamp(-1.0, 1.0);
    let tint = (g.tint.unwrap_or(0.0) / 100.0).clamp(-1.0, 1.0);
    let exp = g.exposure.unwrap_or(0.0).clamp(-4.0, 4.0);
    let contrast = (g.contrast.unwrap_or(0.0) / 100.0).clamp(-1.0, 2.0);
    let highlights = (g.highlights.unwrap_or(0.0) / 100.0).clamp(-1.0, 1.0);
    let shadows = (g.shadows.unwrap_or(0.0) / 100.0).clamp(-1.0, 1.0);
    let sat = (g.saturation.unwrap_or(100.0) / 100.0).clamp(0.0, 4.0);
    let vibrance = (g.vibrance.unwrap_or(0.0) / 100.0).clamp(-1.0, 1.0);

    let wheels_enabled = g.shadows_wheel.is_some_and(|w| !w.is_neutral())
        || g.midtones_wheel.is_some_and(|w| !w.is_neutral())
        || g.highlights_wheel.is_some_and(|w| !w.is_neutral())
        || g.offset_rgb
            .is_some_and(|rgb| rgb.iter().any(|v| v.abs() > 1e-5));

    let wheels = json!({
        "enabled": wheels_enabled,
        "enabled_keyframes": OsKeyframe::constant(if wheels_enabled { 1.0 } else { 0.0 }),
        "global": build_global_wheel_json(g.offset_rgb),
        "shadows": build_wheel_json(g.shadows_wheel),
        "midtones": build_wheel_json(g.midtones_wheel),
        "highlights": build_wheel_json(g.highlights_wheel),
    });

    let (c_all, c_red, c_green, c_blue) = if let Some(ref curves) = g.curves {
        (
            build_animated_curve_json(&curves.luma),
            build_animated_curve_json(&curves.red),
            build_animated_curve_json(&curves.green),
            build_animated_curve_json(&curves.blue),
        )
    } else {
        (
            build_animated_curve_json(&[]),
            build_animated_curve_json(&[]),
            build_animated_curve_json(&[]),
            build_animated_curve_json(&[]),
        )
    };

    json!({
        "id": fx_id,
        "type": "ColorGrade",
        "class_name": "ColorGrade",
        "name": "Color Grade",
        "has_video": true,
        "has_audio": false,
        "apply_before_clip": true,
        "temperature": OsKeyframe::constant(temp),
        "tint": OsKeyframe::constant(tint),
        "exposure": OsKeyframe::constant(exp),
        "contrast": OsKeyframe::constant(contrast),
        "highlights": OsKeyframe::constant(highlights),
        "shadows": OsKeyframe::constant(shadows),
        "saturation": OsKeyframe::constant(sat),
        "vibrance": OsKeyframe::constant(vibrance),
        "mix": OsKeyframe::constant(1.0),
        "wheels": wheels,
        "curve_all": c_all,
        "curve_red": c_red,
        "curve_green": c_green,
        "curve_blue": c_blue,
        "lut_path": "",
        "lut_intensity": OsKeyframe::constant(1.0),
    })
}

fn build_wheel_json(wheel: Option<ColorWheel>) -> Value {
    let w = wheel.unwrap_or_default();
    let rgb = hue_to_rgb_u8(w.hue_deg);
    let amount = w.saturation.clamp(0.0, 1.0);
    let luma = ((w.luma - 0.5) * 2.0).clamp(-1.0, 1.0);
    json!({
        "color": format_hex_rgb(rgb),
        "color_keyframes": OsColor::rgba(rgb[0], rgb[1], rgb[2], 255),
        "amount": amount,
        "amount_keyframes": OsKeyframe::constant(amount),
        "luma": luma,
        "luma_keyframes": OsKeyframe::constant(luma),
    })
}

fn build_global_wheel_json(offset: Option<[f64; 3]>) -> Value {
    let Some([dr, dg, db]) = offset else {
        return build_wheel_json(None);
    };
    let luma = ((dr + dg + db) / 3.0).clamp(-1.0, 1.0);
    let cr = dr - luma;
    let cg = dg - luma;
    let cb = db - luma;
    let max_d = cr.abs().max(cg.abs()).max(cb.abs());
    let amount = (2.0 * max_d).clamp(0.0, 1.0);
    let (r, g, b) = if amount > 1e-6 {
        (
            (0.5 + cr / amount).clamp(0.0, 1.0),
            (0.5 + cg / amount).clamp(0.0, 1.0),
            (0.5 + cb / amount).clamp(0.0, 1.0),
        )
    } else {
        (0.5, 0.5, 0.5)
    };
    let rgb = [
        (r * 255.0).round() as u8,
        (g * 255.0).round() as u8,
        (b * 255.0).round() as u8,
    ];
    json!({
        "color": format_hex_rgb(rgb),
        "color_keyframes": OsColor::rgba(rgb[0], rgb[1], rgb[2], 255),
        "amount": amount,
        "amount_keyframes": OsKeyframe::constant(amount),
        "luma": luma,
        "luma_keyframes": OsKeyframe::constant(luma),
    })
}

fn hue_to_rgb_u8(hue_deg: f64) -> [u8; 3] {
    let h = hue_deg.rem_euclid(360.0) / 60.0;
    let x = 1.0 - (h % 2.0 - 1.0).abs();
    let (r, g, b) = if h < 1.0 {
        (1.0, x, 0.0)
    } else if h < 2.0 {
        (x, 1.0, 0.0)
    } else if h < 3.0 {
        (0.0, 1.0, x)
    } else if h < 4.0 {
        (0.0, x, 1.0)
    } else if h < 5.0 {
        (x, 0.0, 1.0)
    } else {
        (1.0, 0.0, x)
    };
    [
        (r * 255.0).round() as u8,
        (g * 255.0).round() as u8,
        (b * 255.0).round() as u8,
    ]
}

fn build_animated_curve_json(pts: &[ColorCurvePoint]) -> Value {
    if pts.is_empty() {
        return json!({
            "enabled": OsKeyframe::constant(0.0),
            "nodes": [
                {
                    "id": 0,
                    "x": OsKeyframe::constant(0.0),
                    "y": OsKeyframe::constant(0.0),
                    "left_handle_x": OsKeyframe::constant(0.5),
                    "left_handle_y": OsKeyframe::constant(1.0),
                    "right_handle_x": OsKeyframe::constant(0.5),
                    "right_handle_y": OsKeyframe::constant(0.0),
                    "interpolation": INTERP_LINEAR,
                    "handle_type": 0,
                },
                {
                    "id": 1,
                    "x": OsKeyframe::constant(1.0),
                    "y": OsKeyframe::constant(1.0),
                    "left_handle_x": OsKeyframe::constant(0.5),
                    "left_handle_y": OsKeyframe::constant(1.0),
                    "right_handle_x": OsKeyframe::constant(0.5),
                    "right_handle_y": OsKeyframe::constant(0.0),
                    "interpolation": INTERP_LINEAR,
                    "handle_type": 0,
                }
            ]
        });
    }
    let nodes: Vec<Value> = pts
        .iter()
        .enumerate()
        .map(|(i, p)| {
            json!({
                "id": i,
                "x": OsKeyframe::constant(p.x.clamp(0.0, 1.0)),
                "y": OsKeyframe::constant(p.y.clamp(0.0, 1.0)),
                "left_handle_x": OsKeyframe::constant(0.5),
                "left_handle_y": OsKeyframe::constant(1.0),
                "right_handle_x": OsKeyframe::constant(0.5),
                "right_handle_y": OsKeyframe::constant(0.0),
                "interpolation": INTERP_LINEAR,
                "handle_type": 0,
            })
        })
        .collect();
    json!({
        "enabled": OsKeyframe::constant(1.0),
        "nodes": nodes,
    })
}

fn build_openshot_pitch_shift_effect(fx_id: &str, semitones: f64) -> Value {
    json!({
        "id": fx_id,
        "type": "PitchShift",
        "class_name": "PitchShift",
        "name": "Pitch Shift",
        "has_video": false,
        "has_audio": true,
        "pitch": OsKeyframe::constant(semitones.clamp(-24.0, 24.0)),
        "mix": OsKeyframe::constant(1.0),
        "preserve_formants": 0,
        "quality": 1,
    })
}

fn build_openshot_effect_from_ir(fx_id: &str, fx: &EffectInstance) -> Option<Value> {
    if !fx.enabled {
        return None;
    }
    let mn = fx.match_name.trim();
    let os_type = if let Some(rest) = mn.strip_prefix("openshot.") {
        rest
    } else {
        match mn {
            "AE.ADBE Gaussian Blur 2"
            | "AE.ADBE Gaussian Blur"
            | "AE.Impact_Blur_FX"
            | "com.blackmagicdesign.resolvefx.gaussianblur"
            | "com.blackmagicdesign.resolvefx.blur.gaussian"
            | "fc.gaussian_blur"
            | "filmcraft.gaussian_blur"
            | "kdenlive.avfilter.gblur" => "Blur",
            "AE.ADBE Mosaic"
            | "AE.Impact_Mosaic_FX"
            | "com.blackmagicdesign.resolvefx.mosaicblur"
            | "com.blackmagicdesign.resolvefx.stylize.mosaicblur"
            | "fc.mosaic"
            | "filmcraft.mosaic"
            | "kdenlive.frei0r.pixeliz0r" => "Pixelate",
            "AE.ADBE Sharpen"
            | "AE.ADBE Unsharp Mask"
            | "com.blackmagicdesign.resolvefx.sharpen"
            | "com.blackmagicdesign.resolvefx.blur.sharpen"
            | "fc.sharpen"
            | "filmcraft.sharpen" => "Sharpen",
            "AE.ADBE Ultra Key"
            | "com.blackmagicdesign.resolvefx.key.3d"
            | "fc.ultra_key"
            | "filmcraft.ultra_key" => "ChromaKey",
            "AE.ADBE Invert" => "Negate",
            "AE.ADBE SubspaceStabilizer" | "fc.warp_stabilizer" | "filmcraft.stabilizer" => {
                "Stabilizer"
            }
            "AE.ADBE Parametric EQ" | "fc.parametric_eq" | "filmcraft.parametric_eq" => {
                "ParametricEQ"
            }
            "AE.ADBE Dynamics" | "fc.dynamics" | "filmcraft.dynamics" => "Compressor",
            "AE.ADBE Delay" => "Delay",
            "AE.ADBE Multitap Delay" => "Echo",
            _ => return None,
        }
    };

    let param_f64 = |keys: &[&str], def: f64| -> f64 {
        for k in keys {
            if let Some(p) = fx
                .parameters
                .iter()
                .find(|p| p.id.eq_ignore_ascii_case(k) || p.name.eq_ignore_ascii_case(k))
                && let Ok(v) = p.value.trim().parse::<f64>()
                && v.is_finite()
            {
                return v;
            }
        }
        def
    };

    // Extract optional quad mask bounds for Blur/Pixelate (first enabled mask)
    let active_mask = fx.masks.iter().find(|mask| mask.enabled);
    let mask_inverted = active_mask.is_some_and(|mask| mask.inverted);
    let (ml, mt, mr, mb) = active_mask
        .map(|mask| match &mask.geometry {
            nle_core::MaskGeometry::Quad { corners } => {
                let min_x = corners.iter().map(|c| c.0).fold(1.0_f64, f64::min).clamp(0.0, 1.0);
                let max_x = corners.iter().map(|c| c.0).fold(0.0_f64, f64::max).clamp(0.0, 1.0);
                let min_y = corners.iter().map(|c| c.1).fold(1.0_f64, f64::min).clamp(0.0, 1.0);
                let max_y = corners.iter().map(|c| c.1).fold(0.0_f64, f64::max).clamp(0.0, 1.0);
                (min_x, min_y, (1.0 - max_x).clamp(0.0, 1.0), (1.0 - max_y).clamp(0.0, 1.0))
            }
            nle_core::MaskGeometry::Ellipse {
                center_x,
                center_y,
                radius_x,
                radius_y,
                ..
            } => (
                (center_x - radius_x).clamp(0.0, 1.0),
                (center_y - radius_y).clamp(0.0, 1.0),
                (1.0 - (center_x + radius_x)).clamp(0.0, 1.0),
                (1.0 - (center_y + radius_y)).clamp(0.0, 1.0),
            ),
            _ => (0.0, 0.0, 0.0, 0.0),
        })
        .unwrap_or((0.0, 0.0, 0.0, 0.0));

    let is_audio = fx.media_kind == TrackKind::Audio;
    let mut m = Map::new();
    m.insert("id".into(), Value::String(fx_id.to_string()));
    m.insert("type".into(), Value::String(os_type.to_string()));
    m.insert("class_name".into(), Value::String(os_type.to_string()));
    m.insert("name".into(), Value::String(fx.display_name.clone()));
    m.insert("has_video".into(), Value::Bool(!is_audio));
    m.insert("has_audio".into(), Value::Bool(is_audio));

    match os_type {
        "Blur" => {
            let hr = param_f64(&["horizontal_radius", "blurriness", "radius", "sigma"], 5.0);
            let vr = param_f64(&["vertical_radius", "blurriness", "radius", "sigma"], hr);
            let sigma = param_f64(&["sigma"], 3.0);
            let iters = param_f64(&["iterations"], 3.0);
            m.insert("horizontal_radius".into(), serde_json::to_value(OsKeyframe::constant(hr)).unwrap());
            m.insert("vertical_radius".into(), serde_json::to_value(OsKeyframe::constant(vr)).unwrap());
            m.insert("sigma".into(), serde_json::to_value(OsKeyframe::constant(sigma)).unwrap());
            m.insert("iterations".into(), serde_json::to_value(OsKeyframe::constant(iters)).unwrap());
            m.insert("left".into(), serde_json::to_value(OsKeyframe::constant(ml)).unwrap());
            m.insert("top".into(), serde_json::to_value(OsKeyframe::constant(mt)).unwrap());
            m.insert("right".into(), serde_json::to_value(OsKeyframe::constant(mr)).unwrap());
            m.insert("bottom".into(), serde_json::to_value(OsKeyframe::constant(mb)).unwrap());
            if mask_inverted {
                m.insert("mask_invert".into(), Value::Bool(true));
            }
        }
        "Pixelate" => {
            let px = param_f64(&["pixelization", "amount", "size"], 0.5).clamp(0.0, 0.9999);
            m.insert("pixelization".into(), serde_json::to_value(OsKeyframe::constant(px)).unwrap());
            m.insert("left".into(), serde_json::to_value(OsKeyframe::constant(ml)).unwrap());
            m.insert("top".into(), serde_json::to_value(OsKeyframe::constant(mt)).unwrap());
            m.insert("right".into(), serde_json::to_value(OsKeyframe::constant(mr)).unwrap());
            m.insert("bottom".into(), serde_json::to_value(OsKeyframe::constant(mb)).unwrap());
            if mask_inverted {
                m.insert("mask_invert".into(), Value::Bool(true));
            }
        }
        "Sharpen" => {
            let amt = param_f64(&["amount", "sharpen"], 0.5);
            let rad = param_f64(&["radius"], 1.0);
            let thr = param_f64(&["threshold"], 0.0);
            m.insert("amount".into(), serde_json::to_value(OsKeyframe::constant(amt)).unwrap());
            m.insert("radius".into(), serde_json::to_value(OsKeyframe::constant(rad)).unwrap());
            m.insert("threshold".into(), serde_json::to_value(OsKeyframe::constant(thr)).unwrap());
        }
        "ChromaKey" => {
            let fuzz = param_f64(&["fuzz", "tolerance", "similarity"], 5.0);
            let [r, g, b, a] = fx
                .parameters
                .iter()
                .find(|p| p.id.eq_ignore_ascii_case("color") || p.name.eq_ignore_ascii_case("color"))
                .and_then(|p| parse_hex_color(&p.value))
                .unwrap_or([0, 255, 0, 255]);
            m.insert("color".into(), serde_json::to_value(OsColor::rgba(r, g, b, a)).unwrap());
            m.insert("fuzz".into(), serde_json::to_value(OsKeyframe::constant(fuzz)).unwrap());
        }
        "Compressor" => {
            m.insert("threshold".into(), serde_json::to_value(OsKeyframe::constant(param_f64(&["threshold"], -20.0))).unwrap());
            m.insert("ratio".into(), serde_json::to_value(OsKeyframe::constant(param_f64(&["ratio"], 4.0))).unwrap());
            m.insert("attack".into(), serde_json::to_value(OsKeyframe::constant(param_f64(&["attack"], 10.0))).unwrap());
            m.insert("release".into(), serde_json::to_value(OsKeyframe::constant(param_f64(&["release"], 100.0))).unwrap());
            m.insert("makeup_gain".into(), serde_json::to_value(OsKeyframe::constant(param_f64(&["makeup_gain"], 0.0))).unwrap());
            m.insert("bypass".into(), serde_json::to_value(OsKeyframe::constant(0.0)).unwrap());
        }
        "ParametricEQ" => {
            let filter_type = fx
                .parameters
                .iter()
                .find(|p| p.id.eq_ignore_ascii_case("filter_type"))
                .and_then(|p| p.value.trim().parse::<i64>().ok())
                .unwrap_or(6); // PEAKING_NOTCH
            m.insert("filter_type".into(), Value::from(filter_type));
            m.insert("frequency".into(), serde_json::to_value(OsKeyframe::constant(param_f64(&["frequency"], 1000.0))).unwrap());
            m.insert("q_factor".into(), serde_json::to_value(OsKeyframe::constant(param_f64(&["q_factor", "q"], 1.0))).unwrap());
            m.insert("gain".into(), serde_json::to_value(OsKeyframe::constant(param_f64(&["gain"], 0.0))).unwrap());
        }
        _ => {
            // Forward existing numeric/string parameters verbatim for native OpenShot round-trip
            for p in &fx.parameters {
                if let Ok(v) = p.value.trim().parse::<f64>()
                    && v.is_finite()
                {
                    m.insert(p.id.clone(), serde_json::to_value(OsKeyframe::constant(v)).unwrap());
                } else if p.value == "true" || p.value == "false" {
                    m.insert(p.id.clone(), Value::Bool(p.value == "true"));
                } else {
                    m.insert(p.id.clone(), Value::String(p.value.clone()));
                }
            }
        }
    }

    Some(Value::Object(m))
}

fn build_openshot_transition_json(
    fx_id: &str,
    trans: &Transition,
    layer_num: i64,
    seq_fps_f: f64,
) -> Value {
    let pos_sec = trans.start_frame as f64 / seq_fps_f;
    let dur_frames = trans.end_frame.saturating_sub(trans.start_frame).max(1);
    let dur_sec = dur_frames as f64 / seq_fps_f;

    let mask_path = trans
        .parameters
        .get("openshot_mask_path")
        .cloned()
        .unwrap_or_else(|| {
            let lower = format!("{} {}", trans.name, trans.effect_id).to_ascii_lowercase();
            let dir = trans
                .parameters
                .get("direction")
                .map(|s| s.to_ascii_lowercase())
                .unwrap_or_default();
            if lower.contains("iris") || lower.contains("circle") {
                "@transitions/common/circle_in_to_out.svg".into()
            } else if lower.contains("wipe") {
                match dir.as_str() {
                    "right_to_left" => "@transitions/common/wipe_right_to_left.svg".into(),
                    "top_to_bottom" => "@transitions/common/wipe_top_to_bottom.svg".into(),
                    "bottom_to_top" => "@transitions/common/wipe_bottom_to_top.svg".into(),
                    _ => "@transitions/common/wipe_left_to_right.svg".into(),
                }
            } else {
                "@transitions/common/fade.svg".into()
            }
        });

    let contrast_val = trans
        .parameters
        .get("softness")
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|v| v.is_finite())
        .unwrap_or(3.0);

    let brightness = OsKeyframe::from_points(vec![
        OsPoint::new(1.0, 1.0, INTERP_BEZIER),
        OsPoint::new((dur_frames as f64) + 1.0, -1.0, INTERP_BEZIER),
    ]);

    let mask_reader = json!({
        "type": "QtImageReader",
        "path": mask_path,
        "has_video": true,
        "has_audio": false,
        "has_single_image": true,
    });

    json!({
        "id": fx_id,
        "type": "Mask",
        "class_name": "Mask",
        "title": if trans.name.is_empty() { "Transition" } else { trans.name.as_str() },
        "layer": layer_num,
        "position": pos_sec,
        "start": 0.0,
        "end": dur_sec,
        "duration": dur_sec,
        "brightness": brightness,
        "contrast": OsKeyframe::constant(contrast_val),
        "replace_image": false,
        "fade_audio_hint": false,
        "mask_invert": false,
        "reader": mask_reader,
        "mask_reader": mask_reader,
    })
}

fn build_openshot_caption_effect_json(
    fx_id: &str,
    track: &SubtitleTrack,
    layer_num: i64,
    end_sec: f64,
    seq_fps_f: f64,
) -> Value {
    let mut vtt = String::new();
    for cue in &track.cues {
        if !cue.enabled || cue.text.trim().is_empty() {
            continue;
        }
        let sf = cue.start_frame.max(0);
        let ef = cue.end_frame.max(sf.saturating_add(1));
        let s = (sf as f64) / seq_fps_f;
        let e = (ef as f64) / seq_fps_f;
        vtt.push_str(&format!(
            "{} --> {}\n{}\n\n",
            format_vtt_ts(s),
            format_vtt_ts(e),
            cue.text.trim()
        ));
    }

    let font_name = track
        .style
        .font_family
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or("sans");
    let font_size = (track.style.font_size.unwrap_or(48.0) / (1920.0 / 600.0)).clamp(6.0, 200.0);
    let fg = track.style.color_rgb.unwrap_or([255, 255, 255]);
    let bg = track.style.background_rgb.unwrap_or([0, 0, 0]);
    let bg_alpha = if track.style.background_enabled {
        0.75
    } else {
        0.0
    };
    let top_margin = track.style.position_y.unwrap_or(0.75).clamp(0.0, 0.95);

    json!({
        "id": fx_id,
        "type": "Caption",
        "class_name": "Caption",
        "name": track.name,
        "layer": layer_num,
        "position": 0.0,
        "start": 0.0,
        "end": end_sec,
        "duration": end_sec,
        "has_video": true,
        "has_audio": false,
        "caption_text": vtt,
        "caption_font": font_name,
        "font_size": OsKeyframe::constant(font_size),
        "font_alpha": OsKeyframe::constant(1.0),
        "color": OsColor::rgba(fg[0], fg[1], fg[2], 255),
        "stroke": OsColor::rgba(0, 0, 0, 255),
        "stroke_width": OsKeyframe::constant(0.5),
        "background": OsColor::rgba(bg[0], bg[1], bg[2], 255),
        "background_alpha": OsKeyframe::constant(bg_alpha),
        "background_corner": OsKeyframe::constant(10.0),
        "background_padding": OsKeyframe::constant(20.0),
        "left": OsKeyframe::constant(0.1),
        "top": OsKeyframe::constant(top_margin),
        "right": OsKeyframe::constant(0.1),
        "bottom": OsKeyframe::constant(0.0),
        "fade_in": OsKeyframe::constant(0.0),
        "fade_out": OsKeyframe::constant(0.0),
        "line_spacing": OsKeyframe::constant(1.0),
    })
}

fn format_vtt_ts(secs: f64) -> String {
    let total_ms = (secs.max(0.0) * 1000.0).round() as u64;
    let ms = total_ms % 1000;
    let total_s = total_ms / 1000;
    let s = total_s % 60;
    let m = (total_s / 60) % 60;
    let h = total_s / 3600;
    format!("{h:02}:{m:02}:{s:02}.{ms:03}")
}

fn build_openshot_marker_json(mid: &str, m: &Marker, seq_fps_f: f64) -> Value {
    let color = match m.color.to_ascii_lowercase().as_str() {
        "green" => "green",
        "red" => "red",
        "yellow" | "gold" => "yellow",
        "orange" => "orange",
        "purple" | "violet" => "purple",
        "pink" | "rose" | "magenta" => "pink",
        "cyan" => "cyan",
        _ => "blue",
    };
    let mut obj = Map::new();
    obj.insert("id".into(), Value::String(mid.to_string()));
    obj.insert(
        "position".into(),
        Value::from((m.frame.max(0) as f64) / seq_fps_f),
    );
    obj.insert("icon".into(), Value::String(format!("{color}.png")));
    obj.insert("vector".into(), Value::String(color.to_string()));
    if !m.name.is_empty() {
        obj.insert("name".into(), Value::String(m.name.clone()));
    }
    Value::Object(obj)
}

fn float_to_par(par: f64) -> (i64, i64) {
    if !par.is_finite() || !(0.01..=100.0).contains(&par) || (par - 1.0).abs() < 1e-3 {
        return (1, 1);
    }
    if (par - 4.0 / 3.0).abs() < 1e-2 {
        return (4, 3);
    }
    if (par - 1.5).abs() < 1e-2 {
        return (3, 2);
    }
    if (par - 2.0).abs() < 1e-2 {
        return (2, 1);
    }
    reduce_ratio((par * 1000.0).round() as i64, 1000)
}

//! Pure-Rust reader for OpenShot Video Editor (`.osp`) JSON project files (v2.x–v4.x).

use super::schema::*;
use nle_core::{
    BlendMode, Clip, ClipSourceKind, ColorCurvePoint, ColorCurves, ColorWheel, CornerPin,
    EffectCategory,
    EffectInstance, EffectParameter, KeyframeInterpolation, LumetriData, Marker, MarkerScope,
    MaskBlendMode, MaskGeometry, MaskLayer, MediaAsset, MediaKind, MotionTransform, NleError,
    NleFormat, NleResult, PointKeyframe, Project, ProjectReader, Rational, ScalarKeyframe,
    Sequence, SequenceKind, SolidColorData, SpeedKeyframe, SubtitleCue, SubtitleTrack,
    TextAlignment, TextStyle, TitleData, TitleKind, Track, TrackKind, Transition,
    frames_to_timecode, linear_to_db, slice_speed_curve,
};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

pub struct OpenShotReader;

impl ProjectReader for OpenShotReader {
    fn format(&self) -> NleFormat {
        NleFormat::OpenShot
    }

    fn read_file(&self, path: &Path) -> NleResult<Project> {
        read_openshot_file(path)
    }
}

/// Read an OpenShot `.osp` project file from disk into the canonical [`Project`] IR.
pub fn read_openshot_file(path: &Path) -> NleResult<Project> {
    let bytes = crate::read_file_bytes_bounded(path, "OpenShot .osp file")?;
    let default_name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("OpenShot Project");

    // Detect legacy OpenShot 1.x Python pickle binary files early with a helpful message.
    let raw = std::str::from_utf8(&bytes).map_err(|_| {
        NleError::InvalidFormat(
            "OpenShot 1.x binary pickle .osp projects are not supported; re-save the project in OpenShot 2.x/3.x/4.x (JSON .osp format).".into(),
        )
    })?;
    let trimmed = raw.trim_start_matches('\u{feff}').trim_start();
    if !trimmed.starts_with('{') {
        return Err(NleError::InvalidFormat(
            "OpenShot .osp file is not a modern UTF-8 JSON project (legacy OpenShot 1.x pickle projects are not supported).".into(),
        ));
    }

    let mut project = parse_openshot_str_with_base(raw, default_name, path.parent())?;
    project.source_path = Some(path.to_string_lossy().into_owned());
    Ok(project)
}

/// Parse an OpenShot `.osp` JSON string into the canonical [`Project`] IR.
pub fn parse_openshot_str(raw: &str, default_name: &str) -> NleResult<Project> {
    parse_openshot_str_with_base(raw, default_name, None)
}

pub(crate) fn parse_openshot_str_with_base(
    raw: &str,
    default_name: &str,
    project_dir: Option<&Path>,
) -> NleResult<Project> {
    let trimmed = raw.trim_start_matches('\u{feff}').trim();
    if !trimmed.starts_with('{') {
        return Err(NleError::InvalidFormat(
            "OpenShot .osp project root must be a JSON object (OpenShot 1.x pickle projects are not supported).".into(),
        ));
    }

    let root_val: Value = serde_json::from_str(trimmed)
        .map_err(|e| NleError::InvalidFormat(format!("Invalid OpenShot .osp JSON: {e}")))?;
    let root_obj = root_val
        .as_object()
        .ok_or_else(|| NleError::InvalidFormat("OpenShot .osp root must be a JSON object".into()))?;

    // Sanity check that this looks like an OpenShot project (has at least one of layers/clips/files/fps).
    if !root_obj.contains_key("clips")
        && !root_obj.contains_key("layers")
        && !root_obj.contains_key("files")
    {
        return Err(NleError::InvalidFormat(
            "JSON object does not appear to be an OpenShot .osp project (missing clips/layers/files).".into(),
        ));
    }

    let osp: OsProject = serde_json::from_value(root_val)
        .map_err(|e| NleError::InvalidFormat(format!("Failed to decode OpenShot .osp schema: {e}")))?;

    convert_os_project(osp, default_name, project_dir)
}

fn convert_os_project(
    osp: OsProject,
    default_name: &str,
    project_dir: Option<&Path>,
) -> NleResult<Project> {
    let profile_obj = osp.profile_settings.as_ref().and_then(Value::as_object);

    let seq_fps = osp
        .fps
        .and_then(OsFraction::to_fps_rational)
        .or_else(|| {
            profile_obj
                .and_then(|p| p.get("fps"))
                .and_then(|v| serde_json::from_value::<OsFraction>(v.clone()).ok())
                .and_then(OsFraction::to_fps_rational)
        })
        .unwrap_or(Rational::FPS_30);
    let seq_fps_f = seq_fps.as_f64();

    let seq_width = osp
        .width
        .filter(|&w| w > 0)
        .or_else(|| {
            profile_obj
                .and_then(|p| p.get("width"))
                .and_then(Value::as_u64)
                .and_then(|w| u32::try_from(w).ok())
                .filter(|&w| w > 0)
        })
        .unwrap_or(1280);
    let seq_height = osp
        .height
        .filter(|&h| h > 0)
        .or_else(|| {
            profile_obj
                .and_then(|p| p.get("height"))
                .and_then(Value::as_u64)
                .and_then(|h| u32::try_from(h).ok())
                .filter(|&h| h > 0)
        })
        .unwrap_or(720);
    let sample_rate = osp.sample_rate.filter(|&sr| sr >= 8_000).unwrap_or(48_000);
    let project_channels = osp.channels.filter(|&c| c > 0).unwrap_or(2);

    let interlaced = osp.interlaced_frame.unwrap_or_else(|| {
        profile_obj
            .and_then(|p| p.get("progressive"))
            .and_then(Value::as_bool)
            .is_some_and(|prog| !prog)
    });

    let openshot_qt_ver = osp
        .version
        .as_ref()
        .map(|v| v.openshot_qt.as_str())
        .unwrap_or("");
    let is_beta_inverted_alpha = openshot_qt_ver == "0.0.0";

    // Project metadata
    let mut project_metadata = BTreeMap::new();
    if let Some(ref v) = osp.version {
        if !v.openshot_qt.is_empty() {
            project_metadata.insert("openshot_qt_version".into(), v.openshot_qt.clone());
            project_metadata.insert("source_version".into(), format!("OpenShot {}", v.openshot_qt));
        }
        if !v.libopenshot.is_empty() {
            project_metadata.insert("libopenshot_version".into(), v.libopenshot.clone());
        }
    }
    if let Some(ref prof) = osp.profile
        && !prof.is_empty()
    {
        project_metadata.insert("openshot_profile".into(), prof.clone());
    }

    // 1. Parse project `files[]` into `MediaAsset` lookup table
    let mut file_map: HashMap<String, Value> = HashMap::new();
    let mut media_assets: Vec<MediaAsset> = Vec::new();
    let mut seen_asset_ids: HashMap<String, usize> = HashMap::new();

    for (idx, file_val) in osp.files.iter().enumerate() {
        let Some(obj) = file_val.as_object() else {
            continue;
        };
        let file_id = json_str(obj, "id")
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("os_file_{}", idx + 1));
        file_map.insert(file_id.clone(), file_val.clone());

        // Generated QtTextReader files have empty path; they become synthetic Title clips on timeline.
        let reader_type = json_str(obj, "type").unwrap_or_default();
        let raw_path = json_str(obj, "path").unwrap_or_default();
        if reader_type == "QtTextReader" && raw_path.is_empty() {
            continue;
        }
        if raw_path.is_empty() {
            continue;
        }

        let resolved_path = resolve_openshot_path(&raw_path, project_dir, default_name);
        let asset = build_media_asset_from_reader(
            &file_id,
            obj,
            &resolved_path,
            seq_fps,
            sample_rate,
            project_dir,
            default_name,
        );
        seen_asset_ids.insert(file_id, media_assets.len());
        media_assets.push(asset);
    }

    // 2. Collect all layers (explicit `layers[]` + any layer referenced by clips/effects)
    let mut layer_meta: BTreeMap<i64, OsLayer> = BTreeMap::new();
    for (idx, layer) in osp.layers.iter().enumerate() {
        let num = layer
            .number
            .unwrap_or_else(|| ((idx as i64) + 1) * 1_000_000);
        layer_meta.insert(
            num,
            OsLayer {
                id: if layer.id.is_empty() {
                    format!("L{}", idx + 1)
                } else {
                    layer.id.clone()
                },
                label: layer.label.clone(),
                number: Some(num),
                y: layer.y,
                lock: layer.lock,
            },
        );
    }
    for clip_val in &osp.clips {
        if let Some(layer_num) = clip_val.get("layer").and_then(json_as_i64) {
            layer_meta.entry(layer_num).or_insert_with(|| OsLayer {
                id: format!("L_{layer_num}"),
                label: String::new(),
                number: Some(layer_num),
                y: 0,
                lock: false,
            });
        }
    }

    // Per-layer video & audio clips and transitions, keyed by OpenShot layer number (ascending = bottom to top).
    let mut video_clips_by_layer: BTreeMap<i64, Vec<Clip>> = BTreeMap::new();
    let mut audio_clips_by_layer: BTreeMap<i64, Vec<Clip>> = BTreeMap::new();
    let mut video_transitions_by_layer: BTreeMap<i64, Vec<Transition>> = BTreeMap::new();
    let mut audio_transitions_by_layer: BTreeMap<i64, Vec<Transition>> = BTreeMap::new();
    let mut subtitle_tracks: Vec<SubtitleTrack> = Vec::new();

    // 3. Parse clips
    for (clip_idx, clip_val) in osp.clips.iter().enumerate() {
        let Some(obj) = clip_val.as_object() else {
            continue;
        };

        let clip_id = json_str(obj, "id")
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("os_clip_{}", clip_idx + 1));
        let layer_num = obj.get("layer").and_then(json_as_i64).unwrap_or(1_000_000);
        let position_sec = obj.get("position").and_then(json_as_f64).unwrap_or(0.0);
        let start_sec = obj
            .get("start")
            .and_then(json_as_f64)
            .unwrap_or(0.0)
            .max(0.0);
        let raw_end = obj.get("end").and_then(json_as_f64);
        let raw_dur = obj.get("duration").and_then(json_as_f64);
        let min_frame_sec = 1.0 / seq_fps_f.max(1e-3);
        let end_sec = match raw_end {
            Some(e) if e.is_finite() && e > start_sec => e,
            _ => {
                let d = raw_dur.unwrap_or(1.0).max(min_frame_sec);
                let candidate = start_sec + d;
                if candidate.is_finite() {
                    candidate
                } else {
                    start_sec + min_frame_sec
                }
            }
        };
        let clip_dur_sec = {
            let d = end_sec - start_sec;
            if d.is_finite() {
                d.max(min_frame_sec)
            } else {
                min_frame_sec
            }
        };

        let start_frame = (position_sec * seq_fps_f).round() as i64;
        let dur_frames = (clip_dur_sec * seq_fps_f).round().max(1.0) as i64;
        let end_frame = start_frame.saturating_add(dur_frames);

        // Look up associated file entry and clip reader
        let file_id_opt = json_str(obj, "file_id").filter(|s| !s.is_empty());
        let file_obj = file_id_opt
            .as_deref()
            .and_then(|fid| file_map.get(fid))
            .and_then(Value::as_object);
        let reader_obj = obj.get("reader").and_then(Value::as_object);

        let reader_type = reader_obj
            .and_then(|r| json_str(r, "type"))
            .or_else(|| file_obj.and_then(|f| json_str(f, "type")))
            .unwrap_or_default();

        let raw_path = reader_obj
            .and_then(|r| json_str(r, "path"))
            .filter(|s| !s.is_empty())
            .or_else(|| {
                file_obj
                    .and_then(|f| json_str(f, "path"))
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or_default();
        let resolved_path = resolve_openshot_path(&raw_path, project_dir, default_name);

        let clip_title = json_str(obj, "title")
            .filter(|s| !s.is_empty())
            .or_else(|| file_obj.and_then(|f| json_str(f, "name")).filter(|s| !s.is_empty()))
            .or_else(|| cross_platform_file_name(&resolved_path).map(String::from))
            .unwrap_or_else(|| format!("Clip {}", clip_idx + 1));

        // Determine source FPS and dimensions
        let source_fps = reader_obj
            .and_then(|r| r.get("fps"))
            .and_then(|v| serde_json::from_value::<OsFraction>(v.clone()).ok())
            .and_then(OsFraction::to_fps_rational)
            .or_else(|| {
                file_obj
                    .and_then(|f| f.get("fps"))
                    .and_then(|v| serde_json::from_value::<OsFraction>(v.clone()).ok())
                    .and_then(OsFraction::to_fps_rational)
            })
            .unwrap_or(seq_fps);
        let source_width = reader_obj
            .and_then(|r| r.get("width").and_then(Value::as_u64))
            .or_else(|| file_obj.and_then(|f| f.get("width").and_then(Value::as_u64)))
            .map(|v| v as u32)
            .unwrap_or(seq_width);
        let source_height = reader_obj
            .and_then(|r| r.get("height").and_then(Value::as_u64))
            .or_else(|| file_obj.and_then(|f| f.get("height").and_then(Value::as_u64)))
            .map(|v| v as u32)
            .unwrap_or(seq_height);

        // Determine whether this clip is a native direct_text / QtTextReader title or SolidColor
        let direct_text_val = obj
            .get("direct_text")
            .or_else(|| file_obj.and_then(|f| f.get("direct_text")));
        let is_qt_text = reader_type == "QtTextReader" || direct_text_val.is_some();

        let (source_kind, title_data, solid_color) = if is_qt_text {
            parse_qt_text_clip(reader_obj, direct_text_val, seq_width, seq_height)
        } else if let Some(svg_title) = try_parse_svg_title(&resolved_path, project_dir, seq_height) {
            (ClipSourceKind::Title, Some(svg_title), None)
        } else {
            (ClipSourceKind::Media, None, None)
        };

        // Ensure referenced media file exists in `media_assets`
        let media_id = if source_kind.is_synthetic() {
            String::new()
        } else {
            let mid = file_id_opt
                .clone()
                .unwrap_or_else(|| format!("os_media_{}", clip_idx + 1));
            if !seen_asset_ids.contains_key(&mid) && !resolved_path.is_empty() {
                let merged_obj = reader_obj.or(file_obj);
                if let Some(mobj) = merged_obj {
                    let asset = build_media_asset_from_reader(
                        &mid,
                        mobj,
                        &resolved_path,
                        seq_fps,
                        sample_rate,
                        project_dir,
                        default_name,
                    );
                    seen_asset_ids.insert(mid.clone(), media_assets.len());
                    media_assets.push(asset);
                }
            }
            mid
        };

        // Determine media_kind and stream presence (reader flags + clip-level has_video / has_audio overrides)
        let reader_has_single_image = reader_obj
            .and_then(|r| r.get("has_single_image").and_then(Value::as_bool))
            .or_else(|| file_obj.and_then(|f| f.get("has_single_image").and_then(Value::as_bool)))
            .unwrap_or(false);
        let reader_has_video = reader_obj
            .and_then(|r| r.get("has_video").and_then(Value::as_bool))
            .or_else(|| file_obj.and_then(|f| f.get("has_video").and_then(Value::as_bool)))
            .unwrap_or(is_qt_text || reader_has_single_image || reader_type == "QtImageReader");
        let reader_has_audio = reader_obj
            .and_then(|r| r.get("has_audio").and_then(Value::as_bool))
            .or_else(|| file_obj.and_then(|f| f.get("has_audio").and_then(Value::as_bool)))
            .unwrap_or(false);

        let clip_start_x = (start_sec * seq_fps_f).round() + 1.0;
        let has_video_override =
            parse_keyframe_value(obj.get("has_video")).value_at(clip_start_x, -1.0);
        let has_audio_override =
            parse_keyframe_value(obj.get("has_audio")).value_at(clip_start_x, -1.0);

        let emit_video = if source_kind.is_synthetic() {
            true
        } else if has_video_override.round() as i32 == 0 {
            false
        } else if has_video_override.round() as i32 == 1 {
            true
        } else {
            reader_has_video || reader_has_single_image
        };

        let emit_audio = if source_kind.is_synthetic()
            || reader_has_single_image
            || has_audio_override.round() as i32 == 0
        {
            false
        } else if has_audio_override.round() as i32 == 1 {
            true
        } else {
            reader_has_audio
        };

        let media_kind = if reader_has_single_image || reader_type == "QtImageReader" || is_qt_text
        {
            MediaKind::Image
        } else if emit_video {
            MediaKind::Video
        } else if emit_audio {
            MediaKind::Audio
        } else {
            MediaKind::Unknown
        };

        // Parse speed / time remapping (`clip.time`)
        let source_fps_f = source_fps.as_f64();
        let mut source_in_frame = (start_sec * source_fps_f).round() as i64;
        let mut source_out_frame = (end_sec * source_fps_f).round() as i64;
        let mut speed_percent = 100.0;
        let mut reversed = false;
        let mut speed_keyframes: Vec<SpeedKeyframe> = Vec::new();

        let time_kf = parse_keyframe_value(obj.get("time"));
        if time_kf.points.len() >= 2
            && let Some(sliced) = parse_openshot_time_curve(
                &time_kf,
                start_sec,
                clip_dur_sec,
                seq_fps_f,
            )
        {
            speed_percent = sliced.speed_percent;
            reversed = sliced.reversed;
            speed_keyframes = sliced.speed_keyframes;
            source_in_frame = (sliced.source_min_sec.max(0.0) * source_fps_f).round() as i64;
            source_out_frame = (sliced
                .source_max_sec
                .max(sliced.source_min_sec)
                .max(0.0)
                * source_fps_f)
                .round() as i64;
        }

        // Parse clip-level transforms, opacity, blend mode, volume, channel filter
        let mut motion = parse_openshot_motion(
            obj,
            start_sec,
            clip_dur_sec,
            seq_fps_f,
            seq_width,
            seq_height,
            source_width,
            source_height,
        );

        // Legacy OpenShot 2.5.x clip-level crop_x/crop_y/crop_width/crop_height properties
        apply_legacy_25_crop(obj, &mut motion, clip_start_x);

        // Opacity (`alpha`: 0.0..1.0 -> 0.0..100.0%)
        let mut alpha_kf = parse_keyframe_value(obj.get("alpha"));
        if is_beta_inverted_alpha {
            for pt in &mut alpha_kf.points {
                pt.co.y = 1.0 - pt.co.y;
            }
        }
        let (opacity, opacity_keyframes) = extract_scalar_curve(
            &alpha_kf,
            1.0,
            start_sec,
            clip_dur_sec,
            seq_fps_f,
            |v| (v * 100.0).clamp(0.0, 100.0),
        );

        let blend_mode = obj
            .get("composite")
            .and_then(json_as_i64)
            .map(|c| openshot_composite_to_blend(c as i32))
            .unwrap_or(BlendMode::Normal);

        // Volume (`volume`: linear 0.0..1.0+ -> dB)
        let vol_kf = parse_keyframe_value(obj.get("volume"));
        let (volume_db, volume_keyframes) = extract_scalar_curve(
            &vol_kf,
            1.0,
            start_sec,
            clip_dur_sec,
            seq_fps_f,
            linear_to_db,
        );

        // Channel filter (`-1` = all channels, `0` = L, `1` = R, ...)
        let channel_filter = parse_keyframe_value(obj.get("channel_filter"))
            .value_at(clip_start_x, -1.0)
            .round();
        let channel_filter = if channel_filter.is_finite() && (0.0..=64.0).contains(&channel_filter)
        {
            Some(channel_filter as u32)
        } else {
            None
        };
        let audio_source_channels = if let Some(cf) = channel_filter {
            vec![(1, cf + 1)]
        } else {
            Vec::new()
        };

        // Parse clip effects (`clip.effects[]`)
        let mut lumetri_effects: Vec<LumetriData> = Vec::new();
        let mut video_effects: Vec<EffectInstance> = Vec::new();
        let mut audio_effects: Vec<EffectInstance> = Vec::new();
        let mut pitch_semitones = 0.0;

        if let Some(effects_arr) = obj.get("effects").and_then(Value::as_array) {
            for (fx_idx, fx_val) in effects_arr.iter().enumerate() {
                let Some(fx_obj) = fx_val.as_object() else {
                    continue;
                };
                let fx_type = json_str(fx_obj, "type")
                    .or_else(|| json_str(fx_obj, "class_name"))
                    .unwrap_or_default();
                if fx_type.is_empty() {
                    continue;
                }
                match fx_type.as_str() {
                    "Crop" => {
                        apply_crop_effect(fx_obj, &mut motion, start_sec, clip_dur_sec, seq_fps_f);
                    }
                    "ColorGrade" => {
                        let grade = parse_color_grade_effect(
                            fx_obj,
                            lumetri_effects.len(),
                            clip_start_x,
                            project_dir,
                            default_name,
                        );
                        if grade.has_primary_adjustments() || !grade.unmapped_controls.is_empty() {
                            lumetri_effects.push(grade);
                        }
                    }
                    "Brightness" => {
                        if let Some(grade) = parse_brightness_effect(
                            fx_obj,
                            lumetri_effects.len(),
                            clip_start_x,
                        ) {
                            lumetri_effects.push(grade);
                        }
                    }
                    "Saturation" => {
                        if let Some(grade) = parse_saturation_effect(
                            fx_obj,
                            lumetri_effects.len(),
                            clip_start_x,
                        ) {
                            lumetri_effects.push(grade);
                        }
                    }
                    "Hue" => {
                        if let Some(grade) =
                            parse_hue_effect(fx_obj, lumetri_effects.len(), clip_start_x)
                        {
                            lumetri_effects.push(grade);
                        }
                    }
                    "PitchShift" => {
                        let pitch_kf = parse_keyframe_value(fx_obj.get("pitch"));
                        let semi = pitch_kf.value_at(clip_start_x, 0.0);
                        if semi.is_finite() && semi.abs() > 1e-6 {
                            pitch_semitones = semi.clamp(-24.0, 24.0);
                        }
                        if pitch_kf.points.len() > 1 {
                            audio_effects.push(parse_generic_effect(
                                fx_obj,
                                &fx_type,
                                fx_idx,
                                clip_start_x,
                            ));
                        }
                    }
                    "Caption" => {
                        if let Some(track) = parse_caption_effect(
                            fx_obj,
                            position_sec,
                            start_sec,
                            end_sec,
                            seq_fps_f,
                            subtitle_tracks.len() + 1,
                        ) {
                            subtitle_tracks.push(track);
                        }
                    }
                    _ => {
                        let inst =
                            parse_generic_effect(fx_obj, &fx_type, fx_idx, clip_start_x);
                        if inst.media_kind == TrackKind::Audio {
                            audio_effects.push(inst);
                        } else {
                            video_effects.push(inst);
                        }
                    }
                }
            }
        }

        let link_group_id = if emit_video && emit_audio {
            Some(format!("os_link_{clip_id}"))
        } else {
            None
        };

        if emit_video {
            let vclip = Clip {
                id: clip_id.clone(),
                name: clip_title.clone(),
                media_id: media_id.clone(),
                media_path: if source_kind.is_synthetic() {
                    String::new()
                } else {
                    resolved_path.clone()
                },
                media_kind,
                source_kind,
                start_frame,
                end_frame,
                source_in_frame,
                source_out_frame,
                source_fps,
                source_width,
                source_height,
                speed_percent,
                reversed,
                speed_keyframes: speed_keyframes.clone(),
                enabled: true,
                link_group_id: link_group_id.clone(),
                motion,
                opacity,
                opacity_keyframes,
                blend_mode,
                lumetri_effects,
                effects: video_effects,
                title_data,
                solid_color,
                ..Default::default()
            };
            video_clips_by_layer
                .entry(layer_num)
                .or_default()
                .push(vclip);
        }

        if emit_audio {
            let aclip_id = if emit_video {
                format!("{clip_id}_audio")
            } else {
                clip_id.clone()
            };
            let aclip = Clip {
                id: aclip_id,
                name: clip_title,
                media_id,
                media_path: resolved_path,
                media_kind: if emit_video {
                    MediaKind::Video
                } else {
                    MediaKind::Audio
                },
                source_kind: ClipSourceKind::Media,
                start_frame,
                end_frame,
                source_in_frame,
                source_out_frame,
                source_fps,
                source_width,
                source_height,
                speed_percent,
                reversed,
                speed_keyframes,
                enabled: true,
                audio_channel: channel_filter.map_or(0, |cf| cf + 1),
                audio_source_channels,
                link_group_id,
                volume_db,
                volume_keyframes,
                pitch_semitones,
                effects: audio_effects,
                ..Default::default()
            };
            audio_clips_by_layer
                .entry(layer_num)
                .or_default()
                .push(aclip);
        }
    }

    // 4. Parse top-level `effects[]` (transitions & timeline-level Caption effects)
    for fx_val in &osp.effects {
        let Some(fx_obj) = fx_val.as_object() else {
            continue;
        };
        let fx_type = json_str(fx_obj, "type")
            .or_else(|| json_str(fx_obj, "class_name"))
            .unwrap_or_default();
        let layer_num = fx_obj
            .get("layer")
            .and_then(json_as_i64)
            .unwrap_or(1_000_000);
        let pos_sec = fx_obj.get("position").and_then(json_as_f64).unwrap_or(0.0);
        let start_sec = fx_obj
            .get("start")
            .and_then(json_as_f64)
            .unwrap_or(0.0)
            .max(0.0);
        let end_sec = fx_obj
            .get("end")
            .and_then(json_as_f64)
            .or_else(|| {
                fx_obj
                    .get("duration")
                    .and_then(json_as_f64)
                    .map(|d| start_sec + d)
            })
            .unwrap_or(start_sec + 1.0);

        if fx_type == "Caption" {
            if let Some(track) = parse_caption_effect(
                fx_obj,
                pos_sec,
                start_sec,
                end_sec,
                seq_fps_f,
                subtitle_tracks.len() + 1,
            ) {
                subtitle_tracks.push(track);
            }
            continue;
        }

        if fx_type == "Mask" || fx_type.is_empty() {
            let min_frame_sec = 1.0 / seq_fps_f.max(1e-3);
            let dur_sec = {
                let d = end_sec - start_sec;
                if d.is_finite() {
                    d.max(min_frame_sec)
                } else {
                    min_frame_sec
                }
            };
            let t_start = (pos_sec * seq_fps_f).round() as i64;
            let t_dur = (dur_sec * seq_fps_f).round().max(1.0) as i64;
            let t_end = t_start.saturating_add(t_dur);

            let mask_path = fx_obj
                .get("mask_reader")
                .or_else(|| fx_obj.get("reader"))
                .and_then(Value::as_object)
                .and_then(|r| json_str(r, "path"))
                .or_else(|| json_str(fx_obj, "resource"))
                .unwrap_or_default();
            let trans_title = json_str(fx_obj, "title").unwrap_or_default();

            let (name, effect_id, mut params) =
                classify_openshot_transition(&mask_path, &trans_title);
            if !mask_path.is_empty() {
                params.insert("openshot_mask_path".into(), mask_path);
            }
            let contrast_kf = parse_keyframe_value(fx_obj.get("contrast"));
            let contrast_val = contrast_kf.value_at(1.0, 3.0);
            if contrast_val.is_finite() {
                params.insert("softness".into(), format!("{contrast_val:.2}"));
            }

            let alignment = infer_transition_alignment(
                t_start,
                t_end,
                video_clips_by_layer
                    .get(&layer_num)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]),
            );

            video_transitions_by_layer
                .entry(layer_num)
                .or_default()
                .push(Transition {
                    name,
                    effect_id,
                    start_frame: t_start,
                    end_frame: t_end,
                    alignment: alignment.clone(),
                    parameters: params,
                });

            if fx_obj
                .get("fade_audio_hint")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            {
                audio_transitions_by_layer
                    .entry(layer_num)
                    .or_default()
                    .push(Transition {
                        name: "Constant Power".into(),
                        effect_id: "AE.ADBE Constant Power".into(),
                        start_frame: t_start,
                        end_frame: t_end,
                        alignment,
                        parameters: BTreeMap::new(),
                    });
            }
        }
    }

    // 5. Assemble sorted video_tracks and audio_tracks from OpenShot layers (ascending layer number).
    let mut video_tracks: Vec<Track> = Vec::new();
    let mut audio_tracks: Vec<Track> = Vec::new();

    let all_layer_nums: BTreeSet<i64> = layer_meta
        .keys()
        .copied()
        .chain(video_clips_by_layer.keys().copied())
        .chain(audio_clips_by_layer.keys().copied())
        .chain(video_transitions_by_layer.keys().copied())
        .collect();

    for layer_num in &all_layer_nums {
        let meta = layer_meta.get(layer_num);
        let locked = meta.is_some_and(|m| m.lock);
        let label = meta
            .map(|m| m.label.trim())
            .filter(|s| !s.is_empty())
            .map(String::from);

        let mut vclips = video_clips_by_layer.remove(layer_num).unwrap_or_default();
        let mut vtrans = video_transitions_by_layer
            .remove(layer_num)
            .unwrap_or_default();
        if !vclips.is_empty() || !vtrans.is_empty() {
            vclips.sort_by_key(|c| (c.start_frame, c.end_frame));
            vtrans.sort_by_key(|t| (t.start_frame, t.end_frame));
            let idx = video_tracks.len() + 1;
            video_tracks.push(Track {
                index: idx,
                kind: TrackKind::Video,
                name: label.clone().unwrap_or_else(|| format!("V{idx}")),
                enabled: true,
                locked,
                clips: vclips,
                transitions: vtrans,
                ..Default::default()
            });
        }

        let mut aclips = audio_clips_by_layer.remove(layer_num).unwrap_or_default();
        let mut atrans = audio_transitions_by_layer
            .remove(layer_num)
            .unwrap_or_default();
        if !aclips.is_empty() || !atrans.is_empty() {
            aclips.sort_by_key(|c| (c.start_frame, c.end_frame));
            atrans.sort_by_key(|t| (t.start_frame, t.end_frame));
            let idx = audio_tracks.len() + 1;
            audio_tracks.push(Track {
                index: idx,
                kind: TrackKind::Audio,
                name: label.unwrap_or_else(|| format!("A{idx}")),
                enabled: true,
                locked,
                audio_channels: project_channels,
                clips: aclips,
                transitions: atrans,
                ..Default::default()
            });
        }
    }

    // 6. Parse timeline markers (`markers[]`)
    let mut markers: Vec<Marker> = Vec::new();
    for (idx, m) in osp.markers.iter().enumerate() {
        let frame = (m.position * seq_fps_f).round().max(0.0) as i64;
        let color = normalize_openshot_marker_color(&m.vector, &m.icon);
        let name = m
            .name
            .as_deref()
            .or(m.title.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .unwrap_or_else(|| format!("Marker {}", idx + 1));
        markers.push(Marker {
            frame,
            duration_frames: 1,
            name,
            comment: String::new(),
            color,
            scope: MarkerScope::Sequence,
            ..Default::default()
        });
    }
    markers.sort_by_key(|m| m.frame);

    // 7. Build sequence
    let clip_max_frame = video_tracks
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
    let duration_frames = if clip_max_frame > 0 {
        clip_max_frame
    } else {
        osp.duration
            .filter(|d| d.is_finite() && *d > 0.0)
            .map(|d| (d * seq_fps_f).round() as i64)
            .unwrap_or(0)
    };

    let mut seq = Sequence {
        id: if osp.id.is_empty() {
            "T0".into()
        } else {
            osp.id
        },
        name: default_name.to_string(),
        kind: SequenceKind::Timeline,
        width: seq_width,
        height: seq_height,
        frame_rate: seq_fps,
        duration_frames,
        start_tc_frame: 0,
        mark_in: None,
        mark_out: None,
        video_tracks,
        audio_tracks,
        subtitle_tracks,
        audio_buses: Vec::new(),
        markers,
        metadata: BTreeMap::new(),
    };
    seq.set_interlaced(interlaced);
    seq.set_audio_sample_rate(Some(sample_rate));
    if let Some(par) = osp.pixel_ratio.and_then(OsFraction::to_f64)
        && (par - 1.0).abs() > 1e-4
    {
        seq.metadata
            .insert("pixel_aspect_ratio".into(), format!("{par:.6}"));
    }

    let seq_id = seq.id.clone();
    let mut project = Project {
        name: default_name.to_string(),
        source_format: NleFormat::OpenShot,
        source_path: None,
        scale_to_frame_size: true,
        media_assets,
        sequences: vec![seq],
        metadata: project_metadata,
        ..Default::default()
    };
    project.set_open_sequence_ids(std::slice::from_ref(&seq_id));
    project.set_active_sequence_id(Some(&seq_id));
    Ok(project)
}

fn build_media_asset_from_reader(
    id: &str,
    obj: &serde_json::Map<String, Value>,
    resolved_path: &str,
    fallback_fps: Rational,
    fallback_sr: u32,
    project_dir: Option<&Path>,
    project_stem: &str,
) -> MediaAsset {
    let fps = obj
        .get("fps")
        .and_then(|v| serde_json::from_value::<OsFraction>(v.clone()).ok())
        .and_then(OsFraction::to_fps_rational)
        .unwrap_or(fallback_fps);
    let fps_f = fps.as_f64();

    let has_video = obj
        .get("has_video")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let has_audio = obj
        .get("has_audio")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let has_single_image = obj
        .get("has_single_image")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let media_type_str = json_str(obj, "media_type").unwrap_or_default();

    let media_kind = match media_type_str.to_ascii_lowercase().as_str() {
        "image" => MediaKind::Image,
        "audio" => MediaKind::Audio,
        "video" => MediaKind::Video,
        _ => {
            if has_single_image {
                MediaKind::Image
            } else if has_video {
                MediaKind::Video
            } else if has_audio {
                MediaKind::Audio
            } else {
                MediaKind::Unknown
            }
        }
    };

    let width = obj.get("width").and_then(Value::as_u64).unwrap_or(0) as u32;
    let height = obj.get("height").and_then(Value::as_u64).unwrap_or(0) as u32;
    let duration_sec = obj.get("duration").and_then(json_as_f64).unwrap_or(0.0);
    let video_length = obj.get("video_length").and_then(json_as_i64).unwrap_or(0);
    let duration_frames = if video_length > 0 {
        video_length
    } else if duration_sec > 0.0 {
        (duration_sec * fps_f).round() as i64
    } else {
        0
    };

    let audio_channels = obj
        .get("channels")
        .and_then(Value::as_u64)
        .map(|c| c as u32)
        .unwrap_or(if has_audio { 2 } else { 0 });
    let audio_sample_rate = obj
        .get("sample_rate")
        .and_then(Value::as_u64)
        .map(|sr| sr as u32)
        .filter(|&sr| sr >= 8_000)
        .unwrap_or(if has_audio { fallback_sr } else { 0 });

    let proxy_path = obj
        .get("proxy_reader")
        .and_then(Value::as_object)
        .filter(|pr| !pr.get("missing").and_then(Value::as_bool).unwrap_or(false))
        .and_then(|pr| json_str(pr, "path"))
        .filter(|s| !s.is_empty())
        .map(|p| resolve_openshot_path(&p, project_dir, project_stem));

    let pixel_aspect_ratio = obj
        .get("pixel_ratio")
        .and_then(|v| serde_json::from_value::<OsFraction>(v.clone()).ok())
        .and_then(OsFraction::to_f64)
        .filter(|&par| (par - 1.0).abs() > 1e-4);

    let mark_in = obj
        .get("start")
        .and_then(json_as_f64)
        .map(|s| (s * fps_f).round().max(0.0) as i64);
    let mark_out = obj
        .get("end")
        .and_then(json_as_f64)
        .map(|e| (e * fps_f).round().max(0.0) as i64);

    let name = json_str(obj, "name")
        .filter(|s| !s.is_empty())
        .or_else(|| cross_platform_file_name(resolved_path).map(String::from))
        .unwrap_or_else(|| id.to_string());

    let mut metadata = BTreeMap::new();
    if let Some(tags) = json_str(obj, "tags").filter(|s| !s.trim().is_empty()) {
        metadata.insert("Keywords".into(), tags.trim().to_string());
    }
    if let Some(meta_obj) = obj.get("metadata").and_then(Value::as_object) {
        for (k, v) in meta_obj {
            if let Some(s) = v.as_str()
                && !s.is_empty()
            {
                metadata.insert(k.clone(), s.to_string());
            }
        }
    }

    MediaAsset {
        id: id.to_string(),
        name,
        path: resolved_path.to_string(),
        proxy_path,
        media_kind,
        width,
        height,
        frame_rate: fps,
        duration_frames,
        source_tc_frame: 0,
        source_tc_string: frames_to_timecode(0, fps),
        audio_channels,
        audio_sample_rate,
        audio_stream_channels: if audio_channels > 0 {
            vec![audio_channels]
        } else {
            Vec::new()
        },
        audio_track_mappings: Vec::new(),
        color_space: None,
        video_codec: json_str(obj, "vcodec").filter(|s| !s.is_empty()),
        audio_codec: json_str(obj, "acodec").filter(|s| !s.is_empty()),
        alpha_mode: Default::default(),
        data_levels: Default::default(),
        pixel_aspect_ratio,
        rotation_deg: None,
        label_name: None,
        label_preset_index: None,
        mark_in,
        mark_out,
        markers: Vec::new(),
        metadata,
        custom_metadata: BTreeMap::new(),
    }
}

/// Convert OpenShot `clip.time` keyframe curve (1-based project frame X -> 1-based source frame Y)
/// into a canonical [`nle_core::SlicedSpeedCurve`].
fn parse_openshot_time_curve(
    time_kf: &OsKeyframe,
    clip_start_sec: f64,
    clip_dur_sec: f64,
    seq_fps_f: f64,
) -> Option<nle_core::SlicedSpeedCurve> {
    if time_kf.points.len() < 2 || seq_fps_f <= 0.0 {
        return None;
    }
    let mut sorted = time_kf.points.clone();
    sorted.sort_by(|a, b| {
        a.co.x
            .partial_cmp(&b.co.x)
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    // Build SpeedKeyframes in clip-local timeline seconds -> 0-based source media seconds.
    let mut pts: Vec<SpeedKeyframe> = Vec::with_capacity(sorted.len());
    for pt in &sorted {
        let t_sec = ((pt.co.x - 1.0) / seq_fps_f) - clip_start_sec;
        let s_sec = ((pt.co.y - 1.0) / seq_fps_f).max(0.0);
        if let Some(last) = pts.last_mut()
            && (t_sec - last.timeline_sec).abs() < 1e-6
        {
            last.source_sec = s_sec;
            continue;
        }
        pts.push(SpeedKeyframe::linear(t_sec, s_sec));
    }
    if pts.len() < 2 {
        return None;
    }

    // OpenShot's retime.py places the final keyframe at inclusive frame `round(end * fps)`
    // (1 frame before exclusive `clip_dur_sec`). Extend linearly by 1 frame if needed so
    // `slice_speed_curve` doesn't introduce a 1-frame freeze at the tail.
    let frame_dur = 1.0 / seq_fps_f;
    if let (Some(prev), Some(last)) = (pts.get(pts.len() - 2).copied(), pts.last().copied()) {
        let gap = clip_dur_sec - last.timeline_sec;
        if gap > 1e-4 && gap <= frame_dur * 1.5 {
            let dt = last.timeline_sec - prev.timeline_sec;
            if dt > 1e-6 {
                let slope = (last.source_sec - prev.source_sec) / dt;
                let ext_src = (last.source_sec + slope * gap).max(0.0);
                pts.last_mut().unwrap().timeline_sec = clip_dur_sec;
                pts.last_mut().unwrap().source_sec = ext_src;
            }
        }
    }

    // Add gentle ease handles on interior Bezier knots (OpenShot interpolation == 0).
    if pts.len() >= 3 && sorted.len() == pts.len() {
        for i in 1..(pts.len() - 1) {
            if sorted[i].interpolation == INTERP_BEZIER {
                let dt_prev = (pts[i].timeline_sec - pts[i - 1].timeline_sec).max(0.0);
                let dt_next = (pts[i + 1].timeline_sec - pts[i].timeline_sec).max(0.0);
                pts[i].ease_in_sec = (dt_prev * 0.25).min(0.5);
                pts[i].ease_out_sec = (dt_next * 0.25).min(0.5);
            }
        }
    }

    slice_speed_curve(&pts, 0.0, clip_dur_sec)
}

/// Extract a scalar curve (`value` at clip start + optional multi-point `ScalarKeyframe`s).
fn extract_scalar_curve<F>(
    kf: &OsKeyframe,
    default_raw: f64,
    clip_start_sec: f64,
    clip_dur_sec: f64,
    seq_fps_f: f64,
    map_val: F,
) -> (f64, Vec<ScalarKeyframe>)
where
    F: Fn(f64) -> f64,
{
    let dur = clip_dur_sec.max(0.0);
    let start_x = (clip_start_sec * seq_fps_f).round() + 1.0;
    let end_x = ((clip_start_sec + dur) * seq_fps_f).round() + 1.0;
    let initial = map_val(kf.value_at(start_x, default_raw));
    if kf.points.len() <= 1 {
        return (initial, Vec::new());
    }

    let mut sorted: Vec<&OsPoint> = kf
        .points
        .iter()
        .filter(|p| p.co.x.is_finite() && p.co.y.is_finite())
        .collect();
    if sorted.len() <= 1 {
        return (initial, Vec::new());
    }
    sorted.sort_by(|a, b| a.co.x.total_cmp(&b.co.x));

    let has_before = sorted.first().is_some_and(|p| p.co.x < start_x - 1e-4);
    let has_after = sorted.last().is_some_and(|p| p.co.x > end_x + 1e-4);
    let has_at_start = sorted.iter().any(|p| (p.co.x - start_x).abs() <= 1e-4);
    let has_at_end = sorted.iter().any(|p| (p.co.x - end_x).abs() <= 1e-4);

    let mut out: Vec<ScalarKeyframe> = Vec::with_capacity(sorted.len() + 2);
    if has_before && !has_at_start {
        let start_interp = sorted
            .iter()
            .rev()
            .find(|p| p.co.x < start_x - 1e-4)
            .map_or(KeyframeInterpolation::Linear, |p| {
                openshot_interp_to_ir(p.interpolation)
            });
        out.push(ScalarKeyframe::with_interpolation(
            0.0,
            initial,
            start_interp,
        ));
    }
    for pt in &sorted {
        if pt.co.x >= start_x - 1e-4 && pt.co.x <= end_x + 1e-4 {
            let local_sec = (((pt.co.x - 1.0) / seq_fps_f) - clip_start_sec).clamp(0.0, dur);
            let val = map_val(pt.co.y);
            let interp = openshot_interp_to_ir(pt.interpolation);
            if let Some(last) = out.last_mut()
                && (local_sec - last.time_sec).abs() < 1e-5
            {
                last.value = val;
                last.interpolation = interp;
            } else {
                out.push(ScalarKeyframe::with_interpolation(local_sec, val, interp));
            }
        }
    }
    if has_after && !has_at_end && dur > 1e-5 {
        let end_val = map_val(kf.value_at(end_x, default_raw));
        if let Some(last) = out.last_mut()
            && (dur - last.time_sec).abs() < 1e-5
        {
            last.value = end_val;
        } else {
            out.push(ScalarKeyframe::with_interpolation(
                dur,
                end_val,
                KeyframeInterpolation::Linear,
            ));
        }
    }

    // Collapse constant multi-point curves
    if out.len() <= 1
        || out
            .iter()
            .all(|k| (k.value - out[0].value).abs() < 1e-5)
    {
        return (initial, Vec::new());
    }

    let first_val = out[0].value;
    (first_val, out)
}

/// Merge two OpenShot X/Y keyframe curves into a 2D [`PointKeyframe`] vector.
#[allow(clippy::too_many_arguments)]
fn merge_point_curves<F>(
    kf_x: &OsKeyframe,
    kf_y: &OsKeyframe,
    default_x: f64,
    default_y: f64,
    clip_start_sec: f64,
    clip_dur_sec: f64,
    seq_fps_f: f64,
    map_xy: F,
) -> ((f64, f64), Vec<PointKeyframe>)
where
    F: Fn(f64, f64) -> (f64, f64),
{
    let dur = clip_dur_sec.max(0.0);
    let start_x = (clip_start_sec * seq_fps_f).round() + 1.0;
    let end_x = ((clip_start_sec + dur) * seq_fps_f).round() + 1.0;
    let init = map_xy(
        kf_x.value_at(start_x, default_x),
        kf_y.value_at(start_x, default_y),
    );
    let pts_x: Vec<(f64, KeyframeInterpolation)> = kf_x
        .points
        .iter()
        .filter(|pt| pt.co.x.is_finite() && pt.co.y.is_finite())
        .map(|pt| (pt.co.x, openshot_interp_to_ir(pt.interpolation)))
        .collect();
    let pts_y: Vec<(f64, KeyframeInterpolation)> = kf_y
        .points
        .iter()
        .filter(|pt| pt.co.x.is_finite() && pt.co.y.is_finite())
        .map(|pt| (pt.co.x, openshot_interp_to_ir(pt.interpolation)))
        .collect();
    if pts_x.len() <= 1 && pts_y.len() <= 1 {
        return (init, Vec::new());
    }

    // Only collect keyframe timestamps/interpolation from channels that are actually
    // animated (> 1 finite point); static 1-point properties use INTERP_CONSTANT (Hold)
    // and would otherwise overwrite an animated sibling axis's Linear/Bezier interpolation.
    let mut raw_xs: Vec<(f64, KeyframeInterpolation)> = Vec::new();
    if pts_x.len() > 1 {
        raw_xs.extend(pts_x);
    }
    if pts_y.len() > 1 {
        raw_xs.extend(pts_y);
    }
    if raw_xs.len() <= 1 {
        return (init, Vec::new());
    }
    raw_xs.sort_by(|a, b| a.0.total_cmp(&b.0));

    // Deduplicate points at the same frame across both animated axes, preferring
    // smooth interpolation (Bezier > Linear > Hold) when one axis interpolates.
    let mut frame_xs: Vec<(f64, KeyframeInterpolation)> = Vec::with_capacity(raw_xs.len());
    for (fx, interp) in raw_xs {
        if let Some(last) = frame_xs.last_mut()
            && (fx - last.0).abs() <= 1e-4
        {
            last.1 = match (last.1, interp) {
                (KeyframeInterpolation::Bezier, _) | (_, KeyframeInterpolation::Bezier) => {
                    KeyframeInterpolation::Bezier
                }
                (KeyframeInterpolation::Linear, _) | (_, KeyframeInterpolation::Linear) => {
                    KeyframeInterpolation::Linear
                }
                _ => KeyframeInterpolation::Hold,
            };
        } else {
            frame_xs.push((fx, interp));
        }
    }
    if frame_xs.len() <= 1 {
        return (init, Vec::new());
    }

    let has_before = frame_xs.first().is_some_and(|&(fx, _)| fx < start_x - 1e-4);
    let has_after = frame_xs.last().is_some_and(|&(fx, _)| fx > end_x + 1e-4);
    let has_at_start = frame_xs.iter().any(|&(fx, _)| (fx - start_x).abs() <= 1e-4);
    let has_at_end = frame_xs.iter().any(|&(fx, _)| (fx - end_x).abs() <= 1e-4);

    let mut out: Vec<PointKeyframe> = Vec::with_capacity(frame_xs.len() + 2);
    if has_before && !has_at_start {
        let start_interp = frame_xs
            .iter()
            .rev()
            .find(|&&(fx, _)| fx < start_x - 1e-4)
            .map_or(KeyframeInterpolation::Linear, |&(_, interp)| interp);
        out.push(PointKeyframe::with_interpolation(
            0.0,
            init.0,
            init.1,
            start_interp,
        ));
    }
    for (fx, interp) in frame_xs {
        if fx >= start_x - 1e-4 && fx <= end_x + 1e-4 {
            let local_sec = (((fx - 1.0) / seq_fps_f) - clip_start_sec).clamp(0.0, dur);
            let (x, y) = map_xy(kf_x.value_at(fx, default_x), kf_y.value_at(fx, default_y));
            if let Some(last) = out.last_mut()
                && (local_sec - last.time_sec).abs() < 1e-5
            {
                last.x = x;
                last.y = y;
                last.interpolation = interp;
            } else {
                out.push(PointKeyframe::with_interpolation(local_sec, x, y, interp));
            }
        }
    }
    if has_after && !has_at_end && dur > 1e-5 {
        let (x, y) = map_xy(
            kf_x.value_at(end_x, default_x),
            kf_y.value_at(end_x, default_y),
        );
        if let Some(last) = out.last_mut()
            && (dur - last.time_sec).abs() < 1e-5
        {
            last.x = x;
            last.y = y;
        } else {
            out.push(PointKeyframe::with_interpolation(
                dur,
                x,
                y,
                KeyframeInterpolation::Linear,
            ));
        }
    }

    if out.len() <= 1
        || out
            .iter()
            .all(|k| (k.x - out[0].x).abs() < 1e-5 && (k.y - out[0].y).abs() < 1e-5)
    {
        return (init, Vec::new());
    }
    let first = (out[0].x, out[0].y);
    (first, out)
}

#[allow(clippy::too_many_arguments)]
fn parse_openshot_motion(
    obj: &serde_json::Map<String, Value>,
    clip_start_sec: f64,
    clip_dur_sec: f64,
    seq_fps_f: f64,
    seq_w: u32,
    seq_h: u32,
    src_w: u32,
    src_h: u32,
) -> MotionTransform {
    let mut motion = MotionTransform::default();
    let start_x = (clip_start_sec * seq_fps_f).round() + 1.0;

    let gravity = obj
        .get("gravity")
        .and_then(json_as_i64)
        .map(|g| g as i32)
        .unwrap_or(GRAVITY_CENTER);
    let scale_mode = obj
        .get("scale")
        .and_then(json_as_i64)
        .map(|s| s as i32)
        .unwrap_or(SCALE_FIT);

    // Scale X / Scale Y (with negative scale -> flip H/V)
    let sx_kf = parse_keyframe_value(obj.get("scale_x"));
    let sy_kf = parse_keyframe_value(obj.get("scale_y"));
    let raw_sx0 = sx_kf.value_at(start_x, 1.0);
    let raw_sy0 = sy_kf.value_at(start_x, 1.0);
    if raw_sx0 < 0.0 {
        motion.flip_h = true;
    }
    if raw_sy0 < 0.0 {
        motion.flip_v = true;
    }

    let (sx_pct, sx_curve) = extract_scalar_curve(
        &sx_kf,
        1.0,
        clip_start_sec,
        clip_dur_sec,
        seq_fps_f,
        |v| v.abs() * 100.0,
    );
    let (sy_pct, sy_curve) = extract_scalar_curve(
        &sy_kf,
        1.0,
        clip_start_sec,
        clip_dur_sec,
        seq_fps_f,
        |v| v.abs() * 100.0,
    );

    motion.scale = sx_pct;
    let non_uniform = (sx_pct - sy_pct).abs() > 1e-3 || sx_curve != sy_curve;
    if non_uniform {
        motion.scale_y = Some(sy_pct);
    }
    if sx_curve.len() > 1 {
        motion.scale_keyframes = sx_curve;
        motion.has_keyframes = true;
    }
    if non_uniform && sy_curve.len() > 1 {
        motion.scale_y_keyframes = sy_curve;
        motion.has_keyframes = true;
    }

    // Gravity offset from canvas center (in normalized canvas fractions; 0 for GRAVITY_CENTER)
    let (grav_dx, grav_dy) = compute_gravity_center_offset(
        gravity,
        scale_mode,
        f64::from(seq_w.max(1)),
        f64::from(seq_h.max(1)),
        f64::from(src_w.max(1)),
        f64::from(src_h.max(1)),
        sx_pct / 100.0,
        sy_pct / 100.0,
    );

    // Location X / Y -> IR position_x (+right), position_y (+up, opposite of OpenShot's +down!)
    let lx_kf = parse_keyframe_value(obj.get("location_x"));
    let ly_kf = parse_keyframe_value(obj.get("location_y"));
    let ((px, py), pos_curve) = merge_point_curves(
        &lx_kf,
        &ly_kf,
        0.0,
        0.0,
        clip_start_sec,
        clip_dur_sec,
        seq_fps_f,
        |lx, ly| (lx + grav_dx, -(ly + grav_dy)),
    );
    motion.position_x = px;
    motion.position_y = py;
    if pos_curve.len() > 1 {
        motion.position_keyframes = pos_curve;
        motion.has_keyframes = true;
    }

    // Rotation (degrees CW-positive in both OpenShot and IR)
    let rot_kf = parse_keyframe_value(obj.get("rotation"));
    let (rot, rot_curve) = extract_scalar_curve(
        &rot_kf,
        0.0,
        clip_start_sec,
        clip_dur_sec,
        seq_fps_f,
        |v| v,
    );
    motion.rotation = rot;
    if rot_curve.len() > 1 {
        motion.rotation_keyframes = rot_curve;
        motion.has_keyframes = true;
    }

    // Origin X / Y (`0.5, 0.5` neutral -> IR `anchor_x, anchor_y` `0.0, 0.0` neutral, +right / +down)
    let ox_kf = parse_keyframe_value(obj.get("origin_x"));
    let oy_kf = parse_keyframe_value(obj.get("origin_y"));
    let ((ax, ay), anc_curve) = merge_point_curves(
        &ox_kf,
        &oy_kf,
        0.5,
        0.5,
        clip_start_sec,
        clip_dur_sec,
        seq_fps_f,
        |ox, oy| (ox - 0.5, oy - 0.5),
    );
    motion.anchor_x = ax;
    motion.anchor_y = ay;
    if anc_curve.len() > 1 {
        motion.anchor_keyframes = anc_curve;
        motion.has_keyframes = true;
    }

    // Perspective 4-corner pin (`perspective_c1_x..perspective_c4_y`)
    let c1x = parse_keyframe_value(obj.get("perspective_c1_x")).value_at(start_x, -1.0);
    let c1y = parse_keyframe_value(obj.get("perspective_c1_y")).value_at(start_x, -1.0);
    let c2x = parse_keyframe_value(obj.get("perspective_c2_x")).value_at(start_x, -1.0);
    let c2y = parse_keyframe_value(obj.get("perspective_c2_y")).value_at(start_x, -1.0);
    let c3x = parse_keyframe_value(obj.get("perspective_c3_x")).value_at(start_x, -1.0);
    let c3y = parse_keyframe_value(obj.get("perspective_c3_y")).value_at(start_x, -1.0);
    let c4x = parse_keyframe_value(obj.get("perspective_c4_x")).value_at(start_x, -1.0);
    let c4y = parse_keyframe_value(obj.get("perspective_c4_y")).value_at(start_x, -1.0);
    // OpenShot default is -1.0 (disabled). Only set corner_pin when all corners are >= 0 (active).
    if c1x >= 0.0
        && c1y >= 0.0
        && c2x >= 0.0
        && c2y >= 0.0
        && c3x >= 0.0
        && c3y >= 0.0
        && c4x >= 0.0
        && c4y >= 0.0
    {
        let pin = CornerPin {
            top_left: (c1x, c1y),
            top_right: (c2x - 1.0, c2y),
            bot_right: (c3x - 1.0, c3y - 1.0),
            bot_left: (c4x, c4y - 1.0),
        };
        if !pin.is_identity() {
            motion.corner_pin = Some(pin);
        }
    }

    motion
}

/// Compute normalized `(dx, dy)` (+right, +down) from canvas center caused by non-center OpenShot `gravity`.
#[allow(clippy::too_many_arguments)]
fn compute_gravity_center_offset(
    gravity: i32,
    scale_mode: i32,
    fw: f64,
    fh: f64,
    sw: f64,
    sh: f64,
    sx: f64,
    sy: f64,
) -> (f64, f64) {
    if gravity == GRAVITY_CENTER || fw <= 0.0 || fh <= 0.0 || sw <= 0.0 || sh <= 0.0 {
        return (0.0, 0.0);
    }
    let (base_w, base_h) = match scale_mode {
        SCALE_STRETCH => (fw, fh),
        SCALE_CROP => {
            let f = (fw / sw).max(fh / sh);
            (sw * f, sh * f)
        }
        SCALE_FIT => {
            let f = (fw / sw).min(fh / sh);
            (sw * f, sh * f)
        }
        _ => (sw, sh), // SCALE_NONE
    };
    let scaled_w = base_w * sx;
    let scaled_h = base_h * sy;
    let origin_x = match gravity {
        GRAVITY_TOP_LEFT | GRAVITY_LEFT | GRAVITY_BOTTOM_LEFT => 0.0,
        GRAVITY_TOP | GRAVITY_CENTER | GRAVITY_BOTTOM => (fw - scaled_w) / 2.0,
        GRAVITY_TOP_RIGHT | GRAVITY_RIGHT | GRAVITY_BOTTOM_RIGHT => fw - scaled_w,
        _ => (fw - scaled_w) / 2.0,
    };
    let origin_y = match gravity {
        GRAVITY_TOP_LEFT | GRAVITY_TOP | GRAVITY_TOP_RIGHT => 0.0,
        GRAVITY_LEFT | GRAVITY_CENTER | GRAVITY_RIGHT => (fh - scaled_h) / 2.0,
        GRAVITY_BOTTOM_LEFT | GRAVITY_BOTTOM | GRAVITY_BOTTOM_RIGHT => fh - scaled_h,
        _ => (fh - scaled_h) / 2.0,
    };
    let center_x = origin_x + scaled_w / 2.0;
    let center_y = origin_y + scaled_h / 2.0;
    ((center_x - fw / 2.0) / fw, (center_y - fh / 2.0) / fh)
}

/// Migrate legacy OpenShot 2.5.x clip-level crop properties (`crop_x`, `crop_y`, `crop_width`, `crop_height`).
fn apply_legacy_25_crop(
    obj: &serde_json::Map<String, Value>,
    motion: &mut MotionTransform,
    start_x: f64,
) {
    let cx = parse_keyframe_value(obj.get("crop_x")).value_at(start_x, 0.0);
    let cy = parse_keyframe_value(obj.get("crop_y")).value_at(start_x, 0.0);
    let cw = parse_keyframe_value(obj.get("crop_width")).value_at(start_x, 1.0);
    let ch = parse_keyframe_value(obj.get("crop_height")).value_at(start_x, 1.0);
    // OpenShot <= 2.5.x uses `-1.0` as the disabled/uncropped sentinel for `crop_width` / `crop_height`.
    if cx > 1e-4 {
        motion.crop_left = (cx * 100.0).clamp(0.0, 100.0);
    }
    if cy > 1e-4 {
        motion.crop_top = (cy * 100.0).clamp(0.0, 100.0);
    }
    if cw >= 0.0 && (cw - 1.0).abs() > 1e-4 {
        motion.crop_right = ((1.0 - cw) * 100.0).clamp(0.0, 100.0);
    }
    if ch >= 0.0 && (ch - 1.0).abs() > 1e-4 {
        motion.crop_bottom = ((1.0 - ch) * 100.0).clamp(0.0, 100.0);
    }
}

fn apply_crop_effect(
    fx_obj: &serde_json::Map<String, Value>,
    motion: &mut MotionTransform,
    clip_start_sec: f64,
    clip_dur_sec: f64,
    seq_fps_f: f64,
) {
    let to_pct = |v: f64| (v * 100.0).clamp(0.0, 100.0);
    let (l, l_kf) = extract_scalar_curve(
        &parse_keyframe_value(fx_obj.get("left")),
        0.0,
        clip_start_sec,
        clip_dur_sec,
        seq_fps_f,
        to_pct,
    );
    let (r, r_kf) = extract_scalar_curve(
        &parse_keyframe_value(fx_obj.get("right")),
        0.0,
        clip_start_sec,
        clip_dur_sec,
        seq_fps_f,
        to_pct,
    );
    let (t, t_kf) = extract_scalar_curve(
        &parse_keyframe_value(fx_obj.get("top")),
        0.0,
        clip_start_sec,
        clip_dur_sec,
        seq_fps_f,
        to_pct,
    );
    let (b, b_kf) = extract_scalar_curve(
        &parse_keyframe_value(fx_obj.get("bottom")),
        0.0,
        clip_start_sec,
        clip_dur_sec,
        seq_fps_f,
        to_pct,
    );

    if l > 1e-4 || !l_kf.is_empty() {
        motion.crop_left = l;
        motion.crop_left_keyframes = l_kf;
    }
    if r > 1e-4 || !r_kf.is_empty() {
        motion.crop_right = r;
        motion.crop_right_keyframes = r_kf;
    }
    if t > 1e-4 || !t_kf.is_empty() {
        motion.crop_top = t;
        motion.crop_top_keyframes = t_kf;
    }
    if b > 1e-4 || !b_kf.is_empty() {
        motion.crop_bottom = b;
        motion.crop_bottom_keyframes = b_kf;
    }
    if motion.has_explicit_keyframes() {
        motion.has_keyframes = true;
    }
}

/// Parse OpenShot `ColorGrade` effect (`libopenshot/src/effects/ColorGrade.cpp`) -> [`LumetriData`].
fn parse_color_grade_effect(
    fx_obj: &serde_json::Map<String, Value>,
    order: usize,
    frame_x: f64,
    project_dir: Option<&Path>,
    project_stem: &str,
) -> LumetriData {
    let mut animated = false;
    let mut read_kf = |key: &str, default: f64| -> f64 {
        let kf = parse_keyframe_value(fx_obj.get(key));
        if kf.points.len() > 1 {
            animated = true;
        }
        kf.value_at(frame_x, default)
    };

    let temp = read_kf("temperature", 0.0);
    let tint = read_kf("tint", 0.0);
    let exp = read_kf("exposure", 0.0);
    let contrast = read_kf("contrast", 0.0);
    let highlights = read_kf("highlights", 0.0);
    let shadows = read_kf("shadows", 0.0);
    let sat = read_kf("saturation", 1.0);
    let vibrance = read_kf("vibrance", 0.0);

    let mut data = LumetriData {
        order,
        display_name: "OpenShot Color Grade".into(),
        temperature: (temp.abs() > 1e-5).then_some(temp * 100.0),
        tint: (tint.abs() > 1e-5).then_some(tint * 100.0),
        exposure: (exp.abs() > 1e-5).then_some(exp),
        contrast: (contrast.abs() > 1e-5).then_some(contrast * 100.0),
        highlights: (highlights.abs() > 1e-5).then_some(highlights * 100.0),
        shadows: (shadows.abs() > 1e-5).then_some(shadows * 100.0),
        saturation: ((sat - 1.0).abs() > 1e-5).then_some((sat * 100.0).clamp(0.0, 400.0)),
        vibrance: (vibrance.abs() > 1e-5).then_some(vibrance * 100.0),
        is_animated: animated,
        ..Default::default()
    };

    // Parse 3-way color wheels + global offset
    if let Some(wheels_obj) = fx_obj.get("wheels").and_then(Value::as_object) {
        let wheels_enabled = wheels_obj
            .get("enabled")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        if wheels_enabled {
            data.shadows_wheel = wheels_obj
                .get("shadows")
                .and_then(|v| parse_os_wheel(v, frame_x));
            data.midtones_wheel = wheels_obj
                .get("midtones")
                .and_then(|v| parse_os_wheel(v, frame_x));
            data.highlights_wheel = wheels_obj
                .get("highlights")
                .and_then(|v| parse_os_wheel(v, frame_x));
            if let Some(global_val) = wheels_obj.get("global")
                && let Some(rgb) = parse_os_global_wheel_offset(global_val, frame_x)
            {
                data.offset_rgb = Some(rgb);
            }
        }
    }

    // Parse RGB / Luma curves (`curve_all`, `curve_red`, `curve_green`, `curve_blue`)
    let curves = ColorCurves {
        luma: parse_os_animated_curve(fx_obj.get("curve_all"), frame_x),
        red: parse_os_animated_curve(fx_obj.get("curve_red"), frame_x),
        green: parse_os_animated_curve(fx_obj.get("curve_green"), frame_x),
        blue: parse_os_animated_curve(fx_obj.get("curve_blue"), frame_x),
    };
    if !curves.is_empty() {
        data.curves = Some(curves);
    }

    // LUT note if present
    if let Some(lut) = json_str(fx_obj, "lut_path").filter(|s| !s.is_empty()) {
        let resolved = resolve_openshot_path(&lut, project_dir, project_stem);
        let intensity = parse_keyframe_value(fx_obj.get("lut_intensity")).value_at(frame_x, 1.0);
        data.unmapped_controls
            .push(format!("LUT: {resolved} (intensity {intensity:.2})"));
    }

    data
}

fn parse_os_wheel(val: &Value, frame_x: f64) -> Option<ColorWheel> {
    let obj = val.as_object()?;
    let amount = obj
        .get("amount_keyframes")
        .map(|v| parse_keyframe_value(Some(v)))
        .filter(|kf| !kf.is_empty())
        .map(|kf| kf.value_at(frame_x, 0.0))
        .or_else(|| obj.get("amount").and_then(json_as_f64))
        .unwrap_or(0.0);
    let luma_delta = obj
        .get("luma_keyframes")
        .map(|v| parse_keyframe_value(Some(v)))
        .filter(|kf| !kf.is_empty())
        .map(|kf| kf.value_at(frame_x, 0.0))
        .or_else(|| obj.get("luma").and_then(json_as_f64))
        .unwrap_or(0.0);
    let rgb = extract_wheel_rgb(obj, frame_x);
    let (hue_deg, chroma) = rgb_to_hue_sat(rgb);
    let sat = (chroma * amount.abs()).clamp(0.0, 1.0);
    let luma = (0.5 + luma_delta * 0.5).clamp(0.0, 1.0);
    let w = ColorWheel {
        hue_deg: if amount < 0.0 {
            (hue_deg + 180.0) % 360.0
        } else {
            hue_deg
        },
        luma,
        saturation: sat,
    };
    (!w.is_neutral()).then_some(w)
}

fn parse_os_global_wheel_offset(val: &Value, frame_x: f64) -> Option<[f64; 3]> {
    let obj = val.as_object()?;
    let amount = obj
        .get("amount_keyframes")
        .map(|v| parse_keyframe_value(Some(v)))
        .filter(|kf| !kf.is_empty())
        .map(|kf| kf.value_at(frame_x, 0.0))
        .or_else(|| obj.get("amount").and_then(json_as_f64))
        .unwrap_or(0.0);
    let luma = obj
        .get("luma_keyframes")
        .map(|v| parse_keyframe_value(Some(v)))
        .filter(|kf| !kf.is_empty())
        .map(|kf| kf.value_at(frame_x, 0.0))
        .or_else(|| obj.get("luma").and_then(json_as_f64))
        .unwrap_or(0.0);
    let [r, g, b] = extract_wheel_rgb(obj, frame_x);
    let rf = f64::from(r) / 255.0;
    let gf = f64::from(g) / 255.0;
    let bf = f64::from(b) / 255.0;
    let avg = (rf + gf + bf) / 3.0;
    let dr = (rf - avg) * amount + luma;
    let dg = (gf - avg) * amount + luma;
    let db = (bf - avg) * amount + luma;
    if dr.abs() > 1e-5 || dg.abs() > 1e-5 || db.abs() > 1e-5 {
        Some([dr, dg, db])
    } else {
        None
    }
}

fn extract_wheel_rgb(obj: &serde_json::Map<String, Value>, frame_x: f64) -> [u8; 3] {
    if let Some(ckf) = obj.get("color_keyframes")
        && let Ok(c) = serde_json::from_value::<OsColor>(ckf.clone())
        && (!c.red.is_empty() || !c.green.is_empty() || !c.blue.is_empty())
    {
        return [
            c.red.value_at(frame_x, 255.0).round().clamp(0.0, 255.0) as u8,
            c.green.value_at(frame_x, 255.0).round().clamp(0.0, 255.0) as u8,
            c.blue.value_at(frame_x, 255.0).round().clamp(0.0, 255.0) as u8,
        ];
    }
    if let Some(hex) = json_str(obj, "color")
        && let Some([r, g, b, _]) = parse_hex_color(&hex)
    {
        return [r, g, b];
    }
    [255, 255, 255]
}

fn rgb_to_hue_sat([r, g, b]: [u8; 3]) -> (f64, f64) {
    let rf = f64::from(r) / 255.0;
    let gf = f64::from(g) / 255.0;
    let bf = f64::from(b) / 255.0;
    let max = rf.max(gf).max(bf);
    let min = rf.min(gf).min(bf);
    let delta = max - min;
    if delta < 1e-6 {
        return (0.0, 0.0);
    }
    let hue = if (max - rf).abs() < 1e-9 {
        60.0 * (((gf - bf) / delta).rem_euclid(6.0))
    } else if (max - gf).abs() < 1e-9 {
        60.0 * (((bf - rf) / delta) + 2.0)
    } else {
        60.0 * (((rf - gf) / delta) + 4.0)
    };
    let sat = if max > 1e-9 { delta / max } else { 0.0 };
    (hue.rem_euclid(360.0), sat.clamp(0.0, 1.0))
}

fn parse_os_animated_curve(val: Option<&Value>, frame_x: f64) -> Vec<ColorCurvePoint> {
    let Some(obj) = val.and_then(Value::as_object) else {
        return Vec::new();
    };
    let enabled = parse_keyframe_value(obj.get("enabled")).value_at(frame_x, 1.0) >= 0.5;
    if !enabled {
        return Vec::new();
    }
    let Some(nodes) = obj.get("nodes").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut pts: Vec<ColorCurvePoint> = nodes
        .iter()
        .filter_map(|n| {
            let no = n.as_object()?;
            let x = parse_keyframe_value(no.get("x"))
                .value_at(frame_x, 0.0)
                .clamp(0.0, 1.0);
            let y = parse_keyframe_value(no.get("y"))
                .value_at(frame_x, 0.0)
                .clamp(0.0, 1.0);
            Some(ColorCurvePoint { x, y })
        })
        .collect();
    pts.sort_by(|a, b| a.x.partial_cmp(&b.x).unwrap_or(std::cmp::Ordering::Equal));
    if pts.is_empty() || pts.iter().all(|p| (p.x - p.y).abs() < 1e-4) {
        return Vec::new();
    }
    pts
}

fn parse_brightness_effect(
    fx_obj: &serde_json::Map<String, Value>,
    order: usize,
    frame_x: f64,
) -> Option<LumetriData> {
    let b_kf = parse_keyframe_value(fx_obj.get("brightness"));
    let c_kf = parse_keyframe_value(fx_obj.get("contrast"));
    let b = b_kf.value_at(frame_x, 0.0);
    let c = c_kf.value_at(frame_x, 0.0);
    if b.abs() < 1e-5 && c.abs() < 1e-5 {
        return None;
    }
    Some(LumetriData {
        order,
        display_name: "OpenShot Brightness & Contrast".into(),
        // Brightness in [-1..1] maps cleanly to ~[-2..2] exposure stops
        exposure: (b.abs() > 1e-5).then_some(b * 2.0),
        // Contrast in [-128..128] maps to Lumetri [-100..100]
        contrast: (c.abs() > 1e-5).then_some((c / 1.28).clamp(-100.0, 100.0)),
        is_animated: b_kf.points.len() > 1 || c_kf.points.len() > 1,
        ..Default::default()
    })
}

fn parse_saturation_effect(
    fx_obj: &serde_json::Map<String, Value>,
    order: usize,
    frame_x: f64,
) -> Option<LumetriData> {
    let s_kf = parse_keyframe_value(fx_obj.get("saturation"));
    let s = s_kf.value_at(frame_x, 1.0);
    if (s - 1.0).abs() < 1e-5 {
        return None;
    }
    Some(LumetriData {
        order,
        display_name: "OpenShot Color Saturation".into(),
        saturation: Some((s * 100.0).clamp(0.0, 400.0)),
        is_animated: s_kf.points.len() > 1,
        ..Default::default()
    })
}

fn parse_hue_effect(
    fx_obj: &serde_json::Map<String, Value>,
    order: usize,
    frame_x: f64,
) -> Option<LumetriData> {
    let h_kf = parse_keyframe_value(fx_obj.get("hue"));
    let h = h_kf.value_at(frame_x, 0.0);
    let mut deg = (h * 360.0) % 360.0;
    if deg > 180.0 {
        deg -= 360.0;
    } else if deg < -180.0 {
        deg += 360.0;
    }
    if deg.abs() < 1e-4 {
        return None;
    }
    Some(LumetriData {
        order,
        display_name: "OpenShot Hue".into(),
        hue: Some(deg),
        is_animated: h_kf.points.len() > 1,
        ..Default::default()
    })
}

/// Convert an OpenShot video or audio effect into a canonical [`EffectInstance`].
fn parse_generic_effect(
    fx_obj: &serde_json::Map<String, Value>,
    fx_type: &str,
    fx_idx: usize,
    frame_x: f64,
) -> EffectInstance {
    let id = json_str(fx_obj, "id")
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("os_fx_{}", fx_idx + 1));
    let display_name = json_str(fx_obj, "name")
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| fx_type.to_string());

    let (category, media_kind) = classify_openshot_effect(fx_type, fx_obj);

    let mut parameters = Vec::new();
    let mut is_animated = false;
    const SKIP_KEYS: &[&str] = &[
        "id",
        "type",
        "class_name",
        "name",
        "description",
        "parent_effect_id",
        "has_video",
        "has_audio",
        "has_tracked_object",
        "apply_before_clip",
        "order",
        "position",
        "start",
        "end",
        "duration",
        "layer",
        "mask_reader",
        "mask_source_id",
        "mask_invert",
        "mask_time_mode",
        "mask_loop_mode",
        "mask_mode",
        "reader",
    ];

    for (k, v) in fx_obj {
        if SKIP_KEYS.contains(&k.as_str()) {
            continue;
        }
        if let Some(m) = v.as_object()
            && m.contains_key("Points")
        {
            let kf = parse_keyframe_value(Some(v));
            let anim = kf.points.len() > 1;
            if anim {
                is_animated = true;
            }
            let val = kf.value_at(frame_x, 0.0);
            parameters.push(EffectParameter {
                id: k.clone(),
                name: k.clone(),
                value: format!("{val:.4}"),
                is_animated: anim,
            });
        } else if let Some(m) = v.as_object()
            && m.contains_key("red")
            && m.contains_key("green")
            && m.contains_key("blue")
        {
            if let Ok(c) = serde_json::from_value::<OsColor>(v.clone()) {
                let rgb = [
                    c.red.value_at(frame_x, 255.0).round().clamp(0.0, 255.0) as u8,
                    c.green.value_at(frame_x, 255.0).round().clamp(0.0, 255.0) as u8,
                    c.blue.value_at(frame_x, 255.0).round().clamp(0.0, 255.0) as u8,
                ];
                let color_anim =
                    c.red.points.len() > 1 || c.green.points.len() > 1 || c.blue.points.len() > 1;
                if color_anim {
                    is_animated = true;
                }
                parameters.push(EffectParameter {
                    id: k.clone(),
                    name: k.clone(),
                    value: format_hex_rgb(rgb),
                    is_animated: color_anim,
                });
            }
        } else if let Some(s) = v.as_str() {
            if !s.is_empty() {
                parameters.push(EffectParameter {
                    id: k.clone(),
                    name: k.clone(),
                    value: s.to_string(),
                    is_animated: false,
                });
            }
        } else if let Some(b) = v.as_bool() {
            parameters.push(EffectParameter {
                id: k.clone(),
                name: k.clone(),
                value: b.to_string(),
                is_animated: false,
            });
        } else if let Some(n) = v.as_f64() {
            parameters.push(EffectParameter {
                id: k.clone(),
                name: k.clone(),
                value: format!("{n}"),
                is_animated: false,
            });
        }
    }

    // Extract rectangular censoring mask from `Blur` / `Pixelate` margin parameters (`left/top/right/bottom`).
    let mut masks = Vec::new();
    if matches!(fx_type, "Blur" | "Pixelate") {
        let ml = parse_keyframe_value(fx_obj.get("left")).value_at(frame_x, 0.0);
        let mt = parse_keyframe_value(fx_obj.get("top")).value_at(frame_x, 0.0);
        let mr = parse_keyframe_value(fx_obj.get("right")).value_at(frame_x, 0.0);
        let mb = parse_keyframe_value(fx_obj.get("bottom")).value_at(frame_x, 0.0);
        if ml > 1e-4 || mt > 1e-4 || mr > 1e-4 || mb > 1e-4 {
            let x0 = ml.clamp(0.0, 1.0);
            let y0 = mt.clamp(0.0, 1.0);
            let x1 = (1.0 - mr).clamp(x0, 1.0);
            let y1 = (1.0 - mb).clamp(y0, 1.0);
            let inverted = fx_obj
                .get("mask_invert")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            masks.push(MaskLayer {
                name: format!("{fx_type} Region"),
                enabled: true,
                inverted,
                blend_mode: MaskBlendMode::Add,
                feather: 0.0,
                opacity: 100.0,
                expansion: 0.0,
                geometry: MaskGeometry::Quad {
                    corners: [(x0, y0), (x1, y0), (x1, y1), (x0, y1)],
                },
                keyframes: Vec::new(),
            });
        }
    }

    EffectInstance {
        id,
        match_name: format!("openshot.{fx_type}"),
        display_name,
        category,
        media_kind,
        enabled: true,
        is_intrinsic: false,
        is_animated,
        parameters,
        masks,
    }
}

fn classify_openshot_effect(
    fx_type: &str,
    fx_obj: &serde_json::Map<String, Value>,
) -> (EffectCategory, TrackKind) {
    let is_audio = matches!(
        fx_type,
        "Compressor"
            | "Delay"
            | "Distortion"
            | "Echo"
            | "Expander"
            | "Noise"
            | "ParametricEQ"
            | "PitchShift"
            | "Robotization"
            | "Whisperization"
    ) || (fx_obj
        .get("has_audio")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        && !fx_obj
            .get("has_video")
            .and_then(Value::as_bool)
            .unwrap_or(true));

    if is_audio {
        return (EffectCategory::Audio, TrackKind::Audio);
    }

    let cat = match fx_type {
        "Blur" | "Sharpen" | "DenoiseImage" => EffectCategory::Blur,
        "ChromaKey" | "Mask" | "ObjectMask" => EffectCategory::Keying,
        "ColorGrade" | "Brightness" | "Saturation" | "Hue" | "ColorMap" | "ColorShift"
        | "Negate" => EffectCategory::Color,
        "Stabilizer" | "Tracker" => EffectCategory::Stabilization,
        "Crop" | "Shift" | "Bars" | "SphericalProjection" => EffectCategory::Transform,
        "Wave" | "Distort" | "Displace" => EffectCategory::Distort,
        "Pixelate" | "Glow" | "Shadow" | "FilmGrain" | "LensFlare" | "AnalogTape" | "Outline"
        | "Deinterlace" | "Timer" | "AudioVisualization" | "BeatSync" | "ObjectDetection" => {
            EffectCategory::Stylize
        }
        "Caption" => EffectCategory::Title,
        _ => EffectCategory::Other,
    };
    (cat, TrackKind::Video)
}

/// Parse OpenShot `QtTextReader` / `direct_text` clip into `Title` or `SolidColor`.
fn parse_qt_text_clip(
    reader_obj: Option<&serde_json::Map<String, Value>>,
    direct_text_val: Option<&Value>,
    seq_w: u32,
    seq_h: u32,
) -> (ClipSourceKind, Option<TitleData>, Option<SolidColorData>) {
    let dt = direct_text_val.and_then(Value::as_object);

    let text = dt
        .and_then(|d| json_str(d, "text"))
        .or_else(|| reader_obj.and_then(|r| json_str(r, "text")))
        .unwrap_or_default();

    let bg_hex = dt
        .and_then(|d| json_str(d, "background"))
        .or_else(|| reader_obj.and_then(|r| json_str(r, "background_color")))
        .unwrap_or_default();
    let bg_rgba = parse_hex_color(&bg_hex);

    // If there is no text and an opaque/visible background color, treat as SolidColor matte!
    if text.trim().is_empty()
        && let Some([r, g, b, a]) = bg_rgba
        && a > 0
    {
        return (
            ClipSourceKind::SolidColor,
            None,
            Some(SolidColorData {
                color_rgb: [r, g, b],
                alpha: f64::from(a) / 255.0,
            }),
        );
    }

    let font_family = dt
        .and_then(|d| json_str(d, "font_family"))
        .or_else(|| {
            reader_obj
                .and_then(|r| json_str(r, "font"))
                .and_then(|f| f.split(',').next().map(str::trim).map(String::from))
        })
        .filter(|s| !s.is_empty());

    let bold = dt
        .and_then(|d| d.get("font_bold").and_then(Value::as_bool))
        .unwrap_or(false);
    let italic = dt
        .and_then(|d| d.get("font_italic").and_then(Value::as_bool))
        .unwrap_or(false);
    let font_style = match (bold, italic) {
        (true, true) => Some("Bold Italic".into()),
        (true, false) => Some("Bold".into()),
        (false, true) => Some("Italic".into()),
        (false, false) => None,
    };

    let raw_font_size = dt
        .and_then(|d| d.get("font_size").and_then(json_as_f64))
        .or_else(|| {
            reader_obj
                .and_then(|r| json_str(r, "font"))
                .and_then(|f| f.split(',').nth(1)?.trim().parse::<f64>().ok())
        });
    // Scale font size to canonical 1080p reference height
    let scale_to_1080 = 1080.0 / f64::from(seq_h.max(1));
    let font_size = raw_font_size
        .filter(|&s| s.is_finite() && s > 0.0)
        .map(|s| s * scale_to_1080);

    let color_hex = dt
        .and_then(|d| json_str(d, "color"))
        .or_else(|| reader_obj.and_then(|r| json_str(r, "text_color")))
        .unwrap_or_default();
    let color_rgb = parse_hex_color(&color_hex).map(|[r, g, b, _]| [r, g, b]);

    let alignment = match dt
        .and_then(|d| json_str(d, "alignment"))
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "left" => TextAlignment::Left,
        "right" => TextAlignment::Right,
        "center" => TextAlignment::Center,
        _ => match reader_obj
            .and_then(|r| r.get("gravity").and_then(json_as_i64))
            .map(|g| g as i32)
        {
            Some(GRAVITY_TOP_LEFT | GRAVITY_LEFT | GRAVITY_BOTTOM_LEFT) => TextAlignment::Left,
            Some(GRAVITY_TOP_RIGHT | GRAVITY_RIGHT | GRAVITY_BOTTOM_RIGHT) => TextAlignment::Right,
            _ => TextAlignment::Center,
        },
    };

    let (background_enabled, background_rgb) = match bg_rgba {
        Some([r, g, b, a]) if a > 0 => (true, Some([r, g, b])),
        _ => (false, None),
    };

    let _ = seq_w;
    let style = TextStyle {
        font_family,
        font_style,
        font_size,
        color_rgb,
        alignment,
        position_x: Some(0.5),
        position_y: Some(0.5),
        background_enabled,
        background_rgb,
        ..Default::default()
    };

    (
        ClipSourceKind::Title,
        Some(TitleData {
            text,
            kind: TitleKind::Basic,
            style,
        }),
        None,
    )
}

/// Opportunistically recover `TitleData` from an OpenShot title `.svg` file on disk
/// when reading a file-backed project and the file resides in an OpenShot `title/` folder
/// within sandbox boundaries.
fn try_parse_svg_title(
    resolved_path: &str,
    project_dir: Option<&Path>,
    seq_height: u32,
) -> Option<TitleData> {
    project_dir?;
    if resolved_path.is_empty()
        || resolved_path.starts_with("\\\\")
        || resolved_path.starts_with("//")
        || !resolved_path.to_ascii_lowercase().ends_with(".svg")
    {
        return None;
    }
    let lower = resolved_path.to_ascii_lowercase();
    if !lower.contains("/title/") && !lower.contains("\\title\\") {
        return None;
    }
    let path = Path::new(resolved_path);
    if !nle_core::local_media_probe_allowed(path) || !path.is_file() {
        return None;
    }
    let raw = crate::read_file_string_bounded(path, "OpenShot SVG title").ok()?;
    let sanitized = nle_core::strip_safe_xml_doctype(&raw).ok()?;
    let doc = roxmltree::Document::parse_with_options(&sanitized, crate::SAFE_XML_OPTIONS).ok()?;

    let mut lines: Vec<String> = Vec::new();
    let mut font_family: Option<String> = None;
    let mut font_size: Option<f64> = None;
    let mut color_rgb: Option<[u8; 3]> = None;

    for node in doc.descendants() {
        if node.tag_name().name() == "tspan" || node.tag_name().name() == "text" {
            // Only collect direct text content of leaf tspan or text without tspan children
            let has_tspan_child = node
                .children()
                .any(|c| c.is_element() && c.tag_name().name() == "tspan");
            if !has_tspan_child {
                let txt: String = node
                    .children()
                    .filter(|c| c.is_text())
                    .filter_map(|c| c.text())
                    .collect();
                let trimmed = txt.trim();
                if !trimmed.is_empty() {
                    lines.push(trimmed.to_string());
                }
            }
            if let Some(style_str) = node.attribute("style") {
                for decl in style_str.split(';') {
                    if let Some((k, v)) = decl.split_once(':') {
                        let key = k.trim();
                        let val = v.trim();
                        if key == "font-family" && font_family.is_none() {
                            font_family = Some(val.trim_matches(['\'', '"']).to_string());
                        } else if key == "font-size" && font_size.is_none() {
                            let num = val.trim_end_matches(|c: char| !c.is_ascii_digit() && c != '.');
                            if let Ok(px) = num.parse::<f64>()
                                && px.is_finite()
                                && px > 0.0
                            {
                                font_size = Some(px * (1080.0 / f64::from(seq_height.max(1))));
                            }
                        } else if key == "fill"
                            && color_rgb.is_none()
                            && let Some([r, g, b, _]) = parse_hex_color(val)
                        {
                            color_rgb = Some([r, g, b]);
                        }
                    }
                }
            }
        }
    }

    if lines.is_empty() {
        return None;
    }

    Some(TitleData {
        text: lines.join("\n"),
        kind: TitleKind::Basic,
        style: TextStyle {
            font_family,
            font_size,
            color_rgb,
            alignment: TextAlignment::Center,
            position_x: Some(0.5),
            position_y: Some(0.5),
            ..Default::default()
        },
    })
}

/// Parse an OpenShot `Caption` effect (`libopenshot/src/effects/Caption.cpp`) into a [`SubtitleTrack`].
fn parse_caption_effect(
    fx_obj: &serde_json::Map<String, Value>,
    pos_sec: f64,
    start_sec: f64,
    end_sec: f64,
    seq_fps_f: f64,
    track_index: usize,
) -> Option<SubtitleTrack> {
    let caption_text = json_str(fx_obj, "caption_text")?;
    let cues = parse_vtt_caption_cues(
        &caption_text,
        pos_sec,
        start_sec,
        end_sec,
        seq_fps_f,
        track_index,
    );
    if cues.is_empty() {
        return None;
    }

    let font_family = json_str(fx_obj, "caption_font").filter(|s| !s.is_empty());
    let font_size_raw = parse_keyframe_value(fx_obj.get("font_size")).value_at(1.0, 30.0);
    // Caption.cpp scales font_size by frame_width / 600.0; at 1920x1080 that's * 3.2.
    let font_size = (font_size_raw > 0.0).then_some(font_size_raw * (1920.0 / 600.0));
    let color_rgb = fx_obj
        .get("color")
        .and_then(|v| serde_json::from_value::<OsColor>(v.clone()).ok())
        .map(|c| c.rgb_u8());
    let bg_alpha = parse_keyframe_value(fx_obj.get("background_alpha")).value_at(1.0, 0.0);
    let bg_rgb = fx_obj
        .get("background")
        .and_then(|v| serde_json::from_value::<OsColor>(v.clone()).ok())
        .map(|c| c.rgb_u8());
    let top_margin = parse_keyframe_value(fx_obj.get("top")).value_at(1.0, 0.75);

    Some(SubtitleTrack {
        index: track_index,
        name: format!("Captions {track_index}"),
        language: None,
        enabled: true,
        locked: false,
        style: TextStyle {
            font_family,
            font_size,
            color_rgb,
            alignment: TextAlignment::Center,
            position_x: Some(0.5),
            position_y: Some(top_margin.clamp(0.0, 1.0)),
            background_enabled: bg_alpha > 0.01,
            background_rgb: if bg_alpha > 0.01 { bg_rgb } else { None },
            ..Default::default()
        },
        cues,
    })
}

fn parse_vtt_caption_cues(
    text: &str,
    pos_sec: f64,
    start_sec: f64,
    end_sec: f64,
    seq_fps_f: f64,
    track_index: usize,
) -> Vec<SubtitleCue> {
    let mut cues = Vec::new();
    let has_window = end_sec.is_finite() && start_sec.is_finite() && end_sec > start_sec;
    let lines: Vec<&str> = text.lines().collect();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i].trim();
        if let Some((start_s, end_s)) = parse_caption_timestamp_line(line) {
            i += 1;
            let mut body = Vec::new();
            while i < lines.len() {
                let l = lines[i].trim();
                if l.is_empty() || parse_caption_timestamp_line(l).is_some() {
                    break;
                }
                if !l.starts_with("NOTE") {
                    body.push(l);
                }
                i += 1;
            }
            let cue_text = body.join("\n").trim().to_string();
            if !cue_text.is_empty() && end_s > start_s {
                let (vis_start, vis_end) = if has_window {
                    if end_s <= start_sec || start_s >= end_sec {
                        continue;
                    }
                    (start_s.max(start_sec), end_s.min(end_sec))
                } else {
                    (start_s, end_s)
                };
                let tl_start = pos_sec + (vis_start - start_sec);
                let tl_end = pos_sec + (vis_end - start_sec);
                if !tl_start.is_finite() || !tl_end.is_finite() || tl_end <= 0.0 {
                    continue;
                }
                let sf = (tl_start.max(0.0) * seq_fps_f).round() as i64;
                let ef = ((tl_end.max(0.0) * seq_fps_f).round() as i64).max(sf.saturating_add(1));
                cues.push(SubtitleCue {
                    id: format!("os_cap_{track_index}_{}", cues.len() + 1),
                    start_frame: sf,
                    end_frame: ef,
                    text: cue_text,
                    enabled: true,
                    style_override: None,
                });
            }
        } else {
            i += 1;
        }
    }
    cues
}

fn parse_caption_timestamp_line(line: &str) -> Option<(f64, f64)> {
    let (lhs, rhs) = line.split_once("-->")?;
    let start = parse_caption_ts(lhs.trim())?;
    let end = parse_caption_ts(rhs.split_whitespace().next()?)?;
    Some((start, end))
}

/// Parse OpenShot / WebVTT / SRT timestamp: `HH:MM:SS.mmm`, `HH:MM:SS,mmm`, `HH:MM:SS:mmm`, or `MM:SS.mmm`.
fn parse_caption_ts(raw: &str) -> Option<f64> {
    let parse_nonneg = |s: &str| -> Option<f64> {
        if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let v = s.parse::<f64>().ok()?;
        (v.is_finite() && v >= 0.0).then_some(v)
    };
    let normalized = raw.replace(',', ".");
    let (hms_part, frac_part) = if let Some((a, b)) = normalized.rsplit_once('.') {
        (a, Some(b))
    } else {
        // OpenShot default placeholder uses `00:00:00:000` (4 colon-separated parts)
        let parts: Vec<&str> = normalized.split(':').collect();
        if parts.len() == 4 {
            let h = parse_nonneg(parts[0])?;
            let m = parse_nonneg(parts[1])?;
            let s = parse_nonneg(parts[2])?;
            let ms = parse_nonneg(parts[3])?;
            let total = h * 3600.0 + m * 60.0 + s + ms / 1000.0;
            return total.is_finite().then_some(total);
        }
        (normalized.as_str(), None)
    };
    let parts: Vec<&str> = hms_part.split(':').collect();
    let (h, m, s) = match parts.len() {
        3 => (
            parse_nonneg(parts[0])?,
            parse_nonneg(parts[1])?,
            parse_nonneg(parts[2])?,
        ),
        2 => (0.0, parse_nonneg(parts[0])?, parse_nonneg(parts[1])?),
        _ => return None,
    };
    let frac = match frac_part {
        Some(f) if !f.is_empty() => {
            if !f.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let digits: String = f.chars().take(3).collect();
            let padded = format!("{digits:0<3}");
            padded.parse::<f64>().ok()? / 1000.0
        }
        _ => 0.0,
    };
    let total = h * 3600.0 + m * 60.0 + s + frac;
    total.is_finite().then_some(total)
}

fn classify_openshot_transition(
    mask_path: &str,
    title: &str,
) -> (String, String, BTreeMap<String, String>) {
    let mut params = BTreeMap::new();
    let lower_path = mask_path.to_ascii_lowercase();
    let lower_title = title.to_ascii_lowercase();
    let stem = cross_platform_file_stem(&lower_path).unwrap_or("");

    if stem.is_empty() || stem == "fade" || lower_title == "fade" {
        return (
            "Cross Dissolve".into(),
            "AE.ADBE Cross Dissolve".into(),
            params,
        );
    }
    if stem.contains("wipe_left_to_right") {
        params.insert("direction".into(), "left_to_right".into());
        return ("Wipe".into(), "AE.ADBE Wipe".into(), params);
    }
    if stem.contains("wipe_right_to_left") {
        params.insert("direction".into(), "right_to_left".into());
        return ("Wipe".into(), "AE.ADBE Wipe".into(), params);
    }
    if stem.contains("wipe_top_to_bottom") {
        params.insert("direction".into(), "top_to_bottom".into());
        return ("Wipe".into(), "AE.ADBE Wipe".into(), params);
    }
    if stem.contains("wipe_bottom_to_top") {
        params.insert("direction".into(), "bottom_to_top".into());
        return ("Wipe".into(), "AE.ADBE Wipe".into(), params);
    }
    if stem.contains("circle") {
        return ("Iris Round".into(), "AE.ADBE Iris Round".into(), params);
    }
    if stem.contains("wipe") {
        return ("Wipe".into(), "AE.ADBE Wipe".into(), params);
    }
    // Generic grayscale mask wipe
    params.insert("mask_name".into(), stem.to_string());
    (
        if title.is_empty() || lower_title == "transition" {
            "Wipe".into()
        } else {
            title.to_string()
        },
        "AE.ADBE Wipe".into(),
        params,
    )
}

fn infer_transition_alignment(t_start: i64, t_end: i64, clips: &[Clip]) -> String {
    let mid = t_start.saturating_add(t_end.saturating_sub(t_start) / 2);
    for c in clips {
        if c.start_frame.abs_diff(t_start) <= 2 && t_end < c.end_frame {
            return "start".into();
        }
        if c.end_frame.abs_diff(t_end) <= 2 && t_start > c.start_frame {
            return "end".into();
        }
        if c.end_frame.abs_diff(mid) <= 2 || c.start_frame.abs_diff(mid) <= 2 {
            return "center".into();
        }
    }
    "center".into()
}

fn normalize_openshot_marker_color(vector: &str, icon: &str) -> String {
    let raw = if !vector.trim().is_empty() {
        vector.trim()
    } else {
        cross_platform_file_stem(icon.trim()).unwrap_or("blue")
    };
    match raw.to_ascii_lowercase().as_str() {
        "blue" => "Blue".into(),
        "green" => "Green".into(),
        "red" => "Red".into(),
        "yellow" | "gold" => "Yellow".into(),
        "orange" => "Orange".into(),
        "purple" | "violet" => "Purple".into(),
        "pink" | "magenta" | "rose" => "Rose".into(),
        "cyan" => "Cyan".into(),
        "white" => "White".into(),
        _ => "Blue".into(),
    }
}

fn json_str(obj: &serde_json::Map<String, Value>, key: &str) -> Option<String> {
    obj.get(key).and_then(Value::as_str).map(String::from)
}

fn json_as_f64(val: &Value) -> Option<f64> {
    if let Some(n) = val.as_f64() {
        return n.is_finite().then_some(n);
    }
    if let Some(s) = val.as_str() {
        return s.trim().parse::<f64>().ok().filter(|v| v.is_finite());
    }
    None
}

fn json_as_i64(val: &Value) -> Option<i64> {
    if let Some(i) = val.as_i64() {
        return Some(i);
    }
    if let Some(u) = val.as_u64() {
        return i64::try_from(u).ok();
    }
    if let Some(f) = val.as_f64() {
        return f.is_finite().then_some(f.round() as i64);
    }
    if let Some(s) = val.as_str() {
        return s.trim().parse::<i64>().ok();
    }
    None
}

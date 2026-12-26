//! Pure-Rust reader for FilmCraft (`.fcproj`) project files (schema v1–v19+).

use super::schema::*;
use nle_core::{
    ADOBE_TICKS_PER_SECOND, AlphaMode, AudioBus, AudioTrackMapping, BezierVertex, Clip,
    ClipSourceKind, ColorConfig, ColorCurvePoint, ColorCurves, ColorWheel, DataLevels,
    EffectInstance, EffectParameter, HueSatCurves, LumetriData, Marker, MarkerScope, MaskBlendMode,
    MaskGeometry, MaskKeyframe, MaskLayer, MediaAsset, MediaKind, MotionTransform, NleError,
    NleFormat, NleResult, PointKeyframe, Project, ProjectBin, ProjectReader, Rational,
    ScalarKeyframe, Sequence, SequenceKind, SolidColorData, SpeedKeyframe, SubtitleCue,
    SubtitleTrack, TextAlignment, TextStyle, TitleData, TitleKind, Track, TrackKind, Transition,
    frames_to_timecode,
};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

pub struct FilmCraftReader;

impl ProjectReader for FilmCraftReader {
    fn format(&self) -> NleFormat {
        NleFormat::FilmCraft
    }

    fn read_file(&self, path: &Path) -> NleResult<Project> {
        read_filmcraft_file(path)
    }
}

/// Read a FilmCraft `.fcproj` file from disk into the canonical [`Project`] IR.
pub fn read_filmcraft_file(path: &Path) -> NleResult<Project> {
    let raw = crate::read_file_string_bounded(path, "FilmCraft .fcproj file")?;
    let default_name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("FilmCraft Project");
    let mut project = parse_filmcraft_str_with_base(&raw, default_name, path.parent())?;
    project.source_path = Some(path.to_string_lossy().to_string());
    Ok(project)
}

/// Parse a FilmCraft `.fcproj` JSON string into the canonical [`Project`] IR.
pub fn parse_filmcraft_str(raw: &str, default_name: &str) -> NleResult<Project> {
    parse_filmcraft_str_with_base(raw, default_name, None)
}

fn parse_filmcraft_str_with_base(
    raw: &str,
    default_name: &str,
    project_dir: Option<&Path>,
) -> NleResult<Project> {
    let trimmed = raw.trim_start_matches('\u{feff}').trim();
    let root_val: serde_json::Value = serde_json::from_str(trimmed)
        .map_err(|e| NleError::InvalidFormat(format!("Invalid FilmCraft .fcproj JSON: {e}")))?;

    let (fc_project, fc_view, schema_version, generator) = decode_envelope(root_val)?;
    convert_fc_project(
        fc_project,
        fc_view,
        schema_version,
        generator,
        default_name,
        project_dir,
    )
}

fn decode_envelope(
    root: serde_json::Value,
) -> NleResult<(FcProject, Option<FcProjectView>, u32, Option<String>)> {
    let obj = root
        .as_object()
        .ok_or_else(|| NleError::InvalidFormat("FilmCraft .fcproj root must be a JSON object".into()))?;

    // Schema v2+: envelope with integer "schema_version" and "project" object.
    // Older FilmCraft builds (e.g., schema v8–v11) sometimes omitted "format", so validate
    // "format" when present and otherwise verify the embedded project shape.
    if let Some(fmt_val) = obj.get("format") {
        let fmt = fmt_val.as_str().unwrap_or("");
        if fmt != FILMCRAFT_FORMAT_ID {
            return Err(NleError::InvalidFormat(format!(
                "Not a FilmCraft project file (expected format '{FILMCRAFT_FORMAT_ID}', got '{fmt}')"
            )));
        }
    }
    if let Some(sv) = obj
        .get("schema_version")
        .and_then(|v| v.as_u64())
        .and_then(|v| u32::try_from(v).ok())
        && let Some(project_val) = obj.get("project")
        && project_val
            .as_object()
            .is_some_and(|p| p.contains_key("root") && p.contains_key("items"))
    {
        let generator = obj
            .get("generator")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        let project: FcProject = serde_json::from_value(project_val.clone()).map_err(|e| {
            NleError::InvalidFormat(format!("Failed to parse FilmCraft project data: {e}"))
        })?;
        let view: Option<FcProjectView> = obj
            .get("view")
            .cloned()
            .and_then(|v| serde_json::from_value(v).ok());
        return Ok((project, view, sv, generator));
    }

    // Legacy schema v1: bare project object with `"version": 1` and `"root"` / `"items"`
    let is_v1 = obj.get("version").and_then(|v| v.as_u64()) == Some(1)
        && obj.contains_key("root")
        && obj.contains_key("items");
    if is_v1 {
        let project: FcProject = serde_json::from_value(root).map_err(|e| {
            NleError::InvalidFormat(format!("Failed to parse legacy v1 FilmCraft project: {e}"))
        })?;
        return Ok((project, None, 1, None));
    }

    Err(NleError::InvalidFormat(
        "Unrecognized JSON file: not a FilmCraft .fcproj document".into(),
    ))
}

fn convert_fc_project(
    fc: FcProject,
    view: Option<FcProjectView>,
    schema_version: u32,
    generator: Option<String>,
    default_name: &str,
    project_dir: Option<&Path>,
) -> NleResult<Project> {
    let mut project = Project {
        name: if fc.name.trim().is_empty() {
            default_name.to_string()
        } else {
            fc.name.clone()
        },
        source_format: NleFormat::FilmCraft,
        source_path: None,
        color_config: ColorConfig::default(),
        scale_to_frame_size: false,
        bins: Vec::new(),
        media_assets: Vec::new(),
        sequences: Vec::new(),
        metadata: BTreeMap::new(),
        custom_metadata_schema: BTreeMap::new(),
        custom_metadata_types: BTreeMap::new(),
    };

    project
        .metadata
        .insert("filmcraft_schema_version".into(), schema_version.to_string());
    if let Some(gen_str) = generator {
        project
            .metadata
            .insert("filmcraft_generator".into(), gen_str);
    }
    if !fc.notes.is_empty() {
        project.metadata.insert("notes".into(), fc.notes.clone());
    }

    // 1. Index media assets and resolve paths.
    let mut media_by_item_id: HashMap<u64, MediaAsset> = HashMap::new();
    let mut solid_by_item_id: HashMap<u64, SolidColorData> = HashMap::new();
    let mut seq_id_by_item_id: HashMap<u64, String> = HashMap::new();

    for (&item_id, item) in &fc.items {
        match &item.kind {
            FcItemKind::Media(media) => {
                if let Some(solid) = extract_solid_generator(&media.media) {
                    solid_by_item_id.insert(item_id, solid);
                    continue;
                }
                let asset = build_media_asset(
                    item_id,
                    item,
                    media,
                    fc.saved_media_paths.get(&item_id),
                    project_dir,
                );
                media_by_item_id.insert(item_id, asset);
            }
            FcItemKind::Sequence(_) => {
                seq_id_by_item_id.insert(item_id, format!("fc_seq_{item_id}"));
            }
            _ => {}
        }
    }

    // Preserve deterministic item-id ordering for media_assets.
    let mut sorted_media_ids: Vec<u64> = media_by_item_id.keys().copied().collect();
    sorted_media_ids.sort_unstable();
    for id in &sorted_media_ids {
        if let Some(asset) = media_by_item_id.get(id) {
            project.media_assets.push(asset.clone());
        }
    }

    // 2. Build bin hierarchy from fc.root.
    collect_bins(
        &fc.root,
        None,
        &media_by_item_id,
        &seq_id_by_item_id,
        &mut project.bins,
    );

    // 3. Convert sequences.
    let mut sorted_seq_ids: Vec<u64> = seq_id_by_item_id.keys().copied().collect();
    sorted_seq_ids.sort_unstable();

    for item_id in sorted_seq_ids {
        let Some(item) = fc.items.get(&item_id) else {
            continue;
        };
        let FcItemKind::Sequence(fc_seq) = &item.kind else {
            continue;
        };
        if project.color_config.working_space.is_none()
            && !fc_seq.settings.working_space.trim().is_empty()
        {
            project.color_config.working_space = Some(fc_seq.settings.working_space.clone());
        }
        let seq = convert_sequence(
            item_id,
            item,
            fc_seq,
            &fc.items,
            &media_by_item_id,
            &solid_by_item_id,
            &seq_id_by_item_id,
        );
        project.sequences.push(seq);
    }

    // 4. Restore open / active sequence IDs from view block if present.
    if let Some(v) = view {
        let open_ids: Vec<String> = v
            .open_sequences
            .iter()
            .filter_map(|id| seq_id_by_item_id.get(id).cloned())
            .collect();
        if !open_ids.is_empty() {
            project.set_open_sequence_ids(&open_ids);
        }
        if let Some(active) = v.active_sequence.and_then(|id| seq_id_by_item_id.get(&id)) {
            project.set_active_sequence_id(Some(active));
        }
    }

    Ok(project)
}

fn extract_solid_generator(media: &FcMediaRef) -> Option<SolidColorData> {
    match media {
        FcMediaRef::Generator(FcGenerator::ColorMatte { color }) => Some(SolidColorData {
            color_rgb: [
                (color[0].clamp(0.0, 1.0) * 255.0).round() as u8,
                (color[1].clamp(0.0, 1.0) * 255.0).round() as u8,
                (color[2].clamp(0.0, 1.0) * 255.0).round() as u8,
            ],
            alpha: (color[3] as f64).clamp(0.0, 1.0),
        }),
        FcMediaRef::Generator(FcGenerator::BlackVideo) => Some(SolidColorData {
            color_rgb: [0, 0, 0],
            alpha: 1.0,
        }),
        FcMediaRef::Generator(FcGenerator::TransparentVideo) => Some(SolidColorData {
            color_rgb: [0, 0, 0],
            alpha: 0.0,
        }),
        _ => None,
    }
}

fn resolve_media_path(
    raw: &str,
    saved_abs: Option<&str>,
    project_dir: Option<&Path>,
) -> String {
    if raw.is_empty() {
        return saved_abs.unwrap_or_default().to_string();
    }
    let p = Path::new(raw);
    if p.is_absolute() {
        return raw.to_string();
    }
    let safe_exists = |cand: &Path| -> bool {
        let s = cand.to_string_lossy();
        !s.starts_with("\\\\")
            && !s.starts_with("//")
            && nle_core::local_media_probe_allowed(cand)
            && cand.exists()
    };
    if let Some(dir) = project_dir {
        let joined = normalize_lexical_path(&dir.join(p));
        if safe_exists(&joined) {
            return joined.to_string_lossy().to_string();
        }
        if let Some(saved) = saved_abs
            && !saved.is_empty()
            && safe_exists(Path::new(saved))
        {
            return saved.to_string();
        }
        return joined.to_string_lossy().to_string();
    }
    if let Some(saved) = saved_abs
        && !saved.is_empty()
    {
        return saved.to_string();
    }
    raw.to_string()
}

fn normalize_lexical_path(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => match out.components().next_back() {
                Some(Component::Normal(_)) => {
                    out.pop();
                }
                Some(Component::RootDir | Component::Prefix(_)) => {}
                None | Some(Component::ParentDir | Component::CurDir) => {
                    out.push(comp);
                }
            },
            other => out.push(other),
        }
    }
    out
}

fn build_media_asset(
    item_id: u64,
    item: &FcProjectItem,
    media: &FcMediaClip,
    saved: Option<&FcSavedMediaPaths>,
    project_dir: Option<&Path>,
) -> MediaAsset {
    let raw_path = match &media.media {
        FcMediaRef::File { path } => path.as_str(),
        FcMediaRef::Generator(generator_kind) => match generator_kind {
            FcGenerator::BarsAndTone => "filmcraft://generator/bars_and_tone",
            FcGenerator::CountingLeader => "filmcraft://generator/counting_leader",
            FcGenerator::Tone { .. } => "filmcraft://generator/tone",
            FcGenerator::Demo(_) => "filmcraft://generator/demo",
            _ => "filmcraft://generator",
        },
    };
    let resolved_path = if matches!(media.media, FcMediaRef::File { .. }) {
        resolve_media_path(raw_path, saved.and_then(|s| s.media.as_deref()), project_dir)
    } else {
        raw_path.to_string()
    };

    let proxy_path = media.proxy.as_ref().and_then(|pr| match pr {
        FcMediaRef::File { path } if !path.is_empty() => Some(resolve_media_path(
            path,
            saved.and_then(|s| s.proxy.as_deref()),
            project_dir,
        )),
        _ => None,
    });

    let media_kind = match media.info.kind.as_str() {
        "AudioOnly" => MediaKind::Audio,
        "Still" => MediaKind::Image,
        "Movie" | "ImageSequence" | "Synthetic" => {
            if media.info.video.is_some() {
                MediaKind::Video
            } else if !media.info.audio_streams.is_empty() {
                MediaKind::Audio
            } else {
                MediaKind::Video
            }
        }
        _ => {
            if media.info.video.is_some() {
                MediaKind::Video
            } else if !media.info.audio_streams.is_empty() {
                MediaKind::Audio
            } else {
                MediaKind::Unknown
            }
        }
    };

    let (width, height, raw_fps, video_codec, raw_par, data_levels, video_color_space) =
        if let Some(v) = &media.info.video {
            let dl = match v.color.range.as_str() {
                "Full" => DataLevels::Full,
                "Limited" => DataLevels::Video,
                _ => DataLevels::Auto,
            };
            let cs = match (v.color.transfer.as_str(), v.color.primaries.as_str()) {
                ("Pq", _) => Some("Rec. 2100 PQ".to_string()),
                ("Hlg", _) => Some("Rec. 2100 HLG".to_string()),
                ("Linear", _) => Some("Linear (Rec. 709)".to_string()),
                ("Srgb", _) => Some("sRGB".to_string()),
                (_, "Bt2020") => Some("Rec. 2020".to_string()),
                (_, "P3D65") => Some("P3 D65".to_string()),
                _ => None,
            };
            (
                v.width,
                v.height,
                v.frame_rate.to_rational(),
                (!v.codec.is_empty()).then(|| v.codec.clone()),
                v.par,
                dl,
                cs,
            )
        } else {
            (
                0,
                0,
                Rational::FPS_24,
                None,
                (1, 1),
                DataLevels::Auto,
                None,
            )
        };

    let frame_rate = media
        .interpret
        .frame_rate
        .map(FcFrameRate::to_rational)
        .unwrap_or(raw_fps);

    let par_pair = media.interpret.par.unwrap_or(raw_par);
    let pixel_aspect_ratio = if par_pair.0 > 0 && par_pair.1 > 0 && par_pair.0 != par_pair.1 {
        Some(par_pair.0 as f64 / par_pair.1 as f64)
    } else {
        None
    };

    let alpha_mode = if media.interpret.ignore_alpha {
        AlphaMode::None
    } else {
        AlphaMode::Default
    };

    let color_space = media
        .interpret
        .color_space
        .as_deref()
        .map(fc_color_space_to_label)
        .or(video_color_space);

    let duration_frames = frame_rate.adobe_ticks_to_frames(media.info.duration);
    let source_tc_frame = media.info.start_timecode.unwrap_or(0);
    let source_tc_string = frames_to_timecode(source_tc_frame, frame_rate);

    let audio_stream_channels: Vec<u32> = media
        .info
        .audio_streams
        .iter()
        .map(|s| s.channels)
        .collect();
    let audio_channels: u32 = media.info.audio_streams.iter().map(|s| s.channels).sum();
    let audio_sample_rate = media
        .info
        .audio_streams
        .first()
        .map(|s| s.sample_rate)
        .unwrap_or(0);
    let audio_codec = media
        .info
        .audio_streams
        .first()
        .and_then(|s| (!s.codec.is_empty()).then(|| s.codec.clone()));

    let audio_track_mappings: Vec<AudioTrackMapping> = media
        .interpret
        .audio_channels
        .as_ref()
        .map(|map| {
            map.clips
                .iter()
                .map(|ch_list| AudioTrackMapping {
                    channels: ch_list.len().max(1) as u32,
                    source_channels: ch_list.iter().map(|&c| (1, u32::from(c) + 1)).collect(),
                    enabled: true,
                })
                .collect()
        })
        .unwrap_or_default();

    let mark_in = media
        .mark_in
        .map(|t| frame_rate.adobe_ticks_to_frames(t));
    let mark_out = media
        .mark_out
        .map(|t| frame_rate.adobe_ticks_to_frames(t));
    let markers = media
        .markers
        .iter()
        .map(|m| convert_marker(m, frame_rate, MarkerScope::Clip))
        .collect();

    MediaAsset {
        id: format!("fc_item_{item_id}"),
        name: if !item.name.is_empty() {
            item.name.clone()
        } else {
            media.info.name.clone()
        },
        path: resolved_path,
        proxy_path,
        media_kind,
        width,
        height,
        frame_rate,
        duration_frames,
        source_tc_frame,
        source_tc_string,
        audio_channels,
        audio_sample_rate,
        audio_stream_channels,
        audio_track_mappings,
        color_space,
        video_codec,
        audio_codec,
        alpha_mode,
        data_levels,
        pixel_aspect_ratio,
        rotation_deg: None,
        label_name: (!item.label.is_empty()).then(|| item.label.clone()),
        label_preset_index: fc_label_to_index(&item.label),
        mark_in,
        mark_out,
        markers,
        metadata: item.metadata.clone(),
        custom_metadata: BTreeMap::new(),
    }
}

fn collect_bins(
    bin: &FcBin,
    parent_id: Option<&str>,
    media_by_item_id: &HashMap<u64, MediaAsset>,
    seq_id_by_item_id: &HashMap<u64, String>,
    out: &mut Vec<ProjectBin>,
) {
    for child in &bin.children {
        if let FcBinEntry::Bin(sub) = child {
            let sub_id = format!("fc_bin_{}", sub.id);
            let mut media_paths = Vec::new();
            let mut sequence_ids = Vec::new();
            for entry in &sub.children {
                if let FcBinEntry::Item(item_id) = entry {
                    if let Some(asset) = media_by_item_id.get(item_id) {
                        media_paths.push(asset.path.clone());
                    } else if let Some(seq_id) = seq_id_by_item_id.get(item_id) {
                        sequence_ids.push(seq_id.clone());
                    }
                }
            }
            out.push(ProjectBin {
                id: sub_id.clone(),
                name: sub.name.clone(),
                parent_id: parent_id.map(str::to_string),
                media_paths,
                sequence_ids,
                label_name: None,
                label_preset_index: None,
                metadata: BTreeMap::new(),
                custom_metadata: BTreeMap::new(),
            });
            collect_bins(
                sub,
                Some(&sub_id),
                media_by_item_id,
                seq_id_by_item_id,
                out,
            );
        }
    }
}

fn convert_sequence(
    item_id: u64,
    item: &FcProjectItem,
    fc_seq: &FcSequence,
    all_items: &BTreeMap<u64, FcProjectItem>,
    media_by_item_id: &HashMap<u64, MediaAsset>,
    solid_by_item_id: &HashMap<u64, SolidColorData>,
    seq_id_by_item_id: &HashMap<u64, String>,
) -> Sequence {
    let seq_fps = fc_seq.settings.frame_rate.to_rational();
    let seq_w = fc_seq.settings.width.max(1);
    let seq_h = fc_seq.settings.height.max(1);

    let kind = if fc_seq.multicam.is_some() {
        SequenceKind::MulticamClip
    } else if fc_seq.merged.is_some() {
        SequenceKind::CompoundClip
    } else {
        SequenceKind::Timeline
    };

    // Audio buses (Master + Submixes).
    let mut audio_buses: Vec<AudioBus> = Vec::new();
    let mut submix_bus_id_map: HashMap<u64, String> = HashMap::new();
    let master_bus_id = "master".to_string();
    let has_submixes = !fc_seq.submix_tracks.is_empty();
    let master_ch = fc_audio_channels_to_u32(&fc_seq.settings.audio_master);
    if has_submixes || master_ch != 2 {
        audio_buses.push(AudioBus {
            id: master_bus_id.clone(),
            name: "Master".to_string(),
            channels: master_ch,
            is_main: true,
            parent_bus_id: None,
        });
    }
    for sub in &fc_seq.submix_tracks {
        let bus_id = format!("fc_submix_{}", sub.id);
        submix_bus_id_map.insert(sub.id, bus_id);
    }
    for sub in &fc_seq.submix_tracks {
        let bus_id = submix_bus_id_map[&sub.id].clone();
        let parent_bus_id = sub
            .mixer
            .output
            .and_then(|out_id| submix_bus_id_map.get(&out_id).cloned())
            .or_else(|| Some(master_bus_id.clone()));
        audio_buses.push(AudioBus {
            id: bus_id,
            name: sub.name.clone(),
            channels: fc_audio_channels_to_u32(&sub.channels),
            is_main: false,
            parent_bus_id,
        });
    }

    let video_tracks: Vec<Track> = fc_seq
        .video_tracks
        .iter()
        .enumerate()
        .map(|(idx, tr)| {
            convert_track(
                idx + 1,
                TrackKind::Video,
                tr,
                seq_w,
                seq_h,
                seq_fps,
                all_items,
                media_by_item_id,
                solid_by_item_id,
                seq_id_by_item_id,
                &submix_bus_id_map,
            )
        })
        .collect();

    let audio_tracks: Vec<Track> = fc_seq
        .audio_tracks
        .iter()
        .enumerate()
        .map(|(idx, tr)| {
            convert_track(
                idx + 1,
                TrackKind::Audio,
                tr,
                seq_w,
                seq_h,
                seq_fps,
                all_items,
                media_by_item_id,
                solid_by_item_id,
                seq_id_by_item_id,
                &submix_bus_id_map,
            )
        })
        .collect();

    let subtitle_tracks: Vec<SubtitleTrack> = fc_seq
        .caption_tracks
        .iter()
        .enumerate()
        .map(|(idx, ct)| convert_caption_track(idx + 1, ct, seq_fps))
        .collect();

    let markers: Vec<Marker> = fc_seq
        .markers
        .iter()
        .map(|m| convert_marker(m, seq_fps, MarkerScope::Sequence))
        .collect();

    let mark_in = fc_seq.mark_in.map(|t| seq_fps.adobe_ticks_to_frames(t));
    let mark_out = fc_seq.mark_out.map(|t| seq_fps.adobe_ticks_to_frames(t));

    let mut metadata = item.metadata.clone();
    if fc_seq.settings.drop_frame {
        metadata.insert("drop_frame".into(), "true".into());
    }
    if fc_seq.settings.sample_rate != 0 {
        metadata.insert(
            "audio_sample_rate".into(),
            fc_seq.settings.sample_rate.to_string(),
        );
    }
    if fc_seq.master_volume_db.abs() > 1e-6 {
        metadata.insert(
            "master_volume_db".into(),
            format!("{:.3}", fc_seq.master_volume_db),
        );
    }

    let mut seq = Sequence {
        id: seq_id_by_item_id
            .get(&item_id)
            .cloned()
            .unwrap_or_else(|| format!("fc_seq_{item_id}")),
        name: item.name.clone(),
        kind,
        width: seq_w,
        height: seq_h,
        frame_rate: seq_fps,
        duration_frames: 0,
        start_tc_frame: fc_seq.start_timecode,
        mark_in,
        mark_out,
        video_tracks,
        audio_tracks,
        subtitle_tracks,
        audio_buses,
        markers,
        metadata,
    };
    seq.duration_frames = seq.computed_duration_frames();
    seq
}

#[allow(clippy::too_many_arguments)]
fn convert_track(
    index: usize,
    kind: TrackKind,
    tr: &FcTrack,
    seq_w: u32,
    seq_h: u32,
    seq_fps: Rational,
    all_items: &BTreeMap<u64, FcProjectItem>,
    media_by_item_id: &HashMap<u64, MediaAsset>,
    solid_by_item_id: &HashMap<u64, SolidColorData>,
    seq_id_by_item_id: &HashMap<u64, String>,
    submix_bus_id_map: &HashMap<u64, String>,
) -> Track {
    let clips: Vec<Clip> = tr
        .items
        .iter()
        .map(|ti| {
            convert_track_item(
                ti,
                kind,
                seq_w,
                seq_h,
                seq_fps,
                all_items,
                media_by_item_id,
                solid_by_item_id,
                seq_id_by_item_id,
            )
        })
        .collect();

    let is_audio = kind == TrackKind::Audio;
    let transitions: Vec<Transition> = tr
        .transitions
        .iter()
        .map(|t| convert_transition(t, seq_fps, is_audio))
        .collect();

    let output_bus_id = tr
        .mixer
        .output
        .and_then(|id| submix_bus_id_map.get(&id).cloned());
    let send_bus_ids: Vec<String> = tr
        .mixer
        .sends
        .iter()
        .filter(|s| !s.muted)
        .filter_map(|s| submix_bus_id_map.get(&s.target).cloned())
        .collect();

    Track {
        index,
        kind,
        name: if tr.name.is_empty() {
            match kind {
                TrackKind::Video => format!("V{index}"),
                TrackKind::Audio => format!("A{index}"),
            }
        } else {
            tr.name.clone()
        },
        enabled: tr.enabled,
        locked: tr.locked,
        muted: tr.muted,
        solo: tr.solo,
        audio_channels: if is_audio {
            fc_audio_channels_to_u32(&tr.channels)
        } else {
            0
        },
        output_bus_id,
        extra_output_bus_ids: Vec::new(),
        send_bus_ids,
        volume_db: if is_audio { tr.volume_db } else { 0.0 },
        pan: if is_audio { tr.pan } else { 0.0 },
        clips,
        transitions,
        markers: Vec::new(),
    }
}

/// Resolve a potentially nested `Subclip` chain (bounded to 16 hops) to its underlying project item ID.
fn resolve_subclip_target(all_items: &BTreeMap<u64, FcProjectItem>, start_id: u64) -> u64 {
    let mut id = start_id;
    for _ in 0..16 {
        match all_items.get(&id).map(|i| &i.kind) {
            Some(FcItemKind::Subclip { parent, .. }) => id = *parent,
            _ => return id,
        }
    }
    id
}

#[allow(clippy::too_many_arguments)]
fn convert_track_item(
    ti: &FcTrackItem,
    track_kind: TrackKind,
    seq_w: u32,
    seq_h: u32,
    seq_fps: Rational,
    all_items: &BTreeMap<u64, FcProjectItem>,
    media_by_item_id: &HashMap<u64, MediaAsset>,
    solid_by_item_id: &HashMap<u64, SolidColorData>,
    seq_id_by_item_id: &HashMap<u64, String>,
) -> Clip {
    let resolved_id = resolve_subclip_target(all_items, ti.item);
    let target_item = all_items.get(&resolved_id);

    let mut source_kind = ClipSourceKind::Media;
    let mut media_id = String::new();
    let mut media_path = String::new();
    let mut media_kind = if track_kind == TrackKind::Audio {
        MediaKind::Audio
    } else {
        MediaKind::Video
    };
    let mut source_fps = seq_fps;
    let mut source_width = seq_w;
    let mut source_height = seq_h;
    let mut active_angle: Option<String> = None;
    let mut title_data: Option<TitleData> = None;
    let mut solid_color: Option<SolidColorData> = None;

    if let Some(&solid) = solid_by_item_id.get(&resolved_id) {
        source_kind = ClipSourceKind::SolidColor;
        solid_color = Some(solid);
        media_kind = MediaKind::Video;
    } else if let Some(asset) = media_by_item_id.get(&resolved_id) {
        source_kind = ClipSourceKind::Media;
        media_id = asset.id.clone();
        media_path = asset.path.clone();
        media_kind = asset.media_kind;
        source_fps = asset.frame_rate;
        if asset.width > 0 && asset.height > 0 {
            source_width = asset.width;
            source_height = asset.height;
        }
    } else if let Some(pi) = target_item {
        match &pi.kind {
            FcItemKind::Sequence(nested) => {
                source_fps = nested.settings.frame_rate.to_rational();
                source_width = nested.settings.width.max(1);
                source_height = nested.settings.height.max(1);
                media_id = seq_id_by_item_id
                    .get(&resolved_id)
                    .cloned()
                    .unwrap_or_else(|| format!("fc_seq_{resolved_id}"));
                if ti.multicam.is_some_and(|m| m.enabled) || nested.multicam.is_some() {
                    source_kind = ClipSourceKind::MulticamClip;
                    let angle_idx = ti.multicam.map(|m| m.angle as usize).unwrap_or(0);
                    let angle_name = nested
                        .multicam
                        .as_ref()
                        .and_then(|mc| mc.cameras.get(angle_idx))
                        .map(|cam| cam.name.clone())
                        .filter(|n| !n.is_empty())
                        .unwrap_or_else(|| format!("Camera {}", angle_idx + 1));
                    active_angle = Some(angle_name);
                } else if nested.merged.is_some() {
                    source_kind = ClipSourceKind::CompoundClip;
                } else {
                    source_kind = ClipSourceKind::NestedSequence;
                }
            }
            FcItemKind::AdjustmentLayer {
                width,
                height,
                rate,
                ..
            } => {
                source_kind = ClipSourceKind::AdjustmentLayer;
                source_width = (*width).max(1);
                source_height = (*height).max(1);
                source_fps = rate.to_rational();
            }
            FcItemKind::Graphic {
                width,
                height,
                rate,
            } => {
                source_kind = ClipSourceKind::Title;
                source_width = (*width).max(1);
                source_height = (*height).max(1);
                source_fps = rate.to_rational();
                title_data = Some(extract_title_data(
                    &ti.effects,
                    &ti.name,
                    source_width,
                    source_height,
                ));
            }
            _ => {}
        }
    }

    let start_frame = seq_fps.adobe_ticks_to_frames(ti.start);
    let end_frame = seq_fps.adobe_ticks_to_frames(ti.start.saturating_add(ti.duration));

    // Retiming: frame_hold, constant speed / reverse, or time_remap keyframes.
    let (
        speed_percent,
        reversed,
        source_in_ticks,
        source_out_ticks,
        speed_keyframes,
    ) = decode_clip_retiming(ti);

    let source_in_frame = source_fps.adobe_ticks_to_frames(source_in_ticks);
    let source_out_frame = source_fps.adobe_ticks_to_frames(source_out_ticks);

    let retime_interpolation = fc_time_interp_to_ir(&ti.time_interpolation);
    let maintain_audio_pitch = if ti.maintain_pitch {
        Some(true)
    } else if (speed_percent - 100.0).abs() > 1e-4 && track_kind == TrackKind::Audio {
        Some(false)
    } else {
        None
    };

    // Audio channel routing.
    let mut audio_source_channels = Vec::new();
    let mut audio_channel = 0u32;
    if track_kind == TrackKind::Audio {
        let stream_1based = (ti.audio_stream as u32).saturating_add(1);
        if !ti.source_channels.is_empty() {
            audio_channel = u32::from(ti.source_channels[0]).saturating_add(1);
            for &ch in &ti.source_channels {
                audio_source_channels.push((stream_1based, u32::from(ch) + 1));
            }
        } else if ti.audio_stream > 0 {
            audio_source_channels.push((stream_1based, 1));
        }
    }

    // Parse intrinsic + standard effects, color grades, masks, audio volume/pan/pitch.
    let mut motion = MotionTransform::default();
    let mut opacity = 100.0_f64;
    let mut opacity_keyframes: Vec<ScalarKeyframe> = Vec::new();
    let mut blend_mode = nle_core::BlendMode::Normal;
    let mut volume_db = ti.gain_db;
    let mut volume_keyframes: Vec<ScalarKeyframe> = Vec::new();
    let mut pan = 0.0_f64;
    let mut pan_keyframes: Vec<ScalarKeyframe> = Vec::new();
    let mut pitch_semitones = 0.0_f64;
    let mut lumetri_effects: Vec<LumetriData> = Vec::new();
    let mut effects: Vec<EffectInstance> = Vec::new();

    for (fx_idx, fx) in ti.effects.iter().enumerate() {
        match fx.effect.as_str() {
            "motion" => {
                if fx.enabled {
                    parse_motion_effect(
                        fx,
                        seq_w as f64,
                        seq_h as f64,
                        source_width as f64,
                        source_height as f64,
                        &mut motion,
                    );
                }
            }
            "opacity" => {
                if fx.enabled {
                    parse_opacity_effect(
                        fx,
                        &mut opacity,
                        &mut opacity_keyframes,
                        &mut blend_mode,
                    );
                }
            }
            "time_remap" => {
                // Already handled in decode_clip_retiming.
            }
            "volume" => {
                let bypassed = fx
                    .params
                    .get("bypass")
                    .and_then(|p| p.value.as_bool())
                    .unwrap_or(false);
                if fx.enabled
                    && !bypassed
                    && let Some(level) = fx.params.get("level")
                {
                    let static_lvl = level.value.as_f64().unwrap_or(0.0);
                    volume_db = (ti.gain_db + static_lvl).clamp(-96.0, 24.0);
                    if !level.keyframes.is_empty() {
                        volume_keyframes = level
                            .keyframes
                            .iter()
                            .filter_map(|kf| {
                                kf.value.as_f64().map(|v| ScalarKeyframe {
                                    time_sec: ticks_to_sec(kf.time),
                                    value: (ti.gain_db + v).clamp(-96.0, 24.0),
                                    interpolation: Default::default(),
                                })
                            })
                            .collect();
                        if let Some(first) = volume_keyframes.first() {
                            volume_db = first.value;
                        }
                    }
                }
            }
            "channel_volume" => {
                // Keep only if modified from 0 dB defaults.
                let left = fx
                    .params
                    .get("left")
                    .and_then(|p| p.value.as_f64())
                    .unwrap_or(0.0);
                let right = fx
                    .params
                    .get("right")
                    .and_then(|p| p.value.as_f64())
                    .unwrap_or(0.0);
                let animated = fx.params.values().any(FcParam::is_animated);
                if fx.enabled && (left.abs() > 1e-4 || right.abs() > 1e-4 || animated) {
                    effects.push(convert_generic_effect(
                        fx,
                        fx_idx,
                        track_kind,
                        source_width as f64,
                        source_height as f64,
                    ));
                }
            }
            "panner" => {
                if fx.enabled
                    && let Some(bal) = fx.params.get("balance")
                {
                    if let Some(v) = bal.value.as_f64() {
                        pan = v.clamp(-100.0, 100.0);
                    }
                    if !bal.keyframes.is_empty() {
                        pan_keyframes = bal
                            .keyframes
                            .iter()
                            .filter_map(|kf| {
                                kf.value.as_f64().map(|v| ScalarKeyframe {
                                    time_sec: ticks_to_sec(kf.time),
                                    value: v.clamp(-100.0, 100.0),
                                    interpolation: Default::default(),
                                })
                            })
                            .collect();
                        if let Some(first) = pan_keyframes.first() {
                            pan = first.value;
                        }
                    }
                }
            }
            "crop" => {
                if fx.enabled {
                    parse_crop_effect(fx, &mut motion);
                }
            }
            "horizontal_flip" => {
                if fx.enabled {
                    motion.flip_h = !motion.flip_h;
                }
            }
            "vertical_flip" => {
                if fx.enabled {
                    motion.flip_v = !motion.flip_v;
                }
            }
            "pitch_shifter" => {
                if fx.enabled {
                    let semi = fx
                        .params
                        .get("semitones")
                        .and_then(|p| p.value.as_f64())
                        .unwrap_or(0.0);
                    let cents = fx
                        .params
                        .get("cents")
                        .and_then(|p| p.value.as_f64())
                        .unwrap_or(0.0);
                    pitch_semitones += semi + cents / 100.0;
                }
            }
            "lumetri" => {
                if fx.enabled {
                    let lum = parse_lumetri_effect(
                        fx,
                        lumetri_effects.len(),
                        source_width as f64,
                        source_height as f64,
                    );
                    lumetri_effects.push(lum);
                }
            }
            "graphic_text" | "graphic_shape" => {
                // Graphic clip layers are mapped via TitleData; skip from generic effects list.
            }
            _ => {
                effects.push(convert_generic_effect(
                    fx,
                    fx_idx,
                    track_kind,
                    source_width as f64,
                    source_height as f64,
                ));
            }
        }
    }

    let markers: Vec<Marker> = ti
        .markers
        .iter()
        .map(|m| convert_marker(m, source_fps, MarkerScope::Clip))
        .collect();

    Clip {
        id: format!("fc_clip_{}", ti.id),
        name: ti.name.clone(),
        media_id,
        media_path,
        media_kind,
        source_kind,
        active_angle,
        start_frame,
        end_frame,
        source_in_frame,
        source_out_frame,
        start_ticks: None,
        end_ticks: None,
        source_in_ticks: Some(source_in_ticks),
        source_out_ticks: Some(source_out_ticks),
        source_fps,
        source_width,
        source_height,
        speed_percent,
        reversed,
        speed_keyframes,
        retime_interpolation,
        maintain_audio_pitch,
        enabled: ti.enabled,
        audio_channel,
        audio_source_channels,
        link_group_id: ti.link.map(|l| format!("fc_link_{l}")),
        label_name: (!ti.label.is_empty()).then(|| ti.label.clone()),
        label_preset_index: fc_label_to_index(&ti.label),
        motion,
        opacity,
        opacity_keyframes,
        blend_mode,
        volume_db,
        volume_keyframes,
        pan,
        pan_keyframes,
        pitch_semitones,
        fade_in_frames: 0,
        fade_out_frames: 0,
        fade_in_curve: None,
        fade_out_curve: None,
        lumetri_effects,
        effects,
        markers,
        title_data,
        solid_color,
    }
}

fn ticks_to_sec(ticks: i64) -> f64 {
    ticks as f64 / ADOBE_TICKS_PER_SECOND as f64
}

fn decode_clip_retiming(ti: &FcTrackItem) -> (f64, bool, i64, i64, Vec<SpeedKeyframe>) {
    if let Some(held) = ti.frame_hold {
        return (0.0, false, held, held, Vec::new());
    }

    let clip_dur_sec = ticks_to_sec(ti.duration).max(0.0);
    let src_in_sec = ticks_to_sec(ti.source_in);

    // Check animated `time_remap.speed` keyframes first.
    if let Some(tr) = ti.effects.iter().find(|e| e.effect == "time_remap" && e.enabled)
        && let Some(speed_param) = tr.params.get("speed")
        && speed_param.keyframes.len() >= 2
        && clip_dur_sec > 1e-6
    {
        let mut raw_pts: Vec<(f64, f64, bool)> = speed_param
            .keyframes
            .iter()
            .filter_map(|kf| {
                kf.value.as_f64().map(|sp| {
                    let is_hold = kf.interp.eq_ignore_ascii_case("Hold");
                    (ticks_to_sec(kf.time), sp / 100.0, is_hold)
                })
            })
            .collect();
        raw_pts.sort_by(|a, b| a.0.total_cmp(&b.0));

        if raw_pts.len() >= 2 {
            // Integrate piecewise speed(t) over [0, clip_dur_sec] to obtain source_sec(t).
            let mut knots: Vec<f64> = Vec::with_capacity(raw_pts.len() + 2);
            knots.push(0.0);
            for &(t, _, _) in &raw_pts {
                if t > 1e-6 && t < clip_dur_sec - 1e-6 {
                    knots.push(t);
                }
            }
            knots.push(clip_dur_sec);
            knots.sort_by(|a, b| a.total_cmp(b));
            knots.dedup_by(|a, b| (*a - *b).abs() < 1e-6);

            // Right-continuous speed evaluation on [t0, t1) so Hold transitions at knots
            // take the outgoing segment's speed cleanly.
            let eval_speed_right = |t: f64| -> f64 {
                if t < raw_pts[0].0 {
                    return raw_pts[0].1;
                }
                let last = raw_pts[raw_pts.len() - 1];
                if t >= last.0 {
                    return last.1;
                }
                for w in raw_pts.windows(2) {
                    if t >= w[0].0 && t < w[1].0 {
                        if w[0].2 || (w[1].0 - w[0].0).abs() < 1e-9 {
                            return w[0].1;
                        }
                        let alpha = (t - w[0].0) / (w[1].0 - w[0].0);
                        return w[0].1 + (w[1].1 - w[0].1) * alpha;
                    }
                }
                last.1
            };
            // Left-hand limit of speed approaching `t` from within the incoming segment (t0, t1].
            let eval_speed_left = |t: f64| -> f64 {
                if t <= raw_pts[0].0 {
                    return raw_pts[0].1;
                }
                let last = raw_pts[raw_pts.len() - 1];
                if t > last.0 {
                    return last.1;
                }
                for w in raw_pts.windows(2) {
                    if t > w[0].0 && t <= w[1].0 {
                        if w[0].2 || (w[1].0 - w[0].0).abs() < 1e-9 {
                            return w[0].1;
                        }
                        let alpha = (t - w[0].0) / (w[1].0 - w[0].0);
                        return w[0].1 + (w[1].1 - w[0].1) * alpha;
                    }
                }
                last.1
            };

            let mut speed_kfs: Vec<SpeedKeyframe> = Vec::with_capacity(knots.len());
            let mut cur_src = src_in_sec;
            speed_kfs.push(SpeedKeyframe::linear(0.0, cur_src));
            for w in knots.windows(2) {
                let dt = w[1] - w[0];
                let s0 = eval_speed_right(w[0]);
                let s1 = eval_speed_left(w[1]);
                // Exact integral for both constant (Hold) and linear speed segments.
                cur_src += 0.5 * (s0 + s1) * dt;
                speed_kfs.push(SpeedKeyframe::linear(w[1], cur_src.max(0.0)));
            }

            let src_out_ticks = (cur_src.max(0.0) * ADOBE_TICKS_PER_SECOND as f64).round() as i64;
            let avg_speed = ((cur_src - src_in_sec) / clip_dur_sec) * 100.0;
            return (
                avg_speed,
                avg_speed < 0.0,
                ti.source_in,
                src_out_ticks,
                speed_kfs,
            );
        }
    }

    let raw_speed = if ti.speed.is_finite() && ti.speed.abs() > 1e-9 {
        ti.speed
    } else {
        1.0
    };
    let reversed = ti.reverse || raw_speed < 0.0;
    let abs_speed = raw_speed.abs();
    let speed_percent = if reversed {
        -abs_speed * 100.0
    } else {
        abs_speed * 100.0
    };
    let consumed = ((ti.duration as f64) * abs_speed).round() as i64;
    let source_out_ticks = ti.source_in.saturating_add(consumed);

    (
        speed_percent,
        reversed,
        ti.source_in,
        source_out_ticks,
        Vec::new(),
    )
}

fn parse_motion_effect(
    fx: &FcEffectInstance,
    seq_w: f64,
    seq_h: f64,
    src_w: f64,
    src_h: f64,
    motion: &mut MotionTransform,
) {
    let seq_w = seq_w.max(1.0);
    let seq_h = seq_h.max(1.0);
    let src_w = src_w.max(1.0);
    let src_h = src_h.max(1.0);

    let to_ir_pos = |v: FcVec2| -> (f64, f64) {
        let px = if v.x.is_finite() {
            v.x / seq_w - 0.5
        } else {
            0.0
        };
        let py = if v.y.is_finite() {
            0.5 - v.y / seq_h
        } else {
            0.0
        };
        (px, py)
    };
    let to_ir_anchor = |v: FcVec2| -> (f64, f64) {
        let ax = if v.x.is_finite() {
            v.x / src_w - 0.5
        } else {
            0.0
        };
        let ay = if v.y.is_finite() {
            v.y / src_h - 0.5
        } else {
            0.0
        };
        (ax, ay)
    };

    if let Some(pos) = fx.params.get("position") {
        if let Some(v) = pos.value.as_vec2() {
            let (px, py) = to_ir_pos(v);
            motion.position_x = px;
            motion.position_y = py;
        }
        if !pos.keyframes.is_empty() {
            motion.position_keyframes = pos
                .keyframes
                .iter()
                .filter_map(|kf| {
                    kf.value.as_vec2().map(|v| {
                        let (x, y) = to_ir_pos(v);
                        PointKeyframe {
                            time_sec: ticks_to_sec(kf.time),
                            x,
                            y,
                            interpolation: Default::default(),
                        }
                    })
                })
                .collect();
            if let Some(first) = motion.position_keyframes.first() {
                motion.position_x = first.x;
                motion.position_y = first.y;
            }
            if motion.position_keyframes.len() > 1 {
                motion.has_keyframes = true;
            }
        }
    }

    if let Some(anc) = fx.params.get("anchor") {
        if let Some(v) = anc.value.as_vec2() {
            let (ax, ay) = to_ir_anchor(v);
            motion.anchor_x = ax;
            motion.anchor_y = ay;
        }
        if !anc.keyframes.is_empty() {
            motion.anchor_keyframes = anc
                .keyframes
                .iter()
                .filter_map(|kf| {
                    kf.value.as_vec2().map(|v| {
                        let (x, y) = to_ir_anchor(v);
                        PointKeyframe {
                            time_sec: ticks_to_sec(kf.time),
                            x,
                            y,
                            interpolation: Default::default(),
                        }
                    })
                })
                .collect();
            if let Some(first) = motion.anchor_keyframes.first() {
                motion.anchor_x = first.x;
                motion.anchor_y = first.y;
            }
            if motion.anchor_keyframes.len() > 1 {
                motion.has_keyframes = true;
            }
        }
    }

    let uniform_scale = fx
        .params
        .get("uniform_scale")
        .and_then(|p| p.value.as_bool())
        .unwrap_or(true);
    let scale_h_param = fx.params.get("scale");
    let scale_w_param = fx.params.get("scale_width");

    if uniform_scale {
        if let Some(sp) = scale_h_param {
            if let Some(v) = sp.value.as_f64() {
                motion.scale = v;
            }
            if !sp.keyframes.is_empty() {
                motion.scale_keyframes = sp
                    .keyframes
                    .iter()
                    .filter_map(|kf| {
                        kf.value.as_f64().map(|value| ScalarKeyframe {
                            time_sec: ticks_to_sec(kf.time),
                            value,
                            interpolation: Default::default(),
                        })
                    })
                    .collect();
                if let Some(first) = motion.scale_keyframes.first() {
                    motion.scale = first.value;
                }
                if motion.scale_keyframes.len() > 1 {
                    motion.has_keyframes = true;
                }
            }
        }
    } else {
        let sx = scale_w_param
            .and_then(|p| p.value.as_f64())
            .or_else(|| scale_h_param.and_then(|p| p.value.as_f64()))
            .unwrap_or(100.0);
        let sy = scale_h_param
            .and_then(|p| p.value.as_f64())
            .unwrap_or(sx);
        motion.scale = sx;
        if (sx - sy).abs() > 1e-4 {
            motion.scale_y = Some(sy);
        }
        if let Some(wp) = scale_w_param
            && !wp.keyframes.is_empty()
        {
            motion.scale_keyframes = wp
                .keyframes
                .iter()
                .filter_map(|kf| {
                    kf.value.as_f64().map(|value| ScalarKeyframe {
                        time_sec: ticks_to_sec(kf.time),
                        value,
                        interpolation: Default::default(),
                    })
                })
                .collect();
            if let Some(first) = motion.scale_keyframes.first() {
                motion.scale = first.value;
            }
            if motion.scale_keyframes.len() > 1 {
                motion.has_keyframes = true;
            }
        }
        if let Some(hp) = scale_h_param
            && !hp.keyframes.is_empty()
        {
            motion.scale_y_keyframes = hp
                .keyframes
                .iter()
                .filter_map(|kf| {
                    kf.value.as_f64().map(|value| ScalarKeyframe {
                        time_sec: ticks_to_sec(kf.time),
                        value,
                        interpolation: Default::default(),
                    })
                })
                .collect();
            if let Some(first) = motion.scale_y_keyframes.first() {
                motion.scale_y = Some(first.value);
            }
            if motion.scale_y_keyframes.len() > 1 {
                motion.has_keyframes = true;
            }
        }
    }

    if let Some(rot) = fx.params.get("rotation") {
        if let Some(v) = rot.value.as_f64() {
            motion.rotation = v;
        }
        if !rot.keyframes.is_empty() {
            motion.rotation_keyframes = rot
                .keyframes
                .iter()
                .filter_map(|kf| {
                    kf.value.as_f64().map(|value| ScalarKeyframe {
                        time_sec: ticks_to_sec(kf.time),
                        value,
                        interpolation: Default::default(),
                    })
                })
                .collect();
            if let Some(first) = motion.rotation_keyframes.first() {
                motion.rotation = first.value;
            }
            if motion.rotation_keyframes.len() > 1 {
                motion.has_keyframes = true;
            }
        }
    }
}

fn parse_opacity_effect(
    fx: &FcEffectInstance,
    opacity: &mut f64,
    opacity_keyframes: &mut Vec<ScalarKeyframe>,
    blend_mode: &mut nle_core::BlendMode,
) {
    if let Some(op) = fx.params.get("opacity") {
        if let Some(v) = op.value.as_f64() {
            *opacity = v.clamp(0.0, 100.0);
        }
        if !op.keyframes.is_empty() {
            *opacity_keyframes = op
                .keyframes
                .iter()
                .filter_map(|kf| {
                    kf.value.as_f64().map(|v| ScalarKeyframe {
                        time_sec: ticks_to_sec(kf.time),
                        value: v.clamp(0.0, 100.0),
                        interpolation: Default::default(),
                    })
                })
                .collect();
            if let Some(first) = opacity_keyframes.first() {
                *opacity = first.value;
            }
        }
    }
    if let Some(bl) = fx.params.get("blend")
        && let Some(ch) = bl.value.as_choice()
    {
        *blend_mode = fc_blend_choice_to_ir(ch);
    }
}

fn parse_crop_effect(fx: &FcEffectInstance, motion: &mut MotionTransform) {
    let parse_edge = |key: &str, out_val: &mut f64, out_kfs: &mut Vec<ScalarKeyframe>, has_kf: &mut bool| {
        if let Some(p) = fx.params.get(key) {
            if let Some(v) = p.value.as_f64() {
                *out_val = v.clamp(0.0, 100.0);
            }
            if !p.keyframes.is_empty() {
                *out_kfs = p
                    .keyframes
                    .iter()
                    .filter_map(|kf| {
                        kf.value.as_f64().map(|v| ScalarKeyframe {
                            time_sec: ticks_to_sec(kf.time),
                            value: v.clamp(0.0, 100.0),
                            interpolation: Default::default(),
                        })
                    })
                    .collect();
                if let Some(first) = out_kfs.first() {
                    *out_val = first.value;
                }
                if out_kfs.len() > 1 {
                    *has_kf = true;
                }
            }
        }
    };
    parse_edge(
        "left",
        &mut motion.crop_left,
        &mut motion.crop_left_keyframes,
        &mut motion.has_keyframes,
    );
    parse_edge(
        "right",
        &mut motion.crop_right,
        &mut motion.crop_right_keyframes,
        &mut motion.has_keyframes,
    );
    parse_edge(
        "top",
        &mut motion.crop_top,
        &mut motion.crop_top_keyframes,
        &mut motion.has_keyframes,
    );
    parse_edge(
        "bottom",
        &mut motion.crop_bottom,
        &mut motion.crop_bottom_keyframes,
        &mut motion.has_keyframes,
    );
    if let Some(feather) = fx.params.get("feather").and_then(|p| p.value.as_f64())
        && feather.abs() > 1e-6
    {
        motion.crop_softness = feather.clamp(-100.0, 100.0);
    }
}

fn parse_lumetri_effect(
    fx: &FcEffectInstance,
    order: usize,
    src_w: f64,
    src_h: f64,
) -> LumetriData {
    let f_val = |k: &str| fx.params.get(k).and_then(|p| p.value.as_f64());
    let b_val = |k: &str, def: bool| {
        fx.params
            .get(k)
            .and_then(|p| p.value.as_bool())
            .unwrap_or(def)
    };

    let basic_on = b_val("basic_on", true);
    let creative_on = b_val("creative_on", true);
    let curves_on = b_val("curves_on", true);
    let wheels_on = b_val("wheels_on", true);

    let nz = |v: Option<f64>| v.filter(|x| x.abs() > 1e-6);

    let mut data = LumetriData {
        order,
        display_name: "Color Grading".to_string(),
        is_animated: fx.params.values().any(FcParam::is_animated),
        ..Default::default()
    };

    if basic_on {
        data.temperature = nz(f_val("temperature"));
        data.tint = nz(f_val("tint"));
        data.exposure = nz(f_val("exposure"));
        data.contrast = nz(f_val("contrast"));
        data.highlights = nz(f_val("highlights"));
        data.shadows = nz(f_val("shadows"));
        data.whites = nz(f_val("whites"));
        data.blacks = nz(f_val("blacks"));
        if let Some(sat) = f_val("saturation")
            && (sat - 100.0).abs() > 1e-6
        {
            data.saturation = Some(sat);
        }
        if let Some(lut) = fx.params.get("input_lut").and_then(|p| p.value.as_text())
            && !lut.is_empty()
        {
            data.unmapped_controls.push(format!("Input LUT: {lut}"));
        }
    }

    if creative_on {
        data.vibrance = nz(f_val("vibrance"));
        data.sharpen = nz(f_val("sharpen"));
        if let Some(ff) = nz(f_val("faded_film")) {
            data.unmapped_controls.push(format!("Faded Film: {ff:.1}"));
        }
        if let Some(look) = fx.params.get("look").and_then(|p| p.value.as_choice())
            && look > 0
        {
            data.unmapped_controls.push(format!("Look: #{look}"));
        }
        if let Some(lut) = fx.params.get("look_lut").and_then(|p| p.value.as_text())
            && !lut.is_empty()
        {
            data.unmapped_controls.push(format!("Look LUT: {lut}"));
        }
    }

    if curves_on {
        let parse_tone_curve = |k: &str| -> Vec<ColorCurvePoint> {
            let Some(pts) = fx.params.get(k).and_then(|p| p.value.as_curve()) else {
                return Vec::new();
            };
            if is_identity_tone_curve(pts) {
                return Vec::new();
            }
            pts.iter()
                .map(|p| ColorCurvePoint {
                    x: f64::from(p[0]),
                    y: f64::from(p[1]),
                })
                .collect()
        };
        let curves = ColorCurves {
            luma: parse_tone_curve("curve_luma"),
            red: parse_tone_curve("curve_red"),
            green: parse_tone_curve("curve_green"),
            blue: parse_tone_curve("curve_blue"),
        };
        if !curves.is_empty() {
            data.curves = Some(curves);
        }

        let parse_hue_curve = |k: &str| -> Vec<ColorCurvePoint> {
            let Some(pts) = fx.params.get(k).and_then(|p| p.value.as_curve()) else {
                return Vec::new();
            };
            if pts.is_empty() || pts.iter().all(|p| (f64::from(p[1]) - 0.5).abs() < 1e-4) {
                return Vec::new();
            }
            // FilmCraft stores hue curves with y = 0.5 neutral; IR stores signed delta in [-1, 1].
            pts.iter()
                .map(|p| ColorCurvePoint {
                    x: f64::from(p[0]).clamp(0.0, 1.0),
                    y: ((f64::from(p[1]) - 0.5) * 2.0).clamp(-1.0, 1.0),
                })
                .collect()
        };
        let hue_sat = HueSatCurves {
            hue_vs_sat: parse_hue_curve("hue_vs_sat"),
            hue_vs_hue: parse_hue_curve("hue_vs_hue"),
            hue_vs_luma: parse_hue_curve("hue_vs_luma"),
            luma_vs_sat: parse_hue_curve("luma_vs_sat"),
            sat_vs_sat: parse_hue_curve("sat_vs_sat"),
            sat_vs_luma: Vec::new(),
        };
        if !hue_sat.is_empty() {
            data.hue_sat_curves = Some(hue_sat);
        }
    }

    if wheels_on {
        data.shadows_wheel = parse_fc_wheel(fx, "wheel_shadows", "wheel_shadows_l");
        data.midtones_wheel = parse_fc_wheel(fx, "wheel_midtones", "wheel_midtones_l");
        data.highlights_wheel = parse_fc_wheel(fx, "wheel_highlights", "wheel_highlights_l");
    }

    if b_val("hsl_on", false) {
        data.unmapped_controls.push("HSL Secondary".into());
    }
    if b_val("vignette_on", true)
        && let Some(va) = nz(f_val("vignette_amount"))
    {
        data.unmapped_controls.push(format!("Vignette: {va:.2}"));
    }

    data.masks = fx
        .masks
        .iter()
        .filter_map(|m| convert_fc_mask(m, src_w, src_h))
        .collect();

    data
}

fn is_identity_tone_curve(pts: &[[f32; 2]]) -> bool {
    if pts.is_empty() {
        return true;
    }
    pts.iter()
        .all(|p| (f64::from(p[0]) - f64::from(p[1])).abs() < 1e-4)
}

fn parse_fc_wheel(fx: &FcEffectInstance, vec_key: &str, l_key: &str) -> Option<ColorWheel> {
    let v = fx
        .params
        .get(vec_key)
        .and_then(|p| p.value.as_vec2())
        .unwrap_or_default();
    let l = fx
        .params
        .get(l_key)
        .and_then(|p| p.value.as_f64())
        .unwrap_or(0.0);
    let sat = (v.x * v.x + v.y * v.y).sqrt().min(1.0);
    let luma = (0.5 + l / 200.0).clamp(0.0, 1.0);
    if sat < 1e-5 && (luma - 0.5).abs() < 1e-5 {
        return None;
    }
    let hue_deg = if sat >= 1e-5 {
        v.y.atan2(v.x).to_degrees().rem_euclid(360.0)
    } else {
        0.0
    };
    Some(ColorWheel {
        hue_deg,
        luma,
        saturation: sat,
    })
}

fn convert_fc_mask(m: &FcMask, src_w: f64, src_h: f64) -> Option<MaskLayer> {
    let w = src_w.max(1.0);
    let h = src_h.max(1.0);
    let path = m.path.value.as_path()?;
    if path.vertices.is_empty() {
        return None;
    }

    let enabled = !m.mode.eq_ignore_ascii_case("None");
    let blend_mode = match m.mode.to_ascii_lowercase().as_str() {
        "subtract" => MaskBlendMode::Subtract,
        "intersect" | "darken" => MaskBlendMode::Intersect,
        _ => MaskBlendMode::Add,
    };

    let convert_path = |p: &FcMaskPath| -> MaskGeometry {
        let vertices: Vec<BezierVertex> = p
            .vertices
            .iter()
            .map(|v| {
                let x = v.p.x / w;
                let y = v.p.y / h;
                let in_x = (v.p.x + v.t_in.x) / w;
                let in_y = (v.p.y + v.t_in.y) / h;
                let out_x = (v.p.x + v.t_out.x) / w;
                let out_y = (v.p.y + v.t_out.y) / h;
                let smooth = (v.t_in.x.abs() > 1e-6 || v.t_in.y.abs() > 1e-6)
                    || (v.t_out.x.abs() > 1e-6 || v.t_out.y.abs() > 1e-6);
                BezierVertex {
                    x,
                    y,
                    in_x,
                    in_y,
                    out_x,
                    out_y,
                    smooth,
                }
            })
            .collect();
        MaskGeometry::Bezier {
            vertices,
            closed: p.closed,
        }
    };

    let base_geom = if let Some(first_kf) = m.path.keyframes.first()
        && let Some(kf_path) = first_kf.value.as_path()
        && !kf_path.vertices.is_empty()
    {
        convert_path(kf_path)
    } else {
        convert_path(path)
    };

    let feather_px = m.feather.value.as_f64().unwrap_or(0.0);
    let opacity = m.opacity.value.as_f64().unwrap_or(100.0).clamp(0.0, 100.0);
    let expansion_px = m.expansion.value.as_f64().unwrap_or(0.0);

    let keyframes: Vec<MaskKeyframe> = m
        .path
        .keyframes
        .iter()
        .filter_map(|kf| {
            let kf_path = kf.value.as_path()?;
            if kf_path.vertices.is_empty() {
                return None;
            }
            let geom = convert_path(kf_path);
            let (cx, cy, rx, ry, rot) = geom.bounding_center_and_radii_in_frame(w, h);
            Some(MaskKeyframe {
                time_sec: ticks_to_sec(kf.time),
                center_x: cx,
                center_y: cy,
                radius_x: rx,
                radius_y: ry,
                rotation_deg: rot,
                feather: None,
                homography: None,
            })
        })
        .collect();

    Some(MaskLayer {
        name: m.name.clone(),
        blend_mode,
        inverted: m.inverted,
        enabled,
        opacity,
        feather: (feather_px / w).max(0.0),
        expansion: expansion_px / w,
        geometry: base_geom,
        keyframes,
    })
}

fn convert_generic_effect(
    fx: &FcEffectInstance,
    idx: usize,
    track_kind: TrackKind,
    src_w: f64,
    src_h: f64,
) -> EffectInstance {
    let (display_name, category) = fc_effect_display_and_category(&fx.effect);
    let parameters: Vec<EffectParameter> = fx
        .params
        .iter()
        .map(|(k, p)| EffectParameter {
            id: k.clone(),
            name: k.clone(),
            value: p.value.format_summary(),
            is_animated: p.is_animated(),
        })
        .collect();
    let masks: Vec<MaskLayer> = fx
        .masks
        .iter()
        .filter_map(|m| convert_fc_mask(m, src_w, src_h))
        .collect();

    EffectInstance {
        id: format!("fc_fx_{idx}"),
        match_name: format!("fc.{}", fx.effect),
        display_name,
        category,
        media_kind: track_kind,
        enabled: fx.enabled,
        is_intrinsic: false,
        is_animated: fx.params.values().any(FcParam::is_animated),
        parameters,
        masks,
    }
}

fn extract_title_data(
    effects: &[FcEffectInstance],
    fallback_name: &str,
    frame_w: u32,
    frame_h: u32,
) -> TitleData {
    let text_layers: Vec<&FcEffectInstance> = effects
        .iter()
        .filter(|e| e.effect == "graphic_text" && e.enabled)
        .collect();

    if text_layers.is_empty() {
        return TitleData {
            text: fallback_name.to_string(),
            kind: TitleKind::EssentialGraphic,
            style: TextStyle::default(),
        };
    }

    let combined_text: String = text_layers
        .iter()
        .filter_map(|l| l.params.get("text").and_then(|p| p.value.as_text()))
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n");

    let primary = text_layers[0];
    let mut style = TextStyle::default();

    if let Some(font) = primary.params.get("font").and_then(|p| p.value.as_text())
        && !font.is_empty()
    {
        style.font_family = Some(font.to_string());
    }
    if let Some(fs) = primary
        .params
        .get("font_style")
        .and_then(|p| p.value.as_text())
        && !fs.is_empty()
    {
        style.font_style = Some(fs.to_string());
    }
    if let Some(sz) = primary.params.get("size").and_then(|p| p.value.as_f64())
        && sz > 0.0
    {
        // Scale to 1080p reference height if frame height differs.
        let h_scale = 1080.0 / f64::from(frame_h.max(1));
        style.font_size = Some(sz * h_scale);
    }
    if let Some(col) = primary
        .params
        .get("fill_color")
        .and_then(|p| p.value.as_color())
    {
        style.color_rgb = Some([
            (col[0].clamp(0.0, 1.0) * 255.0).round() as u8,
            (col[1].clamp(0.0, 1.0) * 255.0).round() as u8,
            (col[2].clamp(0.0, 1.0) * 255.0).round() as u8,
        ]);
    }
    if let Some(align) = primary.params.get("align").and_then(|p| p.value.as_choice()) {
        style.alignment = match align {
            0 => TextAlignment::Left,
            2 => TextAlignment::Right,
            _ => TextAlignment::Center,
        };
    }
    if let Some(pos) = primary
        .params
        .get("position")
        .and_then(|p| p.value.as_vec2())
    {
        if pos.x.is_finite() {
            style.position_x = Some((pos.x / f64::from(frame_w.max(1))).clamp(0.0, 1.0));
        }
        if pos.y.is_finite() {
            style.position_y = Some((pos.y / f64::from(frame_h.max(1))).clamp(0.0, 1.0));
        }
    }
    style.vertical_text = primary
        .params
        .get("vertical")
        .and_then(|p| p.value.as_bool())
        .unwrap_or(false);
    style.background_enabled = primary
        .params
        .get("background")
        .and_then(|p| p.value.as_bool())
        .unwrap_or(false);
    if style.background_enabled
        && let Some(bg) = primary
            .params
            .get("background_color")
            .and_then(|p| p.value.as_color())
    {
        style.background_rgb = Some([
            (bg[0].clamp(0.0, 1.0) * 255.0).round() as u8,
            (bg[1].clamp(0.0, 1.0) * 255.0).round() as u8,
            (bg[2].clamp(0.0, 1.0) * 255.0).round() as u8,
        ]);
    }
    style.shadow_enabled = primary
        .params
        .get("shadow")
        .and_then(|p| p.value.as_bool())
        .unwrap_or(false);

    TitleData {
        text: if combined_text.is_empty() {
            fallback_name.to_string()
        } else {
            combined_text
        },
        kind: TitleKind::EssentialGraphic,
        style,
    }
}

fn convert_caption_track(index: usize, ct: &FcCaptionTrack, seq_fps: Rational) -> SubtitleTrack {
    let mut style = TextStyle::default();
    if !ct.style.font.is_empty() {
        style.font_family = Some(ct.style.font.clone());
    }
    if !ct.style.font_style.is_empty() {
        style.font_style = Some(ct.style.font_style.clone());
    }
    if ct.style.size > 0.0 {
        style.font_size = Some(f64::from(ct.style.size));
    }
    style.color_rgb = Some([ct.style.color[0], ct.style.color[1], ct.style.color[2]]);
    style.alignment = match ct.style.align.as_str() {
        "Left" => TextAlignment::Left,
        "Right" => TextAlignment::Right,
        _ => TextAlignment::Center,
    };
    style.position_x = Some(0.5);
    let margin = f64::from(ct.style.margin).clamp(0.0, 0.45);
    style.position_y = Some(match ct.style.anchor.as_str() {
        "Top" => margin.max(0.08),
        "Middle" => 0.5,
        _ => (1.0 - margin).clamp(0.55, 0.96),
    });
    style.background_enabled = ct.style.background;
    if ct.style.background {
        style.background_rgb = Some([
            ct.style.background_color[0],
            ct.style.background_color[1],
            ct.style.background_color[2],
        ]);
    }

    let cues: Vec<SubtitleCue> = ct
        .captions
        .iter()
        .map(|c| {
            let start_frame = seq_fps.adobe_ticks_to_frames(c.start);
            let end_frame = seq_fps.adobe_ticks_to_frames(c.start.saturating_add(c.duration));
            SubtitleCue {
                id: format!("fc_cap_{}", c.id),
                start_frame,
                end_frame: end_frame.max(start_frame),
                text: c.text.clone(),
                enabled: true,
                style_override: None,
            }
        })
        .collect();

    SubtitleTrack {
        index,
        name: if ct.name.is_empty() {
            format!("Subtitle {index}")
        } else {
            ct.name.clone()
        },
        language: (!ct.language.trim().is_empty()).then(|| ct.language.clone()),
        enabled: ct.enabled,
        locked: ct.locked,
        style,
        cues,
    }
}

fn convert_transition(t: &FcTransition, seq_fps: Rational, is_audio: bool) -> Transition {
    let (name, effect_id) = fc_transition_to_ir(&t.effect.effect, is_audio);
    let start_frame = seq_fps.adobe_ticks_to_frames(t.start);
    let end_frame = seq_fps.adobe_ticks_to_frames(t.start.saturating_add(t.duration));

    let alignment = match t.align.as_str() {
        "StartAtCut" => "StartAtCut",
        "EndAtCut" => "EndAtCut",
        _ => "CenterAtCut",
    }
    .to_string();

    let mut parameters = BTreeMap::new();
    for (k, p) in &t.effect.params {
        parameters.insert(k.clone(), p.value.format_summary());
    }
    if t.reverse {
        parameters.insert("reverse".into(), "true".into());
    }

    Transition {
        name,
        effect_id,
        start_frame,
        end_frame: end_frame.max(start_frame),
        alignment,
        parameters,
    }
}

fn convert_marker(m: &FcMarker, fps: Rational, scope: MarkerScope) -> Marker {
    let mut extra = BTreeMap::new();
    if !m.url.is_empty() {
        extra.insert("url".into(), m.url.clone());
    }
    if !m.author.is_empty() {
        extra.insert("author".into(), m.author.clone());
    }
    if let Some(hex) = &m.custom_color {
        extra.insert("custom_color".into(), hex.clone());
    }

    Marker {
        frame: fps.adobe_ticks_to_frames(m.start),
        duration_frames: fps.adobe_ticks_to_frames(m.duration),
        name: m.name.clone(),
        comment: m.comment.clone(),
        color: if m.color.is_empty() {
            "Green".to_string()
        } else {
            m.color.clone()
        },
        scope,
        marker_type: fc_marker_kind_to_ir(&m.kind),
        keywords: Vec::new(),
        extra,
    }
}

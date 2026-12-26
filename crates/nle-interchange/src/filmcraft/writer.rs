//! Pure-Rust writer for FilmCraft (`.fcproj`) project files (schema v19).

use super::schema::*;
use nle_core::{
    ADOBE_TICKS_PER_SECOND, AlphaMode, BEZIER_CIRCLE_KAPPA, Clip, ClipSourceKind, ColorWheel,
    ConversionMessage, ConversionOptions, ConversionReport, DataLevels, EffectInstance,
    LumetriData, Marker, MaskBlendMode, MaskGeometry, MaskLayer, MediaAsset, MediaKind, NleFormat,
    NleResult, Project, ProjectBin, ProjectWriter, Rational, Sequence, SequenceKind,
    SolidColorData, SubtitleTrack, TextAlignment, TitleData, Track, TrackKind, Transition,
    apply_relink_rules, flatten_nested_and_multicam_clips,
};
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

pub struct FilmCraftWriter;

impl ProjectWriter for FilmCraftWriter {
    fn format(&self) -> NleFormat {
        NleFormat::FilmCraft
    }

    fn write_file(
        &self,
        project: &Project,
        output_path: &Path,
        options: &ConversionOptions,
    ) -> NleResult<ConversionReport> {
        write_filmcraft_file(project, output_path, options)
    }
}

/// Write a canonical [`Project`] IR to a FilmCraft `.fcproj` file (schema v19, compact UTF-8 JSON).
pub fn write_filmcraft_file(
    project: &Project,
    output_path: &Path,
    options: &ConversionOptions,
) -> NleResult<ConversionReport> {
    let (json, report) = encode_filmcraft_project(project, output_path, options)?;
    nle_core::atomic_write_bytes(output_path, json.as_bytes())?;
    Ok(report)
}

/// Encode a canonical [`Project`] IR to a FilmCraft `.fcproj` compact JSON string + report.
pub fn encode_filmcraft_str(
    project: &Project,
    options: &ConversionOptions,
) -> NleResult<(String, ConversionReport)> {
    encode_filmcraft_project(project, Path::new("project.fcproj"), options)
}

type SolidCacheKey = ([u8; 3], u32, u32, u32, i64, i64);

struct IdAlloc(u64);

impl IdAlloc {
    fn new() -> Self {
        Self(1)
    }
    fn next(&mut self) -> u64 {
        let id = self.0;
        self.0 += 1;
        id
    }
}

fn encode_filmcraft_project(
    project: &Project,
    output_path: &Path,
    options: &ConversionOptions,
) -> NleResult<(String, ConversionReport)> {
    let mut messages: Vec<ConversionMessage> = Vec::new();
    let project_cow: Cow<'_, Project> =
        if options.flatten_nested_and_multicam || !options.relink_rules.is_empty() {
            let mut cloned = project.clone();
            if !options.relink_rules.is_empty() {
                apply_relink_rules(&mut cloned, &options.relink_rules);
            }
            if options.flatten_nested_and_multicam {
                let flat = flatten_nested_and_multicam_clips(&mut cloned);
                messages.extend(flat.messages);
            }
            Cow::Owned(cloned)
        } else {
            Cow::Borrowed(project)
        };
    let project = project_cow.as_ref();

    // Select requested sequences + any transitive nested/multicam dependencies.
    let selected_seqs: Vec<&Sequence> = if options.selected_sequence_ids.is_empty() {
        project.sequences.iter().collect()
    } else {
        let mut needed: HashSet<String> = options.selected_sequence_ids.iter().cloned().collect();
        let mut changed = true;
        while changed {
            changed = false;
            let current: Vec<String> = needed.iter().cloned().collect();
            for sid in current {
                if let Some(seq) = project.sequences.iter().find(|s| s.id == sid) {
                    for tr in seq.video_tracks.iter().chain(seq.audio_tracks.iter()) {
                        for clip in &tr.clips {
                            if clip.source_kind.is_nested_container()
                                && !clip.media_id.is_empty()
                                && needed.insert(clip.media_id.clone())
                            {
                                changed = true;
                            }
                        }
                    }
                }
            }
        }
        project
            .sequences
            .iter()
            .filter(|s| needed.contains(&s.id))
            .collect()
    };

    let mut alloc = IdAlloc::new();
    let mut fc_items: BTreeMap<u64, FcProjectItem> = BTreeMap::new();

    // Pre-allocate sequence ItemIds so nested/multicam clips can reference them immediately.
    let mut seq_item_ids: HashMap<String, u64> = HashMap::new();
    for seq in &selected_seqs {
        seq_item_ids.insert(seq.id.clone(), alloc.next());
    }

    // Determine which media assets to emit.
    let mut used_media_ids: HashSet<String> = HashSet::new();
    let mut used_media_paths: HashSet<String> = HashSet::new();
    for seq in &selected_seqs {
        for tr in seq.video_tracks.iter().chain(seq.audio_tracks.iter()) {
            for clip in &tr.clips {
                if clip.source_kind == ClipSourceKind::Media {
                    if !clip.media_id.is_empty() {
                        used_media_ids.insert(clip.media_id.clone());
                    }
                    if !clip.media_path.is_empty() {
                        used_media_paths.insert(clip.media_path.clone());
                    }
                }
            }
        }
    }

    // Build MediaClip ProjectItems.
    let mut media_item_by_id: HashMap<String, u64> = HashMap::new();
    let mut media_item_by_path: HashMap<String, u64> = HashMap::new();
    let mut media_assets_linked = 0usize;

    for asset in &project.media_assets {
        let is_used = used_media_ids.contains(&asset.id) || used_media_paths.contains(&asset.path);
        if !options.include_unused_media && !is_used {
            continue;
        }
        let item_id = alloc.next();
        let fc_item = build_fc_media_item(
            item_id,
            asset,
            &asset.path,
            asset.proxy_path.as_deref().filter(|p| !p.is_empty()),
            options,
            &mut alloc,
        );
        fc_items.insert(item_id, fc_item);
        media_assets_linked += 1;
        if !asset.id.is_empty() {
            media_item_by_id.insert(asset.id.clone(), item_id);
        }
        if !asset.path.is_empty() {
            media_item_by_path.insert(asset.path.clone(), item_id);
        }
    }

    // Synthetic item caches (AdjustmentLayer, SolidColor, Graphic, plus ad-hoc missing media).
    let mut adj_layer_items: HashMap<(u32, u32, i64, i64), u64> = HashMap::new();
    let mut solid_items: HashMap<SolidCacheKey, u64> = HashMap::new();
    let mut graphic_items: Vec<u64> = Vec::new();

    let mut sequences_converted = 0usize;
    let mut video_clips_converted = 0usize;
    let mut audio_clips_converted = 0usize;
    let mut markers_written = 0usize;
    let mut grades_attached = 0usize;

    // Build all sequences.
    for seq in &selected_seqs {
        let seq_item_id = seq_item_ids[&seq.id];
        let mut ctx = SeqWriteCtx {
            alloc: &mut alloc,
            options,
            fc_items: &mut fc_items,
            seq_item_ids: &seq_item_ids,
            media_item_by_id: &mut media_item_by_id,
            media_item_by_path: &mut media_item_by_path,
            adj_layer_items: &mut adj_layer_items,
            solid_items: &mut solid_items,
            graphic_items: &mut graphic_items,
            all_sequences: &selected_seqs,
            video_clips_converted: &mut video_clips_converted,
            audio_clips_converted: &mut audio_clips_converted,
            media_assets_linked: &mut media_assets_linked,
            markers_written: &mut markers_written,
            grades_attached: &mut grades_attached,
        };
        let fc_seq = build_fc_sequence(seq, &mut ctx);
        let label = if seq.kind == SequenceKind::MulticamClip {
            "Caribbean".to_string()
        } else {
            "Forest".to_string()
        };
        fc_items.insert(
            seq_item_id,
            FcProjectItem {
                id: seq_item_id,
                name: seq.name.clone(),
                label,
                custom_label_color: None,
                kind: FcItemKind::Sequence(Box::new(fc_seq)),
                metadata: seq.metadata.clone(),
                created: seq_item_id,
            },
        );
        sequences_converted += 1;
    }

    let effective_project_name = options
        .project_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            let trimmed = project.name.trim();
            (!trimmed.is_empty()).then_some(trimmed)
        })
        .unwrap_or("Untitled")
        .to_string();

    // Build root bin hierarchy.
    let graphic_item_set: HashSet<u64> = graphic_items.into_iter().collect();
    let mut bins_created = 0usize;
    let bins_slice: &[ProjectBin] = if options.include_bins {
        &project.bins
    } else {
        &[]
    };
    let root = build_root_bin(
        &effective_project_name,
        bins_slice,
        &fc_items,
        &media_item_by_path,
        &seq_item_ids,
        &graphic_item_set,
        &mut alloc,
        &mut bins_created,
    );

    // Optional UI view (open/active sequence tabs).
    let open_seq_ids: Vec<u64> = project
        .open_sequence_ids()
        .iter()
        .filter_map(|id| seq_item_ids.get(id).copied())
        .collect();
    let active_seq_id = project
        .active_sequence_id()
        .and_then(|id| seq_item_ids.get(id).copied())
        .or_else(|| open_seq_ids.first().copied())
        .or_else(|| selected_seqs.first().and_then(|s| seq_item_ids.get(&s.id).copied()));

    let view = if !open_seq_ids.is_empty() || active_seq_id.is_some() {
        let mut open = open_seq_ids;
        if open.is_empty()
            && let Some(act) = active_seq_id
        {
            open.push(act);
        }
        Some(FcProjectView {
            open_sequences: open,
            active_sequence: active_seq_id,
        })
    } else {
        None
    };

    let fc_project = FcProject {
        name: effective_project_name,
        custom_colors: Vec::new(),
        custom_color_names: BTreeMap::new(),
        settings: FcProjectSettings::default(),
        root,
        items: fc_items,
        next_id: alloc.next(),
        notes: project.metadata.get("notes").cloned().unwrap_or_default(),
        saved_media_paths: BTreeMap::new(),
    };

    let envelope = FcEnvelope {
        format: FILMCRAFT_FORMAT_ID.to_string(),
        schema_version: FILMCRAFT_SCHEMA_VERSION,
        generator: Some(format!(
            "Aagedal NLE Project Converter {}",
            env!("CARGO_PKG_VERSION")
        )),
        project: fc_project,
        view,
    };

    let json = serde_json::to_string(&envelope)?;

    let report = ConversionReport {
        output_path: output_path.to_string_lossy().to_string(),
        source_format: project.source_format,
        target_format: NleFormat::FilmCraft,
        sequences_converted,
        video_clips_converted,
        audio_clips_converted,
        media_assets_linked,
        bins_created,
        markers_written,
        grades_attached,
        effect_markers_injected: 0,
        messages,
    };

    Ok((json, report))
}

struct SeqWriteCtx<'a> {
    alloc: &'a mut IdAlloc,
    options: &'a ConversionOptions,
    fc_items: &'a mut BTreeMap<u64, FcProjectItem>,
    seq_item_ids: &'a HashMap<String, u64>,
    media_item_by_id: &'a mut HashMap<String, u64>,
    media_item_by_path: &'a mut HashMap<String, u64>,
    adj_layer_items: &'a mut HashMap<(u32, u32, i64, i64), u64>,
    solid_items: &'a mut HashMap<SolidCacheKey, u64>,
    graphic_items: &'a mut Vec<u64>,
    all_sequences: &'a [&'a Sequence],
    video_clips_converted: &'a mut usize,
    audio_clips_converted: &'a mut usize,
    media_assets_linked: &'a mut usize,
    markers_written: &'a mut usize,
    grades_attached: &'a mut usize,
}

fn build_fc_media_item(
    item_id: u64,
    asset: &MediaAsset,
    path: &str,
    proxy_path: Option<&str>,
    options: &ConversionOptions,
    alloc: &mut IdAlloc,
) -> FcProjectItem {
    let fps = sanitize_fps(asset.frame_rate);
    let kind_str = match asset.media_kind {
        MediaKind::Audio => "AudioOnly",
        MediaKind::Image => "Still",
        MediaKind::Video | MediaKind::Unknown => {
            if asset.width == 0 && asset.height == 0 && asset.audio_channels > 0 {
                "AudioOnly"
            } else {
                "Movie"
            }
        }
    };

    let duration_ticks = if asset.duration_frames > 0 {
        fps.frames_to_adobe_ticks(asset.duration_frames)
    } else if kind_str == "Still" {
        DEFAULT_STILL_TICKS
    } else {
        fps.frames_to_adobe_ticks(24 * 60)
    };

    let par = asset
        .pixel_aspect_ratio
        .filter(|p| p.is_finite() && *p > 0.125 && *p <= 8.0 && (*p - 1.0).abs() > 1e-4)
        .map(f64_to_par)
        .unwrap_or((1, 1));

    let video = if kind_str != "AudioOnly" {
        let (w, h) = if asset.width > 0 && asset.height > 0 {
            (asset.width.min(32_768), asset.height.min(32_768))
        } else {
            (1920, 1080)
        };
        let range = match asset.data_levels {
            DataLevels::Full => "Full",
            DataLevels::Video | DataLevels::Auto => "Limited",
        };
        Some(FcVideoStreamInfo {
            width: w,
            height: h,
            frame_rate: FcFrameRate::from_rational(fps),
            par,
            codec: asset.video_codec.clone().unwrap_or_default(),
            pixel_format: "YUV 4:2:0 8-bit".to_string(),
            color: FcColorInfo {
                matrix: "Bt709".to_string(),
                transfer: "Bt709".to_string(),
                primaries: "Bt709".to_string(),
                range: range.to_string(),
            },
            has_alpha: matches!(
                asset.alpha_mode,
                AlphaMode::Straight | AlphaMode::Premultiplied
            ),
            bitrate: None,
        })
    } else {
        None
    };

    let sample_rate = if asset.audio_sample_rate > 0 {
        asset.audio_sample_rate.clamp(8_000, 384_000)
    } else {
        48_000
    };
    let audio_codec = asset
        .audio_codec
        .clone()
        .unwrap_or_else(|| "PCM".to_string());
    let audio_streams: Vec<FcAudioStreamInfo> = if !asset.audio_stream_channels.is_empty() {
        asset
            .audio_stream_channels
            .iter()
            .take(64)
            .map(|&ch| FcAudioStreamInfo {
                sample_rate,
                channels: ch.max(1),
                codec: audio_codec.clone(),
                bits_per_sample: Some(24),
            })
            .collect()
    } else if asset.audio_channels > 0 || kind_str == "AudioOnly" {
        vec![FcAudioStreamInfo {
            sample_rate,
            channels: asset.audio_channels.max(1),
            codec: audio_codec,
            bits_per_sample: Some(24),
        }]
    } else {
        Vec::new()
    };

    let interpret = FcInterpretation {
        frame_rate: None,
        par: (par != (1, 1)).then_some(par),
        ignore_alpha: asset.alpha_mode == AlphaMode::None,
        invert_alpha: false,
        color_space: asset
            .color_space
            .as_deref()
            .and_then(label_to_fc_color_space)
            .map(str::to_string),
        audio_channels: if !asset.audio_track_mappings.is_empty() {
            let max_ch = asset
                .audio_track_mappings
                .iter()
                .map(|m| m.channels)
                .max()
                .unwrap_or(2);
            let clips: Vec<Vec<u16>> = asset
                .audio_track_mappings
                .iter()
                .map(|m| {
                    m.source_channels
                        .iter()
                        .map(|&(_, ch)| ch.saturating_sub(1) as u16)
                        .collect()
                })
                .collect();
            Some(FcAudioChannelMap {
                format: u32_to_fc_audio_channels(max_ch).to_string(),
                clips,
            })
        } else {
            None
        },
    };

    let markers: Vec<FcMarker> = if options.include_markers {
        asset
            .markers
            .iter()
            .map(|m| build_fc_marker(m, fps, alloc))
            .collect()
    } else {
        Vec::new()
    };

    let name = if !asset.name.is_empty() {
        asset.name.clone()
    } else {
        Path::new(path)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("Media")
            .to_string()
    };

    let container = Path::new(path)
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_uppercase())
        .unwrap_or_default();

    let media_clip = FcMediaClip {
        media: FcMediaRef::File {
            path: path.to_string(),
        },
        info: FcMediaInfo {
            name: name.clone(),
            kind: kind_str.to_string(),
            duration: duration_ticks,
            video,
            audio_streams,
            container,
            start_timecode: (asset.source_tc_frame > 0).then_some(asset.source_tc_frame),
            file_size: None,
        },
        interpret,
        mark_in: asset.mark_in.map(|f| fps.frames_to_adobe_ticks(f)),
        mark_out: asset.mark_out.map(|f| fps.frames_to_adobe_ticks(f)),
        markers,
        offline: false,
        proxy: proxy_path.map(|p| FcMediaRef::File {
            path: p.to_string(),
        }),
    };

    let default_label = if kind_str == "AudioOnly" {
        "Green"
    } else if kind_str == "Still" {
        "Lavender"
    } else {
        "Iris"
    };

    FcProjectItem {
        id: item_id,
        name,
        label: if options.include_clip_colors {
            index_to_fc_label(
                asset.label_preset_index,
                asset.label_name.as_deref(),
                default_label,
            )
        } else {
            default_label.to_string()
        },
        custom_label_color: None,
        kind: FcItemKind::Media(Box::new(media_clip)),
        metadata: asset.metadata.clone(),
        created: item_id,
    }
}

fn build_fc_sequence(seq: &Sequence, ctx: &mut SeqWriteCtx<'_>) -> FcSequence {
    let seq_fps = sanitize_fps(seq.frame_rate);
    let seq_w = seq.width.clamp(16, 32_768);
    let seq_h = seq.height.clamp(16, 32_768);
    let sample_rate = seq
        .metadata
        .get("audio_sample_rate")
        .and_then(|s| s.parse::<u32>().ok())
        .filter(|&sr| (8_000..=384_000).contains(&sr))
        .unwrap_or(48_000);
    let drop_frame = seq
        .metadata
        .get("drop_frame")
        .is_some_and(|s| s.eq_ignore_ascii_case("true"));
    let master_volume_db = seq
        .metadata
        .get("master_volume_db")
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|v| v.is_finite())
        .unwrap_or(0.0);

    // Master & Submix tracks from Sequence::audio_buses.
    let mut master_channels = 2u32;
    let mut submix_track_ids: HashMap<String, u64> = HashMap::new();
    for bus in &seq.audio_buses {
        if bus.is_main {
            master_channels = bus.channels.max(1);
        } else {
            submix_track_ids.insert(bus.id.clone(), ctx.alloc.next());
        }
    }
    let mut submix_tracks: Vec<FcTrack> = Vec::new();
    for bus in &seq.audio_buses {
        if bus.is_main {
            continue;
        }
        let tid = submix_track_ids[&bus.id];
        let output = bus
            .parent_bus_id
            .as_ref()
            .and_then(|pid| submix_track_ids.get(pid).copied());
        submix_tracks.push(FcTrack {
            id: tid,
            kind: "Audio".to_string(),
            name: bus.name.clone(),
            channels: u32_to_fc_audio_channels(bus.channels).to_string(),
            mixer: FcMixerStrip {
                output,
                ..Default::default()
            },
            ..Default::default()
        });
    }

    // Link group ID allocator scoped per sequence.
    let mut link_id_map: HashMap<String, u64> = HashMap::new();

    let mut video_tracks: Vec<FcTrack> = Vec::new();
    for (idx, tr) in seq.video_tracks.iter().enumerate() {
        video_tracks.push(build_fc_track(
            idx + 1,
            tr,
            seq_w,
            seq_h,
            seq_fps,
            &submix_track_ids,
            &mut link_id_map,
            ctx,
        ));
    }
    if video_tracks.is_empty() {
        video_tracks.push(FcTrack {
            id: ctx.alloc.next(),
            kind: "Video".to_string(),
            name: "Video 1".to_string(),
            ..Default::default()
        });
    }

    let mut audio_tracks: Vec<FcTrack> = Vec::new();
    for (idx, tr) in seq.audio_tracks.iter().enumerate() {
        audio_tracks.push(build_fc_track(
            idx + 1,
            tr,
            seq_w,
            seq_h,
            seq_fps,
            &submix_track_ids,
            &mut link_id_map,
            ctx,
        ));
    }
    if audio_tracks.is_empty() {
        audio_tracks.push(FcTrack {
            id: ctx.alloc.next(),
            kind: "Audio".to_string(),
            name: "Audio 1".to_string(),
            ..Default::default()
        });
    }

    let caption_tracks: Vec<FcCaptionTrack> = seq
        .subtitle_tracks
        .iter()
        .map(|st| build_fc_caption_track(st, seq_fps, ctx.alloc))
        .collect();

    let markers: Vec<FcMarker> = if ctx.options.include_markers {
        seq.markers
            .iter()
            .map(|m| {
                *ctx.markers_written += 1;
                build_fc_marker(m, seq_fps, ctx.alloc)
            })
            .collect()
    } else {
        Vec::new()
    };

    // Multicam source metadata when SequenceKind::MulticamClip.
    let multicam = if seq.kind == SequenceKind::MulticamClip {
        let cameras: Vec<FcCamera> = video_tracks
            .iter()
            .enumerate()
            .map(|(i, vt)| FcCamera {
                name: if !vt.name.is_empty() {
                    vt.name.clone()
                } else {
                    format!("Camera {}", i + 1)
                },
                video_track: Some(vt.id),
                audio_tracks: audio_tracks.get(i).map(|at| vec![at.id]).unwrap_or_default(),
                enabled: true,
                source: vt.items.first().map(|c| c.item),
            })
            .collect();
        Some(FcMulticamSource {
            cameras,
            audio: "Camera1".to_string(),
            sync: "in".to_string(),
        })
    } else {
        None
    };

    let preset = format!(
        "{}x{} {:.3}",
        seq_w,
        seq_h,
        seq_fps.as_f64()
    );

    FcSequence {
        settings: FcSequenceSettings {
            width: seq_w,
            height: seq_h,
            frame_rate: FcFrameRate::from_rational(seq_fps),
            par: (1, 1),
            sample_rate,
            drop_frame,
            display: "Timecode".to_string(),
            preset,
            audio_master: u32_to_fc_audio_channels(master_channels).to_string(),
            preview_codec: "ProRes 422".to_string(),
            max_bit_depth: false,
            max_render_quality: false,
            working_space: "Rec. 709".to_string(),
            color: FcColorPipeline::default(),
        },
        video_tracks,
        audio_tracks,
        markers,
        mark_in: seq.mark_in.map(|f| seq_fps.frames_to_adobe_ticks(f)),
        mark_out: seq.mark_out.map(|f| seq_fps.frames_to_adobe_ticks(f)),
        work_area: None,
        start_timecode: seq.start_tc_frame.max(0),
        master_volume_db,
        master_effects: Vec::new(),
        master_mixer: FcMixerStrip::default(),
        submix_tracks,
        caption_tracks,
        multicam,
        merged: None,
    }
}

#[allow(clippy::too_many_arguments)]
fn build_fc_track(
    index: usize,
    tr: &Track,
    seq_w: u32,
    seq_h: u32,
    seq_fps: Rational,
    submix_track_ids: &HashMap<String, u64>,
    link_id_map: &mut HashMap<String, u64>,
    ctx: &mut SeqWriteCtx<'_>,
) -> FcTrack {
    let track_id = ctx.alloc.next();
    let is_audio = tr.kind == TrackKind::Audio;

    let mut items: Vec<FcTrackItem> = Vec::with_capacity(tr.clips.len());
    let mut clip_id_spans: Vec<(u64, i64, i64)> = Vec::with_capacity(tr.clips.len());
    let mut fade_transitions: Vec<FcTransition> = Vec::new();

    for clip in &tr.clips {
        let dur_frames = clip.duration_frames();
        if dur_frames <= 0 {
            continue;
        }
        let fc_clip = build_fc_track_item(
            clip,
            tr.kind,
            seq_w,
            seq_h,
            seq_fps,
            link_id_map,
            ctx,
        );
        let clip_id = fc_clip.id;
        let clip_start = fc_clip.start;
        let clip_end = fc_clip.start.saturating_add(fc_clip.duration);

        // Synthesize single-sided transitions for clip fade handles when no explicit transition covers them.
        if clip.fade_in_frames > 0 {
            let covered = tr.transitions.iter().any(|t| {
                (t.start_frame - clip.start_frame).abs() <= 2
                    && t.end_frame > clip.start_frame
            });
            if !covered {
                let fd = seq_fps.frames_to_adobe_ticks(clip.fade_in_frames.min(dur_frames));
                if fd > 0 {
                    let fx_id = if is_audio {
                        "constant_power"
                    } else {
                        "cross_dissolve"
                    };
                    fade_transitions.push(FcTransition {
                        id: ctx.alloc.next(),
                        effect: FcEffectInstance {
                            effect: fx_id.to_string(),
                            enabled: true,
                            ..Default::default()
                        },
                        start: clip_start,
                        duration: fd,
                        from: None,
                        to: Some(clip_id),
                        align: "StartAtCut".to_string(),
                        reverse: false,
                    });
                }
            }
        }
        if clip.fade_out_frames > 0 {
            let covered = tr.transitions.iter().any(|t| {
                (t.end_frame - clip.end_frame).abs() <= 2 && t.start_frame < clip.end_frame
            });
            if !covered {
                let fd = seq_fps.frames_to_adobe_ticks(clip.fade_out_frames.min(dur_frames));
                if fd > 0 {
                    let fx_id = if is_audio {
                        "constant_power"
                    } else {
                        "cross_dissolve"
                    };
                    fade_transitions.push(FcTransition {
                        id: ctx.alloc.next(),
                        effect: FcEffectInstance {
                            effect: fx_id.to_string(),
                            enabled: true,
                            ..Default::default()
                        },
                        start: clip_end.saturating_sub(fd),
                        duration: fd,
                        from: Some(clip_id),
                        to: None,
                        align: "EndAtCut".to_string(),
                        reverse: false,
                    });
                }
            }
        }

        clip_id_spans.push((clip_id, clip_start, clip_end));
        items.push(fc_clip);
        if is_audio {
            *ctx.audio_clips_converted += 1;
        } else {
            *ctx.video_clips_converted += 1;
        }
    }

    items.sort_by_key(|i| i.start);

    let mut transitions: Vec<FcTransition> = tr
        .transitions
        .iter()
        .filter(|t| t.end_frame > t.start_frame)
        .map(|t| build_fc_transition(t, seq_fps, is_audio, &clip_id_spans, ctx.alloc))
        .collect();
    transitions.extend(fade_transitions);
    transitions.sort_by_key(|t| t.start);

    let output = tr
        .output_bus_id
        .as_ref()
        .and_then(|bid| submix_track_ids.get(bid).copied());
    let sends: Vec<FcTrackSend> = tr
        .send_bus_ids
        .iter()
        .filter_map(|bid| submix_track_ids.get(bid).copied())
        .map(|target| FcTrackSend {
            target,
            level_db: 0.0,
            pan: 0.0,
            pre_fader: false,
            muted: false,
        })
        .collect();

    let channels = if is_audio {
        let ch = if tr.audio_channels > 0 {
            tr.audio_channels
        } else {
            2
        };
        u32_to_fc_audio_channels(ch).to_string()
    } else {
        "Stereo".to_string()
    };

    FcTrack {
        id: track_id,
        kind: if is_audio { "Audio" } else { "Video" }.to_string(),
        name: if !tr.name.is_empty() {
            tr.name.clone()
        } else if is_audio {
            format!("Audio {index}")
        } else {
            format!("Video {index}")
        },
        items,
        transitions,
        locked: tr.locked,
        sync_lock: true,
        enabled: tr.enabled,
        muted: tr.muted,
        solo: tr.solo,
        channels,
        volume_db: if is_audio && tr.volume_db.is_finite() {
            tr.volume_db
        } else {
            0.0
        },
        pan: if is_audio && tr.pan.is_finite() {
            tr.pan.clamp(-100.0, 100.0)
        } else {
            0.0
        },
        effects: Vec::new(),
        mixer: FcMixerStrip {
            sends,
            output,
            ..Default::default()
        },
        label: None,
    }
}

fn build_fc_track_item(
    clip: &Clip,
    track_kind: TrackKind,
    seq_w: u32,
    seq_h: u32,
    seq_fps: Rational,
    link_id_map: &mut HashMap<String, u64>,
    ctx: &mut SeqWriteCtx<'_>,
) -> FcTrackItem {
    let clip_id = ctx.alloc.next();
    let is_audio = track_kind == TrackKind::Audio;
    let src_fps = sanitize_fps(clip.source_fps);
    let src_w = if clip.source_width > 0 {
        clip.source_width
    } else {
        seq_w
    };
    let src_h = if clip.source_height > 0 {
        clip.source_height
    } else {
        seq_h
    };

    let start_ticks = seq_fps.frames_to_adobe_ticks(clip.start_frame.max(0));
    let end_ticks = seq_fps.frames_to_adobe_ticks(clip.end_frame.max(clip.start_frame + 1));
    let duration_ticks = end_ticks.saturating_sub(start_ticks).max(1);

    let source_in_ticks = clip
        .source_in_ticks
        .unwrap_or_else(|| src_fps.frames_to_adobe_ticks(clip.source_in_frame.max(0)))
        .max(0);

    // Resolve or synthesize target ProjectItem ID.
    let (item_id, multicam) = resolve_or_create_target_item(clip, seq_w, seq_h, seq_fps, ctx);

    // Retiming.
    let is_freeze = clip.speed_percent.abs() < 1e-6 && clip.speed_keyframes.len() < 2;
    let frame_hold = if is_freeze {
        Some(source_in_ticks)
    } else {
        None
    };
    let (speed, reverse) = if is_freeze {
        (1.0, false)
    } else {
        let rev = clip.reversed || clip.speed_percent < 0.0;
        let sp = (clip.speed_percent.abs() / 100.0).clamp(0.001, 100.0);
        (sp, rev)
    };

    let link = clip.link_group_id.as_ref().map(|lg| {
        *link_id_map
            .entry(lg.clone())
            .or_insert_with(|| ctx.alloc.next())
    });

    // Audio channel / stream routing.
    let mut audio_stream = 0usize;
    let mut source_channels: Vec<u16> = Vec::new();
    if is_audio {
        if !clip.audio_source_channels.is_empty() {
            let first_stream = clip.audio_source_channels[0].0.saturating_sub(1) as usize;
            audio_stream = first_stream.min(63);
            source_channels = clip
                .audio_source_channels
                .iter()
                .map(|&(_, ch)| ch.saturating_sub(1) as u16)
                .collect();
        } else if clip.audio_channel > 0 {
            source_channels = vec![clip.audio_channel.saturating_sub(1) as u16];
        }
    }

    // Build effects list.
    let mut effects: Vec<FcEffectInstance> = Vec::new();
    if is_audio {
        effects.extend(build_intrinsic_audio_effects(clip));
        if clip.pitch_semitones.abs() > 1e-4 {
            let semi = clip.pitch_semitones.trunc().clamp(-12.0, 12.0);
            let cents = ((clip.pitch_semitones - semi) * 100.0).clamp(-100.0, 100.0);
            let mut params = BTreeMap::new();
            params.insert(
                "semitones".into(),
                FcParam::static_val(FcParamValue::Float(semi)),
            );
            params.insert(
                "cents".into(),
                FcParam::static_val(FcParamValue::Float(cents)),
            );
            effects.push(FcEffectInstance {
                effect: "pitch_shifter".to_string(),
                enabled: true,
                params,
                ..Default::default()
            });
        }
    } else {
        if clip.source_kind == ClipSourceKind::Title
            && let Some(td) = &clip.title_data
        {
            effects.push(build_graphic_text_layer(td, seq_w, seq_h));
        }

        effects.extend(build_intrinsic_video_effects(
            clip,
            seq_w as f64,
            seq_h as f64,
            src_w as f64,
            src_h as f64,
        ));

        if let Some(crop_fx) = build_crop_effect(clip) {
            effects.push(crop_fx);
        }
        if clip.motion.flip_h {
            effects.push(FcEffectInstance {
                effect: "horizontal_flip".to_string(),
                enabled: true,
                ..Default::default()
            });
        }
        if clip.motion.flip_v {
            effects.push(FcEffectInstance {
                effect: "vertical_flip".to_string(),
                enabled: true,
                ..Default::default()
            });
        }

        if ctx.options.include_lumetri_grades {
            for lum in &clip.lumetri_effects {
                if let Some(lum_fx) = build_lumetri_effect(lum, src_w as f64, src_h as f64) {
                    effects.push(lum_fx);
                    *ctx.grades_attached += 1;
                }
            }
        }
    }

    for fx in &clip.effects {
        if fx.is_intrinsic {
            continue;
        }
        if let Some(fc_fx) = build_standard_effect(fx, src_w as f64, src_h as f64) {
            effects.push(fc_fx);
        }
    }

    let markers: Vec<FcMarker> = if ctx.options.include_markers {
        clip.markers
            .iter()
            .map(|m| {
                *ctx.markers_written += 1;
                build_fc_marker(m, src_fps, ctx.alloc)
            })
            .collect()
    } else {
        Vec::new()
    };

    let default_label = match clip.source_kind {
        ClipSourceKind::Title => "Rose",
        ClipSourceKind::AdjustmentLayer => "Violet",
        ClipSourceKind::MulticamClip => "Caribbean",
        ClipSourceKind::NestedSequence | ClipSourceKind::CompoundClip => "Forest",
        _ if is_audio => "Green",
        _ => "Iris",
    };

    FcTrackItem {
        id: clip_id,
        item: item_id,
        name: if !clip.name.is_empty() {
            clip.name.clone()
        } else {
            "Clip".to_string()
        },
        label: if ctx.options.include_clip_colors {
            index_to_fc_label(
                clip.label_preset_index,
                clip.label_name.as_deref(),
                default_label,
            )
        } else {
            default_label.to_string()
        },
        custom_label_color: None,
        start: start_ticks,
        duration: duration_ticks,
        source_in: source_in_ticks,
        speed,
        reverse,
        enabled: clip.enabled,
        link,
        group: None,
        effects,
        markers,
        gain_db: 0.0,
        frame_hold,
        scale_to_frame: false,
        multicam,
        time_interpolation: ir_time_interp_to_fc(clip.retime_interpolation).to_string(),
        maintain_pitch: clip.maintain_audio_pitch.unwrap_or(false),
        hold_filters: false,
        source_channels,
        audio_stream,
    }
}

fn resolve_or_create_target_item(
    clip: &Clip,
    seq_w: u32,
    seq_h: u32,
    seq_fps: Rational,
    ctx: &mut SeqWriteCtx<'_>,
) -> (u64, Option<FcMulticamSel>) {
    match clip.source_kind {
        ClipSourceKind::NestedSequence
        | ClipSourceKind::CompoundClip
        | ClipSourceKind::MulticamClip => {
            if let Some(&target_seq_id) = ctx.seq_item_ids.get(&clip.media_id) {
                let mc_sel = if clip.source_kind == ClipSourceKind::MulticamClip {
                    let angle = resolve_multicam_angle_index(
                        clip.active_angle.as_deref(),
                        ctx.all_sequences
                            .iter()
                            .find(|s| s.id == clip.media_id)
                            .copied(),
                    );
                    Some(FcMulticamSel {
                        enabled: true,
                        angle,
                    })
                } else {
                    None
                };
                return (target_seq_id, mc_sel);
            }
        }
        ClipSourceKind::AdjustmentLayer => {
            let key = (seq_w, seq_h, seq_fps.num, seq_fps.den);
            let id = *ctx.adj_layer_items.entry(key).or_insert_with(|| {
                let id = ctx.alloc.next();
                ctx.fc_items.insert(
                    id,
                    FcProjectItem {
                        id,
                        name: "Adjustment Layer".to_string(),
                        label: "Violet".to_string(),
                        custom_label_color: None,
                        kind: FcItemKind::AdjustmentLayer {
                            width: seq_w,
                            height: seq_h,
                            rate: FcFrameRate::from_rational(seq_fps),
                            duration: DEFAULT_STILL_TICKS,
                        },
                        metadata: BTreeMap::new(),
                        created: id,
                    },
                );
                id
            });
            return (id, None);
        }
        ClipSourceKind::Title => {
            let id = ctx.alloc.next();
            ctx.fc_items.insert(
                id,
                FcProjectItem {
                    id,
                    name: if !clip.name.is_empty() {
                        clip.name.clone()
                    } else {
                        "Graphic".to_string()
                    },
                    label: "Rose".to_string(),
                    custom_label_color: None,
                    kind: FcItemKind::Graphic {
                        width: seq_w,
                        height: seq_h,
                        rate: FcFrameRate::from_rational(seq_fps),
                    },
                    metadata: BTreeMap::new(),
                    created: id,
                },
            );
            ctx.graphic_items.push(id);
            return (id, None);
        }
        ClipSourceKind::SolidColor => {
            let solid = clip.solid_color.unwrap_or(SolidColorData {
                color_rgb: [0, 0, 0],
                alpha: 1.0,
            });
            let alpha_key = (solid.alpha.clamp(0.0, 1.0) * 1000.0).round() as u32;
            let key = (
                solid.color_rgb,
                alpha_key,
                seq_w,
                seq_h,
                seq_fps.num,
                seq_fps.den,
            );
            let id = *ctx.solid_items.entry(key).or_insert_with(|| {
                let id = ctx.alloc.next();
                let color_f = [
                    f32::from(solid.color_rgb[0]) / 255.0,
                    f32::from(solid.color_rgb[1]) / 255.0,
                    f32::from(solid.color_rgb[2]) / 255.0,
                    solid.alpha.clamp(0.0, 1.0) as f32,
                ];
                let generator = if solid.alpha < 1e-4 {
                    FcGenerator::TransparentVideo
                } else if solid.color_rgb == [0, 0, 0] && solid.alpha >= 0.999 {
                    FcGenerator::BlackVideo
                } else {
                    FcGenerator::ColorMatte { color: color_f }
                };
                let name = if !clip.name.is_empty() {
                    clip.name.clone()
                } else {
                    "Color Matte".to_string()
                };
                ctx.fc_items.insert(
                    id,
                    FcProjectItem {
                        id,
                        name: name.clone(),
                        label: "Rose".to_string(),
                        custom_label_color: None,
                        kind: FcItemKind::Media(Box::new(FcMediaClip {
                            media: FcMediaRef::Generator(generator),
                            info: FcMediaInfo {
                                name,
                                kind: "Synthetic".to_string(),
                                duration: DEFAULT_STILL_TICKS,
                                video: Some(FcVideoStreamInfo {
                                    width: seq_w,
                                    height: seq_h,
                                    frame_rate: FcFrameRate::from_rational(seq_fps),
                                    par: (1, 1),
                                    codec: "Synthetic".to_string(),
                                    pixel_format: "RGBA 8-bit".to_string(),
                                    color: FcColorInfo::default(),
                                    has_alpha: solid.alpha < 0.999,
                                    bitrate: None,
                                }),
                                audio_streams: Vec::new(),
                                container: "Synthetic".to_string(),
                                start_timecode: None,
                                file_size: None,
                            },
                            interpret: FcInterpretation::default(),
                            mark_in: None,
                            mark_out: None,
                            markers: Vec::new(),
                            offline: false,
                            proxy: None,
                        })),
                        metadata: BTreeMap::new(),
                        created: id,
                    },
                );
                id
            });
            return (id, None);
        }
        ClipSourceKind::Media => {}
    }

    // Lookup existing MediaAsset by id or path.
    if let Some(&id) = ctx.media_item_by_id.get(&clip.media_id) {
        return (id, None);
    }
    if let Some(&id) = ctx.media_item_by_path.get(&clip.media_path) {
        return (id, None);
    }

    // Synthesize a MediaClip item for clips whose asset wasn't listed in `project.media_assets`.
    let id = ctx.alloc.next();
    let fps = sanitize_fps(clip.source_fps);
    let synth_asset = MediaAsset {
        id: clip.media_id.clone(),
        name: clip.name.clone(),
        path: clip.media_path.clone(),
        proxy_path: None,
        media_kind: clip.media_kind,
        width: if clip.source_width > 0 {
            clip.source_width
        } else {
            seq_w
        },
        height: if clip.source_height > 0 {
            clip.source_height
        } else {
            seq_h
        },
        frame_rate: fps,
        duration_frames: clip.source_out_frame.max(clip.duration_frames()).max(1),
        source_tc_frame: 0,
        source_tc_string: "00:00:00:00".to_string(),
        audio_channels: if clip.media_kind == MediaKind::Audio {
            2
        } else {
            0
        },
        audio_sample_rate: 48_000,
        audio_stream_channels: Vec::new(),
        audio_track_mappings: Vec::new(),
        color_space: None,
        video_codec: None,
        audio_codec: None,
        alpha_mode: AlphaMode::Default,
        data_levels: DataLevels::Auto,
        pixel_aspect_ratio: None,
        rotation_deg: None,
        label_name: clip.label_name.clone(),
        label_preset_index: clip.label_preset_index,
        mark_in: None,
        mark_out: None,
        markers: Vec::new(),
        metadata: BTreeMap::new(),
        custom_metadata: BTreeMap::new(),
    };
    let fc_item = build_fc_media_item(
        id,
        &synth_asset,
        &clip.media_path,
        None,
        ctx.options,
        ctx.alloc,
    );
    ctx.fc_items.insert(id, fc_item);
    *ctx.media_assets_linked += 1;
    if !clip.media_id.is_empty() {
        ctx.media_item_by_id.insert(clip.media_id.clone(), id);
    }
    if !clip.media_path.is_empty() {
        ctx.media_item_by_path.insert(clip.media_path.clone(), id);
    }
    (id, None)
}

fn resolve_multicam_angle_index(active_angle: Option<&str>, target_seq: Option<&Sequence>) -> u32 {
    let names: Vec<&str> = target_seq
        .map(|seq| seq.video_tracks.iter().map(|t| t.name.as_str()).collect())
        .unwrap_or_default();
    nle_core::resolve_multicam_angle_index(active_angle, &names, false) as u32
}

fn sec_to_ticks(sec: f64) -> i64 {
    if !sec.is_finite() {
        return 0;
    }
    (sec * ADOBE_TICKS_PER_SECOND as f64).round() as i64
}

fn build_intrinsic_video_effects(
    clip: &Clip,
    seq_w: f64,
    seq_h: f64,
    src_w: f64,
    src_h: f64,
) -> Vec<FcEffectInstance> {
    let m = &clip.motion;
    let to_fc_pos = |x: f64, y: f64| FcVec2 {
        x: (0.5 + x) * seq_w,
        y: (0.5 - y) * seq_h,
    };
    let to_fc_anchor = |x: f64, y: f64| FcVec2 {
        x: (0.5 + x) * src_w,
        y: (0.5 + y) * src_h,
    };

    let uniform = m.scale_y_keyframes.len() <= 1
        && m.scale_y
            .map(|sy| (sy - m.scale).abs() < 1e-4)
            .unwrap_or(true);
    let scale_h = m.scale_y.unwrap_or(m.scale);
    let scale_w = m.scale;

    let mut motion_params = BTreeMap::new();
    motion_params.insert(
        "position".into(),
        FcParam {
            value: FcParamValue::Vec2(to_fc_pos(m.position_x, m.position_y)),
            keyframes: m
                .position_keyframes
                .iter()
                .map(|kf| {
                    FcKeyframe::linear(
                        sec_to_ticks(kf.time_sec),
                        FcParamValue::Vec2(to_fc_pos(kf.x, kf.y)),
                    )
                })
                .collect(),
        },
    );
    motion_params.insert(
        "anchor".into(),
        FcParam {
            value: FcParamValue::Vec2(to_fc_anchor(m.anchor_x, m.anchor_y)),
            keyframes: m
                .anchor_keyframes
                .iter()
                .map(|kf| {
                    FcKeyframe::linear(
                        sec_to_ticks(kf.time_sec),
                        FcParamValue::Vec2(to_fc_anchor(kf.x, kf.y)),
                    )
                })
                .collect(),
        },
    );
    motion_params.insert(
        "uniform_scale".into(),
        FcParam::static_val(FcParamValue::Bool(uniform)),
    );
    let (scale_h_kfs, scale_w_kfs) = if uniform {
        (
            m.scale_keyframes
                .iter()
                .map(|kf| FcKeyframe::linear(sec_to_ticks(kf.time_sec), FcParamValue::Float(kf.value)))
                .collect(),
            Vec::new(),
        )
    } else {
        (
            m.scale_y_keyframes
                .iter()
                .map(|kf| FcKeyframe::linear(sec_to_ticks(kf.time_sec), FcParamValue::Float(kf.value)))
                .collect(),
            m.scale_keyframes
                .iter()
                .map(|kf| FcKeyframe::linear(sec_to_ticks(kf.time_sec), FcParamValue::Float(kf.value)))
                .collect(),
        )
    };
    motion_params.insert(
        "scale".into(),
        FcParam {
            value: FcParamValue::Float(scale_h),
            keyframes: scale_h_kfs,
        },
    );
    motion_params.insert(
        "scale_width".into(),
        FcParam {
            value: FcParamValue::Float(scale_w),
            keyframes: scale_w_kfs,
        },
    );
    motion_params.insert(
        "rotation".into(),
        FcParam {
            value: FcParamValue::Float(m.rotation),
            keyframes: m
                .rotation_keyframes
                .iter()
                .map(|kf| {
                    FcKeyframe::linear(sec_to_ticks(kf.time_sec), FcParamValue::Float(kf.value))
                })
                .collect(),
        },
    );
    motion_params.insert(
        "anti_flicker".into(),
        FcParam::static_val(FcParamValue::Float(0.0)),
    );

    let motion_fx = FcEffectInstance {
        effect: "motion".to_string(),
        enabled: true,
        params: motion_params,
        ..Default::default()
    };

    // Opacity intrinsic effect.
    let mut opacity_params = BTreeMap::new();
    opacity_params.insert(
        "opacity".into(),
        FcParam {
            value: FcParamValue::Float(clip.opacity.clamp(0.0, 100.0)),
            keyframes: clip
                .opacity_keyframes
                .iter()
                .map(|kf| {
                    FcKeyframe::linear(
                        sec_to_ticks(kf.time_sec),
                        FcParamValue::Float(kf.value.clamp(0.0, 100.0)),
                    )
                })
                .collect(),
        },
    );
    opacity_params.insert(
        "blend".into(),
        FcParam::static_val(FcParamValue::Choice(ir_blend_to_fc_choice(clip.blend_mode))),
    );
    let opacity_fx = FcEffectInstance {
        effect: "opacity".to_string(),
        enabled: true,
        params: opacity_params,
        ..Default::default()
    };

    // Time Remapping intrinsic effect.
    let mut tr_params = BTreeMap::new();
    let tr_kfs: Vec<FcKeyframe> = if clip.speed_keyframes.len() >= 2 {
        let mut out = Vec::with_capacity(clip.speed_keyframes.len());
        for i in 0..clip.speed_keyframes.len() {
            let spd_pct = if i + 1 < clip.speed_keyframes.len() {
                let dt = clip.speed_keyframes[i + 1].timeline_sec
                    - clip.speed_keyframes[i].timeline_sec;
                let ds =
                    clip.speed_keyframes[i + 1].source_sec - clip.speed_keyframes[i].source_sec;
                if dt.abs() > 1e-6 {
                    (ds / dt) * 100.0
                } else {
                    100.0
                }
            } else if i > 0 {
                let dt = clip.speed_keyframes[i].timeline_sec
                    - clip.speed_keyframes[i - 1].timeline_sec;
                let ds =
                    clip.speed_keyframes[i].source_sec - clip.speed_keyframes[i - 1].source_sec;
                if dt.abs() > 1e-6 {
                    (ds / dt) * 100.0
                } else {
                    100.0
                }
            } else {
                100.0
            };
            let mut kf = FcKeyframe::linear(
                sec_to_ticks(clip.speed_keyframes[i].timeline_sec),
                FcParamValue::Float(spd_pct.clamp(-10000.0, 10000.0)),
            );
            let is_sharp = clip.speed_keyframes[i].ease_in_sec <= 1e-5
                && clip.speed_keyframes[i].ease_out_sec <= 1e-5;
            if is_sharp {
                kf.interp = "Hold".to_string();
            }
            out.push(kf);
        }
        out
    } else {
        Vec::new()
    };
    let static_speed = tr_kfs
        .first()
        .and_then(|k| k.value.as_f64())
        .unwrap_or(100.0);
    tr_params.insert(
        "speed".into(),
        FcParam {
            value: FcParamValue::Float(static_speed),
            keyframes: tr_kfs,
        },
    );
    let time_remap_fx = FcEffectInstance {
        effect: "time_remap".to_string(),
        enabled: true,
        params: tr_params,
        ..Default::default()
    };

    vec![motion_fx, opacity_fx, time_remap_fx]
}

fn build_intrinsic_audio_effects(clip: &Clip) -> Vec<FcEffectInstance> {
    let mut vol_params = BTreeMap::new();
    vol_params.insert("bypass".into(), FcParam::static_val(FcParamValue::Bool(false)));
    vol_params.insert(
        "level".into(),
        FcParam {
            value: FcParamValue::Float(clip.volume_db.clamp(-96.0, 15.0)),
            keyframes: clip
                .volume_keyframes
                .iter()
                .map(|kf| {
                    FcKeyframe::linear(
                        sec_to_ticks(kf.time_sec),
                        FcParamValue::Float(kf.value.clamp(-96.0, 15.0)),
                    )
                })
                .collect(),
        },
    );
    let vol_fx = FcEffectInstance {
        effect: "volume".to_string(),
        enabled: true,
        params: vol_params,
        ..Default::default()
    };

    let mut ch_params = BTreeMap::new();
    ch_params.insert("bypass".into(), FcParam::static_val(FcParamValue::Bool(false)));
    ch_params.insert("left".into(), FcParam::static_val(FcParamValue::Float(0.0)));
    ch_params.insert("right".into(), FcParam::static_val(FcParamValue::Float(0.0)));
    let ch_fx = FcEffectInstance {
        effect: "channel_volume".to_string(),
        enabled: true,
        params: ch_params,
        ..Default::default()
    };

    let mut pan_params = BTreeMap::new();
    pan_params.insert(
        "balance".into(),
        FcParam {
            value: FcParamValue::Float(clip.pan.clamp(-100.0, 100.0)),
            keyframes: clip
                .pan_keyframes
                .iter()
                .map(|kf| {
                    FcKeyframe::linear(
                        sec_to_ticks(kf.time_sec),
                        FcParamValue::Float(kf.value.clamp(-100.0, 100.0)),
                    )
                })
                .collect(),
        },
    );
    let pan_fx = FcEffectInstance {
        effect: "panner".to_string(),
        enabled: true,
        params: pan_params,
        ..Default::default()
    };

    vec![vol_fx, ch_fx, pan_fx]
}

fn build_crop_effect(clip: &Clip) -> Option<FcEffectInstance> {
    let m = &clip.motion;
    let has_crop = m.crop_left.abs() > 1e-4
        || m.crop_right.abs() > 1e-4
        || m.crop_top.abs() > 1e-4
        || m.crop_bottom.abs() > 1e-4
        || m.crop_softness.abs() > 1e-4
        || !m.crop_left_keyframes.is_empty()
        || !m.crop_right_keyframes.is_empty()
        || !m.crop_top_keyframes.is_empty()
        || !m.crop_bottom_keyframes.is_empty();
    if !has_crop {
        return None;
    }
    let mk_edge = |v: f64, kfs: &[nle_core::ScalarKeyframe]| FcParam {
        value: FcParamValue::Float(v.clamp(0.0, 100.0)),
        keyframes: kfs
            .iter()
            .map(|kf| {
                FcKeyframe::linear(
                    sec_to_ticks(kf.time_sec),
                    FcParamValue::Float(kf.value.clamp(0.0, 100.0)),
                )
            })
            .collect(),
    };
    let mut params = BTreeMap::new();
    params.insert("left".into(), mk_edge(m.crop_left, &m.crop_left_keyframes));
    params.insert("top".into(), mk_edge(m.crop_top, &m.crop_top_keyframes));
    params.insert(
        "right".into(),
        mk_edge(m.crop_right, &m.crop_right_keyframes),
    );
    params.insert(
        "bottom".into(),
        mk_edge(m.crop_bottom, &m.crop_bottom_keyframes),
    );
    params.insert("zoom".into(), FcParam::static_val(FcParamValue::Bool(false)));
    params.insert(
        "feather".into(),
        FcParam::static_val(FcParamValue::Float(m.crop_softness.abs().clamp(0.0, 1000.0))),
    );
    Some(FcEffectInstance {
        effect: "crop".to_string(),
        enabled: true,
        params,
        ..Default::default()
    })
}

fn build_lumetri_effect(lum: &LumetriData, src_w: f64, src_h: f64) -> Option<FcEffectInstance> {
    if !lum.has_primary_adjustments() && lum.masks.is_empty() {
        return None;
    }
    let mut params = BTreeMap::new();
    let fl = |v: f64| FcParam::static_val(FcParamValue::Float(v));
    let bl = |v: bool| FcParam::static_val(FcParamValue::Bool(v));

    params.insert("basic_on".into(), bl(true));
    params.insert(
        "temperature".into(),
        fl(lum.temperature.unwrap_or(0.0).clamp(-100.0, 100.0)),
    );
    params.insert("tint".into(), fl(lum.tint.unwrap_or(0.0).clamp(-100.0, 100.0)));
    params.insert(
        "exposure".into(),
        fl(lum.exposure.unwrap_or(0.0).clamp(-5.0, 5.0)),
    );
    params.insert(
        "contrast".into(),
        fl(lum.contrast.unwrap_or(0.0).clamp(-100.0, 100.0)),
    );
    params.insert(
        "highlights".into(),
        fl(lum.highlights.unwrap_or(0.0).clamp(-100.0, 100.0)),
    );
    params.insert(
        "shadows".into(),
        fl(lum.shadows.unwrap_or(0.0).clamp(-100.0, 100.0)),
    );
    params.insert(
        "whites".into(),
        fl(lum.whites.unwrap_or(0.0).clamp(-100.0, 100.0)),
    );
    params.insert(
        "blacks".into(),
        fl(lum.blacks.unwrap_or(0.0).clamp(-100.0, 100.0)),
    );
    params.insert(
        "saturation".into(),
        fl(lum.saturation.unwrap_or(100.0).clamp(0.0, 200.0)),
    );

    let has_creative = lum.vibrance.is_some_and(|v| v.abs() > 1e-6)
        || lum.sharpen.is_some_and(|v| v.abs() > 1e-6);
    params.insert("creative_on".into(), bl(has_creative));
    params.insert(
        "vibrance".into(),
        fl(lum.vibrance.unwrap_or(0.0).clamp(-100.0, 100.0)),
    );
    params.insert(
        "sharpen".into(),
        fl(lum.sharpen.unwrap_or(0.0).clamp(-100.0, 100.0)),
    );

    let has_curves = lum.curves.as_ref().is_some_and(|c| !c.is_empty())
        || lum.hue_sat_curves.as_ref().is_some_and(|c| !c.is_empty());
    params.insert("curves_on".into(), bl(has_curves));
    if let Some(c) = &lum.curves {
        let emit_tone = |pts: &[nle_core::ColorCurvePoint]| {
            if pts.is_empty() {
                FcParam::static_val(FcParamValue::Curve(vec![[0.0, 0.0], [1.0, 1.0]]))
            } else {
                FcParam::static_val(FcParamValue::Curve(
                    pts.iter().map(|p| [p.x as f32, p.y as f32]).collect(),
                ))
            }
        };
        params.insert("curve_luma".into(), emit_tone(&c.luma));
        params.insert("curve_red".into(), emit_tone(&c.red));
        params.insert("curve_green".into(), emit_tone(&c.green));
        params.insert("curve_blue".into(), emit_tone(&c.blue));
    }
    if let Some(hs) = &lum.hue_sat_curves {
        let emit_hue = |pts: &[nle_core::ColorCurvePoint]| {
            FcParam::static_val(FcParamValue::Curve(
                pts.iter()
                    .map(|p| {
                        [
                            p.x.clamp(0.0, 1.0) as f32,
                            (0.5 + p.y * 0.5).clamp(0.0, 1.0) as f32,
                        ]
                    })
                    .collect(),
            ))
        };
        if !hs.hue_vs_sat.is_empty() {
            params.insert("hue_vs_sat".into(), emit_hue(&hs.hue_vs_sat));
        }
        if !hs.hue_vs_hue.is_empty() {
            params.insert("hue_vs_hue".into(), emit_hue(&hs.hue_vs_hue));
        }
        if !hs.hue_vs_luma.is_empty() {
            params.insert("hue_vs_luma".into(), emit_hue(&hs.hue_vs_luma));
        }
        if !hs.luma_vs_sat.is_empty() {
            params.insert("luma_vs_sat".into(), emit_hue(&hs.luma_vs_sat));
        }
        if !hs.sat_vs_sat.is_empty() {
            params.insert("sat_vs_sat".into(), emit_hue(&hs.sat_vs_sat));
        }
    }

    let has_wheels = lum.shadows_wheel.is_some_and(|w| !w.is_neutral())
        || lum.midtones_wheel.is_some_and(|w| !w.is_neutral())
        || lum.highlights_wheel.is_some_and(|w| !w.is_neutral());
    params.insert("wheels_on".into(), bl(has_wheels));
    emit_fc_wheel(
        &mut params,
        "wheel_shadows",
        "wheel_shadows_l",
        lum.shadows_wheel,
    );
    emit_fc_wheel(
        &mut params,
        "wheel_midtones",
        "wheel_midtones_l",
        lum.midtones_wheel,
    );
    emit_fc_wheel(
        &mut params,
        "wheel_highlights",
        "wheel_highlights_l",
        lum.highlights_wheel,
    );

    let masks: Vec<FcMask> = lum
        .masks
        .iter()
        .filter_map(|m| build_fc_mask(m, src_w, src_h))
        .collect();

    Some(FcEffectInstance {
        effect: "lumetri".to_string(),
        enabled: true,
        params,
        masks,
        ..Default::default()
    })
}

fn emit_fc_wheel(
    params: &mut BTreeMap<String, FcParam>,
    vec_key: &str,
    l_key: &str,
    wheel: Option<ColorWheel>,
) {
    let (v, l) = if let Some(w) = wheel {
        let rad = w.hue_deg.to_radians();
        let sat = w.saturation.clamp(0.0, 1.0);
        let l_val = ((w.luma - 0.5) * 200.0).clamp(-100.0, 100.0);
        (
            FcVec2 {
                x: rad.cos() * sat,
                y: rad.sin() * sat,
            },
            l_val,
        )
    } else {
        (FcVec2 { x: 0.0, y: 0.0 }, 0.0)
    };
    params.insert(vec_key.into(), FcParam::static_val(FcParamValue::Vec2(v)));
    params.insert(l_key.into(), FcParam::static_val(FcParamValue::Float(l)));
}

fn build_fc_mask(m: &MaskLayer, src_w: f64, src_h: f64) -> Option<FcMask> {
    let w = src_w.max(1.0);
    let h = src_h.max(1.0);
    let base_path = mask_geometry_to_fc_path(&m.geometry, w, h)?;

    let path_kfs: Vec<FcKeyframe> = if m.keyframes.len() > 1 {
        let (base_cx, base_cy, base_rx, base_ry, base_rot) =
            m.geometry.bounding_center_and_radii_in_frame(w, h);
        m.keyframes
            .iter()
            .map(|kf| {
                let transformed = transform_fc_path(
                    &base_path,
                    w,
                    h,
                    base_cx,
                    base_cy,
                    base_rx,
                    base_ry,
                    base_rot,
                    kf,
                );
                FcKeyframe::linear(sec_to_ticks(kf.time_sec), FcParamValue::Path(transformed))
            })
            .collect()
    } else {
        Vec::new()
    };

    let mode = if !m.enabled {
        "None"
    } else {
        match m.blend_mode {
            MaskBlendMode::Add => "Add",
            MaskBlendMode::Subtract => "Subtract",
            MaskBlendMode::Intersect => "Intersect",
        }
    };

    Some(FcMask {
        name: if m.name.is_empty() {
            "Mask".to_string()
        } else {
            m.name.clone()
        },
        path: FcParam {
            value: FcParamValue::Path(base_path),
            keyframes: path_kfs,
        },
        feather: FcParam::static_val(FcParamValue::Float((m.feather * w).max(0.0))),
        opacity: FcParam::static_val(FcParamValue::Float(m.opacity.clamp(0.0, 100.0))),
        expansion: FcParam::static_val(FcParamValue::Float(m.expansion * w)),
        inverted: m.inverted,
        mode: mode.to_string(),
        track_method: "PositionScaleRotation".to_string(),
    })
}

fn mask_geometry_to_fc_path(geom: &MaskGeometry, w: f64, h: f64) -> Option<FcMaskPath> {
    match geom {
        MaskGeometry::Ellipse {
            center_x,
            center_y,
            radius_x,
            radius_y,
            rotation_deg,
        } => {
            let cx = center_x * w;
            let cy = center_y * h;
            let rx = radius_x * w;
            let ry = radius_y * h;
            let k = BEZIER_CIRCLE_KAPPA;
            let rad = rotation_deg.to_radians();
            let (sin_r, cos_r) = rad.sin_cos();
            let rot = |dx: f64, dy: f64| FcVec2 {
                x: dx * cos_r - dy * sin_r,
                y: dx * sin_r + dy * cos_r,
            };
            let pt = |dx: f64, dy: f64| {
                let r = rot(dx, dy);
                FcVec2 {
                    x: cx + r.x,
                    y: cy + r.y,
                }
            };
            let smooth = |p: FcVec2, t: FcVec2| FcMaskVertex {
                p,
                t_in: FcVec2 { x: -t.x, y: -t.y },
                t_out: t,
            };
            Some(FcMaskPath {
                vertices: vec![
                    smooth(pt(0.0, -ry), rot(rx * k, 0.0)),
                    smooth(pt(rx, 0.0), rot(0.0, ry * k)),
                    smooth(pt(0.0, ry), rot(-rx * k, 0.0)),
                    smooth(pt(-rx, 0.0), rot(0.0, -ry * k)),
                ],
                closed: true,
            })
        }
        MaskGeometry::Quad { corners } => Some(FcMaskPath {
            vertices: corners
                .iter()
                .map(|&(x, y)| FcMaskVertex {
                    p: FcVec2 { x: x * w, y: y * h },
                    t_in: FcVec2::default(),
                    t_out: FcVec2::default(),
                })
                .collect(),
            closed: true,
        }),
        MaskGeometry::Bezier { vertices, closed } => {
            if vertices.is_empty() {
                return None;
            }
            Some(FcMaskPath {
                vertices: vertices
                    .iter()
                    .map(|v| FcMaskVertex {
                        p: FcVec2 {
                            x: v.x * w,
                            y: v.y * h,
                        },
                        t_in: FcVec2 {
                            x: (v.in_x - v.x) * w,
                            y: (v.in_y - v.y) * h,
                        },
                        t_out: FcVec2 {
                            x: (v.out_x - v.x) * w,
                            y: (v.out_y - v.y) * h,
                        },
                    })
                    .collect(),
                closed: *closed,
            })
        }
        MaskGeometry::AiMask { .. } => None,
    }
}

#[allow(clippy::too_many_arguments)]
fn transform_fc_path(
    base: &FcMaskPath,
    w: f64,
    h: f64,
    base_cx: f64,
    base_cy: f64,
    base_rx: f64,
    base_ry: f64,
    base_rot: f64,
    kf: &nle_core::MaskKeyframe,
) -> FcMaskPath {
    if let Some(hm) = kf.homography {
        let apply_h = |px: f64, py: f64| -> FcVec2 {
            let nx = px / w;
            let ny = py / h;
            let d = hm[6] * nx + hm[7] * ny + hm[8];
            if d.abs() < 1e-9 {
                return FcVec2 { x: px, y: py };
            }
            let ox = (hm[0] * nx + hm[1] * ny + hm[2]) / d;
            let oy = (hm[3] * nx + hm[4] * ny + hm[5]) / d;
            FcVec2 {
                x: ox * w,
                y: oy * h,
            }
        };
        let vertices = base
            .vertices
            .iter()
            .map(|v| {
                let np = apply_h(v.p.x, v.p.y);
                let nin = apply_h(v.p.x + v.t_in.x, v.p.y + v.t_in.y);
                let nout = apply_h(v.p.x + v.t_out.x, v.p.y + v.t_out.y);
                FcMaskVertex {
                    p: np,
                    t_in: FcVec2 {
                        x: nin.x - np.x,
                        y: nin.y - np.y,
                    },
                    t_out: FcVec2 {
                        x: nout.x - np.x,
                        y: nout.y - np.y,
                    },
                }
            })
            .collect();
        return FcMaskPath {
            vertices,
            closed: base.closed,
        };
    }

    let sx = if base_rx.abs() > 1e-6 {
        kf.radius_x / base_rx
    } else {
        1.0
    };
    let sy = if base_ry.abs() > 1e-6 {
        kf.radius_y / base_ry
    } else {
        1.0
    };
    let d_rot = (kf.rotation_deg - base_rot).to_radians();
    let (sin_r, cos_r) = d_rot.sin_cos();
    let bcx = base_cx * w;
    let bcy = base_cy * h;
    let ncx = kf.center_x * w;
    let ncy = kf.center_y * h;

    let xform_vec = |dx: f64, dy: f64| -> FcVec2 {
        let sdx = dx * sx;
        let sdy = dy * sy;
        FcVec2 {
            x: sdx * cos_r - sdy * sin_r,
            y: sdx * sin_r + sdy * cos_r,
        }
    };

    let vertices = base
        .vertices
        .iter()
        .map(|v| {
            let dp = xform_vec(v.p.x - bcx, v.p.y - bcy);
            FcMaskVertex {
                p: FcVec2 {
                    x: ncx + dp.x,
                    y: ncy + dp.y,
                },
                t_in: xform_vec(v.t_in.x, v.t_in.y),
                t_out: xform_vec(v.t_out.x, v.t_out.y),
            }
        })
        .collect();
    FcMaskPath {
        vertices,
        closed: base.closed,
    }
}

fn build_standard_effect(
    fx: &EffectInstance,
    src_w: f64,
    src_h: f64,
) -> Option<FcEffectInstance> {
    let fc_id = map_ir_effect_to_fc_id(&fx.match_name, &fx.display_name)?;
    let mut params: BTreeMap<String, FcParam> = BTreeMap::new();

    // Map known effect parameters with sensible parsing.
    let get_f64 = |keys: &[&str]| -> Option<f64> {
        for k in keys {
            if let Some(p) = fx.parameters.iter().find(|p| {
                p.id.eq_ignore_ascii_case(k) || p.name.eq_ignore_ascii_case(k)
            }) && let Ok(v) = p.value.trim().parse::<f64>()
                && v.is_finite()
            {
                return Some(v);
            }
        }
        None
    };

    match fc_id.as_str() {
        "gaussian_blur" => {
            let blur = get_f64(&["blurriness", "radius", "sigma", "strength", "HorizontalStrength"])
                .unwrap_or(15.0);
            params.insert(
                "blurriness".into(),
                FcParam::static_val(FcParamValue::Float(blur.clamp(0.0, 3000.0))),
            );
            params.insert(
                "dimensions".into(),
                FcParam::static_val(FcParamValue::Choice(0)),
            );
            params.insert(
                "repeat_edge".into(),
                FcParam::static_val(FcParamValue::Bool(true)),
            );
        }
        "mosaic" => {
            let h_blk = get_f64(&["horizontal", "Horizontal Blocks", "PixelFrequency"])
                .unwrap_or(20.0);
            let v_blk = get_f64(&["vertical", "Vertical Blocks"]).unwrap_or(h_blk);
            params.insert(
                "horizontal".into(),
                FcParam::static_val(FcParamValue::Float(h_blk.clamp(1.0, 4000.0))),
            );
            params.insert(
                "vertical".into(),
                FcParam::static_val(FcParamValue::Float(v_blk.clamp(1.0, 4000.0))),
            );
            params.insert("sharp".into(), FcParam::static_val(FcParamValue::Bool(false)));
        }
        "sharpen" => {
            let amt = get_f64(&["amount", "Sharpen Amount", "strength"]).unwrap_or(20.0);
            params.insert(
                "amount".into(),
                FcParam::static_val(FcParamValue::Float(amt.clamp(0.0, 4000.0))),
            );
        }
        _ => {
            // Preserve generic parameters verbatim by type inference.
            for p in &fx.parameters {
                if let Ok(v) = p.value.trim().parse::<f64>()
                    && v.is_finite()
                {
                    params.insert(p.id.clone(), FcParam::static_val(FcParamValue::Float(v)));
                } else if p.value.eq_ignore_ascii_case("true")
                    || p.value.eq_ignore_ascii_case("false")
                {
                    params.insert(
                        p.id.clone(),
                        FcParam::static_val(FcParamValue::Bool(p.value.eq_ignore_ascii_case("true"))),
                    );
                } else if !p.value.is_empty() {
                    params.insert(
                        p.id.clone(),
                        FcParam::static_val(FcParamValue::Text(p.value.clone())),
                    );
                }
            }
        }
    }

    let masks: Vec<FcMask> = fx
        .masks
        .iter()
        .filter_map(|m| build_fc_mask(m, src_w, src_h))
        .collect();

    Some(FcEffectInstance {
        effect: fc_id,
        enabled: fx.enabled,
        params,
        masks,
        ..Default::default()
    })
}

fn map_ir_effect_to_fc_id(match_name: &str, display_name: &str) -> Option<String> {
    if let Some(stripped) = match_name.strip_prefix("fc.")
        && !stripped.is_empty()
    {
        return Some(stripped.to_string());
    }
    let key = format!("{} {}", match_name, display_name).to_ascii_lowercase();
    let mapped = if key.contains("gaussian blur")
        || key.contains("gaussianblur")
        || key.contains("avfilter.gblur")
        || key.contains("impact_blur")
    {
        "gaussian_blur"
    } else if key.contains("directional blur") || key.contains("directionalblur") {
        "directional_blur"
    } else if key.contains("unsharp mask") || key.contains("unsharpmask") {
        "unsharp_mask"
    } else if key.contains("sharpen") {
        "sharpen"
    } else if key.contains("mosaic")
        || key.contains("pixellate")
        || key.contains("pixeliz")
    {
        "mosaic"
    } else if key.contains("drop shadow") || key.contains("dropshadow") {
        "drop_shadow"
    } else if key.contains("ultra key") || key.contains("chroma key") || key.contains("chromakey") {
        "ultra_key"
    } else if key.contains("luma key") || key.contains("lumakey") {
        "luma_key"
    } else if key.contains("brightness") && key.contains("contrast") {
        "brightness_contrast"
    } else if key.contains("invert") {
        "invert"
    } else if key.contains("black & white") || key.contains("black and white") {
        "black_white"
    } else if key.contains("tint") {
        "tint"
    } else if key.contains("levels") {
        "levels"
    } else if key.contains("warp stabilizer") || key.contains("vidstab") {
        "warp_stabilizer"
    } else if key.contains("mirror") {
        "mirror"
    } else if key.contains("lens distortion") {
        "lens_distortion"
    } else if key.contains("wave warp") {
        "wave_warp"
    } else if key.contains("twirl") {
        "twirl"
    } else if key.contains("parametric") && key.contains("eq") {
        "parametric_eq"
    } else if key.contains("deesser") || key.contains("de-esser") {
        "deesser"
    } else if key.contains("hard limiter") {
        "hard_limiter"
    } else if key.contains("reverb") {
        "studio_reverb"
    } else if key.contains("denoise") || key.contains("de-noise") {
        "denoise"
    } else if key.contains("dynamics") || key.contains("compressor") {
        "dynamics"
    } else {
        return None;
    };
    Some(mapped.to_string())
}

fn build_graphic_text_layer(td: &TitleData, seq_w: u32, seq_h: u32) -> FcEffectInstance {
    let mut params = BTreeMap::new();
    let st = &td.style;
    let h_scale = f64::from(seq_h.max(1)) / 1080.0;

    params.insert(
        "name".into(),
        FcParam::static_val(FcParamValue::Text("Text".to_string())),
    );
    params.insert(
        "text".into(),
        FcParam::static_val(FcParamValue::Text(td.text.clone())),
    );
    params.insert(
        "font".into(),
        FcParam::static_val(FcParamValue::Text(
            st.font_family.clone().unwrap_or_else(|| "Inter".to_string()),
        )),
    );
    params.insert(
        "font_style".into(),
        FcParam::static_val(FcParamValue::Text(
            st.font_style
                .clone()
                .unwrap_or_else(|| "Regular".to_string()),
        )),
    );
    let size = (st.font_size.unwrap_or(96.0) * h_scale).clamp(6.0, 2000.0);
    params.insert("size".into(), FcParam::static_val(FcParamValue::Float(size)));

    let align = match st.alignment {
        TextAlignment::Left => 0,
        TextAlignment::Center => 1,
        TextAlignment::Right => 2,
    };
    params.insert(
        "align".into(),
        FcParam::static_val(FcParamValue::Choice(align)),
    );
    params.insert(
        "vertical".into(),
        FcParam::static_val(FcParamValue::Bool(st.vertical_text)),
    );

    let fill_rgb = st.color_rgb.unwrap_or([255, 255, 255]);
    params.insert("fill".into(), FcParam::static_val(FcParamValue::Bool(true)));
    params.insert(
        "fill_color".into(),
        FcParam::static_val(FcParamValue::Color([
            f32::from(fill_rgb[0]) / 255.0,
            f32::from(fill_rgb[1]) / 255.0,
            f32::from(fill_rgb[2]) / 255.0,
            1.0,
        ])),
    );

    params.insert(
        "background".into(),
        FcParam::static_val(FcParamValue::Bool(st.background_enabled)),
    );
    let bg_rgb = st.background_rgb.unwrap_or([0, 0, 0]);
    params.insert(
        "background_color".into(),
        FcParam::static_val(FcParamValue::Color([
            f32::from(bg_rgb[0]) / 255.0,
            f32::from(bg_rgb[1]) / 255.0,
            f32::from(bg_rgb[2]) / 255.0,
            1.0,
        ])),
    );
    params.insert(
        "shadow".into(),
        FcParam::static_val(FcParamValue::Bool(st.shadow_enabled)),
    );

    let pos_x = st.position_x.unwrap_or(0.5) * f64::from(seq_w.max(1));
    let pos_y = st.position_y.unwrap_or(0.5) * f64::from(seq_h.max(1));
    params.insert(
        "position".into(),
        FcParam::static_val(FcParamValue::Vec2(FcVec2 { x: pos_x, y: pos_y })),
    );
    params.insert(
        "anchor".into(),
        FcParam::static_val(FcParamValue::Vec2(FcVec2 { x: 0.0, y: 0.0 })),
    );
    params.insert(
        "scale".into(),
        FcParam::static_val(FcParamValue::Float(100.0)),
    );
    params.insert(
        "scale_width".into(),
        FcParam::static_val(FcParamValue::Float(100.0)),
    );
    params.insert(
        "uniform_scale".into(),
        FcParam::static_val(FcParamValue::Bool(true)),
    );
    params.insert(
        "rotation".into(),
        FcParam::static_val(FcParamValue::Float(0.0)),
    );
    params.insert(
        "opacity".into(),
        FcParam::static_val(FcParamValue::Float(100.0)),
    );

    FcEffectInstance {
        effect: "graphic_text".to_string(),
        enabled: true,
        params,
        layer: Some(Box::new(FcLayerExtra { uid: 1 })),
        ..Default::default()
    }
}

fn build_fc_caption_track(
    st: &SubtitleTrack,
    seq_fps: Rational,
    alloc: &mut IdAlloc,
) -> FcCaptionTrack {
    let mut style = FcCaptionStyle::default();
    if let Some(font) = &st.style.font_family {
        style.font = font.clone();
    }
    if let Some(fs) = &st.style.font_style {
        style.font_style = fs.clone();
    }
    if let Some(sz) = st.style.font_size {
        style.size = (sz as f32).clamp(12.0, 200.0);
    }
    if let Some(rgb) = st.style.color_rgb {
        style.color = [rgb[0], rgb[1], rgb[2], 255];
    }
    style.align = match st.style.alignment {
        TextAlignment::Left => "Left",
        TextAlignment::Center => "Center",
        TextAlignment::Right => "Right",
    }
    .to_string();
    if let Some(py) = st.style.position_y {
        if py < 0.35 {
            style.anchor = "Top".to_string();
            style.margin = (py as f32).clamp(0.02, 0.35);
        } else if py < 0.65 {
            style.anchor = "Middle".to_string();
            style.margin = 0.0;
        } else {
            style.anchor = "Bottom".to_string();
            style.margin = ((1.0 - py) as f32).clamp(0.02, 0.35);
        }
    }
    style.background = st.style.background_enabled;
    if let Some(bg) = st.style.background_rgb {
        style.background_color = [bg[0], bg[1], bg[2], 191];
    }

    let mut captions: Vec<FcCaption> = st
        .cues
        .iter()
        .filter(|c| c.enabled && c.end_frame > c.start_frame)
        .map(|c| {
            let start = seq_fps.frames_to_adobe_ticks(c.start_frame.max(0));
            let end = seq_fps.frames_to_adobe_ticks(c.end_frame.max(c.start_frame + 1));
            FcCaption {
                id: alloc.next(),
                start,
                duration: end.saturating_sub(start).max(1),
                text: c.text.clone(),
                speaker: None,
                cue_id: None,
                settings: String::new(),
            }
        })
        .collect();
    captions.sort_by_key(|c| c.start);

    // Ensure strict non-overlapping captions for FilmCraft's CaptionTrack::check invariant.
    for i in 1..captions.len() {
        let prev_end = captions[i - 1].start.saturating_add(captions[i - 1].duration);
        if prev_end > captions[i].start {
            let clamped = captions[i].start.saturating_sub(captions[i - 1].start).max(1);
            captions[i - 1].duration = clamped;
        }
    }

    FcCaptionTrack {
        id: alloc.next(),
        name: if st.name.is_empty() {
            format!("Subtitle {}", st.index)
        } else {
            st.name.clone()
        },
        format: "Subtitle".to_string(),
        language: st.language.clone().unwrap_or_else(|| "en".to_string()),
        style,
        enabled: st.enabled,
        locked: st.locked,
        sync_lock: true,
        captions,
        vtt_blocks: Vec::new(),
    }
}

fn build_fc_transition(
    t: &Transition,
    seq_fps: Rational,
    is_audio: bool,
    clip_id_spans: &[(u64, i64, i64)],
    alloc: &mut IdAlloc,
) -> FcTransition {
    let start = seq_fps.frames_to_adobe_ticks(t.start_frame.max(0));
    let end = seq_fps.frames_to_adobe_ticks(t.end_frame.max(t.start_frame + 1));
    let duration = end.saturating_sub(start).max(1);

    let fc_id = ir_transition_to_fc(&t.name, &t.effect_id, is_audio);
    let align = match t.alignment.as_str() {
        "StartAtCut" => "StartAtCut",
        "EndAtCut" => "EndAtCut",
        _ => "CenterAtCut",
    };

    // Resolve outgoing (`from`) and incoming (`to`) clip IDs around the transition span.
    let mid = start.saturating_add(duration / 2);
    let tol = seq_fps.frames_to_adobe_ticks(2).max(1);
    let from = clip_id_spans
        .iter()
        .find(|&&(_, cs, ce)| ce >= start.saturating_sub(tol) && ce <= end.saturating_add(tol) && cs < mid)
        .map(|&(id, _, _)| id);
    let to = clip_id_spans
        .iter()
        .find(|&&(_, cs, ce)| {
            cs >= start.saturating_sub(tol)
                && cs <= end.saturating_add(tol)
                && ce > mid
                && Some(cs) != from.map(|_| -1)
        })
        .filter(|&&(id, _, _)| Some(id) != from)
        .map(|&(id, _, _)| id);

    let reverse = t
        .parameters
        .get("reverse")
        .is_some_and(|v| v.eq_ignore_ascii_case("true"));

    FcTransition {
        id: alloc.next(),
        effect: FcEffectInstance {
            effect: fc_id.to_string(),
            enabled: true,
            ..Default::default()
        },
        start,
        duration,
        from,
        to,
        align: align.to_string(),
        reverse,
    }
}

fn build_fc_marker(m: &Marker, fps: Rational, alloc: &mut IdAlloc) -> FcMarker {
    let start = fps.frames_to_adobe_ticks(m.frame.max(0));
    let duration = fps.frames_to_adobe_ticks(m.duration_frames.max(0));
    let color = index_to_fc_label(None, Some(&m.color), "Green");
    FcMarker {
        url: m.extra.get("url").cloned().unwrap_or_default(),
        author: m.extra.get("author").cloned().unwrap_or_default(),
        custom_color: m.extra.get("custom_color").cloned(),
        id: alloc.next(),
        start,
        duration,
        name: m.name.clone(),
        comment: m.comment.clone(),
        kind: ir_marker_kind_to_fc(m.marker_type).to_string(),
        color,
    }
}

#[allow(clippy::too_many_arguments)]
fn build_root_bin(
    project_name: &str,
    bins: &[ProjectBin],
    fc_items: &BTreeMap<u64, FcProjectItem>,
    media_item_by_path: &HashMap<String, u64>,
    seq_item_ids: &HashMap<String, u64>,
    graphic_item_set: &HashSet<u64>,
    alloc: &mut IdAlloc,
    bins_created: &mut usize,
) -> FcBin {
    let mut placed_items: HashSet<u64> = HashSet::new();

    // Build bin tree recursively from ProjectBin list.
    #[allow(clippy::too_many_arguments)]
    fn build_children(
        parent_id: Option<&str>,
        bins: &[ProjectBin],
        media_item_by_path: &HashMap<String, u64>,
        seq_item_ids: &HashMap<String, u64>,
        placed_items: &mut HashSet<u64>,
        alloc: &mut IdAlloc,
        bins_created: &mut usize,
        depth: usize,
    ) -> Vec<FcBinEntry> {
        if depth > 32 {
            return Vec::new();
        }
        let mut out = Vec::new();
        for b in bins {
            if b.parent_id.as_deref() != parent_id {
                continue;
            }
            let bin_id = alloc.next();
            *bins_created += 1;
            let mut children = Vec::new();
            for mp in &b.media_paths {
                if let Some(&item_id) = media_item_by_path.get(mp)
                    && placed_items.insert(item_id)
                {
                    children.push(FcBinEntry::Item(item_id));
                }
            }
            for sid in &b.sequence_ids {
                if let Some(&item_id) = seq_item_ids.get(sid)
                    && placed_items.insert(item_id)
                {
                    children.push(FcBinEntry::Item(item_id));
                }
            }
            children.extend(build_children(
                Some(&b.id),
                bins,
                media_item_by_path,
                seq_item_ids,
                placed_items,
                alloc,
                bins_created,
                depth + 1,
            ));
            out.push(FcBinEntry::Bin(FcBin {
                id: bin_id,
                name: b.name.clone(),
                children,
            }));
        }
        out
    }

    let mut root_children = build_children(
        None,
        bins,
        media_item_by_path,
        seq_item_ids,
        &mut placed_items,
        alloc,
        bins_created,
        0,
    );

    // Add all remaining unfiled non-graphic items directly to root.
    for &item_id in fc_items.keys() {
        if !graphic_item_set.contains(&item_id) && placed_items.insert(item_id) {
            root_children.push(FcBinEntry::Item(item_id));
        }
    }

    FcBin {
        id: 0,
        name: if project_name.trim().is_empty() {
            "Untitled".to_string()
        } else {
            project_name.to_string()
        },
        children: root_children,
    }
}

fn sanitize_fps(r: Rational) -> Rational {
    if r.num > 0
        && r.den > 0
        && r.num <= i64::from(u32::MAX)
        && r.den <= i64::from(u32::MAX)
        && r.as_f64() > 0.0
        && r.as_f64() <= 1000.0
    {
        r
    } else {
        Rational::FPS_24
    }
}

fn f64_to_par(par: f64) -> (u32, u32) {
    const COMMON: &[(f64, (u32, u32))] = &[
        (1.0, (1, 1)),
        (4.0 / 3.0, (4, 3)),
        (1.3333333, (4, 3)),
        (1.5, (3, 2)),
        (2.0, (2, 1)),
        (0.9090909, (10, 11)),
        (1.0909091, (12, 11)),
        (1.2121212, (40, 33)),
        (1.4545455, (16, 11)),
    ];
    for &(val, pair) in COMMON {
        if (par - val).abs() < 0.005 {
            return pair;
        }
    }
    let den = 1000u32;
    let num = (par * f64::from(den)).round().clamp(125.0, 8000.0) as u32;
    (num, den)
}

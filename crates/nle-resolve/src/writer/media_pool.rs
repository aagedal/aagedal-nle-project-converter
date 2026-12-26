use super::media_blobs::{build_resolve21_proxy_fields_blob_f2, rewrite_media_pool_av_blobs};
use super::xml_patch::{find_immediate_mp_clip_fields_blob, replace_root_db_id, set_child_text};
use crate::audio::encode_virtual_audio_tracks_map;
use crate::binary::{
    ProtoField, ProtoValue, decode_protobuf, decode_wrapper_hex, encode_protobuf,
    encode_wrapper_hex,
};
use crate::state::{
    media_metadata_lockable_blob_xml, mp_item_lockable_blob_xml, premiere_label_to_resolve_color,
};
use nle_core::{AlphaMode, Clip, DataLevels, MediaKind, NleResult, xml_escape};
use std::collections::HashMap;
use std::path::Path;
use uuid::Uuid;

pub(super) struct AudioPoolTemplates<'a> {
    pub(super) wav: &'a str,
    pub(super) mp3: &'a str,
    pub(super) flac: &'a str,
}

impl<'a> AudioPoolTemplates<'a> {
    fn select_for_path(&self, path: &str) -> &'a str {
        let ext = Path::new(&path.replace('\\', "/"))
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        match ext.as_str() {
            "mp3" => self.mp3,
            "flac" => self.flac,
            _ => self.wav,
        }
    }
}

/// Infer native DaVinci Resolve video & audio codec strings for `BtVideoInfo/Clip`, `BtAudioInfo/Clip`,
/// and `BtAudioInfo/TracksBA` (`CodecName`) so generated `MediaPoolItem`s never inherit misleading
/// placeholder `"avc1"` / `"AAC"` strings from the scaffold template when source media is ProRes,
/// HEVC, MXF, RAW, WAV, MP3, FLAC, etc.
pub(super) fn infer_resolve_codecs(
    full_path: &str,
    file_name: &str,
    is_still: bool,
    is_standalone_audio: bool,
    explicit_video_codec: Option<&str>,
    explicit_audio_codec: Option<&str>,
) -> (Option<String>, Option<String>) {
    let ext = Path::new(&full_path.replace('\\', "/"))
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let lower_name = file_name.to_ascii_lowercase();

    let video_codec = if is_still || is_standalone_audio {
        None
    } else if let Some(vc) = explicit_video_codec
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(vc.to_string())
    } else {
        match ext.as_str() {
            "mp4" | "m4v" => {
                if lower_name.contains("hevc")
                    || lower_name.contains("h265")
                    || lower_name.contains("h.265")
                {
                    Some("hvc1".to_string())
                } else {
                    Some("avc1".to_string())
                }
            }
            "mov" => {
                if lower_name.contains("4444") {
                    Some("ap4h".to_string())
                } else if lower_name.contains("prores") && lower_name.contains("hq") {
                    Some("apch".to_string())
                } else if lower_name.contains("prores") && lower_name.contains("lt") {
                    Some("apcs".to_string())
                } else if lower_name.contains("prores") && lower_name.contains("proxy") {
                    Some("apco".to_string())
                } else if lower_name.contains("prores") {
                    Some("apcn".to_string())
                } else if lower_name.contains("hevc")
                    || lower_name.contains("h265")
                    || lower_name.contains("h.265")
                {
                    Some("hvc1".to_string())
                } else if lower_name.contains("dnxhr") || lower_name.contains("dnxhd") {
                    Some("AVdn".to_string())
                } else {
                    // Omit placeholder codec so Resolve probes the actual MOV codec on relink
                    None
                }
            }
            "r3d" => Some("RED".to_string()),
            "braw" => Some("BRAW".to_string()),
            "ari" | "arx" => Some("ARRI".to_string()),
            "crm" => Some("CRM".to_string()),
            "mxf" => sniff_mxf_video_codec(full_path).map(str::to_string),
            "ts" | "m2ts" | "mts" => Some("HDMV".to_string()),
            // MKV, AVI, WebM, etc.: avoid stamping misleading "avc1"
            _ => None,
        }
    };

    let audio_codec = if is_still {
        None
    } else if let Some(ac) = explicit_audio_codec
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(ac.to_string())
    } else {
        match ext.as_str() {
            "wav" | "bwf" | "aif" | "aiff" | "caf" | "mov" | "mxf" | "r3d" | "braw" | "ari"
            | "arx" | "crm" => Some("Linear PCM".to_string()),
            "mp3" => Some("MP3".to_string()),
            "flac" => Some("FLAC".to_string()),
            "mp4" | "m4v" | "m4a" | "aac" | "ts" | "m2ts" | "mts" => Some("AAC".to_string()),
            "opus" | "webm" => Some("Opus".to_string()),
            "ogg" => Some("Vorbis".to_string()),
            _ => None,
        }
    };

    (video_codec, audio_codec)
}

/// Resolve 21.2 `BtClip` protobuf field 18 selects Resolve's container demuxer:
/// - `16384` (`0x4000`): QuickTime / MP4 / MOV / M4A
/// - `16396` (`0x400C`): MXF
/// - `16398` (`0x400E`): MPEG-TS (`.ts` / `.m2ts` / `.mts`, e.g. MAM proxies)
/// - `32768` (`0x8000`): WAV / BWF / RF64
/// - `32776` (`0x8008`): MP3
/// - `32778` (`0x800A`): FLAC
///
/// Returns `None` for other extensions (such as `.png`/`.jpg` stills where the template holds
/// `8230` (`0x2026`)) so the template's native demuxer ID is preserved.
/// Omitting field 18 on proxy `FieldsBlob.f2` clips leaves Resolve with no demuxer so the clip
/// reports `Online Status = Proxy` yet renders "Media Offline" in the viewer.
pub(super) fn resolve_container_demuxer_id(file_name: &str) -> Option<u64> {
    let ext = Path::new(file_name)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "wav" | "bwf" | "rf64" => Some(32768),
        "mp3" => Some(32776),
        "flac" => Some(32778),
        "mxf" => Some(16396),
        "ts" | "m2ts" | "mts" => Some(16398),
        "mp4" | "mov" | "m4v" | "m4a" | "aac" | "3gp" | "3g2" | "qt" => Some(16384),
        _ => None,
    }
}

/// Resolve the physical audio stream channel layout of a media item (e.g. `[1, 1, 1, 1]` for 4×
/// mono PCM `.mov`/`.mxf`, `[2]` for stereo `.mp4`, `[1]` for mono `.wav`).
///
/// Priority:
/// 1. Probed directly from the local container file on disk (`probe_local_audio_layout`)
/// 2. Explicit `MediaAsset.audio_stream_channels` parsed from the source NLE project (works offline)
/// 3. Legacy fallback (`N × 1` for `.mxf` when `ch > 1`, else `[ch]`)
pub(super) fn resolve_physical_audio_streams(
    file_name: &str,
    audio_channels: u32,
    asset_stream_channels: &[u32],
    probed_stream_channels: &[u32],
) -> Vec<u32> {
    if !probed_stream_channels.is_empty() {
        return probed_stream_channels
            .iter()
            .map(|&c| c.clamp(1, 32))
            .collect();
    }
    if !asset_stream_channels.is_empty() {
        return asset_stream_channels
            .iter()
            .map(|&c| c.clamp(1, 32))
            .collect();
    }
    let ch = if audio_channels > 0 {
        audio_channels.clamp(1, 32)
    } else {
        2
    };
    if ch > 1 && file_name.to_ascii_lowercase().ends_with(".mxf") {
        vec![1; ch as usize]
    } else {
        vec![ch]
    }
}

/// Normalize `(stream_1based, chan_in_stream_1based)` pairs against a clip's actual physical stream
/// layout. If a flat channel reference `(1, ch)` exceeds stream 1's width (e.g. `(1, 3)` on a
/// `[1, 1, 1, 1]` 4× mono file), remaps it to the corresponding `(stream, ch_in_stream)` pair.
pub(super) fn normalize_clip_source_channels(
    raw_channels: &[(u32, u32)],
    physical_streams: &[u32],
) -> Vec<(u32, u32)> {
    if physical_streams.is_empty() {
        return raw_channels.to_vec();
    }
    let flat_to_stream = |flat_1based: u32| -> (u32, u32) {
        let mut rem = flat_1based.max(1);
        for (idx, &w) in physical_streams.iter().enumerate() {
            let width = w.max(1);
            if rem <= width {
                return ((idx as u32) + 1, rem);
            }
            rem -= width;
        }
        let last_st = physical_streams.len() as u32;
        let last_ch = physical_streams.last().copied().unwrap_or(1).max(1);
        (last_st, last_ch)
    };

    raw_channels
        .iter()
        .map(|&(st, ch)| {
            let st1 = st.max(1);
            let ch1 = ch.max(1);
            if let Some(&stream_w) = physical_streams.get((st1 - 1) as usize) {
                if ch1 <= stream_w.max(1) {
                    (st1, ch1)
                } else if st1 == 1 {
                    flat_to_stream(ch1)
                } else {
                    (st1, stream_w.max(1))
                }
            } else {
                // Out-of-range stream index (e.g. proxy has fewer streams than HiRes): map via flat index
                flat_to_stream(st1.saturating_sub(1) + ch1)
            }
        })
        .collect()
}

/// Read up to 64 KiB from a regular local file (skipping FIFOs, device nodes, and UNC shares)
/// using a full read loop so partial/interrupted reads don't miss MXF header ULs.
fn read_mxf_header_64k(full_path: &str) -> Option<Vec<u8>> {
    use std::io::Read;
    if full_path.starts_with("\\\\") || full_path.starts_with("//") {
        return None;
    }
    if !nle_core::local_media_probe_allowed(Path::new(full_path)) {
        return None;
    }
    let meta = std::fs::metadata(full_path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let f = std::fs::File::open(full_path).ok()?;
    let mut buf = Vec::with_capacity(65_536.min(meta.len() as usize));
    f.take(65_536).read_to_end(&mut buf).ok()?;
    Some(buf)
}

/// Sniff the SMPTE 377M `PictureEssenceCoding` UL (Local Tag `0x3201`, 16-byte UL) from the first
/// 64 KiB of a local `.mxf` file so DaVinci Resolve receives the exact video codec FourCC (e.g.
/// `"avci"` for AVC-Intra / H.264 MXF, `"AVdn"` for DNxHD/DNxHR, `"xd5c"` for XDCAM MPEG-2).
fn sniff_mxf_video_codec(full_path: &str) -> Option<&'static str> {
    let hdr = read_mxf_header_64k(full_path)?;
    // SMPTE PictureEssenceCoding UL prefix: 06 0E 2B 34 04 01 01 <ver> 04 01 02 02 ...
    const UL_HEAD: &[u8] = &[0x06, 0x0E, 0x2B, 0x34, 0x04, 0x01, 0x01];
    const UL_MID: &[u8] = &[0x04, 0x01, 0x02, 0x02];
    let mut i = 0usize;
    while i + 16 <= hdr.len() {
        if &hdr[i..i + 7] == UL_HEAD && &hdr[i + 8..i + 12] == UL_MID {
            let b12 = hdr[i + 12];
            let b13 = hdr[i + 13];
            if b12 == 0x01 && b13 == 0x32 {
                return Some("avci");
            }
            if b12 == 0x71 {
                return Some("AVdn");
            }
            if b12 == 0x03 && b13 == 0x06 {
                return Some("apcn");
            }
            if b12 == 0x01 && matches!(b13, 0x01 | 0x02 | 0x04) {
                return Some("xd5c");
            }
        }
        i += 1;
    }
    None
}

/// Sniff SMPTE 377M Local Tag `0x320E` (`AspectRatio`, 8 bytes = `u32be num, u32be den`) from a
/// local `.mxf` header and derive pixel aspect ratio `(dar_num / dar_den) / (width / height)` when
/// non-square (e.g. 1440×1080 with 16:9 DAR -> PAR 4/3 = 1.333333...).
pub(super) fn sniff_mxf_par(full_path: &str, width: u32, height: u32) -> Option<f64> {
    if width == 0 || height == 0 || !full_path.to_ascii_lowercase().ends_with(".mxf") {
        return None;
    }
    let hdr = read_mxf_header_64k(full_path)?;
    const TAG: &[u8] = &[0x32, 0x0E, 0x00, 0x08];
    let pos = hdr.windows(4).position(|w| w == TAG)?;
    if pos + 12 > hdr.len() {
        return None;
    }
    let num = u32::from_be_bytes(hdr[pos + 4..pos + 8].try_into().ok()?) as f64;
    let den = u32::from_be_bytes(hdr[pos + 8..pos + 12].try_into().ok()?) as f64;
    if num <= 0.0 || den <= 0.0 {
        return None;
    }
    let dar = num / den;
    let sar = (width as f64) / (height as f64);
    let par = dar / sar;
    if par.is_finite() && (0.25..=4.0).contains(&par) && (par - 1.0).abs() > 1e-3 {
        Some(par)
    } else {
        None
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn ensure_media_pool_item(
    pkey: &str,
    clip: &Clip,
    asset: Option<&nle_core::MediaAsset>,
    is_video: bool,
    include_markers: bool,
    include_clip_colors: bool,
    skip_default_premiere_labels: bool,
    mp_video_tpl: &str,
    mp_still_tpl: &str,
    mp_audio_tpls: &AudioPoolTemplates<'_>,
    media_pool_ids: &mut HashMap<String, String>,
    media_pool_entries: &mut Vec<(String, String)>,
    lockable_blobs: &mut Vec<String>,
) -> NleResult<String> {
    if let Some(existing_id) = media_pool_ids.get(pkey) {
        return Ok(existing_id.clone());
    }
    let item_id = Uuid::new_v4().to_string();
    media_pool_ids.insert(pkey.to_string(), item_id.clone());

    let full_path = if !clip.media_path.is_empty() {
        clip.media_path.clone()
    } else if let Some(p) = asset.map(|a| a.path.as_str()).filter(|p| !p.is_empty()) {
        p.to_string()
    } else {
        format!("/{}", clip.name)
    };
    let is_still = is_video && clip.media_kind == MediaKind::Image;
    let tpl = if is_video {
        if is_still { mp_still_tpl } else { mp_video_tpl }
    } else {
        mp_audio_tpls.select_for_path(&full_path)
    };

    let file_name = Path::new(&full_path.replace('\\', "/"))
        .file_name()
        .and_then(|s| s.to_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| clip.name.clone());
    let clip_display_name = asset
        .map(|a| a.name.as_str())
        .filter(|n| !n.trim().is_empty())
        .or_else(|| (!clip.name.trim().is_empty()).then_some(clip.name.as_str()));

    let duration = if is_still {
        1
    } else {
        asset
            .map(|a| a.duration_frames)
            .unwrap_or(0)
            .max(clip.source_out_frame)
            .max(clip.duration_frames())
            .max(1)
    };
    let fps = asset
        .map(|a| a.frame_rate.as_f64())
        .filter(|f| f.is_finite() && *f > 0.0)
        .or_else(|| {
            let f = clip.source_fps.as_f64();
            (f.is_finite() && f > 0.0).then_some(f)
        })
        .unwrap_or(25.0);
    let width = asset
        .map(|a| a.width)
        .filter(|&w| w > 0)
        .unwrap_or(clip.source_width);
    let height = asset
        .map(|a| a.height)
        .filter(|&h| h > 0)
        .unwrap_or(clip.source_height);
    let source_start = asset.map(|a| a.source_tc_frame).unwrap_or(0);
    let sample_rate = asset.map(|a| a.audio_sample_rate).unwrap_or(48_000);
    let audio_channels = asset.map(|a| a.audio_channels).unwrap_or(2);
    let (vcodec, acodec) = infer_resolve_codecs(
        &full_path,
        &file_name,
        is_still,
        !is_video,
        asset.and_then(|a| a.video_codec.as_deref()),
        asset.and_then(|a| a.audio_codec.as_deref()),
    );

    let mut node = replace_root_db_id(tpl, &item_id);
    node = set_child_text(&node, "UniqueMediaPoolItemId", &Uuid::new_v4().to_string());
    node = set_child_text(&node, "Name", &xml_escape(&file_name));
    let (rewritten, primary_info_id) = rewrite_media_pool_av_blobs(
        &node,
        &full_path,
        &file_name,
        duration,
        fps,
        width,
        height,
        source_start,
        sample_rate,
        audio_channels,
        asset.map(|a| a.audio_stream_channels.as_slice()).unwrap_or(&[]),
        !is_video,
        asset.and_then(|a| a.color_space.as_deref()),
        vcodec.as_deref(),
        acodec.as_deref(),
        asset.map(|a| a.alpha_mode).unwrap_or(AlphaMode::Default),
        asset.map(|a| a.data_levels).unwrap_or(DataLevels::Auto),
        asset.and_then(|a| a.pixel_aspect_ratio),
        asset.and_then(|a| a.rotation_deg),
    )?;
    node = rewritten;

    node = apply_mp_asset_extras(node, asset, clip_display_name, &file_name, !is_video);

    if let (Some(a), Some(info_id)) = (asset, primary_info_id.as_deref())
        && let Some(blob) =
            media_metadata_lockable_blob_xml(info_id, &a.metadata, &a.custom_metadata)
    {
        lockable_blobs.push(blob);
    }
    let mp_markers = if include_markers {
        asset.map(|a| a.markers.as_slice()).unwrap_or(&[])
    } else {
        &[]
    };
    let mp_color = if include_clip_colors {
        asset
            .and_then(|a| a.label_preset_index)
            .filter(|&preset| {
                !(skip_default_premiere_labels
                    && ((is_video && preset == 1) || (!is_video && preset == 2)))
            })
            .and_then(premiere_label_to_resolve_color)
    } else {
        None
    };
    if let Some(blob) = mp_item_lockable_blob_xml(&item_id, mp_markers, mp_color) {
        lockable_blobs.push(blob);
    }

    media_pool_entries.push((
        pkey.to_string(),
        format!("   <Element>\n{node}\n   </Element>"),
    ));
    Ok(item_id)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn ensure_media_pool_asset(
    pkey: &str,
    asset: &nle_core::MediaAsset,
    is_video: bool,
    include_markers: bool,
    include_clip_colors: bool,
    skip_default_premiere_labels: bool,
    mp_video_tpl: &str,
    mp_still_tpl: &str,
    mp_audio_tpls: &AudioPoolTemplates<'_>,
    media_pool_ids: &mut HashMap<String, String>,
    media_pool_entries: &mut Vec<(String, String)>,
    lockable_blobs: &mut Vec<String>,
) -> NleResult<String> {
    if let Some(existing_id) = media_pool_ids.get(pkey) {
        return Ok(existing_id.clone());
    }
    let item_id = Uuid::new_v4().to_string();
    media_pool_ids.insert(pkey.to_string(), item_id.clone());

    let full_path = if !asset.path.is_empty() {
        asset.path.clone()
    } else {
        format!("/{}", asset.name)
    };
    let is_still = is_video && asset.media_kind == MediaKind::Image;
    let tpl = if is_video {
        if is_still { mp_still_tpl } else { mp_video_tpl }
    } else {
        mp_audio_tpls.select_for_path(&full_path)
    };

    let file_name = Path::new(&full_path.replace('\\', "/"))
        .file_name()
        .and_then(|s| s.to_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| asset.name.clone());
    let clip_display_name = (!asset.name.trim().is_empty()).then_some(asset.name.as_str());

    let duration = if is_still {
        1
    } else {
        asset.duration_frames.max(25)
    };
    let raw_fps = asset.frame_rate.as_f64();
    let fps = if raw_fps.is_finite() && raw_fps > 0.0 {
        raw_fps
    } else {
        25.0
    };
    let width = asset.width;
    let height = asset.height;
    let source_start = asset.source_tc_frame;
    let sample_rate = asset.audio_sample_rate;
    let audio_channels = asset.audio_channels;
    let (vcodec, acodec) = infer_resolve_codecs(
        &full_path,
        &file_name,
        is_still,
        !is_video,
        asset.video_codec.as_deref(),
        asset.audio_codec.as_deref(),
    );

    let mut node = replace_root_db_id(tpl, &item_id);
    node = set_child_text(&node, "UniqueMediaPoolItemId", &Uuid::new_v4().to_string());
    node = set_child_text(&node, "Name", &xml_escape(&file_name));
    let (rewritten, primary_info_id) = rewrite_media_pool_av_blobs(
        &node,
        &full_path,
        &file_name,
        duration,
        fps,
        width,
        height,
        source_start,
        sample_rate,
        audio_channels,
        &asset.audio_stream_channels,
        !is_video,
        asset.color_space.as_deref(),
        vcodec.as_deref(),
        acodec.as_deref(),
        asset.alpha_mode,
        asset.data_levels,
        asset.pixel_aspect_ratio,
        asset.rotation_deg,
    )?;
    node = rewritten;

    node = apply_mp_asset_extras(node, Some(asset), clip_display_name, &file_name, !is_video);

    if let Some(info_id) = primary_info_id.as_deref()
        && let Some(blob) =
            media_metadata_lockable_blob_xml(info_id, &asset.metadata, &asset.custom_metadata)
    {
        lockable_blobs.push(blob);
    }
    let mp_markers = if include_markers {
        asset.markers.as_slice()
    } else {
        &[]
    };
    let mp_color = if include_clip_colors {
        asset
            .label_preset_index
            .filter(|&preset| {
                !(skip_default_premiere_labels
                    && ((is_video && preset == 1) || (!is_video && preset == 2)))
            })
            .and_then(premiere_label_to_resolve_color)
    } else {
        None
    };
    if let Some(blob) = mp_item_lockable_blob_xml(&item_id, mp_markers, mp_color) {
        lockable_blobs.push(blob);
    }

    media_pool_entries.push((
        pkey.to_string(),
        format!("   <Element>\n{node}\n   </Element>"),
    ));
    Ok(item_id)
}

/// Apply MediaPool asset extras to a `<Sm2MpVideoClip>` / `<Sm2MpAudioClip>` XML block:
/// - `<VirtualAudioTracksBA>` when `asset.audio_track_mappings` is non-empty (Clip Attributes)
/// - Root `<FieldsBlob>` custom display Clip Name (`f1.f1.f1.f2` for `Sm2MpVideoClip`,
///   `f1.f1.f2` for `Sm2MpAudioClip` where `Sm2MpItem` sits one level shallower) and linked proxy path
///   (`f2` keyed-dict `"VIDEO_INFO"` -> `"Clip"` wrapper protobuf).
fn apply_mp_asset_extras(
    mut node: String,
    asset: Option<&nle_core::MediaAsset>,
    clip_display_name: Option<&str>,
    file_name: &str,
    is_audio: bool,
) -> String {
    if let Some(a) = asset {
        if !a.audio_track_mappings.is_empty() {
            let vat_hex = encode_virtual_audio_tracks_map(&a.audio_track_mappings);
            node = set_child_text(&node, "VirtualAudioTracksBA", &vat_hex);
        }
        // Source clip Mark In / Mark Out (Resolve MarkOutVideo/MarkOutAudio is inclusive).
        let mark_in_str = a
            .mark_in
            .filter(|&v| v >= 0)
            .map(|v| v.to_string())
            .unwrap_or_default();
        let mark_out_str = a
            .mark_out
            .filter(|&v| v > 0)
            .map(|v| v.saturating_sub(1).to_string())
            .unwrap_or_default();
        if !is_audio {
            node = set_child_text(&node, "MarkInVideo", &mark_in_str);
            node = set_child_text(&node, "MarkOutVideo", &mark_out_str);
        }
        node = set_child_text(&node, "MarkInAudio", &mark_in_str);
        node = set_child_text(&node, "MarkOutAudio", &mark_out_str);
    }

    let custom_name = clip_display_name
        .map(str::trim)
        .filter(|n| !n.is_empty() && *n != file_name);
    let proxy_path = asset
        .and_then(|a| a.proxy_path.as_deref())
        .filter(|p| !p.trim().is_empty());

    if custom_name.is_none() && proxy_path.is_none() {
        return node;
    }

    let Some((blob_start, blob_end)) = find_immediate_mp_clip_fields_blob(&node) else {
        return node;
    };
    let Ok(raw) = decode_wrapper_hex(&node[blob_start..blob_end]) else {
        return node;
    };
    let Ok(mut top_fields) = decode_protobuf(&raw) else {
        return node;
    };

    if let Some(cname) = custom_name {
        let mut updated = false;
        if is_audio {
            // Sm2MpAudioClip inherits directly from Sm2MpItem: f1 (audio clip) -> f1 (Sm2MpItem) -> f2 (Clip Name).
            for f in &mut top_fields {
                if f.number == 1
                    && let ProtoValue::Bytes(f1_bytes) = &mut f.value
                    && let Ok(mut f1_fields) = decode_protobuf(f1_bytes)
                {
                    let mut found_f11 = false;
                    for sf in &mut f1_fields {
                        if sf.number == 1
                            && let ProtoValue::Bytes(f11_bytes) = &mut sf.value
                            && let Ok(mut f11_fields) = decode_protobuf(f11_bytes)
                        {
                            f11_fields.retain(|lf| lf.number != 2);
                            f11_fields.push(ProtoField::bytes(2, cname.as_bytes().to_vec()));
                            *f11_bytes = encode_protobuf(&f11_fields);
                            found_f11 = true;
                            updated = true;
                        }
                    }
                    if !found_f11 {
                        let f11 = encode_protobuf(&[ProtoField::bytes(
                            2,
                            cname.as_bytes().to_vec(),
                        )]);
                        f1_fields.insert(0, ProtoField::bytes(1, f11));
                        updated = true;
                    }
                    *f1_bytes = encode_protobuf(&f1_fields);
                }
            }
            if !updated {
                let f11 = encode_protobuf(&[ProtoField::bytes(2, cname.as_bytes().to_vec())]);
                let f1 = encode_protobuf(&[ProtoField::bytes(1, f11)]);
                top_fields.insert(0, ProtoField::bytes(1, f1));
            }
        } else {
            // Sm2MpVideoClip -> Sm2MpClip -> Sm2MpItem: f1.f1.f1.f2 (Clip Name).
            for f in &mut top_fields {
                if f.number == 1
                    && let ProtoValue::Bytes(f1_bytes) = &mut f.value
                    && let Ok(mut f1_fields) = decode_protobuf(f1_bytes)
                {
                    for sf in &mut f1_fields {
                        if sf.number == 1
                            && let ProtoValue::Bytes(f11_bytes) = &mut sf.value
                            && let Ok(mut f11_fields) = decode_protobuf(f11_bytes)
                        {
                            let mut found_f111 = false;
                            for ssf in &mut f11_fields {
                                if ssf.number == 1
                                    && let ProtoValue::Bytes(f111_bytes) = &mut ssf.value
                                    && let Ok(mut f111_fields) = decode_protobuf(f111_bytes)
                                {
                                    f111_fields.retain(|lf| lf.number != 2);
                                    f111_fields
                                        .push(ProtoField::bytes(2, cname.as_bytes().to_vec()));
                                    *f111_bytes = encode_protobuf(&f111_fields);
                                    found_f111 = true;
                                    updated = true;
                                }
                            }
                            if !found_f111 {
                                let f111 = encode_protobuf(&[ProtoField::bytes(
                                    2,
                                    cname.as_bytes().to_vec(),
                                )]);
                                f11_fields.insert(0, ProtoField::bytes(1, f111));
                                updated = true;
                            }
                            *f11_bytes = encode_protobuf(&f11_fields);
                        }
                    }
                    *f1_bytes = encode_protobuf(&f1_fields);
                }
            }
            if !updated {
                let f111 = encode_protobuf(&[ProtoField::bytes(2, cname.as_bytes().to_vec())]);
                let f11 = encode_protobuf(&[ProtoField::bytes(1, f111)]);
                let f1 = encode_protobuf(&[ProtoField::bytes(1, f11)]);
                top_fields.insert(0, ProtoField::bytes(1, f1));
            }
        }
    }

    if let Some(ppath) = proxy_path
        && !is_audio
    {
        let outer_kd = build_resolve21_proxy_fields_blob_f2(ppath, asset, &node);
        top_fields.retain(|f| f.number != 2);
        top_fields.push(ProtoField::bytes(2, outer_kd));
    }

    let new_hex = encode_wrapper_hex(&encode_protobuf(&top_fields));
    let mut next = String::with_capacity(node.len() - (blob_end - blob_start) + new_hex.len());
    next.push_str(&node[..blob_start]);
    next.push_str(&new_hex);
    next.push_str(&node[blob_end..]);
    next
}


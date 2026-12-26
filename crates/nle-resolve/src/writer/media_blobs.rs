use super::media_pool::{
    infer_resolve_codecs, resolve_container_demuxer_id, resolve_physical_audio_streams,
    sniff_mxf_par,
};
use super::xml_patch::{
    extract_attr, extract_elements_by_tag, extract_tag_inner, find_immediate_mp_clip_fields_blob,
    replace_attr_first, set_child_text,
};
use crate::binary::{
    ProtoField, ProtoValue, decode_flag_prefixed_hex, decode_keyed_fields, decode_protobuf,
    decode_wrapper_hex, encode_flag_prefixed_hex, encode_keyed_fields, encode_protobuf,
    encode_qvariant_bytearray_list, encode_utf16be, encode_utf16le, encode_wrapper_bytes,
    encode_wrapper_hex, hex_decode, hex_encode, replace_subslice,
};
use nle_core::{AlphaMode, DataLevels, NleResult};
use std::path::Path;
use uuid::Uuid;

fn extract_first_tag_hex(xml: &str, tag: &str) -> Option<Vec<u8>> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = start + xml[start..].find(&close)?;
    hex_decode(xml[start..end].trim()).ok()
}

/// Build Resolve 21.2's complete `Sm2MpVideoClip/FieldsBlob.f2` keyed-dict for an attached proxy:
/// - `VIDEO_INFO` (`BtVideoInfo` with `Clip`, `Time`, `Geometry`, `Radiometry`, `Proxy`, `VideoMetadata`, `UniqueId`, `DbType`)
/// - `AUDIO_TRACKS_EXTENTS` (`QVariantList` of `[0.0f64le, dur_sec_f64le]` bytearrays) when audio is present
/// - `AUDIO_INFO_VEC` (`QVariantList` of `BtAudioInfo` keyed-dicts with `TracksBA` + proxy `Clip`) when audio is present
pub(super) fn build_resolve21_proxy_fields_blob_f2(
    proxy_path: &str,
    asset: Option<&nle_core::MediaAsset>,
    node_xml: &str,
) -> Vec<u8> {
    let norm = proxy_path.replace('\\', "/");
    let p_dir = Path::new(&norm)
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let p_file = Path::new(&norm)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(&norm)
        .to_string();

    let width = asset.map(|a| a.width).filter(|&w| w > 0).unwrap_or(1920);
    let height = asset.map(|a| a.height).filter(|&h| h > 0).unwrap_or(1080);
    let fps = asset
        .map(|a| a.frame_rate.as_f64())
        .filter(|&f| f.is_finite() && f > 0.0)
        .unwrap_or(25.0);
    let source_tc_frame = asset
        .map(|a| a.source_tc_frame.max(0))
        .unwrap_or(0);
    let num_frames = asset
        .map(|a| a.duration_frames.clamp(1, i32::MAX as i64) as i32)
        .unwrap_or(100);
    let dur_sec = (num_frames as f64) / fps;

    // Infer container demuxer (`f18`) and codec FourCC (`f5`) from the *proxy* file path/extension
    // (NOT the HiRes asset, e.g. an MXF/ProRes HiRes often has an H.264 `.mp4` or MPEG-TS `.ts` proxy).
    let proxy_audio_probe = nle_core::probe_local_audio_layout(&norm);
    let (proxy_vcodec, mut proxy_acodec) =
        infer_resolve_codecs(&norm, &p_file, false, false, None, None);
    if let Some(ref probe) = proxy_audio_probe
        && let Some(ref pc) = probe.codec_name
    {
        proxy_acodec = Some(pc.clone());
    }
    let proxy_container_id = resolve_container_demuxer_id(&p_file).unwrap_or(16384);
    let proxy_mtime_us: u64 = if !norm.starts_with("\\\\")
        && !norm.starts_with("//")
        && nle_core::local_media_probe_allowed(Path::new(&norm))
    {
        std::fs::metadata(&norm)
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_micros() as u64)
            .unwrap_or(1_789_374_204_649_844)
    } else {
        1_789_374_204_649_844
    };

    let qstr = |s: &str| encode_utf16be(s);
    let uuid_str = || Uuid::new_v4().to_string();

    let video_metadata_kd = encode_keyed_fields(&[
        ("UniqueId".into(), 10, qstr(&uuid_str())),
        ("DbType".into(), 10, qstr("BtVideoMetadata")),
    ]);

    // Resolve 21.2 keeps `StartFrame = 0` for single video files and stores non-zero SMPTE TC
    // in the `Timecode` QString key (matching `rewrite_media_pool_av_blobs`).
    let mut fps_bytes = [0u8; 16];
    fps_bytes[..8].copy_from_slice(&fps.to_le_bytes());
    let mut time_entries = vec![
        ("UniqueId".into(), 10u32, qstr(&uuid_str())),
        ("StartFrame".into(), 2, 0i32.to_be_bytes().to_vec()),
        ("NumFrames".into(), 2, num_frames.to_be_bytes().to_vec()),
        ("FrameRate".into(), 12, fps_bytes.to_vec()),
        ("DbType".into(), 10, qstr("BtVideoTime")),
    ];
    if source_tc_frame > 0 {
        let tc = nle_core::frames_to_timecode(
            source_tc_frame,
            nle_core::Rational::from_fps_approx(fps),
        );
        time_entries.push(("Timecode".into(), 10, qstr(&tc)));
    }
    let time_kd = encode_keyed_fields(&time_entries);

    let radiometry_bytes = extract_first_tag_hex(node_xml, "Radiometry").unwrap_or_else(|| {
        vec![
            0x80, 0x08, 0x94, 0x03, 0x10, 0x02, 0x28, 0x10, 0x88, 0x01, 0x32, 0x90, 0x01, 0xd0,
            0x80, 0xe8, 0x04, 0x98, 0x01, 0x00, 0xd8, 0x01, 0x00,
        ]
    });

    let proxy_meta_kd = encode_keyed_fields(&[
        ("UniqueId".into(), 10, qstr(&uuid_str())),
        ("DbType".into(), 10, qstr("BtVideoProxy")),
        ("DataManagerID".into(), 2, 50i32.to_be_bytes().to_vec()),
    ]);

    let mut res_bytes = [0u8; 16];
    res_bytes[..8].copy_from_slice(&(width as u64).to_be_bytes());
    res_bytes[8..].copy_from_slice(&(height as u64).to_be_bytes());
    let frame_size = ((width as u64)
        .saturating_mul(height as u64)
        .saturating_mul(3)
        / 2)
    .min(i32::MAX as u64) as i32;
    let mut geom_entries = vec![
        ("UniqueId".into(), 10u32, qstr(&uuid_str())),
        ("Resolution".into(), 12, res_bytes.to_vec()),
        ("FrameSize".into(), 2, frame_size.to_be_bytes().to_vec()),
        ("DbType".into(), 10, qstr("BtGeometry")),
    ];
    if let Some(par) = asset
        .and_then(|a| a.pixel_aspect_ratio)
        .filter(|p| p.is_finite() && *p > 0.0 && (*p - 1.0).abs() > 1e-3)
    {
        geom_entries.push((
            "PixelAspectRatio".into(),
            135,
            (par as f32 as f64).to_be_bytes().to_vec(),
        ));
    }
    let geometry_kd = encode_keyed_fields(&geom_entries);

    let mut clip_fields = vec![
        ProtoField::bytes(1, p_dir.as_bytes().to_vec()),
        ProtoField::bytes(2, p_file.as_bytes().to_vec()),
        ProtoField::bytes(3, b"Mon Sep 14 16:23:24 2026".to_vec()),
    ];
    if let Some(ref vc) = proxy_vcodec {
        clip_fields.push(ProtoField::bytes(5, vc.as_bytes().to_vec()));
    }
    clip_fields.push(ProtoField::bytes(6, p_file.as_bytes().to_vec()));
    clip_fields.push(ProtoField::bytes(7, uuid_str().into_bytes()));
    clip_fields.push(ProtoField::varint(13, proxy_mtime_us));
    clip_fields.push(ProtoField::varint(15, 2));
    clip_fields.push(ProtoField::varint(16, 100));
    clip_fields.push(ProtoField::varint(18, proxy_container_id));
    let clip_proto = encode_protobuf(&clip_fields);
    let clip_wrapped = encode_wrapper_bytes(&clip_proto);

    let vi_kd = encode_keyed_fields(&[
        ("VideoMetadata".into(), 12, video_metadata_kd),
        ("UniqueId".into(), 10, qstr(&uuid_str())),
        ("Time".into(), 12, time_kd),
        ("Radiometry".into(), 12, radiometry_bytes),
        ("Proxy".into(), 12, proxy_meta_kd),
        ("Geometry".into(), 12, geometry_kd),
        ("DbType".into(), 10, qstr("BtVideoInfo")),
        ("Clip".into(), 12, clip_wrapped),
    ]);

    let mut outer_entries = vec![("VIDEO_INFO".to_string(), 12u32, vi_kd)];

    if let Some(raw_tracks_ba) = extract_first_tag_hex(node_xml, "TracksBA") {
        // Rewrite `TracksBA` for the *proxy* file: if the local proxy was probed, emit its exact
        // physical stream count/channels/sample rate (e.g. a 4× mono PCM HiRes often has a 1× stereo
        // AAC `.mp4` proxy); otherwise preserve the HiRes track layout with updated `UniqueId` & `CodecName`.
        let (tracks_ba, track_count) = if let Ok(mut phys) = decode_keyed_fields(&raw_tracks_ba) {
            if let Some(ref probe) = proxy_audio_probe
                && !probe.stream_channels.is_empty()
                && let Some((_, ttype, template_track_raw)) = phys.first().cloned()
                && let Ok(base_fields) = decode_keyed_fields(&template_track_raw)
            {
                let rate = probe
                    .sample_rate
                    .or_else(|| asset.map(|a| a.audio_sample_rate).filter(|&r| r > 0))
                    .unwrap_or(48_000);
                let sample_dur = (dur_sec * rate as f64).round().max(1.0) as i64;
                let mut new_phys = Vec::with_capacity(probe.stream_channels.len());
                for (idx, &stream_ch) in probe.stream_channels.iter().enumerate() {
                    let sch = stream_ch.clamp(1, 32);
                    let mut tfields = base_fields.clone();
                    let mut saw_ch_layout = false;
                    let mut saw_codec_name = false;
                    for (k, kind, v) in &mut tfields {
                        if k == "UniqueId" {
                            *v = qstr(&uuid_str());
                        } else if k == "IdxTrack" {
                            *v = (idx as u32).to_be_bytes().to_vec();
                        } else if k == "SampleRate" {
                            *v = rate.to_be_bytes().to_vec();
                        } else if k == "Duration" {
                            *v = sample_dur.to_be_bytes().to_vec();
                        } else if k == "NumChannels" {
                            *v = sch.to_be_bytes().to_vec();
                        } else if k == "ChannelLayout" {
                            saw_ch_layout = true;
                            if sch == 1 || sch == 2 {
                                *kind = 2;
                                *v = sch.to_be_bytes().to_vec();
                            } else if sch == 6 {
                                *kind = 2;
                                *v = 9u32.to_be_bytes().to_vec();
                            }
                        } else if k == "CodecName" {
                            saw_codec_name = true;
                            if let Some(ref ac) = proxy_acodec {
                                *kind = 10;
                                *v = qstr(ac);
                            }
                        }
                    }
                    if matches!(sch, 1 | 2 | 6) {
                        if !saw_ch_layout {
                            let layout = if sch == 6 { 9u32 } else { sch };
                            tfields.push(("ChannelLayout".into(), 2, layout.to_be_bytes().to_vec()));
                        }
                    } else {
                        tfields.retain(|(k, _, _)| k != "ChannelLayout");
                    }
                    if let Some(ref ac) = proxy_acodec {
                        if !saw_codec_name {
                            tfields.push(("CodecName".into(), 10, qstr(ac)));
                        }
                    } else {
                        tfields.retain(|(k, _, _)| k != "CodecName");
                    }
                    new_phys.push((idx.to_string(), ttype, encode_keyed_fields(&tfields)));
                }
                let cnt = new_phys.len().clamp(1, 64);
                (encode_keyed_fields(&new_phys), cnt)
            } else {
                for (_, _, track_raw) in &mut phys {
                    if let Ok(mut tfields) = decode_keyed_fields(track_raw) {
                        for (k, _, v) in &mut tfields {
                            if k == "UniqueId" {
                                *v = qstr(&uuid_str());
                            } else if k == "CodecName"
                                && let Some(ref ac) = proxy_acodec
                            {
                                *v = qstr(ac);
                            }
                        }
                        if proxy_acodec.is_none() {
                            tfields.retain(|(k, _, _)| k != "CodecName");
                        }
                        *track_raw = encode_keyed_fields(&tfields);
                    }
                }
                let cnt = phys.len().clamp(1, 64);
                (encode_keyed_fields(&phys), cnt)
            }
        } else {
            (raw_tracks_ba, 1)
        };

        let mut ext_bytes = [0u8; 16];
        ext_bytes[..8].copy_from_slice(&0.0f64.to_le_bytes());
        ext_bytes[8..].copy_from_slice(&dur_sec.to_le_bytes());
        let extents_vec = vec![ext_bytes.to_vec(); track_count];
        let extents_list = encode_qvariant_bytearray_list(&extents_vec);

        let mut audio_clip_fields = vec![
            ProtoField::bytes(1, p_dir.as_bytes().to_vec()),
            ProtoField::bytes(2, p_file.as_bytes().to_vec()),
            ProtoField::bytes(3, b"Mon Sep 14 16:23:24 2026".to_vec()),
        ];
        if let Some(ref ac) = proxy_acodec {
            audio_clip_fields.push(ProtoField::bytes(5, ac.as_bytes().to_vec()));
        }
        audio_clip_fields.push(ProtoField::varint(13, proxy_mtime_us));
        audio_clip_fields.push(ProtoField::varint(15, 2));
        audio_clip_fields.push(ProtoField::varint(16, 100));
        audio_clip_fields.push(ProtoField::varint(18, proxy_container_id));
        audio_clip_fields.push(ProtoField::varint(19, 16));
        let audio_clip_proto = encode_protobuf(&audio_clip_fields);
        let audio_clip_wrapped = encode_wrapper_bytes(&audio_clip_proto);
        let audio_info_kd = encode_keyed_fields(&[
            ("UniqueId".into(), 10, qstr(&uuid_str())),
            ("TracksBA".into(), 12, tracks_ba),
            ("DbType".into(), 10, qstr("BtAudioInfo")),
            ("Clip".into(), 12, audio_clip_wrapped),
        ]);
        let audio_info_list = encode_qvariant_bytearray_list(&[audio_info_kd]);

        outer_entries.push(("AUDIO_TRACKS_EXTENTS".into(), 9, extents_list));
        outer_entries.push(("AUDIO_INFO_VEC".into(), 9, audio_info_list));
    }

    encode_keyed_fields(&outer_entries)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn rewrite_media_pool_av_blobs(
    xml: &str,
    full_path: &str,
    file_name: &str,
    duration: i64,
    fps: f64,
    width: u32,
    height: u32,
    source_start: i64,
    sample_rate: u32,
    audio_channels: u32,
    audio_stream_channels: &[u32],
    is_standalone_audio: bool,
    color_space: Option<&str>,
    video_codec: Option<&str>,
    audio_codec: Option<&str>,
    alpha_mode: AlphaMode,
    data_levels: DataLevels,
    pixel_aspect_ratio: Option<f64>,
    rotation_deg: Option<u16>,
) -> NleResult<(String, Option<String>)> {
    let mut out = xml.to_string();
    let mut primary_info_id: Option<String> = None;
    let effective_rotation = rotation_deg.or_else(|| nle_core::probe_mov_mp4_rotation(full_path));
    let probed_audio = nle_core::probe_local_audio_layout(full_path);
    let physical_streams = resolve_physical_audio_streams(
        file_name,
        audio_channels,
        audio_stream_channels,
        probed_audio
            .as_ref()
            .map(|p| p.stream_channels.as_slice())
            .unwrap_or(&[]),
    );
    let effective_sample_rate = probed_audio
        .as_ref()
        .and_then(|p| p.sample_rate)
        .unwrap_or(if sample_rate > 0 { sample_rate } else { 48_000 });
    let effective_audio_codec = audio_codec.or_else(|| {
        probed_audio
            .as_ref()
            .and_then(|p| p.codec_name.as_deref())
    });
    let norm = full_path.replace('\\', "/");
    let parent_dir = Path::new(&norm)
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "/".to_string());
    let video_uuid = Uuid::new_v4().to_string();

    for info_tag in ["BtVideoInfo", "BtAudioInfo"] {
        let blocks = extract_elements_by_tag(&out, info_tag);

        for orig_block in blocks {
            let mut block = orig_block.clone();
            let old_info_id = extract_attr(&block, info_tag, "DbId").unwrap_or_default();
            let new_info_id = Uuid::new_v4().to_string();
            if primary_info_id.is_none()
                && ((info_tag == "BtVideoInfo" && !is_standalone_audio)
                    || (info_tag == "BtAudioInfo" && is_standalone_audio))
            {
                primary_info_id = Some(new_info_id.clone());
            }
            block = replace_attr_first(&block, info_tag, "DbId", &new_info_id);

            if info_tag == "BtVideoInfo" {
                if let Some(cs) = color_space {
                    let csl = cs.to_ascii_lowercase();
                    if csl.contains("pq") || csl.contains("2084") {
                        // Verified Resolve 21.2 10-bit BT.2100 PQ <Radiometry> protobuf
                        // (f1=404, f2=2, f14=2, f15=122, f16=64, f17=50, f18=262456, f19=0, f27=0)
                        const RADIOMETRY_BT2100_PQ: &str =
                            "8008940310027002787a8001408801329001b88210980100d80100";
                        block = set_child_text(&block, "Radiometry", RADIOMETRY_BT2100_PQ);
                    } else if csl.contains("hlg") {
                        // Verified Resolve 21.2 10-bit BT.2100 HLG <Radiometry> protobuf
                        // (f1=404, f2=2, f14=2, f15=118, f16=60, f17=50, f18=262450, f19=0, f27=0)
                        const RADIOMETRY_BT2100_HLG: &str =
                            "8008940310027002787680013c8801329001b28210980100d80100";
                        block = set_child_text(&block, "Radiometry", RADIOMETRY_BT2100_HLG);
                    }
                }
                if (alpha_mode != AlphaMode::Default
                    || data_levels != DataLevels::Auto
                    || effective_rotation.is_some())
                    && let Some(rad_hex) = extract_tag_inner(&block, "Radiometry")
                    && let Some(patched) = patch_bt_radiometry(
                        &rad_hex,
                        alpha_mode,
                        data_levels,
                        effective_rotation,
                    )
                {
                    block = set_child_text(&block, "Radiometry", &patched);
                }
            }

            if let Some(clip_hex) = extract_tag_inner(&block, "Clip")
                && let Ok(raw) = decode_wrapper_hex(&clip_hex)
                && let Ok(mut fields) = decode_protobuf(&raw)
            {
                let desired_container_id = resolve_container_demuxer_id(file_name);
                let desired_codec = if info_tag == "BtVideoInfo" {
                    video_codec
                } else {
                    effective_audio_codec
                };
                let mut saw_codec_field = false;
                let mut saw_container_field = false;
                for f in &mut fields {
                    match &mut f.value {
                        ProtoValue::Bytes(bytes) => match f.number {
                            1 => *bytes = parent_dir.as_bytes().to_vec(),
                            2 => *bytes = file_name.as_bytes().to_vec(),
                            5 => {
                                saw_codec_field = true;
                                if let Some(c) = desired_codec {
                                    *bytes = c.as_bytes().to_vec();
                                }
                            }
                            6 if info_tag == "BtVideoInfo" => {
                                *bytes = file_name.as_bytes().to_vec()
                            }
                            7 if info_tag == "BtVideoInfo" => {
                                *bytes = video_uuid.as_bytes().to_vec()
                            }
                            _ => {}
                        },
                        // Field 18 selects Resolve's container demuxer (16384 MOV/MP4, 16396 MXF,
                        // 16398 MPEG-TS, 32768 WAV, 32776 MP3, 32778 FLAC, 8230 PNG still).
                        // Only overwrite when we have an exact known demuxer ID for this extension.
                        ProtoValue::Varint(v) if f.number == 18 => {
                            saw_container_field = true;
                            if let Some(cid) = desired_container_id {
                                *v = cid;
                            }
                        }
                        _ => {}
                    }
                }
                if !saw_container_field
                    && let Some(cid) = desired_container_id
                {
                    fields.push(ProtoField::varint(18, cid));
                }
                if desired_codec.is_none() {
                    // Strip placeholder codec (e.g. template "avc1" / "AAC") so Resolve probes accurately
                    fields.retain(|f| f.number != 5);
                } else if !saw_codec_field && let Some(c) = desired_codec {
                    let insert_pos = fields
                        .iter()
                        .position(|f| f.number > 5)
                        .unwrap_or(fields.len());
                    fields.insert(insert_pos, ProtoField::bytes(5, c.as_bytes().to_vec()));
                }
                let new_hex = encode_wrapper_hex(&encode_protobuf(&fields));
                block = set_child_text(&block, "Clip", &new_hex);
            }

            if info_tag == "BtVideoInfo" {
                if let Some(time_hex) = extract_tag_inner(&block, "Time")
                    && let Ok(raw) = hex_decode(&time_hex)
                    && let Ok(mut tfields) = decode_keyed_fields(&raw)
                {
                    // Resolve 21.2 keeps `StartFrame = 0` for single video/MXF/MOV/MP4 files
                    // and stores embedded source timecode in the `Timecode` QString key.
                    // Writing a large SMPTE TC frame count into `StartFrame` causes Resolve to
                    // treat the asset as a missing image-sequence offset ("Media Offline").
                    let mut saw_tc = false;
                    let tc_str = if source_start > 0 && fps > 0.0 {
                        Some(nle_core::frames_to_timecode(
                            source_start,
                            nle_core::Rational::from_fps_approx(fps),
                        ))
                    } else {
                        None
                    };
                    for (k, kind, v) in &mut tfields {
                        match k.as_str() {
                            "UniqueId" => {
                                *kind = 10;
                                *v = encode_utf16be(&Uuid::new_v4().to_string());
                            }
                            "StartFrame" => {
                                *kind = 2;
                                *v = 0i32.to_be_bytes().to_vec();
                            }
                            "NumFrames" if duration > 0 => {
                                *kind = 2;
                                *v = (duration.min(i32::MAX as i64) as i32).to_be_bytes().to_vec();
                            }
                            "FrameRate" if fps > 0.0 => {
                                *kind = 12;
                                let mut fr = Vec::with_capacity(16);
                                fr.extend_from_slice(&fps.to_le_bytes());
                                fr.extend_from_slice(&[0u8; 8]);
                                *v = fr;
                            }
                            "Timecode" => {
                                saw_tc = true;
                                if let Some(ref tc) = tc_str {
                                    *kind = 10;
                                    *v = encode_utf16be(tc);
                                }
                            }
                            _ => {}
                        }
                    }
                    if let Some(tc) = tc_str {
                        if !saw_tc {
                            tfields.push(("Timecode".to_string(), 10, encode_utf16be(&tc)));
                        }
                    } else {
                        tfields.retain(|(k, _, _)| k != "Timecode");
                    }
                    block = set_child_text(&block, "Time", &hex_encode(&encode_keyed_fields(&tfields)));
                }
                if width > 0
                    && height > 0
                    && let Some(geo_hex) = extract_tag_inner(&block, "Geometry")
                    && let Ok(raw) = hex_decode(&geo_hex)
                    && let Ok(mut gfields) = decode_keyed_fields(&raw)
                {
                    let mut res = Vec::with_capacity(16);
                    res.extend_from_slice(&(width as u64).to_be_bytes());
                    res.extend_from_slice(&(height as u64).to_be_bytes());
                    let effective_par = pixel_aspect_ratio
                        .filter(|p| p.is_finite() && *p > 0.0 && (*p - 1.0).abs() > 1e-3)
                        .or_else(|| sniff_mxf_par(full_path, width, height));
                    let is_transposed = matches!(effective_rotation, Some(90) | Some(270));
                    let mut saw_par = false;
                    let mut saw_transposed = false;
                    for (k, kind, v) in &mut gfields {
                        if k == "UniqueId" {
                            *kind = 10;
                            *v = encode_utf16be(&Uuid::new_v4().to_string());
                        } else if k == "Resolution" {
                            *kind = 12;
                            *v = res.clone();
                        } else if k == "IsResolutionTransposed" {
                            saw_transposed = true;
                            if is_transposed {
                                *kind = 1;
                                *v = vec![1u8];
                            }
                        } else if k == "PixelAspectRatio" {
                            saw_par = true;
                            if let Some(par) = effective_par {
                                *kind = 135;
                                *v = (par as f32 as f64).to_be_bytes().to_vec();
                            }
                        }
                    }
                    if is_transposed {
                        if !saw_transposed {
                            let insert_pos = gfields
                                .iter()
                                .position(|(k, _, _)| k == "Resolution")
                                .map(|i| i + 1)
                                .unwrap_or(gfields.len());
                            gfields.insert(
                                insert_pos,
                                ("IsResolutionTransposed".to_string(), 1, vec![1u8]),
                            );
                        }
                    } else {
                        gfields.retain(|(k, _, _)| k != "IsResolutionTransposed");
                    }
                    if let Some(par) = effective_par {
                        if !saw_par {
                            gfields.push((
                                "PixelAspectRatio".to_string(),
                                135,
                                (par as f32 as f64).to_be_bytes().to_vec(),
                            ));
                        }
                    } else {
                        gfields.retain(|(k, _, _)| k != "PixelAspectRatio");
                    }
                    block = set_child_text(
                        &block,
                        "Geometry",
                        &hex_encode(&encode_keyed_fields(&gfields)),
                    );
                }
            } else if info_tag == "BtAudioInfo"
                && duration > 0
                && fps.is_finite()
                && fps > 0.0
                && let Some(tracks_hex) = extract_tag_inner(&block, "TracksBA")
                && let Ok(raw) = hex_decode(&tracks_hex)
                && let Ok(mut phys) = decode_keyed_fields(&raw)
            {
                let rate = effective_sample_rate;
                let sample_dur = ((duration as f64 / fps) * rate as f64).round() as i64;
                let start_sec = if source_start > 0 && fps > 0.0 {
                    (source_start as f64) / fps
                } else {
                    0.0
                };
                if let Some((_, ttype, template_track_raw)) = phys.first().cloned()
                    && let Ok(base_fields) = decode_keyed_fields(&template_track_raw)
                {
                    let mut new_phys = Vec::with_capacity(physical_streams.len());
                    for (idx, &stream_ch) in physical_streams.iter().enumerate() {
                        let sch = stream_ch.clamp(1, 32);
                        let mut tfields = base_fields.clone();
                        let mut saw_ch_layout = false;
                        let mut saw_codec_name = false;
                        for (k, kind, v) in &mut tfields {
                            if k == "UniqueId" {
                                *v = encode_utf16be(&Uuid::new_v4().to_string());
                            } else if k == "StartTime" {
                                *kind = 6;
                                *v = start_sec.to_be_bytes().to_vec();
                            } else if k == "SampleRate" {
                                *v = rate.to_be_bytes().to_vec();
                            } else if k == "Duration" {
                                *v = sample_dur.to_be_bytes().to_vec();
                            } else if k == "NumChannels" {
                                *v = sch.to_be_bytes().to_vec();
                            } else if k == "ChannelLayout" {
                                saw_ch_layout = true;
                                if sch == 1 || sch == 2 {
                                    *kind = 2;
                                    *v = sch.to_be_bytes().to_vec();
                                } else if sch == 6 {
                                    *kind = 2;
                                    *v = 9u32.to_be_bytes().to_vec();
                                }
                            } else if k == "IdxTrack" {
                                *v = (idx as u32).to_be_bytes().to_vec();
                            } else if k == "CodecName" {
                                saw_codec_name = true;
                                if let Some(ac) = effective_audio_codec {
                                    *kind = 10;
                                    *v = encode_utf16be(ac);
                                }
                            }
                        }
                        if matches!(sch, 1 | 2 | 6) {
                            if !saw_ch_layout {
                                let layout = if sch == 6 { 9u32 } else { sch };
                                tfields.push((
                                    "ChannelLayout".to_string(),
                                    2,
                                    layout.to_be_bytes().to_vec(),
                                ));
                            }
                        } else {
                            tfields.retain(|(k, _, _)| k != "ChannelLayout");
                        }
                        if let Some(ac) = effective_audio_codec {
                            if !saw_codec_name {
                                tfields.push(("CodecName".to_string(), 10, encode_utf16be(ac)));
                            }
                        } else {
                            tfields.retain(|(k, _, _)| k != "CodecName");
                        }
                        new_phys.push((idx.to_string(), ttype, encode_keyed_fields(&tfields)));
                    }
                    phys = new_phys;
                }
                block =
                    set_child_text(&block, "TracksBA", &hex_encode(&encode_keyed_fields(&phys)));
            }

            out = out.replacen(&orig_block, &block, 1);

            // Update root clip's <FieldsBlob> audio track summary (f1.f1.f5 for Sm2MpVideoClip,
            // f1.f5 for Sm2MpAudioClip): MediaRef (UTF-16BE BtAudioInfo DbId), MediaExtents
            // ([start_sec, dur_sec]), Type (0 = Stereo, 4 = 5.1, 3 = Adaptive, omitted = Mono),
            // CodecName, and ChannelVecBA ("0".."ch-1" with TrackIdx/ChannelIdx per physical stream).
            if let Some((blob_start, blob_end)) = find_immediate_mp_clip_fields_blob(&out)
                && let Ok(raw) = decode_wrapper_hex(&out[blob_start..blob_end])
            {
                let updated_raw = if info_tag == "BtAudioInfo" {
                    let rate = effective_sample_rate;
                    let start_sec = if source_start > 0 && fps > 0.0 {
                        (source_start as f64) / fps
                    } else {
                        0.0
                    };
                    let dur_sec = if duration > 0 && fps > 0.0 {
                        let sample_dur = ((duration as f64 / fps) * rate as f64).round() as i64;
                        (sample_dur as f64) / (rate as f64)
                    } else {
                        2.0
                    };
                    rebuild_mp_audio_fields_blob(
                        &raw,
                        is_standalone_audio,
                        &new_info_id,
                        &physical_streams,
                        start_sec,
                        dur_sec,
                        effective_audio_codec,
                    )
                    .unwrap_or_else(|| {
                        let mut fb = raw.clone();
                        if !old_info_id.is_empty() {
                            fb = replace_subslice(
                                &fb,
                                &encode_utf16be(&old_info_id),
                                &encode_utf16be(&new_info_id),
                            );
                            fb = replace_subslice(
                                &fb,
                                &encode_utf16le(&old_info_id),
                                &encode_utf16le(&new_info_id),
                            );
                        }
                        fb
                    })
                } else if !old_info_id.is_empty() {
                    let fb = replace_subslice(
                        &raw,
                        &encode_utf16be(&old_info_id),
                        &encode_utf16be(&new_info_id),
                    );
                    replace_subslice(
                        &fb,
                        &encode_utf16le(&old_info_id),
                        &encode_utf16le(&new_info_id),
                    )
                } else {
                    raw
                };
                let new_hex = encode_wrapper_hex(&updated_raw);
                let mut next =
                    String::with_capacity(out.len() - (blob_end - blob_start) + new_hex.len());
                next.push_str(&out[..blob_start]);
                next.push_str(&new_hex);
                next.push_str(&out[blob_end..]);
                out = next;
            }
        }
    }

    Ok((out, primary_info_id))
}

/// Rebuild Resolve 21's Media Pool audio track descriptor inside `<Sm2MpVideoClip>` (`f1.f1.f5`)
/// or `<Sm2MpAudioClip>` (`f1.f5`) `<FieldsBlob>` so `ChannelVecBA.MediaRef` points to the clip's
/// actual `<BtAudioInfo DbId>`, `MediaExtents` covers the full source duration instead of the
/// 2.0-second template clip, and every physical stream in `physical_streams` (e.g. `[1, 1, 1, 1]`
/// for 4× mono PCM `.mov`/`.mxf`) gets its own `"0".."S-1"` entry with `TrackIdx` / `ChannelIdx`.
pub(super) fn rebuild_mp_audio_fields_blob(
    raw: &[u8],
    is_audio_clip: bool,
    audio_info_id: &str,
    physical_streams: &[u32],
    start_sec: f64,
    dur_sec: f64,
    audio_codec: Option<&str>,
) -> Option<Vec<u8>> {
    let mut top_fields = decode_protobuf(raw).ok()?;
    let streams: Vec<u32> = if physical_streams.is_empty() {
        vec![2]
    } else {
        physical_streams
            .iter()
            .take(32)
            .map(|&c| c.clamp(1, 32))
            .collect()
    };

    let build_f5_bytes = |existing_f5: &[u8]| -> Vec<u8> {
        let mut preserved_bit_depth: Option<(u32, Vec<u8>)> = None;
        if let Ok(outer) = decode_keyed_fields(existing_f5)
            && let Some((_, _, first_track)) = outer.first()
            && let Ok(inner) = decode_keyed_fields(first_track)
            && let Some((_, kind, val)) = inner.into_iter().find(|(k, _, _)| k == "BitDepth")
        {
            preserved_bit_depth = Some((kind, val));
        }

        let mut extents = Vec::with_capacity(16);
        extents.extend_from_slice(&start_sec.to_le_bytes());
        extents.extend_from_slice(&dur_sec.max(0.0).to_le_bytes());

        let mut outer_tracks: Vec<(String, u32, Vec<u8>)> = Vec::with_capacity(streams.len());
        for (s_idx, &ch_count) in streams.iter().enumerate() {
            let mut chan_vec_entries: Vec<(String, u32, Vec<u8>)> =
                Vec::with_capacity(ch_count as usize);
            for c in 0..ch_count {
                let mut ch_fields: Vec<(String, u32, Vec<u8>)> =
                    vec![("MediaRef".into(), 10, encode_utf16be(audio_info_id))];
                if s_idx > 0 {
                    ch_fields.push(("TrackIdx".into(), 2, (s_idx as i32).to_be_bytes().to_vec()));
                }
                if c > 0 {
                    ch_fields.push(("ChannelIdx".into(), 2, (c as i32).to_be_bytes().to_vec()));
                }
                chan_vec_entries.push((c.to_string(), 12, encode_keyed_fields(&ch_fields)));
            }

            let mut track_entries: Vec<(String, u32, Vec<u8>)> = Vec::new();
            let track_type: Option<u32> = match ch_count {
                1 => None,    // Mono omits Type (matches neutral-source.mp4 & neutral-audio.wav)
                2 => Some(0), // Stereo (matches neutral-audio.mp3 & neutral-audio.flac)
                6 => Some(4), // 5.1 Surround
                _ => Some(3), // Adaptive
            };
            if let Some(tt) = track_type {
                track_entries.push(("Type".into(), 3, tt.to_be_bytes().to_vec()));
            }
            track_entries.push(("MediaExtents".into(), 12, extents.clone()));
            if let Some(ac) = audio_codec {
                track_entries.push(("CodecName".into(), 10, encode_utf16be(ac)));
            }
            track_entries.push(("ChannelVecBA".into(), 12, encode_keyed_fields(&chan_vec_entries)));
            if let Some((bd_kind, ref bd_val)) = preserved_bit_depth {
                track_entries.push(("BitDepth".into(), bd_kind, bd_val.clone()));
            }

            outer_tracks.push((s_idx.to_string(), 12, encode_keyed_fields(&track_entries)));
        }

        encode_keyed_fields(&outer_tracks)
    };

    let mut updated = false;
    if is_audio_clip {
        // Sm2MpAudioClip: f1 -> f5
        for f in &mut top_fields {
            if f.number == 1
                && let ProtoValue::Bytes(f1_bytes) = &mut f.value
                && let Ok(mut f1_fields) = decode_protobuf(f1_bytes)
            {
                let mut found_f5 = false;
                for sf in &mut f1_fields {
                    if sf.number == 5
                        && let ProtoValue::Bytes(f5_bytes) = &mut sf.value
                    {
                        *f5_bytes = build_f5_bytes(f5_bytes);
                        found_f5 = true;
                        updated = true;
                    }
                }
                if !found_f5 {
                    f1_fields.push(ProtoField::bytes(5, build_f5_bytes(&[])));
                    updated = true;
                }
                *f1_bytes = encode_protobuf(&f1_fields);
            }
        }
    } else {
        // Sm2MpVideoClip: f1 -> f1 -> f5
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
                        let mut found_f5 = false;
                        for ssf in &mut f11_fields {
                            if ssf.number == 5
                                && let ProtoValue::Bytes(f5_bytes) = &mut ssf.value
                            {
                                *f5_bytes = build_f5_bytes(f5_bytes);
                                found_f5 = true;
                                updated = true;
                            }
                        }
                        if !found_f5 {
                            f11_fields.push(ProtoField::bytes(5, build_f5_bytes(&[])));
                            updated = true;
                        }
                        *f11_bytes = encode_protobuf(&f11_fields);
                    }
                }
                *f1_bytes = encode_protobuf(&f1_fields);
            }
        }
    }

    if !updated {
        return None;
    }
    Some(encode_protobuf(&top_fields))
}

/// Patch Resolve 21.2 `BtVideoInfo/Radiometry` protobuf (`0x80` / `0x81`) with:
/// - `AlphaMode` (`f6`: `1` = Premultiplied, `3` = Straight, omitted = None)
/// - `DataLevels` (`f13`: `1` = Video, `2` = Full, omitted = Auto)
/// - Display rotation (`f19` and `f27`: clockwise degrees × 2 — `0`, `180`, `360`, `540`)
pub(super) fn patch_bt_radiometry(
    hex: &str,
    alpha_mode: AlphaMode,
    data_levels: DataLevels,
    rotation_deg: Option<u16>,
) -> Option<String> {
    let raw = decode_flag_prefixed_hex(hex).ok()?;
    let mut fields = decode_protobuf(&raw).ok()?;

    let upsert_varint = |fields: &mut Vec<ProtoField>, num: u32, val: Option<u64>| {
        fields.retain(|f| f.number != num);
        if let Some(v) = val {
            let pos = fields
                .iter()
                .position(|f| f.number > num)
                .unwrap_or(fields.len());
            fields.insert(pos, ProtoField::varint(num, v));
        }
    };

    match alpha_mode {
        AlphaMode::Premultiplied => upsert_varint(&mut fields, 6, Some(1)),
        AlphaMode::Straight => upsert_varint(&mut fields, 6, Some(3)),
        AlphaMode::None => upsert_varint(&mut fields, 6, None),
        AlphaMode::Default => {}
    }

    match data_levels {
        DataLevels::Video => upsert_varint(&mut fields, 13, Some(1)),
        DataLevels::Full => upsert_varint(&mut fields, 13, Some(2)),
        DataLevels::Auto => upsert_varint(&mut fields, 13, None),
    }

    if let Some(deg) = rotation_deg {
        let rot2 = (nle_core::normalize_rotation_deg(deg as i32) as u64) * 2;
        upsert_varint(&mut fields, 19, Some(rot2));
        upsert_varint(&mut fields, 27, Some(rot2));
    }

    Some(encode_flag_prefixed_hex(&encode_protobuf(&fields)))
}


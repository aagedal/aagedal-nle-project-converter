use crate::error::{DraftError, DraftResult};
use crate::manifest::{AssetEntry, FfprobeProber, MediaProber, normalize_rel_path};
use nle_core::{MediaKind, Rational, frames_to_timecode, normalize_rotation_deg};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// Prober selection mode for media folder scanning and on-the-fly draft compilation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ProberMode {
    /// Prefer `ffprobe` when available on PATH; fall back automatically to pure-Rust
    /// [`NativeProber`] when `ffprobe` is absent (or fails on a natively supported container).
    #[default]
    Auto,
    /// Require `ffprobe` (fail if `ffprobe` is unavailable).
    Ffprobe,
    /// Force pure-Rust [`NativeProber`] (MP4/MOV/M4V/M4A, WAV/BWF, PNG, JPEG) without invoking `ffprobe`.
    Native,
}

/// Seek-based pure-Rust container prober supporting QuickTime/MP4 (`.mov`, `.mp4`, `.m4v`, `.m4a`,
/// `.qt`, `.3gp`), RIFF/RF64 Broadcast WAV (`.wav`, `.bwf`), PNG (`.png`), and JPEG (`.jpg`, `.jpeg`).
///
/// Always skips bulk media payloads (`mdat` / `data`) via [`Seek`] so multi-gigabyte camera originals
/// are probed in microseconds without external binaries.
#[derive(Debug, Clone, Copy, Default)]
pub struct NativeProber;

impl NativeProber {
    /// Returns `true` if `ext` (case-insensitive, without leading dot) is natively supported.
    pub fn supports_extension(ext: &str) -> bool {
        matches!(
            ext.trim_start_matches('.').to_ascii_lowercase().as_str(),
            "mov" | "mp4" | "m4v" | "m4a" | "qt" | "3gp" | "3g2" | "wav" | "bwf" | "png" | "jpg" | "jpeg"
        )
    }
}

impl MediaProber for NativeProber {
    fn probe(&self, abs_path: &Path, rel_path: &str) -> DraftResult<AssetEntry> {
        let ext = abs_path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();

        let mut file = File::open(abs_path).map_err(|e| {
            DraftError::Probe(format!(
                "NativeProber could not open '{}': {e}",
                abs_path.display()
            ))
        })?;

        match ext.as_str() {
            "mov" | "mp4" | "m4v" | "m4a" | "qt" | "3gp" | "3g2" => {
                probe_isobmff_reader(&mut file, abs_path, rel_path)
            }
            "wav" | "bwf" => probe_wav_reader(&mut file, abs_path, rel_path),
            "png" => probe_png_reader(&mut file, abs_path, rel_path),
            "jpg" | "jpeg" => {
                let mut buffered = std::io::BufReader::new(file);
                probe_jpeg_reader(&mut buffered, abs_path, rel_path)
            }
            _ => Err(DraftError::Probe(format!(
                "NativeProber does not support '.{ext}' ('{rel_path}'); install ffprobe for full format coverage."
            ))),
        }
    }
}

/// Composite prober that combines [`FfprobeProber`] with pure-Rust [`NativeProber`] fallback.
#[derive(Debug, Clone)]
pub struct FallbackProber {
    ffprobe: Option<FfprobeProber>,
    native: NativeProber,
    allow_native_fallback: bool,
    fell_back_from_missing_ffprobe: bool,
}

impl FallbackProber {
    /// Build a prober according to `mode`.
    ///
    /// - [`ProberMode::Auto`]: checks `ffprobe` once; if missing, silently switches to [`NativeProber`]
    ///   (`used_native_fallback() == true`).
    /// - [`ProberMode::Ffprobe`]: returns an error immediately if `ffprobe` is unavailable.
    /// - [`ProberMode::Native`]: uses [`NativeProber`] directly without touching `ffprobe`.
    pub fn new(ffprobe_binary: PathBuf, mode: ProberMode) -> DraftResult<Self> {
        match mode {
            ProberMode::Native => Ok(Self {
                ffprobe: None,
                native: NativeProber,
                allow_native_fallback: true,
                fell_back_from_missing_ffprobe: false,
            }),
            ProberMode::Ffprobe => {
                let fp = FfprobeProber {
                    binary: ffprobe_binary,
                };
                fp.check_available()?;
                Ok(Self {
                    ffprobe: Some(fp),
                    native: NativeProber,
                    allow_native_fallback: false,
                    fell_back_from_missing_ffprobe: false,
                })
            }
            ProberMode::Auto => {
                let fp = FfprobeProber {
                    binary: ffprobe_binary,
                };
                if fp.check_available().is_ok() {
                    Ok(Self {
                        ffprobe: Some(fp),
                        native: NativeProber,
                        allow_native_fallback: true,
                        fell_back_from_missing_ffprobe: false,
                    })
                } else {
                    Ok(Self {
                        ffprobe: None,
                        native: NativeProber,
                        allow_native_fallback: true,
                        fell_back_from_missing_ffprobe: true,
                    })
                }
            }
        }
    }

    pub fn active_backend_name(&self) -> &'static str {
        if self.ffprobe.is_some() {
            "ffprobe"
        } else {
            "native"
        }
    }

    pub fn used_native_fallback(&self) -> bool {
        self.fell_back_from_missing_ffprobe
    }
}

impl MediaProber for FallbackProber {
    fn probe(&self, abs_path: &Path, rel_path: &str) -> DraftResult<AssetEntry> {
        if let Some(fp) = &self.ffprobe {
            match fp.probe(abs_path, rel_path) {
                Ok(entry) => Ok(entry),
                Err(fp_err) => {
                    if !self.allow_native_fallback {
                        return Err(fp_err);
                    }
                    let ext = abs_path
                        .extension()
                        .and_then(|s| s.to_str())
                        .unwrap_or("");
                    if NativeProber::supports_extension(ext) {
                        self.native.probe(abs_path, rel_path).or(Err(fp_err))
                    } else {
                        Err(fp_err)
                    }
                }
            }
        } else {
            self.native.probe(abs_path, rel_path)
        }
    }
}

// ---------------------------------------------------------------------------
// QuickTime / MP4 / ISOBMFF seek-based container prober
// ---------------------------------------------------------------------------

const MAX_MOOV_BYTES: usize = 64 * 1024 * 1024;

fn iter_boxes(data: &[u8]) -> impl Iterator<Item = ([u8; 4], &[u8])> {
    let mut pos = 0usize;
    std::iter::from_fn(move || {
        if pos + 8 > data.len() {
            return None;
        }
        let size32 = u32::from_be_bytes(data[pos..pos + 4].try_into().ok()?) as usize;
        let kind: [u8; 4] = data[pos + 4..pos + 8].try_into().ok()?;
        let (box_size, header_len) = if size32 == 1 {
            if pos + 16 > data.len() {
                return None;
            }
            let s64 = u64::from_be_bytes(data[pos + 8..pos + 16].try_into().ok()?);
            (usize::try_from(s64).ok()?, 16usize)
        } else if size32 == 0 {
            (data.len() - pos, 8usize)
        } else {
            (size32, 8usize)
        };
        if box_size < header_len || pos.checked_add(box_size)? > data.len() {
            return None;
        }
        let payload = &data[pos + header_len..pos + box_size];
        pos += box_size;
        Some((kind, payload))
    })
}

fn read_u16_be(data: &[u8], off: usize) -> Option<u16> {
    let end = off.checked_add(2)?;
    Some(u16::from_be_bytes(data.get(off..end)?.try_into().ok()?))
}

fn read_u32_be(data: &[u8], off: usize) -> Option<u32> {
    let end = off.checked_add(4)?;
    Some(u32::from_be_bytes(data.get(off..end)?.try_into().ok()?))
}

fn read_i32_be(data: &[u8], off: usize) -> Option<i32> {
    let end = off.checked_add(4)?;
    Some(i32::from_be_bytes(data.get(off..end)?.try_into().ok()?))
}

fn read_u64_be(data: &[u8], off: usize) -> Option<u64> {
    let end = off.checked_add(8)?;
    Some(u64::from_be_bytes(data.get(off..end)?.try_into().ok()?))
}

fn read_f64_be(data: &[u8], off: usize) -> Option<f64> {
    let end = off.checked_add(8)?;
    Some(f64::from_be_bytes(data.get(off..end)?.try_into().ok()?))
}

fn fourcc_to_string(bytes: &[u8]) -> Option<String> {
    if bytes.len() != 4 {
        return None;
    }
    if bytes.iter().all(|&b| b.is_ascii_graphic() || b == b' ') {
        let s = std::str::from_utf8(bytes).ok()?.trim();
        if !s.is_empty() {
            return Some(s.to_string());
        }
    }
    None
}

fn normalize_isobmff_audio_codec(fourcc: &str) -> String {
    match fourcc.to_ascii_lowercase().as_str() {
        "lpcm" | "sowt" | "twos" | "in24" | "in32" | "fl32" | "fl64" | "raw" | "ulaw" | "alaw" => {
            "Linear PCM".into()
        }
        "mp4a" => "AAC".into(),
        "alac" => "ALAC".into(),
        "flac" => "FLAC".into(),
        "opus" => "Opus".into(),
        ".mp3" | "mp3" => "MP3".into(),
        _ => fourcc.to_string(),
    }
}

fn color_primaries_name(primaries: u16, matrix: u16) -> Option<String> {
    match matrix {
        1 => Some("bt709".into()),
        9 => Some("bt2020nc".into()),
        10 => Some("bt2020c".into()),
        6 => Some("smpte170m".into()),
        5 => Some("bt470bg".into()),
        _ => match primaries {
            1 => Some("bt709".into()),
            9 => Some("bt2020".into()),
            6 => Some("smpte170m".into()),
            _ => None,
        },
    }
}

#[derive(Default)]
struct IsoVideoInfo {
    width: u32,
    height: u32,
    rotation_deg: u16,
    pixel_aspect_ratio: Option<f64>,
    fps: Option<Rational>,
    duration_sec: Option<f64>,
    codec: Option<String>,
    color_space: Option<String>,
    is_vfr: bool,
}

#[derive(Default)]
struct IsoAudioInfo {
    channels: u32,
    sample_rate: u32,
    codec: Option<String>,
    duration_sec: Option<f64>,
}

#[derive(Default)]
struct IsoTimecodeInfo {
    drop_frame: bool,
    nominal_fps: u8,
    chunk_offset: Option<u64>,
    reel_name: Option<String>,
}

/// Probe any seekable QuickTime / MP4 / ISOBMFF stream into an [`AssetEntry`].
pub fn probe_isobmff_reader<R: Read + Seek>(
    reader: &mut R,
    abs_path: &Path,
    rel_path: &str,
) -> DraftResult<AssetEntry> {
    let file_len = reader.seek(SeekFrom::End(0))?;
    reader.seek(SeekFrom::Start(0))?;

    let mut pos = 0u64;
    let mut hdr = [0u8; 8];
    let mut ext_buf = [0u8; 8];
    let mut moov_bytes: Option<Vec<u8>> = None;
    let mut saw_valid_box = false;
    let mut safety = 0u32;

    while pos.checked_add(8).is_some_and(|end| end <= file_len) && safety < 4096 {
        safety += 1;
        reader.seek(SeekFrom::Start(pos))?;
        if reader.read_exact(&mut hdr).is_err() {
            break;
        }
        let size32 = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as u64;
        let kind = &hdr[4..8];
        let (box_size, header_len) = if size32 == 1 {
            if pos.checked_add(16).is_none_or(|end| end > file_len) {
                break;
            }
            reader.read_exact(&mut ext_buf)?;
            (u64::from_be_bytes(ext_buf), 16u64)
        } else if size32 == 0 {
            (file_len - pos, 8u64)
        } else {
            (size32, 8u64)
        };
        if box_size < header_len || pos.saturating_add(box_size) > file_len {
            break;
        }
        if matches!(kind, b"ftyp" | b"moov" | b"mdat" | b"wide" | b"free" | b"skip" | b"pnot") {
            saw_valid_box = true;
        }
        if kind == b"moov" {
            let payload_len_u64 = box_size - header_len;
            if payload_len_u64 > MAX_MOOV_BYTES as u64 {
                return Err(DraftError::Probe(format!(
                    "NativeProber: moov box in '{rel_path}' exceeds {} MB safety limit",
                    MAX_MOOV_BYTES / (1024 * 1024)
                )));
            }
            let payload_len = usize::try_from(payload_len_u64).map_err(|_| {
                DraftError::Probe(format!(
                    "NativeProber: moov box in '{rel_path}' exceeds addressable memory"
                ))
            })?;
            let mut buf = vec![0u8; payload_len];
            reader.read_exact(&mut buf)?;
            moov_bytes = Some(buf);
            break;
        }
        pos += box_size;
    }

    let moov = moov_bytes.ok_or_else(|| {
        DraftError::Probe(format!(
            "NativeProber: no 'moov' atom found in '{}' (valid ISOBMFF={saw_valid_box})",
            rel_path
        ))
    })?;

    let mut mvhd_duration_sec: Option<f64> = None;
    let mut video: Option<IsoVideoInfo> = None;
    let mut total_audio_channels = 0u32;
    let mut audio_sample_rate = 0u32;
    let mut audio_codec: Option<String> = None;
    let mut audio_duration_sec: Option<f64> = None;
    let mut timecode_info: Option<IsoTimecodeInfo> = None;

    for (kind, payload) in iter_boxes(&moov) {
        if &kind == b"mvhd" {
            if let Some(dur) = parse_mvhd_duration(payload) {
                mvhd_duration_sec = Some(dur);
            }
        } else if &kind == b"trak" {
            parse_trak_box(
                payload,
                &mut video,
                &mut total_audio_channels,
                &mut audio_sample_rate,
                &mut audio_codec,
                &mut audio_duration_sec,
                &mut timecode_info,
            );
        }
    }

    let has_video = video.is_some();
    let kind = if has_video {
        MediaKind::Video
    } else if total_audio_channels > 0 {
        MediaKind::Audio
    } else {
        MediaKind::Unknown
    };

    let mut width = 0u32;
    let mut height = 0u32;
    let mut rotation_deg: Option<u16> = None;
    let mut pixel_aspect_ratio: Option<f64> = None;
    let mut fps_rational: Option<Rational> = None;
    let mut video_codec: Option<String> = None;
    let mut color_space: Option<String> = None;
    let mut is_vfr = false;
    let mut video_dur_sec: Option<f64> = None;

    if let Some(v) = video {
        width = v.width;
        height = v.height;
        if v.rotation_deg != 0 {
            rotation_deg = Some(v.rotation_deg);
        }
        if v.rotation_deg == 90 || v.rotation_deg == 270 {
            std::mem::swap(&mut width, &mut height);
        }
        pixel_aspect_ratio = v.pixel_aspect_ratio;
        fps_rational = v.fps;
        video_codec = v.codec;
        color_space = v.color_space;
        is_vfr = v.is_vfr;
        video_dur_sec = v.duration_sec;
    }

    let duration_sec = mvhd_duration_sec
        .or(video_dur_sec)
        .or(audio_duration_sec)
        .unwrap_or(0.0)
        .max(0.0);

    let effective_fps = fps_rational.unwrap_or(Rational::FPS_25);
    let duration_frames = (duration_sec * effective_fps.as_f64()).round() as i64;

    // Extract QuickTime `tmcd` starting frame by seeking to its chunk offset
    let mut start_tc: Option<String> = None;
    let mut start_tc_frame = 0i64;
    let mut has_embedded_tc = false;
    let mut metadata = BTreeMap::new();

    if let Some(tc) = timecode_info {
        if let Some(reel) = tc.reel_name {
            metadata.insert("Tape Name".into(), reel);
        }
        if let Some(off) = tc.chunk_offset
            && off.checked_add(4).is_some_and(|end| end <= file_len)
            && reader.seek(SeekFrom::Start(off)).is_ok()
        {
            let mut tc_bytes = [0u8; 4];
            if reader.read_exact(&mut tc_bytes).is_ok() {
                let raw_frame = u32::from_be_bytes(tc_bytes) as i64;
                let (scaled_frame, tc_fps) = if tc.nominal_fps > 0 && fps_rational.is_none() {
                    (raw_frame, Rational::new(tc.nominal_fps as i64, 1))
                } else if tc.nominal_fps > 0 && tc.nominal_fps as i64 != effective_fps.timebase() {
                    // HFR QuickTime files (e.g. 50fps / 59.94fps) commonly encode `tmcd` at a
                    // half-rate nominal_fps (25 / 30). Rescale into `effective_fps` frame units so
                    // `start_tc_frame` and `start_tc` match the video track timebase.
                    let num = (raw_frame as i128) * (effective_fps.timebase() as i128);
                    let den = tc.nominal_fps as i128;
                    let scaled = ((num + den / 2) / den) as i64;
                    (scaled, effective_fps)
                } else {
                    (raw_frame, effective_fps)
                };
                start_tc_frame = scaled_frame;
                start_tc = Some(format_tmcd_timecode(scaled_frame, tc_fps, tc.drop_frame));
                has_embedded_tc = true;
            }
        }
    }

    Ok(AssetEntry {
        path: normalize_rel_path(rel_path),
        absolute_path: Some(abs_path.to_string_lossy().into_owned()),
        kind,
        duration_sec: (duration_sec * 1000.0).round() / 1000.0,
        duration_frames,
        fps: fps_rational.map(|r| r.to_string()),
        width,
        height,
        pixel_aspect_ratio,
        rotation_deg,
        start_tc,
        start_tc_frame,
        has_embedded_tc,
        audio_channels: total_audio_channels,
        audio_sample_rate,
        video_codec,
        audio_codec,
        color_space,
        is_vfr,
        transcript: None,
        metadata,
    })
}

fn format_tmcd_timecode(frame: i64, fps: Rational, drop_frame: bool) -> String {
    let total_frames = frame.max(0) as i128;
    let display_fps = fps.timebase().max(1) as i128;
    let is_df = drop_frame && matches!(display_fps, 30 | 60);
    let sep = if is_df { ';' } else { ':' };
    let display_frames = if is_df {
        let drop_frames: i128 = if display_fps == 60 { 4 } else { 2 };
        let frames_per_minute = display_fps * 60;
        let frames_per_10min = 10 * frames_per_minute - 9 * drop_frames;
        let d = total_frames / frames_per_10min;
        let m = total_frames % frames_per_10min;
        let extra = if m < drop_frames {
            0
        } else {
            drop_frames * ((m - drop_frames) / (frames_per_minute - drop_frames))
        };
        total_frames + drop_frames * 9 * d + extra
    } else {
        total_frames
    };
    let frames_per_hour = 3600 * display_fps;
    let frames_per_min = 60 * display_fps;
    let hours = display_frames / frames_per_hour;
    let rem = display_frames % frames_per_hour;
    let minutes = rem / frames_per_min;
    let rem = rem % frames_per_min;
    let seconds = rem / display_fps;
    let frames = rem % display_fps;
    format!("{hours:02}{sep}{minutes:02}{sep}{seconds:02}{sep}{frames:02}")
}

fn parse_mvhd_duration(payload: &[u8]) -> Option<f64> {
    let version = *payload.first()?;
    let (timescale, duration) = match version {
        0 => {
            let ts = read_u32_be(payload, 12)?;
            let dur = read_u32_be(payload, 16)?;
            if dur == u32::MAX {
                return None;
            }
            (ts as f64, dur as f64)
        }
        1 => {
            let ts = read_u32_be(payload, 20)?;
            let dur = read_u64_be(payload, 24)?;
            if dur == u64::MAX {
                return None;
            }
            (ts as f64, dur as f64)
        }
        _ => return None,
    };
    if timescale > 0.0 && duration > 0.0 {
        Some(duration / timescale)
    } else {
        None
    }
}

fn parse_mdhd(payload: &[u8]) -> Option<(u32, u64)> {
    let version = *payload.first()?;
    match version {
        0 => {
            let ts = read_u32_be(payload, 12)?;
            let dur = read_u32_be(payload, 16)?;
            if dur == u32::MAX {
                return None;
            }
            Some((ts, dur as u64))
        }
        1 => {
            let ts = read_u32_be(payload, 20)?;
            let dur = read_u64_be(payload, 24)?;
            if dur == u64::MAX {
                return None;
            }
            Some((ts, dur))
        }
        _ => None,
    }
}

fn parse_tkhd(payload: &[u8]) -> Option<(u32, u32, u16)> {
    let version = *payload.first()?;
    let (matrix_off, dims_off) = match version {
        0 => (40usize, 76usize),
        1 => (52usize, 88usize),
        _ => return None,
    };
    if payload.len() < dims_off + 8 {
        return None;
    }
    let a = read_i32_be(payload, matrix_off)? as f64;
    let b = read_i32_be(payload, matrix_off + 4)? as f64;
    let rot = if a.abs() < 1.0 && b.abs() < 1.0 {
        0
    } else {
        let deg = b.atan2(a).to_degrees().rem_euclid(360.0);
        normalize_rotation_deg(deg.round() as i32)
    };
    let w = read_u32_be(payload, dims_off)? >> 16;
    let h = read_u32_be(payload, dims_off + 4)? >> 16;
    Some((w, h, rot))
}

fn parse_trak_box(
    trak: &[u8],
    video: &mut Option<IsoVideoInfo>,
    total_audio_channels: &mut u32,
    audio_sample_rate: &mut u32,
    audio_codec: &mut Option<String>,
    audio_duration_sec: &mut Option<f64>,
    timecode_info: &mut Option<IsoTimecodeInfo>,
) {
    let mut tkhd_info: Option<(u32, u32, u16)> = None;
    let mut mdia_bytes: Option<&[u8]> = None;

    for (ckind, cdata) in iter_boxes(trak) {
        if &ckind == b"tkhd" {
            tkhd_info = parse_tkhd(cdata);
        } else if &ckind == b"mdia" {
            mdia_bytes = Some(cdata);
        }
    }

    let Some(mdia) = mdia_bytes else {
        return;
    };

    let mut handler = [0u8; 4];
    let mut mdhd_ts = 0u32;
    let mut mdhd_dur = 0u64;
    let mut minf_bytes: Option<&[u8]> = None;

    for (mkind, mdata) in iter_boxes(mdia) {
        if &mkind == b"mdhd" {
            if let Some((ts, dur)) = parse_mdhd(mdata) {
                mdhd_ts = ts;
                mdhd_dur = dur;
            }
        } else if &mkind == b"hdlr" && mdata.len() >= 12 {
            handler.copy_from_slice(&mdata[8..12]);
        } else if &mkind == b"minf" {
            minf_bytes = Some(mdata);
        }
    }

    let Some(minf) = minf_bytes else {
        return;
    };
    let stbl = iter_boxes(minf)
        .find(|(k, _)| k == b"stbl")
        .map(|(_, d)| d);
    let Some(stbl) = stbl else {
        return;
    };

    let mut stsd_bytes: Option<&[u8]> = None;
    let mut stts_bytes: Option<&[u8]> = None;
    let mut stco_bytes: Option<&[u8]> = None;
    let mut co64_bytes: Option<&[u8]> = None;

    for (skind, sdata) in iter_boxes(stbl) {
        match &skind {
            b"stsd" => stsd_bytes = Some(sdata),
            b"stts" => stts_bytes = Some(sdata),
            b"stco" => stco_bytes = Some(sdata),
            b"co64" => co64_bytes = Some(sdata),
            _ => {}
        }
    }

    let media_dur_sec = if mdhd_ts > 0 && mdhd_dur > 0 {
        Some(mdhd_dur as f64 / mdhd_ts as f64)
    } else {
        None
    };

    match &handler {
        b"vide" if video.is_none() => {
            let mut info = IsoVideoInfo {
                duration_sec: media_dur_sec,
                ..Default::default()
            };
            if let Some((tw, th, rot)) = tkhd_info {
                info.width = tw;
                info.height = th;
                info.rotation_deg = rot;
            }
            if let Some(stsd) = stsd_bytes
                && stsd.len() > 8
                && let Some((entry_kind, entry_data)) = iter_boxes(&stsd[8..]).next()
            {
                info.codec = fourcc_to_string(&entry_kind);
                if let (Some(cw), Some(ch)) = (read_u16_be(entry_data, 24), read_u16_be(entry_data, 26))
                    && cw > 0
                    && ch > 0
                {
                    info.width = cw as u32;
                    info.height = ch as u32;
                }
                if entry_data.len() > 78 {
                    for (sub_k, sub_d) in iter_boxes(&entry_data[78..]) {
                        if &sub_k == b"pasp"
                            && let (Some(h), Some(v)) = (read_u32_be(sub_d, 0), read_u32_be(sub_d, 4))
                            && h > 0
                            && v > 0
                        {
                            let par = h as f64 / v as f64;
                            if (par - 1.0).abs() > 0.01 {
                                info.pixel_aspect_ratio = Some(par);
                            }
                        } else if &sub_k == b"colr"
                            && sub_d.len() >= 10
                            && (&sub_d[0..4] == b"nclc" || &sub_d[0..4] == b"nclx")
                            && let (Some(prim), Some(mat)) =
                                (read_u16_be(sub_d, 4), read_u16_be(sub_d, 8))
                        {
                            info.color_space = color_primaries_name(prim, mat);
                        }
                    }
                }
            }
            if let Some(stts) = stts_bytes
                && mdhd_ts > 0
                && let Some((fps, is_vfr)) = parse_stts_fps(stts, mdhd_ts)
            {
                info.fps = Some(fps);
                info.is_vfr = is_vfr;
            }
            *video = Some(info);
        }
        b"soun" => {
            let mut ainfo = IsoAudioInfo {
                duration_sec: media_dur_sec,
                ..Default::default()
            };
            if let Some(stsd) = stsd_bytes
                && stsd.len() > 8
                && let Some((entry_kind, entry_data)) = iter_boxes(&stsd[8..]).next()
            {
                if let Some(fc) = fourcc_to_string(&entry_kind) {
                    ainfo.codec = Some(normalize_isobmff_audio_codec(&fc));
                }
                // QuickTime SoundDescription v2 payload layout (after 8-byte box header):
                // [0..6] reserved, [6..8] dataRefIndex, [8..10] version(2), [10..32] legacy fields,
                // [32..40] audioSampleRate (f64 BE), [40..44] numAudioChannels (u32 BE),
                // [44..48] always7F000000, [48..52] constBitsPerChannel.
                let sound_ver = read_u16_be(entry_data, 8).unwrap_or(0);
                if sound_ver == 2 && entry_data.len() >= 44 {
                    if let Some(sr) = read_f64_be(entry_data, 32)
                        && sr.is_finite()
                        && sr > 0.0
                    {
                        ainfo.sample_rate = sr.round() as u32;
                    }
                    ainfo.channels = read_u32_be(entry_data, 40).unwrap_or(0);
                } else if entry_data.len() >= 28 {
                    ainfo.channels = read_u16_be(entry_data, 16).unwrap_or(0) as u32;
                    ainfo.sample_rate = read_u32_be(entry_data, 24).unwrap_or(0) >> 16;
                }
            }
            if ainfo.sample_rate == 0 && mdhd_ts >= 8_000 {
                ainfo.sample_rate = mdhd_ts;
            }
            if ainfo.channels == 0 {
                ainfo.channels = 2;
            }
            *total_audio_channels = total_audio_channels.saturating_add(ainfo.channels);
            if *audio_sample_rate == 0 {
                *audio_sample_rate = ainfo.sample_rate;
            }
            if audio_codec.is_none() {
                *audio_codec = ainfo.codec;
            }
            if audio_duration_sec.is_none() {
                *audio_duration_sec = ainfo.duration_sec;
            }
        }
        b"tmcd" if timecode_info.is_none() => {
            let mut tc = IsoTimecodeInfo::default();
            if let Some(stsd) = stsd_bytes
                && stsd.len() > 8
                && let Some((entry_kind, entry_data)) = iter_boxes(&stsd[8..]).next()
                && &entry_kind == b"tmcd"
                && entry_data.len() >= 25
            {
                let flags = read_u32_be(entry_data, 12).unwrap_or(0);
                tc.drop_frame = (flags & 0x01) != 0;
                tc.nominal_fps = entry_data[24];
                // Optional child `name` box inside tmcd sample entry carries reel/tape name
                if entry_data.len() > 26 {
                    for (sub_k, sub_d) in iter_boxes(&entry_data[26..]) {
                        if &sub_k == b"name" && sub_d.len() > 4 {
                            let str_len = read_u16_be(sub_d, 0).unwrap_or(0) as usize;
                            let bytes = sub_d.get(4..4 + str_len).unwrap_or(&sub_d[4..]);
                            if let Ok(s) = std::str::from_utf8(bytes) {
                                let trimmed = s.trim();
                                if !trimmed.is_empty() {
                                    tc.reel_name = Some(trimmed.to_string());
                                }
                            }
                        }
                    }
                }
            }
            if let Some(stco) = stco_bytes
                && read_u32_be(stco, 4).unwrap_or(0) >= 1
            {
                tc.chunk_offset = read_u32_be(stco, 8).map(|v| v as u64);
            } else if let Some(co64) = co64_bytes
                && read_u32_be(co64, 4).unwrap_or(0) >= 1
            {
                tc.chunk_offset = read_u64_be(co64, 8);
            }
            *timecode_info = Some(tc);
        }
        _ => {}
    }
}

fn parse_stts_fps(stts: &[u8], timescale: u32) -> Option<(Rational, bool)> {
    let entry_count = read_u32_be(stts, 4)? as usize;
    let mut total_samples: u64 = 0;
    let mut total_ticks: u64 = 0;
    let mut min_delta: Option<u32> = None;
    let mut max_delta: Option<u32> = None;

    for i in 0..entry_count {
        let Some(off) = i.checked_mul(8).and_then(|v| v.checked_add(8)) else {
            break;
        };
        let Some(count) = read_u32_be(stts, off) else {
            break;
        };
        let Some(delta) = read_u32_be(stts, off + 4) else {
            break;
        };
        if count == 0 || delta == 0 {
            continue;
        }
        total_samples = total_samples.saturating_add(count as u64);
        total_ticks = total_ticks.saturating_add((count as u64).saturating_mul(delta as u64));
        // Ignore single-frame tail/edit deltas when checking for VFR
        if count >= 2 {
            min_delta = Some(min_delta.map_or(delta, |m| m.min(delta)));
            max_delta = Some(max_delta.map_or(delta, |m| m.max(delta)));
        }
    }

    if total_samples == 0 || total_ticks == 0 {
        return None;
    }
    let avg_fps = (timescale as f64) * (total_samples as f64) / (total_ticks as f64);
    if !avg_fps.is_finite() || avg_fps <= 0.5 || avg_fps > 240.0 {
        return None;
    }
    let is_vfr = match (min_delta, max_delta) {
        (Some(mn), Some(mx)) if mn > 0 => ((mx - mn) as f64 / mn as f64) > 0.05,
        _ => false,
    };
    Some((Rational::from_fps_approx(avg_fps), is_vfr))
}

// ---------------------------------------------------------------------------
// RIFF / RF64 WAV / Broadcast WAV (BWF) seek-based prober
// ---------------------------------------------------------------------------

/// Probe any seekable WAV / RF64 / BWF stream into an [`AssetEntry`].
pub fn probe_wav_reader<R: Read + Seek>(
    reader: &mut R,
    abs_path: &Path,
    rel_path: &str,
) -> DraftResult<AssetEntry> {
    let file_len = reader.seek(SeekFrom::End(0))?;
    reader.seek(SeekFrom::Start(0))?;

    let mut riff_hdr = [0u8; 12];
    reader.read_exact(&mut riff_hdr).map_err(|e| {
        DraftError::Probe(format!("NativeProber: truncated WAV header in '{rel_path}': {e}"))
    })?;
    let is_rf64 = &riff_hdr[0..4] == b"RF64";
    if (&riff_hdr[0..4] != b"RIFF" && !is_rf64) || &riff_hdr[8..12] != b"WAVE" {
        return Err(DraftError::Probe(format!(
            "NativeProber: '{}' is not a valid RIFF/RF64 WAVE file",
            rel_path
        )));
    }

    let mut pos = 12u64;
    let mut channels = 0u32;
    let mut sample_rate = 0u32;
    let mut byte_rate = 0u32;
    let mut block_align = 0u32;
    let mut audio_format = 0u16;
    let mut data_size: Option<u64> = None;
    let mut ds64_data_size: Option<u64> = None;
    let mut bwf_time_ref: Option<u64> = None;
    let mut metadata = BTreeMap::new();

    let mut chunk_hdr = [0u8; 8];
    let mut safety = 0u32;
    while pos.checked_add(8).is_some_and(|end| end <= file_len) && safety < 4096 {
        safety += 1;
        reader.seek(SeekFrom::Start(pos))?;
        if reader.read_exact(&mut chunk_hdr).is_err() {
            break;
        }
        let chunk_id = &chunk_hdr[0..4];
        let chunk_size = u32::from_le_bytes([
            chunk_hdr[4],
            chunk_hdr[5],
            chunk_hdr[6],
            chunk_hdr[7],
        ]) as u64;
        let effective_size = if is_rf64 && chunk_id == b"data" && chunk_size == 0xFFFF_FFFF {
            ds64_data_size.unwrap_or(file_len.saturating_sub(pos + 8))
        } else {
            chunk_size
        };

        match chunk_id {
            b"ds64" if chunk_size >= 16 => {
                let mut buf = [0u8; 24];
                let to_read = (chunk_size as usize).min(buf.len());
                if reader.read_exact(&mut buf[..to_read]).is_ok() && to_read >= 16 {
                    ds64_data_size = Some(u64::from_le_bytes(buf[8..16].try_into().unwrap()));
                }
            }
            b"fmt " if chunk_size >= 16 => {
                let mut buf = [0u8; 16];
                reader.read_exact(&mut buf)?;
                audio_format = u16::from_le_bytes([buf[0], buf[1]]);
                channels = u16::from_le_bytes([buf[2], buf[3]]) as u32;
                sample_rate = u32::from_le_bytes([buf[4], buf[5], buf[6], buf[7]]);
                byte_rate = u32::from_le_bytes([buf[8], buf[9], buf[10], buf[11]]);
                block_align = u16::from_le_bytes([buf[12], buf[13]]) as u32;
            }
            b"data" => {
                data_size = Some(effective_size);
            }
            b"bext" if chunk_size >= 346 => {
                let mut buf = [0u8; 346];
                if reader.read_exact(&mut buf).is_ok() {
                    let lo = u32::from_le_bytes(buf[338..342].try_into().unwrap()) as u64;
                    let hi = u32::from_le_bytes(buf[342..346].try_into().unwrap()) as u64;
                    let samples = (hi << 32) | lo;
                    if samples > 0 {
                        bwf_time_ref = Some(samples);
                        metadata.insert("BWF TimeReference".into(), samples.to_string());
                    }
                    let desc_end = buf[0..256].iter().position(|&b| b == 0).unwrap_or(256);
                    if let Ok(desc) = std::str::from_utf8(&buf[0..desc_end]) {
                        let trimmed = desc.trim();
                        if !trimmed.is_empty() {
                            metadata.insert("Comments".into(), trimmed.to_string());
                        }
                    }
                }
            }
            _ => {}
        }

        // RIFF chunks are word-aligned (padded to even byte boundary).
        // Break cleanly on overflow or once past EOF instead of saturating to u64::MAX.
        let Some(padded) = effective_size.checked_add(effective_size & 1) else {
            break;
        };
        let Some(next_pos) = pos.checked_add(8).and_then(|p| p.checked_add(padded)) else {
            break;
        };
        if next_pos <= pos || next_pos > file_len {
            break;
        }
        pos = next_pos;
    }

    if sample_rate == 0 || channels == 0 {
        return Err(DraftError::Probe(format!(
            "NativeProber: WAV file '{rel_path}' is missing a valid 'fmt ' chunk"
        )));
    }

    let is_uncompressed_pcm = matches!(audio_format, 1 | 3 | 0xFFFE);
    let duration_sec = match data_size {
        Some(bytes) if is_uncompressed_pcm && sample_rate > 0 && block_align > 0 => {
            bytes as f64 / (sample_rate as f64 * block_align as f64)
        }
        Some(bytes) if byte_rate > 0 => bytes as f64 / byte_rate as f64,
        Some(bytes) if sample_rate > 0 && block_align > 0 => {
            bytes as f64 / (sample_rate as f64 * block_align as f64)
        }
        _ => 0.0,
    };

    let audio_codec = match audio_format {
        1 | 3 | 0xFFFE => Some("Linear PCM".to_string()),
        _ => Some(format!("wav_fmt_0x{audio_format:04x}")),
    };

    let effective_fps = Rational::FPS_25;
    let duration_frames = (duration_sec * effective_fps.as_f64()).round() as i64;

    let (start_tc, start_tc_frame, has_embedded_tc) = if let Some(samples) = bwf_time_ref {
        let sec = samples as f64 / sample_rate as f64;
        let frame = (sec * effective_fps.as_f64()).round() as i64;
        (Some(frames_to_timecode(frame, effective_fps)), frame, true)
    } else {
        (None, 0, false)
    };

    Ok(AssetEntry {
        path: normalize_rel_path(rel_path),
        absolute_path: Some(abs_path.to_string_lossy().into_owned()),
        kind: MediaKind::Audio,
        duration_sec: (duration_sec * 1000.0).round() / 1000.0,
        duration_frames,
        fps: None,
        width: 0,
        height: 0,
        pixel_aspect_ratio: None,
        rotation_deg: None,
        start_tc,
        start_tc_frame,
        has_embedded_tc,
        audio_channels: channels,
        audio_sample_rate: sample_rate,
        video_codec: None,
        audio_codec,
        color_space: None,
        is_vfr: false,
        transcript: None,
        metadata,
    })
}

// ---------------------------------------------------------------------------
// PNG & JPEG still image probers
// ---------------------------------------------------------------------------

/// Probe any seekable PNG stream into an [`AssetEntry`].
pub fn probe_png_reader<R: Read + Seek>(
    reader: &mut R,
    abs_path: &Path,
    rel_path: &str,
) -> DraftResult<AssetEntry> {
    reader.seek(SeekFrom::Start(0))?;
    let mut header = [0u8; 24];
    reader.read_exact(&mut header).map_err(|e| {
        DraftError::Probe(format!("NativeProber: truncated PNG header in '{rel_path}': {e}"))
    })?;
    let ihdr_len = u32::from_be_bytes(header[8..12].try_into().unwrap());
    if &header[0..8] != b"\x89PNG\r\n\x1a\n" || ihdr_len != 13 || &header[12..16] != b"IHDR" {
        return Err(DraftError::Probe(format!(
            "NativeProber: '{}' is not a valid PNG image",
            rel_path
        )));
    }
    let width = u32::from_be_bytes(header[16..20].try_into().unwrap());
    let height = u32::from_be_bytes(header[20..24].try_into().unwrap());
    if width == 0 || height == 0 {
        return Err(DraftError::Probe(format!(
            "NativeProber: PNG '{}' has invalid zero dimensions ({width}x{height})",
            rel_path
        )));
    }

    Ok(AssetEntry {
        path: normalize_rel_path(rel_path),
        absolute_path: Some(abs_path.to_string_lossy().into_owned()),
        kind: MediaKind::Image,
        duration_sec: 0.0,
        duration_frames: 0,
        fps: None,
        width,
        height,
        pixel_aspect_ratio: None,
        rotation_deg: None,
        start_tc: None,
        start_tc_frame: 0,
        has_embedded_tc: false,
        audio_channels: 0,
        audio_sample_rate: 0,
        video_codec: Some("png".into()),
        audio_codec: None,
        color_space: None,
        is_vfr: false,
        transcript: None,
        metadata: BTreeMap::new(),
    })
}

/// Probe any seekable JPEG stream into an [`AssetEntry`] (including EXIF orientation).
pub fn probe_jpeg_reader<R: Read + Seek>(
    reader: &mut R,
    abs_path: &Path,
    rel_path: &str,
) -> DraftResult<AssetEntry> {
    reader.seek(SeekFrom::Start(0))?;
    let mut soi = [0u8; 2];
    reader.read_exact(&mut soi).map_err(|e| {
        DraftError::Probe(format!("NativeProber: truncated JPEG header in '{rel_path}': {e}"))
    })?;
    if soi != [0xFF, 0xD8] {
        return Err(DraftError::Probe(format!(
            "NativeProber: '{}' is not a valid JPEG image",
            rel_path
        )));
    }

    let mut width = 0u32;
    let mut height = 0u32;
    let mut rotation_deg: Option<u16> = None;

    let mut safety = 0u32;
    while safety < 4096 {
        safety += 1;
        // Scan for 0xFF marker prefix
        let mut b = [0u8; 1];
        if reader.read_exact(&mut b).is_err() {
            break;
        }
        if b[0] != 0xFF {
            continue;
        }
        // Skip fill 0xFF bytes (bounded to prevent DoS on crafted files)
        let mut marker = [0u8; 1];
        loop {
            if safety >= 4096 || reader.read_exact(&mut marker).is_err() {
                marker[0] = 0xD9;
                break;
            }
            if marker[0] != 0xFF {
                break;
            }
            safety += 1;
        }
        let m = marker[0];
        if m == 0xD9 || m == 0xDA || m == 0x00 {
            // EOI / SOS (entropy-coded data starts) / stuffed zero
            break;
        }
        // Standalone markers without length
        if matches!(m, 0x01 | 0xD0..=0xD8) {
            continue;
        }
        let mut len_buf = [0u8; 2];
        if reader.read_exact(&mut len_buf).is_err() {
            break;
        }
        let seg_len = u16::from_be_bytes(len_buf) as usize;
        if seg_len < 2 {
            break;
        }
        let payload_len = seg_len - 2;

        let is_sof = matches!(
            m,
            0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF
        );
        if is_sof && payload_len >= 5 {
            let mut sof = [0u8; 5];
            reader.read_exact(&mut sof)?;
            height = u16::from_be_bytes([sof[1], sof[2]]) as u32;
            width = u16::from_be_bytes([sof[3], sof[4]]) as u32;
            break;
        } else if m == 0xE1 && rotation_deg.is_none() && (14..=65536).contains(&payload_len) {
            let mut app1 = vec![0u8; payload_len];
            if reader.read_exact(&mut app1).is_ok() {
                rotation_deg = parse_exif_orientation_deg(&app1);
            }
        } else {
            reader.seek(SeekFrom::Current(payload_len as i64))?;
        }
    }

    if width == 0 || height == 0 {
        return Err(DraftError::Probe(format!(
            "NativeProber: could not find JPEG SOF dimensions in '{rel_path}'"
        )));
    }

    if matches!(rotation_deg, Some(90 | 270)) {
        std::mem::swap(&mut width, &mut height);
    }

    Ok(AssetEntry {
        path: normalize_rel_path(rel_path),
        absolute_path: Some(abs_path.to_string_lossy().into_owned()),
        kind: MediaKind::Image,
        duration_sec: 0.0,
        duration_frames: 0,
        fps: None,
        width,
        height,
        pixel_aspect_ratio: None,
        rotation_deg,
        start_tc: None,
        start_tc_frame: 0,
        has_embedded_tc: false,
        audio_channels: 0,
        audio_sample_rate: 0,
        video_codec: Some("mjpeg".into()),
        audio_codec: None,
        color_space: None,
        is_vfr: false,
        transcript: None,
        metadata: BTreeMap::new(),
    })
}

fn parse_exif_orientation_deg(app1: &[u8]) -> Option<u16> {
    if !app1.starts_with(b"Exif\0\0") || app1.len() < 14 {
        return None;
    }
    let tiff = &app1[6..];
    let little = match &tiff[0..2] {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let u16_at = |off: usize| -> Option<u16> {
        let end = off.checked_add(2)?;
        let b: [u8; 2] = tiff.get(off..end)?.try_into().ok()?;
        Some(if little {
            u16::from_le_bytes(b)
        } else {
            u16::from_be_bytes(b)
        })
    };
    let u32_at = |off: usize| -> Option<u32> {
        let end = off.checked_add(4)?;
        let b: [u8; 4] = tiff.get(off..end)?.try_into().ok()?;
        Some(if little {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        })
    };
    if u16_at(2)? != 42 {
        return None;
    }
    let ifd0 = usize::try_from(u32_at(4)?).ok()?;
    let count = u16_at(ifd0)? as usize;
    for i in 0..count {
        let entry = ifd0.checked_add(2)?.checked_add(i.checked_mul(12)?)?;
        if u16_at(entry)? == 0x0112 {
            let orient = u16_at(entry.checked_add(8)?)?;
            return match orient {
                3 => Some(180),
                6 => Some(90),
                8 => Some(270),
                _ => None,
            };
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn box_bytes(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(8 + payload.len());
        out.extend_from_slice(&((8 + payload.len()) as u32).to_be_bytes());
        out.extend_from_slice(kind);
        out.extend_from_slice(payload);
        out
    }

    #[test]
    fn native_prober_parses_mov_video_audio_rotation_and_tmcd() {
        // Build a synthetic QuickTime MOV: 1920x1080 rotated 90° CW -> 1080x1920 @ 25fps,
        // 4s duration, 2ch 48kHz PCM, plus QuickTime `tmcd` chunk at 01:00:00:00 (90_000f).
        let ftyp = box_bytes(b"ftyp", b"qt  \x00\x00\x00\x00");
        // Place the 4-byte big-endian timecode sample right inside `mdat`!
        let mdat_payload_offset = (ftyp.len() + 8) as u32;
        let mdat = box_bytes(b"mdat", &90_000u32.to_be_bytes());

        // mvhd v0: timescale=1000, duration=4000 (4.0s)
        let mut mvhd = vec![0u8; 100];
        mvhd[12..16].copy_from_slice(&1000u32.to_be_bytes());
        mvhd[16..20].copy_from_slice(&4000u32.to_be_bytes());

        // Video trak: tkhd rotated 90° CW + 1920x1080
        let mut v_tkhd = vec![0u8; 84];
        const ONE: i32 = 1 << 16;
        v_tkhd[40..44].copy_from_slice(&0i32.to_be_bytes());
        v_tkhd[44..48].copy_from_slice(&ONE.to_be_bytes());
        v_tkhd[52..56].copy_from_slice(&(-ONE).to_be_bytes());
        v_tkhd[56..60].copy_from_slice(&0i32.to_be_bytes());
        v_tkhd[76..80].copy_from_slice(&(1920u32 << 16).to_be_bytes());
        v_tkhd[80..84].copy_from_slice(&(1080u32 << 16).to_be_bytes());

        let mut v_mdhd = vec![0u8; 24];
        v_mdhd[12..16].copy_from_slice(&25_000u32.to_be_bytes());
        v_mdhd[16..20].copy_from_slice(&100_000u32.to_be_bytes());
        let mut v_hdlr = vec![0u8; 24];
        v_hdlr[8..12].copy_from_slice(b"vide");

        let mut apcn_entry = vec![0u8; 78];
        apcn_entry[24..26].copy_from_slice(&1920u16.to_be_bytes());
        apcn_entry[26..28].copy_from_slice(&1080u16.to_be_bytes());
        // Add colr nclc bt709 child box
        let mut colr = Vec::new();
        colr.extend_from_slice(b"nclc");
        colr.extend_from_slice(&1u16.to_be_bytes());
        colr.extend_from_slice(&1u16.to_be_bytes());
        colr.extend_from_slice(&1u16.to_be_bytes());
        apcn_entry.extend_from_slice(&box_bytes(b"colr", &colr));
        let mut v_stsd = vec![0u8; 8];
        v_stsd[4..8].copy_from_slice(&1u32.to_be_bytes());
        v_stsd.extend_from_slice(&box_bytes(b"apcn", &apcn_entry));

        // stts: 100 samples * delta 1000 at timescale 25000 => 25.0 fps
        let mut v_stts = vec![0u8; 16];
        v_stts[4..8].copy_from_slice(&1u32.to_be_bytes());
        v_stts[8..12].copy_from_slice(&100u32.to_be_bytes());
        v_stts[12..16].copy_from_slice(&1000u32.to_be_bytes());

        let mut v_stbl = box_bytes(b"stsd", &v_stsd);
        v_stbl.extend_from_slice(&box_bytes(b"stts", &v_stts));
        let mut v_mdia = box_bytes(b"mdhd", &v_mdhd);
        v_mdia.extend_from_slice(&box_bytes(b"hdlr", &v_hdlr));
        v_mdia.extend_from_slice(&box_bytes(b"minf", &box_bytes(b"stbl", &v_stbl)));
        let mut v_trak = box_bytes(b"tkhd", &v_tkhd);
        v_trak.extend_from_slice(&box_bytes(b"mdia", &v_mdia));

        // Audio trak: QuickTime v2 SoundDescription (4ch, 48kHz, 24-bit PCM)
        let mut a_hdlr = vec![0u8; 24];
        a_hdlr[8..12].copy_from_slice(b"soun");
        let mut lpcm_entry = vec![0u8; 56];
        lpcm_entry[8..10].copy_from_slice(&2u16.to_be_bytes()); // version 2
        lpcm_entry[32..40].copy_from_slice(&48_000.0f64.to_be_bytes()); // audioSampleRate
        lpcm_entry[40..44].copy_from_slice(&4u32.to_be_bytes()); // numAudioChannels
        lpcm_entry[44..48].copy_from_slice(&0x7F00_0000u32.to_be_bytes()); // always7F000000
        lpcm_entry[48..52].copy_from_slice(&24u32.to_be_bytes()); // constBitsPerChannel
        let mut a_stsd = vec![0u8; 8];
        a_stsd[4..8].copy_from_slice(&1u32.to_be_bytes());
        a_stsd.extend_from_slice(&box_bytes(b"lpcm", &lpcm_entry));
        let mut a_mdia = box_bytes(b"hdlr", &a_hdlr);
        a_mdia.extend_from_slice(&box_bytes(
            b"minf",
            &box_bytes(b"stbl", &box_bytes(b"stsd", &a_stsd)),
        ));
        let a_trak = box_bytes(b"mdia", &a_mdia);

        // Timecode trak (`tmcd`) pointing to `mdat_payload_offset`
        let mut t_hdlr = vec![0u8; 24];
        t_hdlr[8..12].copy_from_slice(b"tmcd");
        let mut tmcd_entry = vec![0u8; 26];
        tmcd_entry[24] = 25;
        let mut t_stsd = vec![0u8; 8];
        t_stsd[4..8].copy_from_slice(&1u32.to_be_bytes());
        t_stsd.extend_from_slice(&box_bytes(b"tmcd", &tmcd_entry));
        let mut t_stco = vec![0u8; 12];
        t_stco[4..8].copy_from_slice(&1u32.to_be_bytes());
        t_stco[8..12].copy_from_slice(&mdat_payload_offset.to_be_bytes());
        let mut t_stbl = box_bytes(b"stsd", &t_stsd);
        t_stbl.extend_from_slice(&box_bytes(b"stco", &t_stco));
        let mut t_mdia = box_bytes(b"hdlr", &t_hdlr);
        t_mdia.extend_from_slice(&box_bytes(b"minf", &box_bytes(b"stbl", &t_stbl)));
        let t_trak = box_bytes(b"mdia", &t_mdia);

        let mut moov_payload = box_bytes(b"mvhd", &mvhd);
        moov_payload.extend_from_slice(&box_bytes(b"trak", &v_trak));
        moov_payload.extend_from_slice(&box_bytes(b"trak", &a_trak));
        moov_payload.extend_from_slice(&box_bytes(b"trak", &t_trak));

        let mut file = Vec::new();
        file.extend_from_slice(&ftyp);
        file.extend_from_slice(&mdat);
        file.extend_from_slice(&box_bytes(b"moov", &moov_payload));

        let mut cursor = Cursor::new(file);
        let entry =
            probe_isobmff_reader(&mut cursor, Path::new("/shoot/Vert.mov"), "Vert.mov").unwrap();
        assert_eq!(entry.kind, MediaKind::Video);
        assert_eq!(entry.rotation_deg, Some(90));
        assert_eq!(entry.width, 1080);
        assert_eq!(entry.height, 1920);
        assert_eq!(entry.fps.as_deref(), Some("25"));
        assert!((entry.duration_sec - 4.0).abs() < 0.01);
        assert_eq!(entry.audio_channels, 4);
        assert_eq!(entry.audio_sample_rate, 48_000);
        assert_eq!(entry.video_codec.as_deref(), Some("apcn"));
        assert_eq!(entry.audio_codec.as_deref(), Some("Linear PCM"));
        assert_eq!(entry.color_space.as_deref(), Some("bt709"));
        assert!(entry.has_embedded_tc);
        assert_eq!(entry.start_tc.as_deref(), Some("01:00:00:00"));
        assert_eq!(entry.start_tc_frame, 90_000);
        assert!(!entry.is_vfr);
    }

    #[test]
    fn native_prober_parses_bwf_wav_with_time_reference() {
        // 48kHz, 4ch, 24-bit PCM (block_align = 12), 2.5s = 120_000 frames = 1_440_000 bytes
        let mut fmt = [0u8; 16];
        fmt[0..2].copy_from_slice(&1u16.to_le_bytes()); // PCM
        fmt[2..4].copy_from_slice(&4u16.to_le_bytes()); // 4ch
        fmt[4..8].copy_from_slice(&48_000u32.to_le_bytes());
        fmt[8..12].copy_from_slice(&(48_000u32 * 12).to_le_bytes());
        fmt[12..14].copy_from_slice(&12u16.to_le_bytes());
        fmt[14..16].copy_from_slice(&24u16.to_le_bytes());

        // BWF bext with TimeReference = 1 hour @ 48kHz = 172_800_000 samples
        let mut bext = vec![0u8; 346];
        bext[0..10].copy_from_slice(b"Zoom F8n\0\0");
        let tr: u64 = 172_800_000;
        bext[338..342].copy_from_slice(&(tr as u32).to_le_bytes());
        bext[342..346].copy_from_slice(&((tr >> 32) as u32).to_le_bytes());

        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&0u32.to_le_bytes()); // size placeholder
        wav.extend_from_slice(b"WAVE");
        wav.extend_from_slice(b"fmt ");
        wav.extend_from_slice(&(fmt.len() as u32).to_le_bytes());
        wav.extend_from_slice(&fmt);
        wav.extend_from_slice(b"bext");
        wav.extend_from_slice(&(bext.len() as u32).to_le_bytes());
        wav.extend_from_slice(&bext);
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&1_440_000u32.to_le_bytes());
        // Don't even need the 1.44 MB payload in the buffer since we only inspect headers!
        let mut cursor = Cursor::new(wav);
        let entry =
            probe_wav_reader(&mut cursor, Path::new("/shoot/Zoom.wav"), "Zoom.wav").unwrap();
        assert_eq!(entry.kind, MediaKind::Audio);
        assert_eq!(entry.audio_channels, 4);
        assert_eq!(entry.audio_sample_rate, 48_000);
        assert_eq!(entry.audio_codec.as_deref(), Some("Linear PCM"));
        assert!((entry.duration_sec - 2.5).abs() < 0.01);
        assert!(entry.has_embedded_tc);
        assert_eq!(entry.start_tc.as_deref(), Some("01:00:00:00"));
        assert_eq!(entry.metadata.get("Comments").map(String::as_str), Some("Zoom F8n"));
    }

    #[test]
    fn native_prober_parses_png_and_jpeg_with_exif_rotation() {
        // Minimal PNG header
        let mut png = Vec::new();
        png.extend_from_slice(b"\x89PNG\r\n\x1a\n");
        png.extend_from_slice(&13u32.to_be_bytes());
        png.extend_from_slice(b"IHDR");
        png.extend_from_slice(&3840u32.to_be_bytes());
        png.extend_from_slice(&2160u32.to_be_bytes());
        let mut cur = Cursor::new(png);
        let entry = probe_png_reader(&mut cur, Path::new("/shoot/Card.png"), "Card.png").unwrap();
        assert_eq!(entry.kind, MediaKind::Image);
        assert_eq!((entry.width, entry.height), (3840, 2160));
        assert_eq!(entry.video_codec.as_deref(), Some("png"));

        // Minimal JPEG with EXIF Orientation=6 (90° CW) and coded 4000x3000 -> display 3000x4000
        let mut exif = Vec::new();
        exif.extend_from_slice(b"Exif\0\0");
        exif.extend_from_slice(b"MM"); // big-endian TIFF
        exif.extend_from_slice(&42u16.to_be_bytes());
        exif.extend_from_slice(&8u32.to_be_bytes()); // IFD0 offset
        exif.extend_from_slice(&1u16.to_be_bytes()); // 1 entry
        exif.extend_from_slice(&0x0112u16.to_be_bytes()); // Orientation tag
        exif.extend_from_slice(&3u16.to_be_bytes()); // SHORT
        exif.extend_from_slice(&1u32.to_be_bytes()); // count
        exif.extend_from_slice(&6u16.to_be_bytes()); // value = 6 (90° CW)
        exif.extend_from_slice(&0u16.to_be_bytes()); // padding

        let mut jpg = Vec::new();
        jpg.extend_from_slice(&[0xFF, 0xD8]); // SOI
        jpg.extend_from_slice(&[0xFF, 0xE1]); // APP1
        jpg.extend_from_slice(&((exif.len() + 2) as u16).to_be_bytes());
        jpg.extend_from_slice(&exif);
        jpg.extend_from_slice(&[0xFF, 0xC0]); // SOF0
        jpg.extend_from_slice(&11u16.to_be_bytes());
        jpg.push(8); // precision
        jpg.extend_from_slice(&3000u16.to_be_bytes()); // height
        jpg.extend_from_slice(&4000u16.to_be_bytes()); // width
        jpg.extend_from_slice(&[3, 1, 0x11, 0]);
        jpg.extend_from_slice(&[0xFF, 0xD9]); // EOI

        let mut jcur = Cursor::new(jpg);
        let jentry =
            probe_jpeg_reader(&mut jcur, Path::new("/shoot/Photo.jpg"), "Photo.jpg").unwrap();
        assert_eq!(jentry.kind, MediaKind::Image);
        assert_eq!(jentry.rotation_deg, Some(90));
        assert_eq!((jentry.width, jentry.height), (3000, 4000));
        assert_eq!(jentry.video_codec.as_deref(), Some("mjpeg"));
    }

    #[test]
    fn probe_wav_reader_handles_rf64_overflow_data_size_without_panicking() {
        // Minimal RF64 WAV with ds64 reporting data_size = u64::MAX - 8, followed by fmt + data(0xFFFFFFFF).
        let mut wav = Vec::new();
        wav.extend_from_slice(b"RF64");
        wav.extend_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
        wav.extend_from_slice(b"WAVE");
        // ds64 chunk (24 bytes payload: riff_size, data_size, sample_count)
        wav.extend_from_slice(b"ds64");
        wav.extend_from_slice(&24u32.to_le_bytes());
        wav.extend_from_slice(&100u64.to_le_bytes());
        wav.extend_from_slice(&(u64::MAX - 8).to_le_bytes());
        wav.extend_from_slice(&0u64.to_le_bytes());
        // fmt chunk (16 bytes)
        wav.extend_from_slice(b"fmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
        wav.extend_from_slice(&2u16.to_le_bytes()); // stereo
        wav.extend_from_slice(&48_000u32.to_le_bytes()); // sample rate
        wav.extend_from_slice(&192_000u32.to_le_bytes()); // byte rate
        wav.extend_from_slice(&4u16.to_le_bytes()); // block align
        wav.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
        // data chunk with RF64 0xFFFFFFFF sentinel
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&0xFFFF_FFFFu32.to_le_bytes());

        let mut cur = Cursor::new(wav);
        let entry =
            probe_wav_reader(&mut cur, Path::new("/shoot/Crafted.wav"), "Crafted.wav").unwrap();
        assert_eq!(entry.audio_sample_rate, 48_000);
        assert_eq!(entry.audio_channels, 2);
    }

    #[test]
    fn native_mov_prober_rescales_hfr_tmcd_and_ffprobe_mode_disables_fallback() {
        // Helper to wrap big-endian MP4/MOV box
        fn mk_box(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
            let mut b = Vec::with_capacity(8 + payload.len());
            b.extend_from_slice(&((8 + payload.len()) as u32).to_be_bytes());
            b.extend_from_slice(kind);
            b.extend_from_slice(payload);
            b
        }

        // mvhd v0: timescale=1000, duration=4000 (4.0s)
        let mut mvhd_p = vec![0u8; 24];
        mvhd_p[12..16].copy_from_slice(&1000u32.to_be_bytes());
        mvhd_p[16..20].copy_from_slice(&4000u32.to_be_bytes());
        let mvhd = mk_box(b"mvhd", &mvhd_p);

        // Video track: 50fps (mdhd timescale=50, duration=200, stts count=200 delta=1)
        let mut v_mdhd_p = vec![0u8; 24];
        v_mdhd_p[12..16].copy_from_slice(&50u32.to_be_bytes());
        v_mdhd_p[16..20].copy_from_slice(&200u32.to_be_bytes());
        let mut v_hdlr_p = vec![0u8; 16];
        v_hdlr_p[8..12].copy_from_slice(b"vide");
        let mut v_stts_p = vec![0u8; 16];
        v_stts_p[4..8].copy_from_slice(&1u32.to_be_bytes());
        v_stts_p[8..12].copy_from_slice(&200u32.to_be_bytes());
        v_stts_p[12..16].copy_from_slice(&1u32.to_be_bytes());
        let mut v_stbl_p = Vec::new();
        v_stbl_p.extend_from_slice(&mk_box(b"stts", &v_stts_p));
        let mut v_minf_p = Vec::new();
        v_minf_p.extend_from_slice(&mk_box(b"stbl", &v_stbl_p));
        let mut v_mdia_p = Vec::new();
        v_mdia_p.extend_from_slice(&mk_box(b"mdhd", &v_mdhd_p));
        v_mdia_p.extend_from_slice(&mk_box(b"hdlr", &v_hdlr_p));
        v_mdia_p.extend_from_slice(&mk_box(b"minf", &v_minf_p));
        let v_trak = mk_box(b"trak", &mk_box(b"mdia", &v_mdia_p));

        // Timecode track: nominal_fps = 25, chunk offset pointing to raw_frame = 90_000 (01:00:00:00@25)
        let tc_data_offset = 16u32; // inside mdat right after 8-byte ftyp + 8-byte mdat header
        let mut t_hdlr_p = vec![0u8; 16];
        t_hdlr_p[8..12].copy_from_slice(b"tmcd");
        // stsd v0 with 1 tmcd sample entry (flags=0, timescale=25, frame_dur=1, num_frames=25)
        let mut tmcd_entry = vec![0u8; 34];
        let tmcd_len = tmcd_entry.len() as u32;
        tmcd_entry[0..4].copy_from_slice(&tmcd_len.to_be_bytes());
        tmcd_entry[4..8].copy_from_slice(b"tmcd");
        tmcd_entry[20..24].copy_from_slice(&0u32.to_be_bytes()); // flags (non-drop)
        tmcd_entry[24..28].copy_from_slice(&25u32.to_be_bytes()); // timescale
        tmcd_entry[28..32].copy_from_slice(&1u32.to_be_bytes()); // frame_dur
        tmcd_entry[32] = 25; // nominal_fps = 25!
        let mut t_stsd_p = vec![0u8; 8];
        t_stsd_p[4..8].copy_from_slice(&1u32.to_be_bytes());
        t_stsd_p.extend_from_slice(&tmcd_entry);
        let mut t_stco_p = vec![0u8; 12];
        t_stco_p[4..8].copy_from_slice(&1u32.to_be_bytes());
        t_stco_p[8..12].copy_from_slice(&tc_data_offset.to_be_bytes());
        let mut t_stbl_p = Vec::new();
        t_stbl_p.extend_from_slice(&mk_box(b"stsd", &t_stsd_p));
        t_stbl_p.extend_from_slice(&mk_box(b"stco", &t_stco_p));
        let mut t_mdia_p = Vec::new();
        t_mdia_p.extend_from_slice(&mk_box(b"hdlr", &t_hdlr_p));
        t_mdia_p.extend_from_slice(&mk_box(b"minf", &mk_box(b"stbl", &t_stbl_p)));
        let t_trak = mk_box(b"trak", &mk_box(b"mdia", &t_mdia_p));

        let mut moov_p = Vec::new();
        moov_p.extend_from_slice(&mvhd);
        moov_p.extend_from_slice(&v_trak);
        moov_p.extend_from_slice(&t_trak);
        let moov = mk_box(b"moov", &moov_p);

        let mut mov = Vec::new();
        mov.extend_from_slice(&mk_box(b"ftyp", b""));
        mov.extend_from_slice(&mk_box(b"mdat", &90_000u32.to_be_bytes()));
        mov.extend_from_slice(&moov);

        let mut cur = Cursor::new(mov);
        let entry = probe_isobmff_reader(&mut cur, Path::new("/shoot/HFR50.mov"), "HFR50.mov").unwrap();
        assert_eq!(entry.fps.as_deref(), Some("50"));
        assert_eq!(entry.start_tc.as_deref(), Some("01:00:00:00"));
        assert_eq!(
            entry.start_tc_frame, 180_000,
            "25fps tmcd frame 90000 on 50fps video must rescale to 180000"
        );
    }
}

use crate::error::{DraftError, DraftResult};
use nle_core::{MediaKind, Rational, frames_to_timecode, timecode_to_frames};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Normalized media file entry produced by `nle-convert scan` or on-the-fly probing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AssetEntry {
    /// Path relative to `media_root` using forward slashes (e.g. `"CamA/A001.mov"`).
    pub path: String,
    /// Absolute filesystem path on disk.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub absolute_path: Option<String>,
    pub kind: MediaKind,
    pub duration_sec: f64,
    #[serde(default)]
    pub duration_frames: i64,
    /// Exact rational frame rate string (e.g. `"24000/1001"`, `"25"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fps: Option<String>,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pixel_aspect_ratio: Option<f64>,
    /// Container display rotation in clockwise degrees (`0`, `90`, `180`, `270`).
    /// `width` and `height` always store post-rotation display dimensions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation_deg: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_tc: Option<String>,
    #[serde(default)]
    pub start_tc_frame: i64,
    #[serde(default)]
    pub has_embedded_tc: bool,
    #[serde(default)]
    pub audio_channels: u32,
    #[serde(default)]
    pub audio_sample_rate: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video_codec: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_codec: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_space: Option<String>,
    #[serde(default)]
    pub is_vfr: bool,
    /// Auto-discovered paired transcript relative path (`.srt` or Whisper `.json`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transcript: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub metadata: BTreeMap<String, String>,
}

impl AssetEntry {
    pub fn parsed_fps(&self) -> Option<Rational> {
        let raw = self.fps.as_deref()?;
        parse_rational_str(raw)
    }

    pub fn resolved_absolute_path(&self, media_root: &Path) -> PathBuf {
        if let Some(abs) = &self.absolute_path {
            let p = PathBuf::from(abs);
            if p.is_absolute() {
                return p;
            }
        }
        let rel = PathBuf::from(&self.path);
        if rel.is_absolute() {
            rel
        } else {
            media_root.join(rel)
        }
    }
}

/// Hint group of 2+ assets whose embedded timecode spans overlap (candidate multicam sync set).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimecodeSyncGroup {
    pub group_id: String,
    pub start_tc: String,
    pub end_tc: String,
    pub assets: Vec<String>,
}

/// Machine-readable inventory of a media folder produced by `nle-convert scan`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MediaManifest {
    pub schema_version: u32,
    pub media_root: String,
    pub assets: Vec<AssetEntry>,
    /// Unpaired `.srt` / Whisper `.json` transcript files discovered under `media_root`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unpaired_transcripts: Vec<String>,
    /// Candidate multicam groups detected from overlapping embedded SMPTE timecodes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub timecode_sync_groups: Vec<TimecodeSyncGroup>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

impl MediaManifest {
    pub fn find_asset(&self, query: &str) -> Option<&AssetEntry> {
        let norm = normalize_rel_path(query);
        self.assets
            .iter()
            .find(|a| normalize_rel_path(&a.path) == norm)
            .or_else(|| {
                // Fallback: match case-insensitively on relative path
                self.assets
                    .iter()
                    .find(|a| normalize_rel_path(&a.path).eq_ignore_ascii_case(&norm))
            })
            .or_else(|| {
                // Fallback: match unique filename if caller omitted subdirectory
                let matches: Vec<&AssetEntry> = self
                    .assets
                    .iter()
                    .filter(|a| {
                        Path::new(&a.path)
                            .file_name()
                            .and_then(|s| s.to_str())
                            .is_some_and(|n| n.eq_ignore_ascii_case(&norm))
                    })
                    .collect();
                if matches.len() == 1 {
                    Some(matches[0])
                } else {
                    None
                }
            })
    }
}

/// Pluggable media metadata prober trait (`ffprobe` today, native Rust container prober optional later).
pub trait MediaProber: Send + Sync {
    fn probe(&self, abs_path: &Path, rel_path: &str) -> DraftResult<AssetEntry>;
}

/// Production prober backed by `ffprobe` (`-print_format json -show_format -show_streams`).
#[derive(Debug, Clone)]
pub struct FfprobeProber {
    pub binary: PathBuf,
}

impl Default for FfprobeProber {
    fn default() -> Self {
        Self {
            binary: PathBuf::from("ffprobe"),
        }
    }
}

impl FfprobeProber {
    pub fn check_available(&self) -> DraftResult<()> {
        let out = Command::new(&self.binary).arg("-version").output();
        match out {
            Ok(o) if o.status.success() => Ok(()),
            Ok(o) => Err(DraftError::Probe(format!(
                "'{}' exited with status {}: {}",
                self.binary.display(),
                o.status,
                String::from_utf8_lossy(&o.stderr).trim()
            ))),
            Err(e) => Err(DraftError::Probe(format!(
                "Could not run '{}' ({e}). Install FFmpeg/ffprobe and ensure it is on PATH.",
                self.binary.display()
            ))),
        }
    }
}

/// Format a local filesystem path for `ffprobe -i` with an explicit `file:` prefix so FFmpeg
/// never confuses relative paths containing colons, leading `file:`, or literal `"-"` for another
/// protocol or stdin.
fn ffprobe_file_input_arg(abs_path: &Path) -> std::ffi::OsString {
    let mut arg = std::ffi::OsString::from("file:");
    arg.push(abs_path.as_os_str());
    arg
}

impl MediaProber for FfprobeProber {
    fn probe(&self, abs_path: &Path, rel_path: &str) -> DraftResult<AssetEntry> {
        const FFPROBE_TIMEOUT: Duration = Duration::from_secs(30);
        const MAX_FFPROBE_OUTPUT: usize = 16 * 1024 * 1024;

        let mut child = Command::new(&self.binary)
            .args([
                "-v",
                "error",
                "-protocol_whitelist",
                "file",
                "-print_format",
                "json",
                "-show_format",
                "-show_streams",
                "-i",
            ])
            .arg(ffprobe_file_input_arg(abs_path))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| {
                DraftError::Probe(format!(
                    "Failed to invoke '{}' on '{}': {e}",
                    self.binary.display(),
                    abs_path.display()
                ))
            })?;

        let stdout_handle = child.stdout.take().map(|mut out| {
            std::thread::spawn(move || {
                nle_core::read_to_end_bounded(&mut out, MAX_FFPROBE_OUTPUT, "ffprobe stdout")
            })
        });
        let stderr_handle = child.stderr.take().map(|mut err| {
            std::thread::spawn(move || {
                nle_core::read_to_end_bounded(&mut err, MAX_FFPROBE_OUTPUT, "ffprobe stderr")
            })
        });

        let deadline = Instant::now() + FFPROBE_TIMEOUT;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => {
                    if Instant::now() >= deadline {
                        let _ = child.kill();
                        let _ = child.wait();
                        if let Some(h) = stdout_handle {
                            let _ = h.join();
                        }
                        if let Some(h) = stderr_handle {
                            let _ = h.join();
                        }
                        return Err(DraftError::Probe(format!(
                            "ffprobe timed out after {}s on '{}'",
                            FFPROBE_TIMEOUT.as_secs(),
                            abs_path.display()
                        )));
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(e) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(DraftError::Probe(format!(
                        "Failed waiting for '{}' on '{}': {e}",
                        self.binary.display(),
                        abs_path.display()
                    )));
                }
            }
        };

        let stdout = stdout_handle
            .map(|h| h.join().unwrap_or_else(|_| Ok(Vec::new())))
            .transpose()
            .map_err(|e| {
                DraftError::Probe(format!(
                    "Failed reading ffprobe stdout on '{}': {e}",
                    abs_path.display()
                ))
            })?
            .unwrap_or_default();
        let stderr = stderr_handle
            .map(|h| h.join().unwrap_or_else(|_| Ok(Vec::new())))
            .transpose()
            .unwrap_or_default()
            .unwrap_or_default();

        if !status.success() {
            let stderr_text = String::from_utf8_lossy(&stderr);
            return Err(DraftError::Probe(format!(
                "ffprobe failed on '{}': {}",
                abs_path.display(),
                stderr_text.trim()
            )));
        }

        let json_str = String::from_utf8_lossy(&stdout);
        parse_ffprobe_json(&json_str, abs_path, rel_path)
    }
}

/// Parse `ffprobe -print_format json -show_format -show_streams` output into an `AssetEntry`.
pub fn parse_ffprobe_json(
    json_str: &str,
    abs_path: &Path,
    rel_path: &str,
) -> DraftResult<AssetEntry> {
    let root: serde_json::Value = serde_json::from_str(json_str)
        .map_err(|e| DraftError::Probe(format!("Invalid ffprobe JSON for '{rel_path}': {e}")))?;

    let streams = root
        .get("streams")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let format = root.get("format");

    let ext = abs_path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let is_image_ext = is_image_extension(&ext);

    let video_stream = streams.iter().find(|s| {
        s.get("codec_type").and_then(|v| v.as_str()) == Some("video")
            && s.get("disposition")
                .and_then(|d| d.get("attached_pic"))
                .and_then(|v| v.as_i64())
                .unwrap_or(0)
                == 0
    });
    let audio_streams: Vec<&serde_json::Value> = streams
        .iter()
        .filter(|s| s.get("codec_type").and_then(|v| v.as_str()) == Some("audio"))
        .collect();

    let kind = if is_image_ext {
        MediaKind::Image
    } else if let Some(vs) = video_stream {
        let nb_frames = vs
            .get("nb_frames")
            .and_then(|v| v.as_str())
            .and_then(|s| s.parse::<u64>().ok());
        let codec_name = vs
            .get("codec_name")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if matches!(codec_name, "png" | "mjpeg" | "bmp" | "tiff" | "webp" | "exr")
            && nb_frames == Some(1)
            && audio_streams.is_empty()
        {
            MediaKind::Image
        } else {
            MediaKind::Video
        }
    } else if !audio_streams.is_empty() {
        MediaKind::Audio
    } else {
        MediaKind::Unknown
    };

    let mut width = 0u32;
    let mut height = 0u32;
    let mut fps_rational: Option<Rational> = None;
    let mut pixel_aspect_ratio: Option<f64> = None;
    let mut rotation_deg: Option<u16> = None;
    let mut video_codec: Option<String> = None;
    let mut color_space: Option<String> = None;
    let mut is_vfr = false;

    if let Some(vs) = video_stream {
        width = vs
            .get("width")
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as u32;
        height = vs
            .get("height")
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as u32;

        // Account for display rotation (90/270 deg mobile clips); prefer QuickTime/MP4 tkhd
        // clockwise probe when available on disk so orientation matches Premiere/Resolve/FCP.
        let probed_rot = nle_core::probe_mov_mp4_rotation(&abs_path.to_string_lossy());
        let ff_rot = extract_stream_rotation(vs);
        let eff_rot = probed_rot.unwrap_or_else(|| nle_core::normalize_rotation_deg(ff_rot as i32));
        if eff_rot != 0 {
            rotation_deg = Some(eff_rot);
        }
        if eff_rot == 90 || eff_rot == 270 {
            std::mem::swap(&mut width, &mut height);
        }

        if let Some(sar) = vs.get("sample_aspect_ratio").and_then(|v| v.as_str())
            && let Some((n, d)) = sar.split_once(':')
            && let (Ok(num), Ok(den)) = (n.parse::<f64>(), d.parse::<f64>())
            && num > 0.0
            && den > 0.0
            && ((num / den) - 1.0).abs() > 0.01
        {
            pixel_aspect_ratio = Some(num / den);
        }

        if kind == MediaKind::Video {
            let r_fps = vs
                .get("r_frame_rate")
                .and_then(|v| v.as_str())
                .and_then(parse_rational_str);
            let avg_fps = vs
                .get("avg_frame_rate")
                .and_then(|v| v.as_str())
                .and_then(parse_rational_str);

            // Detect VFR if avg_frame_rate and r_frame_rate diverge noticeably
            if let (Some(rf), Some(af)) = (r_fps, avg_fps) {
                let diff = (rf.as_f64() - af.as_f64()).abs();
                if diff > 0.15 && af.as_f64() > 1.0 && rf.as_f64() <= 240.0 {
                    is_vfr = true;
                }
            }
            fps_rational = avg_fps
                .filter(|r| r.as_f64() > 0.5 && r.as_f64() <= 240.0)
                .or_else(|| r_fps.filter(|r| r.as_f64() > 0.5 && r.as_f64() <= 240.0))
                .map(|r| Rational::from_fps_approx(r.as_f64()));
        }

        video_codec = vs
            .get("codec_tag_string")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty() && !s.starts_with('[') && *s != "0x0000")
            .or_else(|| vs.get("codec_name").and_then(|v| v.as_str()))
            .map(str::to_string);

        color_space = vs
            .get("color_space")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty() && *s != "unknown")
            .map(str::to_string);
    }

    let mut audio_channels = 0u32;
    let mut audio_sample_rate = 0u32;
    let mut audio_codec: Option<String> = None;
    for a_s in &audio_streams {
        let ch = a_s
            .get("channels")
            .and_then(|v| v.as_u64())
            .map(|n| u32::try_from(n).unwrap_or(u32::MAX))
            .unwrap_or(0);
        audio_channels = audio_channels.saturating_add(ch);
        if audio_sample_rate == 0 {
            audio_sample_rate = a_s
                .get("sample_rate")
                .and_then(|v| v.as_str().and_then(|s| s.parse::<u32>().ok()).or_else(|| v.as_u64().map(|n| n as u32)))
                .unwrap_or(0);
        }
        if audio_codec.is_none() {
            audio_codec = a_s
                .get("codec_name")
                .and_then(|v| v.as_str())
                .map(normalize_audio_codec);
        }
    }

    let duration_sec = if kind == MediaKind::Image {
        0.0
    } else {
        format
            .and_then(|f| f.get("duration"))
            .and_then(parse_json_f64)
            .or_else(|| {
                video_stream
                    .and_then(|s| s.get("duration"))
                    .and_then(parse_json_f64)
            })
            .or_else(|| {
                audio_streams
                    .first()
                    .and_then(|s| s.get("duration"))
                    .and_then(parse_json_f64)
            })
            .unwrap_or(0.0)
            .max(0.0)
    };

    let effective_fps = fps_rational.unwrap_or(Rational::FPS_25);
    let duration_frames = if kind == MediaKind::Image {
        0
    } else {
        (duration_sec * effective_fps.as_f64()).round() as i64
    };

    // Extract embedded SMPTE timecode from stream/format tags or BWF time_reference
    let mut raw_tc = extract_tag_ci(video_stream, "timecode")
        .or_else(|| {
            streams
                .iter()
                .filter(|s| s.get("codec_type").and_then(|v| v.as_str()) == Some("data"))
                .find_map(|s| extract_tag_ci(Some(s), "timecode"))
        })
        .or_else(|| extract_tag_ci(format, "timecode"));

    let parsed_tc_frame = raw_tc
        .as_deref()
        .and_then(|tc| timecode_to_frames(tc, effective_fps));
    let mut has_embedded_tc = parsed_tc_frame.is_some();
    let mut start_tc_frame = parsed_tc_frame.unwrap_or(0);

    // BWF WAV `time_reference` (samples since midnight) for Zoom / Sound Devices recorders
    let mut bwf_time_ref: Option<u64> = None;
    if raw_tc.is_none()
        && audio_sample_rate > 0
        && let Some(tr_str) = extract_tag_ci(format, "time_reference")
        && let Ok(samples) = tr_str.trim().parse::<u64>()
        && samples > 0
    {
        bwf_time_ref = Some(samples);
        let sec = samples as f64 / audio_sample_rate as f64;
        start_tc_frame = (sec * effective_fps.as_f64()).round() as i64;
        raw_tc = Some(frames_to_timecode(start_tc_frame, effective_fps));
        has_embedded_tc = true;
    }

    let mut metadata = BTreeMap::new();
    if let Some(samples) = bwf_time_ref {
        metadata.insert("BWF TimeReference".into(), samples.to_string());
    }
    if let Some(reel) = extract_tag_ci(video_stream, "reel_name")
        .or_else(|| extract_tag_ci(format, "reel_name"))
    {
        metadata.insert("Tape Name".into(), reel);
    }
    if let Some(comment) = extract_tag_ci(format, "comment") {
        metadata.insert("Comments".into(), comment);
    }
    if let Some(creation) = extract_tag_ci(format, "creation_time") {
        metadata.insert("Creation Time".into(), creation);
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
        start_tc: raw_tc,
        start_tc_frame,
        has_embedded_tc,
        audio_channels,
        audio_sample_rate,
        video_codec,
        audio_codec,
        color_space,
        is_vfr,
        transcript: None,
        metadata,
    })
}

fn extract_stream_rotation(stream: &serde_json::Value) -> i64 {
    if let Some(rot) = extract_tag_ci(Some(stream), "rotate")
        && let Ok(deg) = rot.trim().parse::<i64>()
    {
        return deg.rem_euclid(360);
    }
    if let Some(side_data) = stream.get("side_data_list").and_then(|v| v.as_array()) {
        for sd in side_data {
            // FFmpeg `av_display_rotation_get` reports counter-clockwise degrees
            // (e.g. `-90` for a 90° clockwise portrait clip). Convert to clockwise.
            if let Some(deg) = sd
                .get("rotation")
                .and_then(|v| v.as_f64())
                .filter(|d| d.is_finite())
            {
                return (-deg.round() as i64).rem_euclid(360);
            }
        }
    }
    0
}

fn extract_tag_ci(obj: Option<&serde_json::Value>, key: &str) -> Option<String> {
    let tags = obj?.get("tags")?.as_object()?;
    for (k, v) in tags {
        if k.eq_ignore_ascii_case(key)
            && let Some(s) = v.as_str()
            && !s.trim().is_empty()
        {
            return Some(s.trim().to_string());
        }
    }
    None
}

fn parse_json_f64(v: &serde_json::Value) -> Option<f64> {
    v.as_f64()
        .or_else(|| v.as_str().and_then(|s| s.trim().parse::<f64>().ok()))
        .filter(|n| n.is_finite())
}

fn normalize_audio_codec(raw: &str) -> String {
    let low = raw.to_ascii_lowercase();
    if low.starts_with("pcm_") {
        "Linear PCM".into()
    } else if low == "aac" {
        "AAC".into()
    } else if low == "mp3" {
        "MP3".into()
    } else if low == "flac" {
        "FLAC".into()
    } else if low == "alac" {
        "ALAC".into()
    } else if low == "opus" {
        "Opus".into()
    } else {
        raw.to_string()
    }
}

pub fn parse_rational_str(raw: &str) -> Option<Rational> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "0/0" || trimmed == "0/1" {
        return None;
    }
    if let Some((n, d)) = trimmed.split_once('/') {
        let num: i64 = n.trim().parse().ok()?;
        let den: i64 = d.trim().parse().ok()?;
        if num <= 0 || den <= 0 {
            return None;
        }
        return Some(Rational::new(num, den));
    }
    let f: f64 = trimmed.parse().ok()?;
    if !f.is_finite() || f <= 0.0 {
        return None;
    }
    Some(Rational::from_fps_approx(f))
}

#[derive(Debug, Clone)]
pub struct ScanOptions {
    pub recursive: bool,
    pub include_hidden: bool,
    pub extensions: Option<BTreeSet<String>>,
    pub max_threads: usize,
}

impl Default for ScanOptions {
    fn default() -> Self {
        Self {
            recursive: true,
            include_hidden: false,
            extensions: None,
            max_threads: 8,
        }
    }
}

/// Scan a media directory, probe all media files in parallel, pair sidecar `.srt` / Whisper `.json`
/// transcripts, and detect overlapping timecode sync groups.
pub fn scan_media_folder(
    root: &Path,
    prober: &dyn MediaProber,
    options: &ScanOptions,
) -> DraftResult<MediaManifest> {
    let canon_root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    if !canon_root.is_dir() {
        return Err(DraftError::Other(format!(
            "Media root '{}' is not a directory",
            canon_root.display()
        )));
    }

    let mut media_files: Vec<(PathBuf, String)> = Vec::new();
    let mut transcript_files: Vec<(PathBuf, String)> = Vec::new();
    let mut scan_warnings: Vec<String> = Vec::new();
    collect_files(
        &canon_root,
        &canon_root,
        options,
        &mut media_files,
        &mut transcript_files,
        &mut scan_warnings,
    )?;

    media_files.sort_by(|a, b| a.1.cmp(&b.1));
    transcript_files.sort_by(|a, b| a.1.cmp(&b.1));

    // Probe files in parallel using scoped threads (capped to prevent thread/process exhaustion)
    const MAX_SCAN_THREADS: usize = 32;
    let worker_count = options
        .max_threads
        .clamp(1, MAX_SCAN_THREADS)
        .min(media_files.len().max(1));
    let mut probed: Vec<(usize, Result<AssetEntry, String>)> = Vec::with_capacity(media_files.len());

    let probe_safe = |abs: &Path, rel: &str| -> Result<AssetEntry, String> {
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| prober.probe(abs, rel))) {
            Ok(Ok(asset)) => Ok(asset),
            Ok(Err(e)) => Err(e.to_string()),
            Err(payload) => {
                let msg = payload
                    .downcast_ref::<&str>()
                    .copied()
                    .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
                    .unwrap_or("unknown panic");
                Err(format!("Media prober panicked on '{rel}': {msg}"))
            }
        }
    };

    if worker_count <= 1 || media_files.len() <= 2 {
        for (idx, (abs, rel)) in media_files.iter().enumerate() {
            let res = probe_safe(abs, rel);
            probed.push((idx, res));
        }
    } else {
        let next_idx = std::sync::atomic::AtomicUsize::new(0);
        let results = std::sync::Mutex::new(Vec::with_capacity(media_files.len()));
        std::thread::scope(|s| {
            for _ in 0..worker_count {
                s.spawn(|| loop {
                    let i = next_idx.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if i >= media_files.len() {
                        break;
                    }
                    let (abs, rel) = &media_files[i];
                    let res = probe_safe(abs, rel);
                    results
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .push((i, res));
                });
            }
        });
        probed = results.into_inner().unwrap_or_else(|e| e.into_inner());
        probed.sort_by_key(|(i, _)| *i);
    }

    let mut assets = Vec::new();
    let mut warnings = scan_warnings;
    for (_, res) in probed {
        match res {
            Ok(asset) => assets.push(asset),
            Err(err) => warnings.push(err),
        }
    }

    // Pair sidecar .srt and Whisper .json transcripts with matching assets
    let mut used_transcripts: BTreeSet<String> = BTreeSet::new();
    pair_transcripts(&mut assets, &transcript_files, &mut used_transcripts);

    let unpaired_transcripts: Vec<String> = transcript_files
        .into_iter()
        .map(|(_, rel)| rel)
        .filter(|rel| !used_transcripts.contains(rel))
        .collect();

    let timecode_sync_groups = detect_timecode_sync_groups(&assets);

    Ok(MediaManifest {
        schema_version: 1,
        media_root: canon_root.to_string_lossy().into_owned(),
        assets,
        unpaired_transcripts,
        timecode_sync_groups,
        warnings,
    })
}

fn collect_files(
    root: &Path,
    dir: &Path,
    options: &ScanOptions,
    media_files: &mut Vec<(PathBuf, String)>,
    transcript_files: &mut Vec<(PathBuf, String)>,
    warnings: &mut Vec<String>,
) -> DraftResult<()> {
    let rd = match std::fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) if dir == root => return Err(e.into()),
        Err(e) => {
            warnings.push(format!("Skipped unreadable directory '{}': {e}", dir.display()));
            return Ok(());
        }
    };
    let mut entries = Vec::new();
    for item in rd {
        match item {
            Ok(entry) => entries.push(entry),
            Err(e) => warnings.push(format!(
                "Skipped unreadable directory entry in '{}': {e}",
                dir.display()
            )),
        }
    }
    entries.sort_by_key(|e| e.file_name());

    for entry in entries {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if !options.include_hidden && name_str.starts_with('.') {
            continue;
        }
        let path = entry.path();
        let ft = match entry.file_type() {
            Ok(ft) => ft,
            Err(e) => {
                warnings.push(format!("Skipped unreadable path '{}': {e}", path.display()));
                continue;
            }
        };
        if ft.is_dir() {
            if options.recursive {
                // Skip macOS bundle packages like .fcpbundle or .app
                let lower = name_str.to_ascii_lowercase();
                if lower.ends_with(".fcpbundle") || lower.ends_with(".app") {
                    continue;
                }
                collect_files(root, &path, options, media_files, transcript_files, warnings)?;
            }
            continue;
        }
        if !ft.is_file() {
            continue;
        }
        let rel = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();

        if ext == "srt" {
            transcript_files.push((path, rel));
            continue;
        }
        if ext == "json" && is_likely_whisper_json(&path) {
            transcript_files.push((path, rel));
            continue;
        }

        let matches_media = match &options.extensions {
            Some(allowed) => allowed.contains(&ext),
            None => is_supported_media_extension(&ext),
        };
        if matches_media {
            media_files.push((path, rel));
        }
    }
    Ok(())
}

fn is_likely_whisper_json(path: &Path) -> bool {
    let fname = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if fname.ends_with(".whisper.json") {
        return true;
    }
    // Lightweight sniff: parse only if file <= 20 MB and contains whisper keys
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if meta.len() > 20 * 1024 * 1024 {
        return false;
    }
    let Ok(raw) = std::fs::read_to_string(path) else {
        return false;
    };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return false;
    };
    val.get("segments").and_then(|v| v.as_array()).is_some()
        || val.get("transcription").and_then(|v| v.as_array()).is_some()
}

fn pair_transcripts(
    assets: &mut [AssetEntry],
    transcripts: &[(PathBuf, String)],
    used: &mut BTreeSet<String>,
) {
    // Prefer Whisper JSON over .srt when both exist for the same stem
    let mut by_dir_stem: BTreeMap<(String, String), Vec<&str>> = BTreeMap::new();
    let mut by_stem: BTreeMap<String, Vec<&str>> = BTreeMap::new();

    for (_, rel) in transcripts {
        let p = Path::new(rel);
        let dir = p
            .parent()
            .map(|d| d.to_string_lossy().replace('\\', "/"))
            .unwrap_or_default();
        let stem = transcript_stem(rel);
        by_dir_stem
            .entry((dir, stem.clone()))
            .or_default()
            .push(rel.as_str());
        by_stem.entry(stem).or_default().push(rel.as_str());
    }

    let pick_best = |candidates: &[&str]| -> Option<String> {
        candidates
            .iter()
            .find(|c| c.to_ascii_lowercase().ends_with(".json"))
            .or_else(|| candidates.first())
            .map(|s| (*s).to_string())
    };

    // Pass 1: Exact same folder + stem
    for asset in assets.iter_mut() {
        let p = Path::new(&asset.path);
        let dir = p
            .parent()
            .map(|d| d.to_string_lossy().replace('\\', "/"))
            .unwrap_or_default();
        let stem = p
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if stem.is_empty() {
            continue;
        }
        if let Some(cands) = by_dir_stem.get(&(dir, stem))
            && let Some(best) = pick_best(cands)
        {
            used.insert(best.clone());
            asset.transcript = Some(best);
        }
    }

    // Pass 2: Unique unused stem match anywhere in folder tree (e.g. Transcripts/A001.whisper.json).
    // Only pair when both the remaining unmatched assets with this stem and the remaining unused
    // transcript folder for this stem are unambiguous.
    let mut unmatched_stem_counts: BTreeMap<String, usize> = BTreeMap::new();
    for asset in assets.iter() {
        if asset.transcript.is_some() {
            continue;
        }
        let stem = Path::new(&asset.path)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if !stem.is_empty() {
            *unmatched_stem_counts.entry(stem).or_insert(0) += 1;
        }
    }

    for asset in assets.iter_mut() {
        if asset.transcript.is_some() {
            continue;
        }
        let stem = Path::new(&asset.path)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if stem.is_empty() || unmatched_stem_counts.get(&stem).copied().unwrap_or(0) != 1 {
            continue;
        }
        if let Some(cands) = by_stem.get(&stem) {
            let unused: Vec<&str> = cands
                .iter()
                .copied()
                .filter(|c| !used.contains(*c))
                .collect();
            let distinct_dirs: BTreeSet<String> = unused
                .iter()
                .map(|rel| {
                    Path::new(rel)
                        .parent()
                        .map(|d| d.to_string_lossy().replace('\\', "/"))
                        .unwrap_or_default()
                })
                .collect();
            if distinct_dirs.len() == 1
                && let Some(best) = pick_best(&unused)
            {
                used.insert(best.clone());
                asset.transcript = Some(best);
            }
        }
    }
}

fn transcript_stem(rel: &str) -> String {
    let fname = Path::new(rel)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    for suffix in [".whisper.json", ".json", ".srt"] {
        if let Some(base) = fname.strip_suffix(suffix) {
            return base.to_string();
        }
    }
    fname
}

/// Group assets with embedded SMPTE timecodes whose intervals overlap (multicam hint).
pub fn detect_timecode_sync_groups(assets: &[AssetEntry]) -> Vec<TimecodeSyncGroup> {
    struct Span<'a> {
        path: &'a str,
        start_sec: f64,
        end_sec: f64,
        fps: Rational,
    }

    let mut spans: Vec<Span<'_>> = assets
        .iter()
        .filter(|a| a.has_embedded_tc && a.duration_sec > 0.0)
        .map(|a| {
            let fps = a.parsed_fps().unwrap_or(Rational::FPS_25);
            let start_sec = a.start_tc_frame as f64 / fps.as_f64();
            Span {
                path: a.path.as_str(),
                start_sec,
                end_sec: start_sec + a.duration_sec,
                fps,
            }
        })
        .collect();

    spans.sort_by(|a, b| {
        a.start_sec
            .partial_cmp(&b.start_sec)
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    let mut groups = Vec::new();
    let mut cur_paths: Vec<String> = Vec::new();
    let mut cur_start = 0.0f64;
    let mut cur_end = 0.0f64;
    let mut cur_fps = Rational::FPS_25;

    for sp in spans {
        if cur_paths.is_empty() {
            cur_paths.push(sp.path.to_string());
            cur_start = sp.start_sec;
            cur_end = sp.end_sec;
            cur_fps = sp.fps;
        } else if sp.start_sec < cur_end {
            cur_paths.push(sp.path.to_string());
            cur_end = cur_end.max(sp.end_sec);
        } else {
            if cur_paths.len() >= 2 {
                let idx = groups.len() + 1;
                groups.push(TimecodeSyncGroup {
                    group_id: format!("tc-group-{idx}"),
                    start_tc: frames_to_timecode((cur_start * cur_fps.as_f64()).round() as i64, cur_fps),
                    end_tc: frames_to_timecode((cur_end * cur_fps.as_f64()).round() as i64, cur_fps),
                    assets: std::mem::take(&mut cur_paths),
                });
            } else {
                cur_paths.clear();
            }
            cur_paths.push(sp.path.to_string());
            cur_start = sp.start_sec;
            cur_end = sp.end_sec;
            cur_fps = sp.fps;
        }
    }
    if cur_paths.len() >= 2 {
        let idx = groups.len() + 1;
        groups.push(TimecodeSyncGroup {
            group_id: format!("tc-group-{idx}"),
            start_tc: frames_to_timecode((cur_start * cur_fps.as_f64()).round() as i64, cur_fps),
            end_tc: frames_to_timecode((cur_end * cur_fps.as_f64()).round() as i64, cur_fps),
            assets: cur_paths,
        });
    }

    groups
}

pub fn normalize_rel_path(p: &str) -> String {
    let s = p.trim().replace('\\', "/");
    s.trim_start_matches("./").to_string()
}

pub fn is_image_extension(ext: &str) -> bool {
    matches!(
        ext,
        "png" | "jpg" | "jpeg" | "tif" | "tiff" | "bmp" | "webp" | "psd" | "exr" | "dpx" | "heic"
    )
}

pub fn is_supported_media_extension(ext: &str) -> bool {
    is_image_extension(ext)
        || matches!(
            ext,
            "mov"
                | "mp4"
                | "m4v"
                | "mxf"
                | "mkv"
                | "avi"
                | "webm"
                | "mts"
                | "m2ts"
                | "mpg"
                | "mpeg"
                | "r3d"
                | "braw"
                | "crm"
                | "ari"
                | "wav"
                | "aif"
                | "aiff"
                | "mp3"
                | "m4a"
                | "aac"
                | "flac"
                | "ogg"
                | "opus"
                | "bwf"
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ffprobe_video_and_bwf_audio_json() {
        let video_json = r#"{
            "streams": [
                {
                    "codec_type": "video",
                    "codec_name": "prores",
                    "codec_tag_string": "apcn",
                    "width": 3840,
                    "height": 2160,
                    "r_frame_rate": "24000/1001",
                    "avg_frame_rate": "24000/1001",
                    "sample_aspect_ratio": "1:1",
                    "color_space": "bt709",
                    "tags": { "timecode": "01:00:10:00", "reel_name": "A001" }
                },
                {
                    "codec_type": "audio",
                    "codec_name": "pcm_s24le",
                    "channels": 2,
                    "sample_rate": "48000"
                }
            ],
            "format": {
                "duration": "120.120"
            }
        }"#;
        let entry =
            parse_ffprobe_json(video_json, Path::new("/shoot/CamA/A001.mov"), "CamA/A001.mov")
                .unwrap();
        assert_eq!(entry.kind, MediaKind::Video);
        assert_eq!(entry.width, 3840);
        assert_eq!(entry.height, 2160);
        assert_eq!(entry.fps.as_deref(), Some("24000/1001"));
        assert_eq!(entry.audio_channels, 2);
        assert_eq!(entry.audio_sample_rate, 48000);
        assert_eq!(entry.video_codec.as_deref(), Some("apcn"));
        assert_eq!(entry.audio_codec.as_deref(), Some("Linear PCM"));
        assert!(entry.has_embedded_tc);
        assert_eq!(entry.start_tc.as_deref(), Some("01:00:10:00"));
        assert_eq!(entry.start_tc_frame, 86_640);
        assert!(!entry.is_vfr);

        // BWF WAV with time_reference at 1 hour @ 48kHz = 172_800_000 samples
        let wav_json = r#"{
            "streams": [
                {
                    "codec_type": "audio",
                    "codec_name": "pcm_s24le",
                    "channels": 4,
                    "sample_rate": "48000"
                }
            ],
            "format": {
                "duration": "150.0",
                "tags": { "time_reference": "172800000" }
            }
        }"#;
        let wav = parse_ffprobe_json(
            wav_json,
            Path::new("/shoot/Audio/Zoom.wav"),
            "Audio/Zoom.wav",
        )
        .unwrap();
        assert_eq!(wav.kind, MediaKind::Audio);
        assert_eq!(wav.audio_channels, 4);
        assert!(wav.has_embedded_tc);
        assert_eq!(wav.start_tc.as_deref(), Some("01:00:00:00"));
    }

    #[test]
    fn detects_overlapping_timecode_sync_groups() {
        let mk = |path: &str, tc_frame: i64, dur: f64| AssetEntry {
            path: path.into(),
            absolute_path: None,
            kind: MediaKind::Video,
            duration_sec: dur,
            duration_frames: (dur * 25.0) as i64,
            fps: Some("25".into()),
            width: 1920,
            height: 1080,
            pixel_aspect_ratio: None,
            rotation_deg: None,
            start_tc: Some(frames_to_timecode(tc_frame, Rational::FPS_25)),
            start_tc_frame: tc_frame,
            has_embedded_tc: true,
            audio_channels: 2,
            audio_sample_rate: 48000,
            video_codec: None,
            audio_codec: None,
            color_space: None,
            is_vfr: false,
            transcript: None,
            metadata: BTreeMap::new(),
        };
        let assets = vec![
            mk("CamA.mov", 90_000, 60.0),      // 01:00:00:00 .. 01:01:00:00
            mk("CamB.mov", 90_125, 55.0),      // 01:00:05:00 .. 01:01:00:00
            mk("Audio.wav", 89_875, 70.0),     // 00:59:55:00 .. 01:01:05:00
            mk("LaterClip.mov", 180_000, 10.0), // 02:00:00:00 .. 02:00:10:00
        ];
        let groups = detect_timecode_sync_groups(&assets);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].assets.len(), 3);
    }

    #[test]
    fn extract_stream_rotation_inverts_display_matrix_ccw_to_cw_and_prefixes_ffprobe_file_arg() {
        let s_neg90 = serde_json::json!({
            "side_data_list": [{ "side_data_type": "Display Matrix", "rotation": -90 }]
        });
        assert_eq!(extract_stream_rotation(&s_neg90), 90);

        let s_pos90_float = serde_json::json!({
            "side_data_list": [{ "side_data_type": "Display Matrix", "rotation": 90.0 }]
        });
        assert_eq!(extract_stream_rotation(&s_pos90_float), 270);

        let s_180 = serde_json::json!({
            "side_data_list": [{ "side_data_type": "Display Matrix", "rotation": -180.0 }]
        });
        assert_eq!(extract_stream_rotation(&s_180), 180);

        // `file:` prefix protects relative paths with colons or `-`
        assert_eq!(
            ffprobe_file_input_arg(Path::new("2026-01-01_12:00.mov")),
            std::ffi::OsString::from("file:2026-01-01_12:00.mov")
        );
        assert_eq!(
            ffprobe_file_input_arg(Path::new("-")),
            std::ffi::OsString::from("file:-")
        );
    }

    #[test]
    fn scan_media_dir_catches_worker_prober_panic_as_warning() {
        struct PanickingProber;
        impl MediaProber for PanickingProber {
            fn probe(&self, _abs: &Path, rel: &str) -> DraftResult<AssetEntry> {
                if rel.contains("bad") {
                    panic!("simulated prober crash");
                }
                Ok(AssetEntry {
                    path: rel.to_string(),
                    absolute_path: None,
                    kind: MediaKind::Video,
                    duration_sec: 10.0,
                    duration_frames: 250,
                    fps: Some("25".into()),
                    width: 1920,
                    height: 1080,
                    pixel_aspect_ratio: None,
                    rotation_deg: None,
                    start_tc: None,
                    start_tc_frame: 0,
                    has_embedded_tc: false,
                    audio_channels: 2,
                    audio_sample_rate: 48_000,
                    video_codec: None,
                    audio_codec: None,
                    color_space: None,
                    is_vfr: false,
                    transcript: None,
                    metadata: BTreeMap::new(),
                })
            }
        }

        let dir = std::env::temp_dir().join(format!(
            "nle_draft_panic_probe_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["good1.mov", "bad.mov", "good2.mov", "good3.mov"] {
            std::fs::write(dir.join(name), b"stub").unwrap();
        }

        let opts = ScanOptions {
            max_threads: 4,
            ..Default::default()
        };
        let manifest = scan_media_folder(&dir, &PanickingProber, &opts).unwrap();
        let _ = std::fs::remove_dir_all(&dir);

        assert_eq!(manifest.assets.len(), 3);
        assert_eq!(manifest.warnings.len(), 1);
        assert!(manifest.warnings[0].contains("simulated prober crash"));
    }
}

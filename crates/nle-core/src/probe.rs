use crate::url::file_url_to_path;
use std::cell::RefCell;
use std::path::{Path, PathBuf};

thread_local! {
    /// Optional thread-scoped allowlist of canonical root directories for opportunistic local media
    /// probing (`probe_mov_mp4_rotation`, Resolve MXF header sniffing, `.nleproject` auto-relink).
    /// `None` means unrestricted (CLI / GUI default); `Some(roots)` restricts opportunistic probes
    /// strictly to canonicalized paths inside one of `roots` (used by sandboxed `nle-mcp`).
    static LOCAL_MEDIA_PROBE_ROOTS: RefCell<Option<Vec<PathBuf>>> = const { RefCell::new(None) };
}

/// Execute `f` with opportunistic local media probing restricted to `roots` on the current thread.
/// Restores the previous scope even if `f` panics.
pub fn with_local_media_probe_roots<R>(roots: Vec<PathBuf>, f: impl FnOnce() -> R) -> R {
    struct ResetGuard(Option<Vec<PathBuf>>);
    impl Drop for ResetGuard {
        fn drop(&mut self) {
            LOCAL_MEDIA_PROBE_ROOTS.with(|cell| {
                *cell.borrow_mut() = self.0.take();
            });
        }
    }
    let prev = LOCAL_MEDIA_PROBE_ROOTS.with(|cell| cell.borrow_mut().replace(roots));
    let _guard = ResetGuard(prev);
    f()
}

/// Returns `true` if opportunistic local filesystem probing/auto-relinking of `path` is permitted
/// in the current thread's probe-root scope.
pub fn local_media_probe_allowed(path: &Path) -> bool {
    LOCAL_MEDIA_PROBE_ROOTS.with(|cell| {
        let borrow = cell.borrow();
        let Some(roots) = borrow.as_ref() else {
            return true;
        };
        if roots.is_empty() {
            return false;
        }
        let Ok(canon) = std::fs::canonicalize(path) else {
            return false;
        };
        roots.iter().any(|root| canon.starts_with(root))
    })
}

/// Physical audio stream layout probed directly from a local media container header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContainerAudioProbe {
    /// Channel count of each physical audio stream in container order (e.g. `[1, 1, 1, 1]` for
    /// 4 discrete mono tracks in a QuickTime `.mov`, `[2]` for stereo `.mp4`, `[1]` for mono `.wav`).
    pub stream_channels: Vec<u32>,
    /// Sample rate in Hz (e.g. `48000`), if detected.
    pub sample_rate: Option<u32>,
    /// Canonical audio codec label (`"Linear PCM"`, `"AAC"`, `"AC3"`, `"MP3"`, `"FLAC"`), if detected.
    pub codec_name: Option<String>,
    /// Bits per sample (e.g. `16`, `24`, `32`), if detected.
    pub bit_depth: Option<u32>,
}

fn normalize_local_probe_path(path: &str) -> Option<String> {
    let fs_path = file_url_to_path(path);
    if fs_path.is_empty() {
        return None;
    }
    // Avoid opening FIFOs, device nodes, or UNC shares (`\\server\share`) from untrusted project metadata.
    if fs_path.starts_with("\\\\") || fs_path.starts_with("//") {
        return None;
    }
    if !local_media_probe_allowed(Path::new(&fs_path)) {
        return None;
    }
    let meta = std::fs::metadata(&fs_path).ok()?;
    if !meta.is_file() {
        return None;
    }
    Some(fs_path)
}

/// Best-effort pure-Rust probe of a local media file's physical audio stream layout, sample rate,
/// and codec (`MOV`/`MP4`/`M4A`, `WAV`/`RF64`, `AIFF`/`AIFC`, `FLAC`).
///
/// Uses `Seek` to skip `mdat` payloads so multi-gigabyte media files are inspected in microseconds
/// without spawning external binaries.
pub fn probe_local_audio_layout(path: &str) -> Option<ContainerAudioProbe> {
    let fs_path = normalize_local_probe_path(path)?;
    let ext = Path::new(&fs_path)
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())?;
    let mut file = std::fs::File::open(&fs_path).ok()?;
    match ext.as_str() {
        "mov" | "mp4" | "m4v" | "m4a" | "qt" | "3gp" | "3g2" => {
            parse_mov_mp4_audio_from_reader(&mut file)
        }
        "wav" | "bwf" | "rf64" => parse_wav_audio_from_reader(&mut file),
        "aif" | "aiff" | "aifc" => parse_aiff_audio_from_reader(&mut file),
        "flac" => parse_flac_audio_from_reader(&mut file),
        _ => None,
    }
}

fn read_isobmff_moov<R: std::io::Read + std::io::Seek>(reader: &mut R) -> Option<Vec<u8>> {
    use std::io::SeekFrom;
    let file_len = reader.seek(SeekFrom::End(0)).ok()?;
    reader.seek(SeekFrom::Start(0)).ok()?;

    let mut pos = 0u64;
    let mut hdr = [0u8; 8];
    let mut ext_buf = [0u8; 8];
    let mut safety = 0u32;
    while pos + 8 <= file_len && safety < 4096 {
        safety += 1;
        reader.seek(SeekFrom::Start(pos)).ok()?;
        reader.read_exact(&mut hdr).ok()?;
        let size32 = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as u64;
        let kind = &hdr[4..8];
        let (box_size, header_len) = if size32 == 1 {
            if pos + 16 > file_len {
                break;
            }
            reader.read_exact(&mut ext_buf).ok()?;
            (u64::from_be_bytes(ext_buf), 16u64)
        } else if size32 == 0 {
            (file_len - pos, 8u64)
        } else {
            (size32, 8u64)
        };
        if box_size < header_len || pos.saturating_add(box_size) > file_len {
            break;
        }
        if kind == b"moov" {
            let payload_len_u64 = box_size - header_len;
            if payload_len_u64 > 64 * 1024 * 1024 {
                return None;
            }
            let payload_len = usize::try_from(payload_len_u64).ok()?;
            let mut buf = vec![0u8; payload_len];
            reader.read_exact(&mut buf).ok()?;
            return Some(buf);
        }
        pos += box_size;
    }
    None
}

/// Parse physical audio stream channel counts, sample rate, and codec from any seekable
/// QuickTime / MP4 stream.
pub fn parse_mov_mp4_audio_from_reader<R: std::io::Read + std::io::Seek>(
    reader: &mut R,
) -> Option<ContainerAudioProbe> {
    let moov = read_isobmff_moov(reader)?;
    let mut stream_channels = Vec::new();
    let mut sample_rate: Option<u32> = None;
    let mut codec_name: Option<String> = None;
    let mut bit_depth: Option<u32> = None;

    for (kind, trak) in iter_isobmff_children(&moov) {
        if &kind != b"trak" {
            continue;
        }
        let Some((_, mdia)) = iter_isobmff_children(trak).find(|(k, _)| k == b"mdia") else {
            continue;
        };
        let is_sound = iter_isobmff_children(mdia)
            .any(|(k, d)| &k == b"hdlr" && d.len() >= 12 && &d[8..12] == b"soun");
        if !is_sound {
            continue;
        }
        let Some((_, minf)) = iter_isobmff_children(mdia).find(|(k, _)| k == b"minf") else {
            continue;
        };
        let Some((_, stbl)) = iter_isobmff_children(minf).find(|(k, _)| k == b"stbl") else {
            continue;
        };
        let Some((_, stsd)) = iter_isobmff_children(stbl).find(|(k, _)| k == b"stsd") else {
            continue;
        };
        // stsd FullBox: [ver+flags: 4][entry_count: 4][entries...]
        if stsd.len() < 16 {
            continue;
        }
        if let Some((fourcc, entry)) = iter_isobmff_children(&stsd[8..]).next() {
            // AudioSampleEntry body (after 8-byte box header):
            // [reserved: 6][data_ref_idx: 2][version: 2][rev: 2][vendor: 4] = 16 bytes
            // v0/v1: [channelcount: u16 @16][samplesize: u16 @18][comp: 2][pkt: 2][samplerate 16.16: u32 @24]
            // v2:    [always3: 2 @16][always16: 2 @18][...-2: 2][0: 2][0x10000: 4][sizeOfStruct: 4 @28]
            //        [audioSampleRate: f64be @32][numAudioChannels: u32be @40][7f000000: 4 @44][bitsPerChannel: u32be @48]
            if entry.len() < 28 {
                continue;
            }
            let version = u16::from_be_bytes([entry[8], entry[9]]);
            let (ch, sr, bd) = if version == 2 && entry.len() >= 52 {
                let sr_f = f64::from_be_bytes(entry[32..40].try_into().ok()?);
                let sr_u = if sr_f.is_finite() && (8000.0..=384_000.0).contains(&sr_f) {
                    Some(sr_f.round() as u32)
                } else {
                    None
                };
                let ch_u = u32::from_be_bytes(entry[40..44].try_into().ok()?).clamp(1, 32);
                let bd_u = u32::from_be_bytes(entry[48..52].try_into().ok()?);
                (ch_u, sr_u, (bd_u > 0 && bd_u <= 64).then_some(bd_u))
            } else {
                let ch_u = u16::from_be_bytes([entry[16], entry[17]]) as u32;
                let bd_u = u16::from_be_bytes([entry[18], entry[19]]) as u32;
                let sr_fixed = u32::from_be_bytes([entry[24], entry[25], entry[26], entry[27]]);
                let sr_u = sr_fixed >> 16;
                (
                    ch_u.clamp(1, 32),
                    (8000..=384_000).contains(&sr_u).then_some(sr_u),
                    (bd_u > 0 && bd_u <= 64).then_some(bd_u),
                )
            };
            stream_channels.push(ch);
            if sample_rate.is_none() {
                sample_rate = sr;
            }
            if bit_depth.is_none() {
                bit_depth = bd;
            }
            if codec_name.is_none() {
                codec_name = match &fourcc {
                    b"lpcm" | b"sowt" | b"twos" | b"in24" | b"in32" | b"fl32" | b"fl64"
                    | b"raw " => Some("Linear PCM".to_string()),
                    b"mp4a" => Some("AAC".to_string()),
                    b"ac-3" | b"ec-3" => Some("AC3".to_string()),
                    b".mp3" => Some("MP3".to_string()),
                    b"fLaC" => Some("FLAC".to_string()),
                    _ => None,
                };
            }
        }
    }

    if stream_channels.is_empty() {
        return None;
    }
    Some(ContainerAudioProbe {
        stream_channels,
        sample_rate,
        codec_name,
        bit_depth,
    })
}

/// Parse channel count, sample rate, and bit depth from any seekable WAV / BWF / RF64 stream.
pub fn parse_wav_audio_from_reader<R: std::io::Read + std::io::Seek>(
    reader: &mut R,
) -> Option<ContainerAudioProbe> {
    use std::io::SeekFrom;
    let file_len = reader.seek(SeekFrom::End(0)).ok()?;
    reader.seek(SeekFrom::Start(0)).ok()?;
    let mut riff = [0u8; 12];
    reader.read_exact(&mut riff).ok()?;
    if (&riff[0..4] != b"RIFF" && &riff[0..4] != b"RF64") || &riff[8..12] != b"WAVE" {
        return None;
    }
    let mut pos = 12u64;
    let mut hdr = [0u8; 8];
    let mut safety = 0u32;
    while pos + 8 <= file_len && safety < 256 {
        safety += 1;
        reader.seek(SeekFrom::Start(pos)).ok()?;
        reader.read_exact(&mut hdr).ok()?;
        let cid = &hdr[0..4];
        let csize = u32::from_le_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]) as u64;
        if cid == b"fmt " && csize >= 16 {
            let mut fmt = [0u8; 16];
            reader.read_exact(&mut fmt).ok()?;
            let fmt_tag = u16::from_le_bytes([fmt[0], fmt[1]]);
            let ch = u16::from_le_bytes([fmt[2], fmt[3]]) as u32;
            let sr = u32::from_le_bytes([fmt[4], fmt[5], fmt[6], fmt[7]]);
            let bps = u16::from_le_bytes([fmt[14], fmt[15]]) as u32;
            if ch == 0 || ch > 32 {
                return None;
            }
            let codec = match fmt_tag {
                1 | 3 | 0xFFFE => Some("Linear PCM".to_string()),
                _ => None,
            };
            return Some(ContainerAudioProbe {
                stream_channels: vec![ch],
                sample_rate: (8000..=384_000).contains(&sr).then_some(sr),
                codec_name: codec,
                bit_depth: (bps > 0 && bps <= 64).then_some(bps),
            });
        }
        // RIFF chunks are word-aligned (padded to even byte boundary).
        pos = pos.checked_add(8)?.checked_add(csize + (csize & 1))?;
    }
    None
}

fn parse_aiff_audio_from_reader<R: std::io::Read + std::io::Seek>(
    reader: &mut R,
) -> Option<ContainerAudioProbe> {
    use std::io::SeekFrom;
    let file_len = reader.seek(SeekFrom::End(0)).ok()?;
    reader.seek(SeekFrom::Start(0)).ok()?;
    let mut form = [0u8; 12];
    reader.read_exact(&mut form).ok()?;
    if &form[0..4] != b"FORM" || (&form[8..12] != b"AIFF" && &form[8..12] != b"AIFC") {
        return None;
    }
    let mut pos = 12u64;
    let mut hdr = [0u8; 8];
    let mut safety = 0u32;
    while pos + 8 <= file_len && safety < 256 {
        safety += 1;
        reader.seek(SeekFrom::Start(pos)).ok()?;
        reader.read_exact(&mut hdr).ok()?;
        let cid = &hdr[0..4];
        let csize = u32::from_be_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]) as u64;
        if cid == b"COMM" && csize >= 18 {
            let mut comm = [0u8; 18];
            reader.read_exact(&mut comm).ok()?;
            let ch = u16::from_be_bytes([comm[0], comm[1]]) as u32;
            let bps = u16::from_be_bytes([comm[6], comm[7]]) as u32;
            // Decode 80-bit IEEE 754 extended sample rate (bytes 8..18).
            let exp = (u16::from_be_bytes([comm[8], comm[9]]) & 0x7FFF) as i32 - 16383;
            let mant = u64::from_be_bytes(comm[10..18].try_into().ok()?);
            let sr = if (0..=30).contains(&exp) && mant != 0 {
                let val = (mant >> (63 - exp)) as u32;
                (8000..=384_000).contains(&val).then_some(val)
            } else {
                None
            };
            if ch == 0 || ch > 32 {
                return None;
            }
            return Some(ContainerAudioProbe {
                stream_channels: vec![ch],
                sample_rate: sr,
                codec_name: Some("Linear PCM".to_string()),
                bit_depth: (bps > 0 && bps <= 64).then_some(bps),
            });
        }
        pos = pos.checked_add(8)?.checked_add(csize + (csize & 1))?;
    }
    None
}

fn parse_flac_audio_from_reader<R: std::io::Read + std::io::Seek>(
    reader: &mut R,
) -> Option<ContainerAudioProbe> {
    use std::io::SeekFrom;
    reader.seek(SeekFrom::Start(0)).ok()?;
    let mut buf = [0u8; 42];
    reader.read_exact(&mut buf).ok()?;
    if &buf[0..4] != b"fLaC" || (buf[4] & 0x7F) != 0 {
        return None;
    }
    // STREAMINFO bytes 18..22 (offset +8 -> buf[18..22]):
    // 20-bit sample rate | 3-bit (channels - 1) | 5-bit (bps - 1) | 4-bit total_samples_hi
    let packed = u32::from_be_bytes([buf[18], buf[19], buf[20], buf[21]]);
    let sr = packed >> 12;
    let ch = ((packed >> 9) & 0x7) + 1;
    let bps = ((packed >> 4) & 0x1F) + 1;
    Some(ContainerAudioProbe {
        stream_channels: vec![ch],
        sample_rate: (8000..=384_000).contains(&sr).then_some(sr),
        codec_name: Some("FLAC".to_string()),
        bit_depth: Some(bps),
    })
}

/// Best-effort probe of a QuickTime / MP4 / ISOBMFF file's video track `tkhd` display matrix
/// rotation in clockwise degrees (`0`, `90`, `180`, `270`).
///
/// Uses `Seek` to skip `mdat` payloads so multi-gigabyte media files are inspected in microseconds.
/// Returns `None` if the path is not a QuickTime/MP4 container, does not exist on disk, cannot be
/// opened, or contains no video `tkhd` matrix.
pub fn probe_mov_mp4_rotation(path: &str) -> Option<u16> {
    let fs_path = normalize_local_probe_path(path)?;
    let ext = Path::new(&fs_path)
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())?;
    if !matches!(ext.as_str(), "mov" | "mp4" | "m4v" | "qt" | "3gp" | "3g2") {
        return None;
    }
    let mut file = std::fs::File::open(&fs_path).ok()?;
    parse_mov_mp4_rotation_from_reader(&mut file)
}

/// Parse the primary video track's `tkhd` display rotation (`0`, `90`, `180`, `270` degrees CW)
/// from any seekable QuickTime / MP4 stream.
pub fn parse_mov_mp4_rotation_from_reader<R: std::io::Read + std::io::Seek>(
    reader: &mut R,
) -> Option<u16> {
    let moov = read_isobmff_moov(reader)?;
    parse_moov_video_rotation(&moov)
}

fn iter_isobmff_children(data: &[u8]) -> impl Iterator<Item = ([u8; 4], &[u8])> {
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

fn parse_moov_video_rotation(moov: &[u8]) -> Option<u16> {
    for (kind, trak) in iter_isobmff_children(moov) {
        if &kind != b"trak" {
            continue;
        }
        let mut is_video = false;
        let mut tkhd_payload: Option<&[u8]> = None;
        for (ckind, cdata) in iter_isobmff_children(trak) {
            if &ckind == b"tkhd" {
                tkhd_payload = Some(cdata);
            } else if &ckind == b"mdia" {
                for (mkind, mdata) in iter_isobmff_children(cdata) {
                    // FullBox hdlr: [ver+flags: 4][pre_defined: 4][handler_type: 4]
                    if &mkind == b"hdlr" && mdata.len() >= 12 && &mdata[8..12] == b"vide" {
                        is_video = true;
                    }
                }
            }
        }
        if !is_video {
            continue;
        }
        if let Some(tkhd) = tkhd_payload {
            let Some(&version) = tkhd.first() else {
                continue;
            };
            let matrix_off = match version {
                0 => 40usize,
                1 => 52usize,
                _ => continue,
            };
            if tkhd.len() < matrix_off + 36 {
                continue;
            }
            let a = i32::from_be_bytes(tkhd[matrix_off..matrix_off + 4].try_into().ok()?) as f64;
            let b =
                i32::from_be_bytes(tkhd[matrix_off + 4..matrix_off + 8].try_into().ok()?) as f64;
            if a.abs() < 1.0 && b.abs() < 1.0 {
                continue;
            }
            let deg = b.atan2(a).to_degrees().rem_euclid(360.0);
            let snapped = ((deg / 90.0).round() as i32).rem_euclid(4) * 90;
            return Some(snapped as u16);
        }
    }
    None
}

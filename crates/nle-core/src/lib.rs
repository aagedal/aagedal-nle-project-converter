pub mod error;
pub mod flatten;
pub mod io;
pub mod mask;
pub mod model;
pub mod probe;
pub mod report;
pub mod sanitize;
pub mod time;
pub mod url;
pub mod xml;

pub use error::{NleError, NleResult};
pub use flatten::{FlattenSummary, flatten_nested_and_multicam_clips};
pub use io::{
    atomic_write_bytes, atomic_write_with, copy_bounded, read_to_end_bounded,
    read_to_string_bounded,
};
pub use mask::*;
pub use model::*;
pub use probe::{
    ContainerAudioProbe, local_media_probe_allowed, parse_mov_mp4_audio_from_reader,
    parse_mov_mp4_rotation_from_reader, parse_wav_audio_from_reader, probe_local_audio_layout,
    probe_mov_mp4_rotation, with_local_media_probe_roots,
};
pub use report::*;
pub use sanitize::clamp_project_timing;
pub use time::{
    ADOBE_TICKS_PER_SECOND, Rational, convert_frames, frames_to_timecode,
    frames_to_timecode_with_df, timecode_to_frames,
};
pub use url::{file_url_to_path, path_to_file_url, percent_decode_path, percent_encode_path};
pub use xml::{strip_safe_xml_doctype, xml_escape};

use std::collections::{HashMap, HashSet};
use std::path::Path;

/// Collect the selected sequences from `project` together with the full transitive closure of
/// any nested sequences, compound clips, or multicam clips referenced by them, preserving their
/// original order in `project.sequences`.
///
/// When `selected_ids` is empty, all sequences in `project` are returned.
pub fn collect_target_sequences<'a>(
    project: &'a Project,
    selected_ids: &[String],
) -> Vec<&'a Sequence> {
    if selected_ids.is_empty() {
        return project.sequences.iter().collect();
    }
    let by_id: HashMap<&str, &Sequence> = project
        .sequences
        .iter()
        .map(|s| (s.id.as_str(), s))
        .collect();
    let mut needed: HashSet<&str> = HashSet::with_capacity(selected_ids.len());
    let mut queue: Vec<&str> = Vec::with_capacity(selected_ids.len());
    for id in selected_ids {
        if by_id.contains_key(id.as_str()) && needed.insert(id.as_str()) {
            queue.push(id.as_str());
        }
    }
    while let Some(seq_id) = queue.pop() {
        let Some(seq) = by_id.get(seq_id) else {
            continue;
        };
        for track in seq.video_tracks.iter().chain(seq.audio_tracks.iter()) {
            for clip in &track.clips {
                if clip.source_kind.is_nested_container()
                    && !clip.media_id.is_empty()
                    && by_id.contains_key(clip.media_id.as_str())
                    && needed.insert(clip.media_id.as_str())
                {
                    queue.push(clip.media_id.as_str());
                }
            }
        }
    }
    project
        .sequences
        .iter()
        .filter(|s| needed.contains(s.id.as_str()))
        .collect()
}

/// Resolve a multicam `active_angle` label (e.g. `"Camera 2"`, `"Angle 3"`, `"V2"`, `"2"`,
/// or an exact track name) to a 0-based angle index.
///
/// First matches `track_names` case-insensitively (after trimming), then falls back to the
/// trailing 1-based integer suffix. When `require_in_bounds` is `true`, out-of-range numeric
/// indices fall back to `0`.
pub fn resolve_multicam_angle_index<S: AsRef<str>>(
    active_angle: Option<&str>,
    track_names: &[S],
    require_in_bounds: bool,
) -> usize {
    let Some(angle) = active_angle.map(str::trim).filter(|s| !s.is_empty()) else {
        return 0;
    };
    if let Some(pos) = track_names
        .iter()
        .position(|t| t.as_ref().trim().eq_ignore_ascii_case(angle))
    {
        return pos;
    }
    let digits: String = angle
        .chars()
        .rev()
        .take_while(|c| c.is_ascii_digit())
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    if let Ok(num) = digits.parse::<usize>()
        && num >= 1
        && (!require_in_bounds || num <= track_names.len())
    {
        return num - 1;
    }
    0
}

/// Trait implemented by every NLE project reader (Premiere `.prproj`, Resolve `.drp`, FCPXML, Kdenlive, ...).
pub trait ProjectReader {
    fn format(&self) -> NleFormat;
    fn read_file(&self, path: &Path) -> NleResult<Project>;
}

/// Trait implemented by every NLE project writer.
pub trait ProjectWriter {
    fn format(&self) -> NleFormat;
    fn write_file(
        &self,
        project: &Project,
        output_path: &Path,
        options: &ConversionOptions,
    ) -> NleResult<ConversionReport>;
}

/// Normalize a rotation angle in degrees to a canonical right-angle value (`0`, `90`, `180`, `270`).
pub fn normalize_rotation_deg(deg: i32) -> u16 {
    let q = ((deg as f64 / 90.0).round() as i32).rem_euclid(4);
    (q * 90) as u16
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::borrow::Cow;
    use std::io::Write;

    #[test]
    fn xml_escape_borrows_clean_and_strips_invalid_control_chars() {
        let clean = xml_escape("Clip_01-Final.mov");
        assert!(matches!(clean, Cow::Borrowed(_)));
        assert_eq!(clean, "Clip_01-Final.mov");

        let dirty = xml_escape("A & B <\"C\">\x01\t\n");
        assert!(matches!(dirty, Cow::Owned(_)));
        assert_eq!(dirty, "A &amp; B &lt;&quot;C&quot;&gt;\t\n");
    }

    #[test]
    fn collect_target_sequences_includes_transitive_nested_dependencies() {
        let mk_seq = |id: &str, kind: SequenceKind, nested_ref: Option<(&str, ClipSourceKind)>| {
            let mut video_tracks = Vec::new();
            if let Some((target_id, sk)) = nested_ref {
                video_tracks.push(Track {
                    index: 0,
                    kind: TrackKind::Video,
                    name: "V1".into(),
                    enabled: true,
                    locked: false,
                    muted: false,
                    solo: false,
                    audio_channels: 0,
                    output_bus_id: None,
                    extra_output_bus_ids: Vec::new(),
                    send_bus_ids: Vec::new(),
                    volume_db: 0.0,
                    pan: 0.0,
                    clips: vec![Clip {
                        source_kind: sk,
                        media_id: target_id.into(),
                        ..Default::default()
                    }],
                    transitions: Vec::new(),
                    markers: Vec::new(),
                });
            }
            Sequence {
                id: id.into(),
                name: id.into(),
                kind,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                duration_frames: 100,
                start_tc_frame: 0,
                mark_in: None,
                mark_out: None,
                video_tracks,
                audio_tracks: Vec::new(),
                subtitle_tracks: Vec::new(),
                audio_buses: Vec::new(),
                markers: Vec::new(),
                metadata: std::collections::BTreeMap::new(),
            }
        };

        let project = Project {
            sequences: vec![
                mk_seq(
                    "main",
                    SequenceKind::Timeline,
                    Some(("mid", ClipSourceKind::NestedSequence)),
                ),
                mk_seq(
                    "mid",
                    SequenceKind::CompoundClip,
                    Some(("leaf", ClipSourceKind::MulticamClip)),
                ),
                mk_seq("leaf", SequenceKind::MulticamClip, None),
                mk_seq("unused", SequenceKind::Timeline, None),
            ],
            ..Default::default()
        };

        let collected = collect_target_sequences(&project, &["main".into()]);
        let ids: Vec<&str> = collected.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, vec!["main", "mid", "leaf"]);
    }

    #[test]
    fn parses_isobmff_tkhd_rotation_matrices_across_all_right_angles() {
        fn box_bytes(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
            let mut out = Vec::with_capacity(8 + payload.len());
            out.extend_from_slice(&((8 + payload.len()) as u32).to_be_bytes());
            out.extend_from_slice(kind);
            out.extend_from_slice(payload);
            out
        }

        fn make_mov(version: u8, a: i32, b: i32, c: i32, d: i32) -> Vec<u8> {
            let mut tkhd = vec![0u8; if version == 0 { 84 } else { 96 }];
            tkhd[0] = version;
            let moff = if version == 0 { 40 } else { 52 };
            tkhd[moff..moff + 4].copy_from_slice(&a.to_be_bytes());
            tkhd[moff + 4..moff + 8].copy_from_slice(&b.to_be_bytes());
            tkhd[moff + 12..moff + 16].copy_from_slice(&c.to_be_bytes());
            tkhd[moff + 16..moff + 20].copy_from_slice(&d.to_be_bytes());
            let mut hdlr = vec![0u8; 16];
            hdlr[8..12].copy_from_slice(b"vide");
            let mdia = box_bytes(b"mdia", &box_bytes(b"hdlr", &hdlr));
            let mut trak_payload = box_bytes(b"tkhd", &tkhd);
            trak_payload.extend_from_slice(&mdia);
            let moov = box_bytes(b"moov", &box_bytes(b"trak", &trak_payload));
            let mut file = box_bytes(b"ftyp", b"qt  \x00\x00\x00\x00");
            file.extend_from_slice(&box_bytes(b"mdat", &[0u8; 128]));
            file.extend_from_slice(&moov);
            file
        }

        const ONE: i32 = 1 << 16;
        for (ver, a, b, c, d, expected) in [
            (0u8, ONE, 0, 0, ONE, 0u16),
            (0, 0, ONE, -ONE, 0, 90),
            (0, -ONE, 0, 0, -ONE, 180),
            (0, 0, -ONE, ONE, 0, 270),
            (1, 0, ONE, -ONE, 0, 90),
            (1, -ONE, 0, 0, -ONE, 180),
        ] {
            let bytes = make_mov(ver, a, b, c, d);
            let mut cursor = std::io::Cursor::new(bytes);
            assert_eq!(
                parse_mov_mp4_rotation_from_reader(&mut cursor),
                Some(expected),
                "version={ver} expected {expected}°"
            );
        }
    }

    #[test]
    fn strip_safe_xml_doctype_strips_bare_headers_and_rejects_entity_subsets() {
        let plain = "<fcpxml version=\"1.11\"/>";
        assert!(matches!(
            strip_safe_xml_doctype(plain).unwrap(),
            Cow::Borrowed(_)
        ));

        let bare = "<?xml version=\"1.0\"?>\n<!DOCTYPE fcpxml>\n<fcpxml version=\"1.11\"/>";
        let stripped = strip_safe_xml_doctype(bare).unwrap();
        assert!(!stripped.contains("DOCTYPE"));
        assert!(stripped.contains("<fcpxml"));

        let plist = "<?xml version=\"1.0\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist/>";
        let stripped_plist = strip_safe_xml_doctype(plist).unwrap();
        assert!(!stripped_plist.contains("DOCTYPE"));
        assert!(stripped_plist.contains("<plist/>"));

        let bomb = "<?xml version=\"1.0\"?>\n<!DOCTYPE fcpxml [\n<!ENTITY a \"AAAA\">\n<!ENTITY b \"&a;&a;\">\n]>\n<fcpxml>&b;</fcpxml>";
        assert!(strip_safe_xml_doctype(bomb).is_err());
    }

    #[test]
    fn atomic_write_with_preserves_existing_file_on_error() {
        let path = std::env::temp_dir().join(format!(
            "nle_core_atomic_preserve_{}.txt",
            std::process::id()
        ));
        std::fs::write(&path, b"original content").unwrap();
        let res: Result<(), std::io::Error> = atomic_write_with(&path, |f| {
            f.write_all(b"partial corrupt")?;
            Err(std::io::Error::other("simulated disk failure"))
        });
        assert!(res.is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"original content");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn probes_multi_mono_mov_and_mono_wav_audio_layouts() {
        fn box_bytes(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
            let mut out = Vec::with_capacity(8 + payload.len());
            out.extend_from_slice(&((8 + payload.len()) as u32).to_be_bytes());
            out.extend_from_slice(kind);
            out.extend_from_slice(payload);
            out
        }

        // Build a synthetic 4x mono PCM .mov (4 `soun` tracks with `sowt` 1ch 48kHz 16-bit)
        let mut moov_payload = Vec::new();
        for _ in 0..4 {
            let mut hdlr = vec![0u8; 16];
            hdlr[8..12].copy_from_slice(b"soun");
            let mut entry = vec![0u8; 28];
            entry[16..18].copy_from_slice(&1u16.to_be_bytes()); // 1 channel
            entry[18..20].copy_from_slice(&16u16.to_be_bytes()); // 16-bit
            entry[24..28].copy_from_slice(&(48_000u32 << 16).to_be_bytes()); // 48000 Hz 16.16
            let mut stsd = vec![0u8; 8];
            stsd[4..8].copy_from_slice(&1u32.to_be_bytes()); // 1 entry
            stsd.extend_from_slice(&box_bytes(b"sowt", &entry));
            let stbl = box_bytes(b"stbl", &box_bytes(b"stsd", &stsd));
            let minf = box_bytes(b"minf", &stbl);
            let mut mdia_payload = box_bytes(b"hdlr", &hdlr);
            mdia_payload.extend_from_slice(&minf);
            let trak = box_bytes(b"trak", &box_bytes(b"mdia", &mdia_payload));
            moov_payload.extend_from_slice(&trak);
        }
        let mut mov = box_bytes(b"ftyp", b"qt  \x00\x00\x00\x00");
        mov.extend_from_slice(&box_bytes(b"mdat", &[0u8; 64]));
        mov.extend_from_slice(&box_bytes(b"moov", &moov_payload));

        let mov_probe =
            parse_mov_mp4_audio_from_reader(&mut std::io::Cursor::new(mov)).expect("probe mov");
        assert_eq!(mov_probe.stream_channels, vec![1, 1, 1, 1]);
        assert_eq!(mov_probe.sample_rate, Some(48_000));
        assert_eq!(mov_probe.codec_name.as_deref(), Some("Linear PCM"));
        assert_eq!(mov_probe.bit_depth, Some(16));

        // Build a synthetic mono 32-bit float 48kHz WAV
        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&36u32.to_le_bytes());
        wav.extend_from_slice(b"WAVE");
        wav.extend_from_slice(b"fmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&3u16.to_le_bytes()); // IEEE float
        wav.extend_from_slice(&1u16.to_le_bytes()); // 1 channel (mono)
        wav.extend_from_slice(&48_000u32.to_le_bytes());
        wav.extend_from_slice(&(48_000u32 * 4).to_le_bytes());
        wav.extend_from_slice(&4u16.to_le_bytes());
        wav.extend_from_slice(&32u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&0u32.to_le_bytes());

        let wav_probe =
            parse_wav_audio_from_reader(&mut std::io::Cursor::new(wav)).expect("probe wav");
        assert_eq!(wav_probe.stream_channels, vec![1]);
        assert_eq!(wav_probe.sample_rate, Some(48_000));
        assert_eq!(wav_probe.codec_name.as_deref(), Some("Linear PCM"));
        assert_eq!(wav_probe.bit_depth, Some(32));
    }

    #[test]
    fn atomic_write_handles_near_name_max_filenames() {
        let dir = std::env::temp_dir().join(format!("nle_atomic_long_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let long_name = format!("{}.json", "a".repeat(235));
        let path = dir.join(&long_name);
        atomic_write_bytes(&path, b"hello").expect("atomic write near 255-byte filename");
        assert_eq!(std::fs::read(&path).unwrap(), b"hello");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn file_url_round_trip_and_multicam_angle_resolution() {
        assert_eq!(
            path_to_file_url("/Users/me/My Clips/Shot #1.mov"),
            "file:///Users/me/My%20Clips/Shot%20%231.mov"
        );
        assert_eq!(
            file_url_to_path("file:///Users/me/My%20Clips/Shot%20%231.mov"),
            "/Users/me/My Clips/Shot #1.mov"
        );
        assert_eq!(
            file_url_to_path("file://localhost/C:/Media/clip.mov"),
            "C:/Media/clip.mov"
        );
        // Hostnames starting with "localhost" must not be corrupted by prefix stripping
        assert_eq!(
            file_url_to_path("file://localhost-nas/media/clip.mov"),
            "localhost-nas/media/clip.mov"
        );
        assert_eq!(
            file_url_to_path("file://localhost.localdomain/media/clip.mov"),
            "localhost.localdomain/media/clip.mov"
        );

        let names = ["Cam A", "Cam B", "Wide"];
        assert_eq!(resolve_multicam_angle_index(Some("cam b"), &names, true), 1);
        assert_eq!(
            resolve_multicam_angle_index(Some("Camera 3"), &names, true),
            2
        );
        assert_eq!(
            resolve_multicam_angle_index(Some("Camera 9"), &names, true),
            0
        );
        assert_eq!(
            resolve_multicam_angle_index(Some("Camera 9"), &names, false),
            8
        );
    }
}

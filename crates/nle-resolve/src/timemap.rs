use crate::binary::{
    ProtoField, ProtoValue, decode_flag_prefixed_bytes, decode_keyed_fields, decode_protobuf,
    encode_keyed_fields, encode_protobuf, encode_utf16be, hex_decode, hex_encode,
};
use nle_core::{ADOBE_TICKS_PER_SECOND, SpeedKeyframe, clamped_speed_ease_handles};
use uuid::Uuid;

pub const STILL_SOURCE_IN: &str = "86400";
const KEYED_INT32: u32 = 0x02;
const KEYED_DOUBLE: u32 = 0x06;
const KEYED_STRING: u32 = 0x0A;
const KEYED_BYTES: u32 = 0x0C;

/// Encode DaVinci Resolve's 60,000-second still-image hold map at source zero.
pub fn build_still_timemap() -> String {
    let extent = 60_000.0_f64;
    let mut kf = vec![0x80, 0x0A, 0x00, 0x0A, 0x09, 0x09];
    kf.extend_from_slice(&extent.to_le_bytes());

    let entries = vec![
        (
            "YMin".into(),
            KEYED_DOUBLE,
            (-1.0_f64).to_be_bytes().to_vec(),
        ),
        (
            "YMax".into(),
            KEYED_DOUBLE,
            (-1.0_f64).to_be_bytes().to_vec(),
        ),
        ("XMax".into(), KEYED_DOUBLE, extent.to_be_bytes().to_vec()),
        (
            "UniqueId".into(),
            KEYED_STRING,
            encode_utf16be(&Uuid::new_v4().to_string()),
        ),
        ("KeyframesBA".into(), KEYED_BYTES, kf),
        ("DbType".into(), KEYED_STRING, encode_utf16be("Sm2TimeMap")),
    ];
    hex_encode(&encode_keyed_fields(&entries))
}

/// Encode a DaVinci Resolve freeze-frame (0% speed) timemap holding `hold_sec` across a 60,000s span.
pub fn build_freeze_timemap(hold_sec: f64) -> String {
    let extent = 60_000.0_f64;
    let hold = if hold_sec.is_finite() {
        hold_sec.max(0.0)
    } else {
        0.0
    };
    let mut kf = vec![0x80, 0x0A, 0x09, 0x11];
    kf.extend_from_slice(&hold.to_le_bytes());
    kf.extend_from_slice(&[0x0A, 0x12, 0x09]);
    kf.extend_from_slice(&extent.to_le_bytes());
    kf.push(0x11);
    kf.extend_from_slice(&hold.to_le_bytes());

    let entries = vec![
        (
            "YMin".into(),
            KEYED_DOUBLE,
            (-1.0_f64).to_be_bytes().to_vec(),
        ),
        (
            "YMax".into(),
            KEYED_DOUBLE,
            (-1.0_f64).to_be_bytes().to_vec(),
        ),
        ("XMax".into(), KEYED_DOUBLE, extent.to_be_bytes().to_vec()),
        (
            "UniqueId".into(),
            KEYED_STRING,
            encode_utf16be(&Uuid::new_v4().to_string()),
        ),
        (
            "LastValidYOffset".into(),
            KEYED_DOUBLE,
            hold.to_be_bytes().to_vec(),
        ),
        ("KeyframesBA".into(), KEYED_BYTES, kf),
        ("DbType".into(), KEYED_STRING, encode_utf16be("Sm2TimeMap")),
    ];
    hex_encode(&encode_keyed_fields(&entries))
}

/// Build `MediaTimemapBA` hex for identity (100%), constant forward speed, reverse speed (`< 0`),
/// or freeze frame (`== 0`, holding at frame 0; use `build_freeze_timemap` for non-zero hold offsets).
pub fn build_media_timemap(
    source_frames: i64,
    source_fps: f64,
    speed_percent: f64,
    audio: bool,
) -> String {
    let frames = source_frames.max(1);
    let fps = if source_fps.is_finite() && source_fps > 0.0 {
        source_fps
    } else {
        25.0
    };
    let end_seconds = (frames - 1) as f64 / fps;
    let speed = if speed_percent.is_finite() {
        speed_percent / 100.0
    } else {
        1.0
    };

    if (speed - 1.0).abs() < 1e-6 || frames < 2 {
        let mut buf = vec![0x02];
        if audio {
            buf.extend_from_slice(&end_seconds.to_be_bytes());
        } else {
            buf.extend_from_slice(&end_seconds.to_be_bytes());
            buf.extend_from_slice(&0.0_f64.to_be_bytes());
            buf.extend_from_slice(&end_seconds.to_be_bytes());
            buf.extend_from_slice(&0.0_f64.to_be_bytes());
            buf.extend_from_slice(&end_seconds.to_be_bytes());
        }
        return hex_encode(&buf);
    }

    // Freeze frame (0% speed): hold at frame 0 across 60,000s record span.
    if speed.abs() < 1e-6 {
        return build_freeze_timemap(0.0);
    }

    // Reverse constant speed (< 0): (x=0, y=end_seconds) -> (x=record_end, y=0).
    if speed < 0.0 {
        let record_end = end_seconds / speed.abs();
        let mut kf = vec![0x80, 0x0A, 0x09, 0x11];
        kf.extend_from_slice(&end_seconds.to_le_bytes());
        kf.extend_from_slice(&[0x0A, 0x09, 0x09]);
        kf.extend_from_slice(&record_end.to_le_bytes());

        let entries = vec![
            (
                "YMin".into(),
                KEYED_DOUBLE,
                (-1.0_f64).to_be_bytes().to_vec(),
            ),
            (
                "YMax".into(),
                KEYED_DOUBLE,
                (-1.0_f64).to_be_bytes().to_vec(),
            ),
            (
                "XMax".into(),
                KEYED_DOUBLE,
                record_end.to_be_bytes().to_vec(),
            ),
            (
                "UniqueId".into(),
                KEYED_STRING,
                encode_utf16be(&Uuid::new_v4().to_string()),
            ),
            ("KeyframesBA".into(), KEYED_BYTES, kf),
            ("DbType".into(), KEYED_STRING, encode_utf16be("Sm2TimeMap")),
        ];
        return hex_encode(&encode_keyed_fields(&entries));
    }

    let record_end = end_seconds / speed;
    let mut kf = vec![0x80, 0x0A, 0x00, 0x0A, 0x12, 0x09];
    kf.extend_from_slice(&record_end.to_le_bytes());
    kf.push(0x11);
    kf.extend_from_slice(&end_seconds.to_le_bytes());

    let entries = vec![
        (
            "YMin".into(),
            KEYED_DOUBLE,
            (-1.0_f64).to_be_bytes().to_vec(),
        ),
        (
            "YMax".into(),
            KEYED_DOUBLE,
            (-1.0_f64).to_be_bytes().to_vec(),
        ),
        (
            "XMax".into(),
            KEYED_DOUBLE,
            record_end.to_be_bytes().to_vec(),
        ),
        (
            "UniqueId".into(),
            KEYED_STRING,
            encode_utf16be(&Uuid::new_v4().to_string()),
        ),
        (
            "LastValidYOffset".into(),
            KEYED_DOUBLE,
            end_seconds.to_be_bytes().to_vec(),
        ),
        ("KeyframesBA".into(), KEYED_BYTES, kf),
        ("DbType".into(), KEYED_STRING, encode_utf16be("Sm2TimeMap")),
    ];
    hex_encode(&encode_keyed_fields(&entries))
}

/// Encode a multi-point variable speed ramp (`SpeedKeyframe` list, with optional smooth corner
/// ease handles) into Resolve `MediaTimemapBA` hex (`Mode = 2`, 48-byte `f3` Bezier handles).
pub fn build_speed_ramp_timemap(keyframes: &[SpeedKeyframe]) -> Option<String> {
    let finite_kfs: Vec<SpeedKeyframe> = keyframes
        .iter()
        .copied()
        .filter(|pt| pt.timeline_sec.is_finite() && pt.source_sec.is_finite())
        .collect();
    if finite_kfs.len() < 2 {
        return None;
    }
    let keyframes = finite_kfs.as_slice();
    let eases = clamped_speed_ease_handles(keyframes);
    let mut kf_fields: Vec<ProtoField> = Vec::with_capacity(keyframes.len());
    for (idx, pt) in keyframes.iter().enumerate() {
        let mut sub = Vec::new();
        if pt.timeline_sec.abs() > 1e-12 {
            sub.push(ProtoField::f64_le(1, pt.timeline_sec));
        }
        if pt.source_sec.abs() > 1e-12 {
            sub.push(ProtoField::f64_le(2, pt.source_sec));
        }
        // Resolve Mode=2 Retime Curve stores 48 bytes = 6 little-endian f64s in field 3:
        // (left_dx, left_dy, right_dx, right_dy, 0.0, 0.0).
        let (ein, eout) = eases[idx];
        let mut handles = [0.0_f64; 6];
        if idx > 0 && idx + 1 < keyframes.len() && (ein > 1e-6 || eout > 1e-6) {
            let prev = keyframes[idx - 1];
            let next = keyframes[idx + 1];
            let dt_in = pt.timeline_sec - prev.timeline_sec;
            let dt_out = next.timeline_sec - pt.timeline_sec;
            let s_in = if dt_in.abs() > 1e-9 {
                let s = (pt.source_sec - prev.source_sec) / dt_in;
                if s.is_finite() { s } else { 0.0 }
            } else {
                0.0
            };
            let s_out = if dt_out.abs() > 1e-9 {
                let s = (next.source_sec - pt.source_sec) / dt_out;
                if s.is_finite() { s } else { 0.0 }
            } else {
                0.0
            };
            if ein.is_finite() {
                handles[0] = -ein;
                handles[1] = -ein * s_in;
            }
            if eout.is_finite() {
                handles[2] = eout;
                handles[3] = eout * s_out;
            }
        }
        let mut hbytes = Vec::with_capacity(48);
        for h in handles {
            hbytes.extend_from_slice(&h.to_le_bytes());
        }
        sub.push(ProtoField::bytes(3, hbytes));
        kf_fields.push(ProtoField::bytes(1, encode_protobuf(&sub)));
    }
    let mut kf = vec![0x80];
    kf.extend_from_slice(&encode_protobuf(&kf_fields));

    let last = keyframes.last().unwrap();
    let x_max = last.timeline_sec.max(0.0);
    let y_last = last.source_sec.max(0.0);

    let entries = vec![
        (
            "YMin".into(),
            KEYED_DOUBLE,
            (-1.0_f64).to_be_bytes().to_vec(),
        ),
        (
            "YMax".into(),
            KEYED_DOUBLE,
            (-1.0_f64).to_be_bytes().to_vec(),
        ),
        ("XMax".into(), KEYED_DOUBLE, x_max.to_be_bytes().to_vec()),
        (
            "UniqueId".into(),
            KEYED_STRING,
            encode_utf16be(&Uuid::new_v4().to_string()),
        ),
        ("Mode".into(), KEYED_INT32, 2i32.to_be_bytes().to_vec()),
        (
            "LastValidYOffset".into(),
            KEYED_DOUBLE,
            y_last.to_be_bytes().to_vec(),
        ),
        ("KeyframesBA".into(), KEYED_BYTES, kf),
        ("DbType".into(), KEYED_STRING, encode_utf16be("Sm2TimeMap")),
    ];
    Some(hex_encode(&encode_keyed_fields(&entries)))
}

/// Decode Resolve's `MediaTimemapBA` hex into `(speed_percent, reversed, freeze_hold_sec, speed_keyframes)`.
/// Supports both `0x80` uncompressed and `0x81` zstd-compressed `KeyframesBA` payloads, and
/// decodes Resolve `Mode = 2` 48-byte Bezier ease handles (`f3`) into `ease_in_sec`/`ease_out_sec`.
/// `speed_keyframes` is populated when the timemap contains more than 2 control points (a variable speed ramp).
pub fn decode_media_timemap_full(
    hex: &str,
) -> Option<(f64, bool, Option<f64>, Vec<SpeedKeyframe>)> {
    let raw = hex_decode(hex).ok()?;
    if raw.is_empty() {
        return None;
    }
    if raw[0] == 0x02 {
        return Some((100.0, false, None, Vec::new()));
    }
    let fields = decode_keyed_fields(&raw).ok()?;
    let kf_raw = fields
        .into_iter()
        .find(|(k, _, _)| k == "KeyframesBA")
        .map(|(_, _, v)| v)?;
    // KeyframesBA begins with a 1-byte flags prefix: 0x80 (raw protobuf) or 0x81 (zstd-compressed protobuf).
    let pb_owned = match kf_raw.first().copied() {
        Some(0x80) | Some(0x81) => decode_flag_prefixed_bytes(&kf_raw).ok()?,
        _ => kf_raw,
    };
    let pb = decode_protobuf(&pb_owned).ok()?;
    let mut points: Vec<SpeedKeyframe> = Vec::new();
    for f in pb {
        if f.number == 1
            && let ProtoValue::Bytes(bytes) = f.value
        {
            let mut x = 0.0_f64;
            let mut y = 0.0_f64;
            let mut ease_in = 0.0_f64;
            let mut ease_out = 0.0_f64;
            if let Ok(sub) = decode_protobuf(&bytes) {
                for sf in sub {
                    match (sf.number, sf.value) {
                        (1, ProtoValue::Fixed64(arr)) => x = f64::from_le_bytes(arr),
                        (2, ProtoValue::Fixed64(arr)) => y = f64::from_le_bytes(arr),
                        (3, ProtoValue::Bytes(hb)) if hb.len() >= 32 => {
                            let lx = f64::from_le_bytes(hb[0..8].try_into().unwrap());
                            let rx = f64::from_le_bytes(hb[16..24].try_into().unwrap());
                            if lx.is_finite() && lx < -1e-6 {
                                ease_in = -lx;
                            }
                            if rx.is_finite() && rx > 1e-6 {
                                ease_out = rx;
                            }
                        }
                        _ => {}
                    }
                }
            }
            if x.is_finite() && y.is_finite() {
                points.push(SpeedKeyframe::eased(x, y, ease_in, ease_out));
            }
        }
    }
    if points.len() < 2 {
        return None;
    }
    let first = points[0];
    let last = *points.last().unwrap();
    let dx = last.timeline_sec - first.timeline_sec;
    if !dx.is_finite() || dx.abs() < 1e-9 {
        return None;
    }
    let dy = last.source_sec - first.source_sec;
    if !dy.is_finite() {
        return None;
    }
    let speed_keyframes = if points.len() > 2 { points } else { Vec::new() };
    if dy.abs() < 1e-9 && speed_keyframes.is_empty() {
        return Some((0.0, false, Some(first.source_sec.max(0.0)), Vec::new()));
    }
    let speed = (dy / dx) * 100.0;
    if !speed.is_finite() {
        return None;
    }
    Some((speed, speed < 0.0, None, speed_keyframes))
}

/// Decode Resolve's `MediaTimemapBA` hex into `(speed_percent, reversed, freeze_hold_sec)`.
/// Returns `Some((100.0, false, None))` for identity `0x02...` maps, negative speed + `reversed = true`
/// for reverse playback, and `Some((0.0, false, Some(hold_sec)))` for freeze frames / still holds.
pub fn decode_media_timemap_detail(hex: &str) -> Option<(f64, bool, Option<f64>)> {
    let (spd, rev, hold, _) = decode_media_timemap_full(hex)?;
    Some((spd, rev, hold))
}

/// Decode Resolve's `MediaTimemapBA` hex into `(speed_percent, reversed)`.
pub fn decode_media_timemap(hex: &str) -> Option<(f64, bool)> {
    let (spd, rev, _) = decode_media_timemap_detail(hex)?;
    Some((spd, rev))
}

/// Encode source in-point as Resolve's record-domain frame position (integer or `whole|<f64_le_hex>`).
/// For reversed clips (`reversed = true`), Resolve measures `<In>` backwards from the end of the media
/// (`(asset_frames - source_out) / source_fps / |speed| * timeline_fps`).
pub fn retimed_source_in(
    source_in: i64,
    source_out: i64,
    asset_frames: i64,
    source_fps: f64,
    timeline_fps: f64,
    speed_percent: f64,
    reversed: bool,
) -> String {
    retimed_source_in_with_ticks(
        source_in,
        source_out,
        None,
        None,
        asset_frames,
        source_fps,
        timeline_fps,
        speed_percent,
        reversed,
    )
}

/// Like [`retimed_source_in`], but prefers exact Adobe-tick source timestamps when available so
/// mixed-frame-rate J/L-cuts (e.g. a 25fps clip trimmed on odd 50fps timeline frames) do not drift
/// by 1 timeline frame when rounded to integer source frames.
#[allow(clippy::too_many_arguments)]
pub fn retimed_source_in_with_ticks(
    source_in: i64,
    source_out: i64,
    source_in_ticks: Option<i64>,
    source_out_ticks: Option<i64>,
    asset_frames: i64,
    source_fps: f64,
    timeline_fps: f64,
    speed_percent: f64,
    reversed: bool,
) -> String {
    let src_rate = if source_fps.is_finite() && source_fps > 0.0 {
        source_fps
    } else {
        25.0
    };
    let tl_rate = if timeline_fps.is_finite() && timeline_fps > 0.0 {
        timeline_fps
    } else {
        25.0
    };
    let speed = if speed_percent.is_finite() && speed_percent.abs() > 1e-6 {
        speed_percent.abs() / 100.0
    } else {
        1.0
    };

    let is_reversed = reversed || (speed_percent.is_finite() && speed_percent < 0.0);
    let effective_src_sec = if is_reversed {
        if let Some(out_ticks) = source_out_ticks.filter(|&t| t >= 0) {
            let asset_sec = asset_frames.max(0) as f64 / src_rate;
            let out_sec = out_ticks as f64 / ADOBE_TICKS_PER_SECOND as f64;
            (asset_sec - out_sec).max(0.0)
        } else {
            (asset_frames - source_out).max(0) as f64 / src_rate
        }
    } else if let Some(in_ticks) = source_in_ticks.filter(|&t| t >= 0) {
        in_ticks as f64 / ADOBE_TICKS_PER_SECOND as f64
    } else {
        source_in.max(0) as f64 / src_rate
    };

    let record_frames = effective_src_sec / speed * tl_rate;
    if !record_frames.is_finite() {
        return "0".to_string();
    }
    let whole = record_frames.floor();
    let frac = record_frames - whole;
    if frac.abs() < 1e-9 {
        format!("{}", whole as i64)
    } else if (1.0 - frac).abs() < 1e-9 {
        format!("{}", whole as i64 + 1)
    } else {
        format!("{}|{}", whole as i64, hex_encode(&frac.to_le_bytes()))
    }
}

use serde::{Deserialize, Serialize};
use std::fmt;

/// Adobe Premiere Pro internal ticks per second (254,016,000,000).
/// Divisible by all standard integer and NTSC film/broadcast frame rates and audio rates.
pub const ADOBE_TICKS_PER_SECOND: i64 = 254_016_000_000;

/// Exact rational number (`num / den`) for drift-free NLE time math.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Rational {
    pub num: i64,
    pub den: i64,
}

impl Rational {
    pub const ZERO: Self = Self { num: 0, den: 1 };
    pub const FPS_23_976: Self = Self {
        num: 24000,
        den: 1001,
    };
    pub const FPS_24: Self = Self { num: 24, den: 1 };
    pub const FPS_25: Self = Self { num: 25, den: 1 };
    pub const FPS_29_97: Self = Self {
        num: 30000,
        den: 1001,
    };
    pub const FPS_30: Self = Self { num: 30, den: 1 };
    pub const FPS_50: Self = Self { num: 50, den: 1 };
    pub const FPS_59_94: Self = Self {
        num: 60000,
        den: 1001,
    };
    pub const FPS_60: Self = Self { num: 60, den: 1 };

    pub fn new(num: i64, den: i64) -> Self {
        assert!(den != 0, "Rational denominator cannot be zero");
        let (mut n, mut d) = (num as i128, den as i128);
        if d < 0 {
            n = -n;
            d = -d;
        }
        if n == 0 {
            return Self::ZERO;
        }
        let g = gcd_u128(n.unsigned_abs(), d.unsigned_abs()) as i128;
        let rn = (n / g).clamp(i64::MIN as i128, i64::MAX as i128) as i64;
        let rd = (d / g).clamp(1, i64::MAX as i128) as i64;
        Self { num: rn, den: rd }
    }

    pub fn as_f64(self) -> f64 {
        if self.den == 0 {
            return 0.0;
        }
        self.num as f64 / self.den as f64
    }

    /// Snap a floating-point FPS (or Adobe tick duration) to the nearest canonical rational FPS.
    pub fn from_fps_approx(fps: f64) -> Self {
        if !fps.is_finite() || !(0.001..=1000.0).contains(&fps) {
            return Self::FPS_30;
        }
        const KNOWN: &[Rational] = &[
            Rational::FPS_23_976,
            Rational::FPS_24,
            Rational::FPS_25,
            Rational::FPS_29_97,
            Rational::FPS_30,
            Rational {
                num: 48000,
                den: 1001,
            },
            Rational { num: 48, den: 1 },
            Rational::FPS_50,
            Rational::FPS_59_94,
            Rational::FPS_60,
            Rational {
                num: 120000,
                den: 1001,
            },
            Rational { num: 120, den: 1 },
        ];
        for &rate in KNOWN {
            if (rate.as_f64() - fps).abs() < 0.015 {
                return rate;
            }
        }
        let scaled = (fps * 1000.0).round() as i64;
        if scaled <= 0 {
            return Self::FPS_30;
        }
        Self::new(scaled, 1000)
    }

    /// Convert an Adobe Premiere `FrameRate` tick duration (ticks per frame) into an exact `Rational` FPS.
    pub fn from_adobe_frame_ticks(frame_ticks: i64) -> Self {
        if frame_ticks <= 0 || frame_ticks >= 9_000_000_000_000_000_000 {
            return Self::FPS_30;
        }
        let approx = ADOBE_TICKS_PER_SECOND as f64 / frame_ticks as f64;
        Self::from_fps_approx(approx)
    }

    /// Convert Adobe pproTicks to frame count at this FPS (using 128-bit integer arithmetic).
    pub fn adobe_ticks_to_frames(self, ticks: i64) -> i64 {
        if ticks <= 0 || self.num <= 0 || self.den <= 0 {
            return 0;
        }
        // frames = round(ticks / ADOBE_TICKS_PER_SECOND * (num / den))
        let numerator = (ticks as i128) * (self.num as i128);
        let denominator = (ADOBE_TICKS_PER_SECOND as i128) * (self.den as i128);
        let rounded = if numerator >= 0 {
            numerator.saturating_add(denominator / 2) / denominator
        } else {
            numerator.saturating_sub(denominator / 2) / denominator
        };
        rounded.clamp(i64::MIN as i128, i64::MAX as i128) as i64
    }

    /// Convert frame count at this FPS back to Adobe pproTicks.
    pub fn frames_to_adobe_ticks(self, frames: i64) -> i64 {
        if self.num <= 0 || self.den <= 0 {
            return 0;
        }
        let denominator = self.num as i128;
        if let Some(numerator) = (frames as i128)
            .checked_mul(ADOBE_TICKS_PER_SECOND as i128)
            .and_then(|v| v.checked_mul(self.den as i128))
        {
            let rounded = if numerator >= 0 {
                numerator.saturating_add(denominator / 2) / denominator
            } else {
                numerator.saturating_sub(denominator / 2) / denominator
            };
            return rounded.clamp(i64::MIN as i128, i64::MAX as i128) as i64;
        }

        // Fallback when `frames * ADOBE_TICKS_PER_SECOND * den` exceeds i128 range
        // (e.g., deserialized extreme Rational values).
        let approx = (frames as f64)
            * (ADOBE_TICKS_PER_SECOND as f64)
            * (self.den as f64)
            / (self.num as f64);
        if !approx.is_finite() {
            return if frames >= 0 { i64::MAX } else { i64::MIN };
        }
        approx
            .round()
            .clamp(i64::MIN as f64, i64::MAX as f64) as i64
    }

    /// Whether this frame rate is an NTSC 1000/1001 fractional rate (23.976, 29.97, 59.94, etc.).
    pub fn is_ntsc(self) -> bool {
        self.den == 1001
    }

    /// Integer timebase (e.g. 24 for 23.976, 30 for 29.97, 25 for 25).
    pub fn timebase(self) -> i64 {
        if self.num <= 0 || self.den <= 0 {
            return 30;
        }
        let v = self.as_f64();
        if !v.is_finite() || v <= 0.0 {
            return 30;
        }
        (v.round() as i64).clamp(1, 10_000)
    }

    /// Duration of a single frame as a rational number of seconds (inverse of FPS).
    pub fn frame_duration(self) -> Self {
        if self.num <= 0 || self.den <= 0 {
            return Self::new(1, 30);
        }
        Self::new(self.den, self.num)
    }

    /// Convert a frame count at this FPS into FCPXML rational time string (e.g. `"1001/24000s"` or `"0s"`).
    pub fn frames_to_fcpxml(self, frames: i64) -> String {
        if frames == 0 || self.num <= 0 || self.den <= 0 {
            return "0s".to_string();
        }
        let num = (frames as i128) * (self.den as i128);
        let den = self.num as i128;
        let g = gcd_u128(num.unsigned_abs(), den.unsigned_abs()) as i128;
        let rn = num / g;
        let rd = den / g;
        if rd == 1 {
            format!("{rn}s")
        } else {
            format!("{rn}/{rd}s")
        }
    }

    /// Human-readable frame rate label (e.g. "23.976", "25", "29.97", "59.94").
    pub fn label(self) -> String {
        if self.den == 1 {
            format!("{}", self.num)
        } else {
            let v = format!("{:.3}", self.as_f64());
            v.trim_end_matches('0').trim_end_matches('.').to_string()
        }
    }
}

impl Default for Rational {
    fn default() -> Self {
        Self::FPS_25
    }
}

impl fmt::Display for Rational {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.den == 1 {
            write!(f, "{}", self.num)
        } else {
            write!(f, "{}/{}", self.num, self.den)
        }
    }
}

/// Format an absolute frame count as SMPTE timecode (`HH:MM:SS:FF` or drop-frame `HH;MM;SS;FF`).
/// Uses drop-frame by default for NTSC 29.97 and 59.94; pass explicit `drop_frame` to
/// `frames_to_timecode_with_df` when NDF vs. DF is known from the sequence or media container.
pub fn frames_to_timecode(total_frames: i64, fps: Rational) -> String {
    frames_to_timecode_with_df(total_frames, fps, None)
}

/// Format an absolute frame count as SMPTE timecode with optional explicit drop-frame override.
/// When `drop_frame` is `Some(true)`, uses drop-frame (`;`) if `fps` is an NTSC 30/60 timebase
/// (29.97 / 59.94); when `Some(false)`, forces non-drop-frame (`:`); when `None`, defaults to
/// drop-frame for 29.97 / 59.94 and non-drop-frame otherwise.
pub fn frames_to_timecode_with_df(
    total_frames: i64,
    fps: Rational,
    drop_frame: Option<bool>,
) -> String {
    let total_frames = total_frames.max(0) as i128;
    let display_fps = fps.timebase().max(1) as i128;
    let is_ntsc = fps.is_ntsc();
    let supports_df = is_ntsc && matches!(display_fps, 30 | 60);
    let is_dropframe = match drop_frame {
        Some(df) => df && supports_df,
        None => supports_df,
    };
    let sep = if is_dropframe { ';' } else { ':' };

    let display_frames = if is_dropframe {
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

/// Parse an SMPTE timecode string (`HH:MM:SS:FF` or drop-frame `HH;MM;SS;FF` / `HH:MM:SS;FF`)
/// into an absolute frame count at `fps`.
pub fn timecode_to_frames(tc: &str, fps: Rational) -> Option<i64> {
    let trimmed = tc.trim();
    if trimmed.is_empty() {
        return None;
    }
    let is_drop = trimmed.contains(';');
    let parts: Vec<i64> = trimmed
        .split([':', ';'])
        .map(|p| p.trim().parse::<i64>().ok())
        .collect::<Option<Vec<_>>>()?;
    if parts.len() != 4 {
        return None;
    }
    let (h, m, s, f) = (parts[0], parts[1], parts[2], parts[3]);
    if h < 0 || m < 0 || s < 0 || f < 0 {
        return None;
    }
    let display_fps = fps.timebase().max(1);
    let total_minutes = h.checked_mul(60)?.checked_add(m)?;
    let total_seconds = h
        .checked_mul(3600)?
        .checked_add(m.checked_mul(60)?)?
        .checked_add(s)?;
    let raw_frames = total_seconds.checked_mul(display_fps)?.checked_add(f)?;
    if is_drop && matches!(display_fps, 30 | 60) {
        let drop_frames: i64 = if display_fps == 60 { 4 } else { 2 };
        let dropped = drop_frames.checked_mul(total_minutes - (total_minutes / 10))?;
        Some(raw_frames.saturating_sub(dropped).max(0))
    } else {
        Some(raw_frames.max(0))
    }
}

/// Convert a frame count from `from_fps` to `to_fps` with overflow-safe rounding.
pub fn convert_frames(frames: i64, from_fps: Rational, to_fps: Rational) -> i64 {
    if frames == 0 || from_fps == to_fps {
        return frames;
    }
    if from_fps.num <= 0 || from_fps.den <= 0 || to_fps.num <= 0 || to_fps.den <= 0 {
        return frames;
    }
    let den_opt = (from_fps.num as i128).checked_mul(to_fps.den as i128);
    let num_opt = (frames as i128)
        .checked_mul(to_fps.num as i128)
        .and_then(|v| v.checked_mul(from_fps.den as i128));
    if let (Some(num), Some(den)) = (num_opt, den_opt)
        && den > 0
    {
        let rounded = if num >= 0 {
            num.saturating_add(den / 2) / den
        } else {
            num.saturating_sub(den / 2) / den
        };
        return rounded.clamp(i64::MIN as i128, i64::MAX as i128) as i64;
    }
    // Fallback when intermediate 128-bit products exceed i128 range.
    let approx = (frames as f64) * (to_fps.as_f64() / from_fps.as_f64());
    if !approx.is_finite() {
        return if frames >= 0 { i64::MAX } else { i64::MIN };
    }
    approx
        .round()
        .clamp(i64::MIN as f64, i64::MAX as f64) as i64
}

fn gcd_u128(mut a: u128, mut b: u128) -> u128 {
    while b != 0 {
        let t = b;
        b = a % b;
        a = t;
    }
    a.max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adobe_ticks_roundtrip_ntsc_and_pal() {
        let fps25 = Rational::from_adobe_frame_ticks(10_160_640_000);
        assert_eq!(fps25, Rational::FPS_25);
        assert_eq!(
            fps25.adobe_ticks_to_frames(ADOBE_TICKS_PER_SECOND * 10),
            250
        );
        assert_eq!(
            fps25.frames_to_adobe_ticks(250),
            ADOBE_TICKS_PER_SECOND * 10
        );

        let fps23976 = Rational::from_adobe_frame_ticks(10_594_584_000);
        assert_eq!(fps23976, Rational::FPS_23_976);
        assert!(fps23976.is_ntsc());
        assert_eq!(fps23976.adobe_ticks_to_frames(10_594_584_000 * 24), 24);
    }

    #[test]
    fn timecode_formatting() {
        assert_eq!(frames_to_timecode(90_000, Rational::FPS_25), "01:00:00:00");
        assert_eq!(
            frames_to_timecode(25 * 62 + 13, Rational::FPS_25),
            "00:01:02:13"
        );
        assert_eq!(frames_to_timecode(0, Rational::FPS_29_97), "00;00;00;00");

        assert_eq!(
            timecode_to_frames("01:00:00:00", Rational::FPS_25),
            Some(90_000)
        );
        assert_eq!(
            timecode_to_frames("00:01:02:13", Rational::FPS_25),
            Some(25 * 62 + 13)
        );
        assert_eq!(
            timecode_to_frames("01:00:00:00", Rational::FPS_23_976),
            Some(86_400)
        );
        // 23.976 is NTSC fractional but NEVER drop-frame (must use ':' separator)
        assert_eq!(
            frames_to_timecode(86_400, Rational::FPS_23_976),
            "01:00:00:00"
        );
        // Drop-frame 29.97 minute boundaries (00;00;59;28 -> 00;00;59;29 -> 00;01;00;02)
        assert_eq!(frames_to_timecode(1798, Rational::FPS_29_97), "00;00;59;28");
        assert_eq!(frames_to_timecode(1799, Rational::FPS_29_97), "00;00;59;29");
        assert_eq!(frames_to_timecode(1800, Rational::FPS_29_97), "00;01;00;02");
        assert_eq!(
            frames_to_timecode(17_981, Rational::FPS_29_97),
            "00;09;59;29"
        );
        assert_eq!(
            frames_to_timecode(17_982, Rational::FPS_29_97),
            "00;10;00;00"
        );
        for f in [0, 1798, 1799, 1800, 17_981, 17_982, 107_892] {
            let tc = frames_to_timecode(f, Rational::FPS_29_97);
            assert_eq!(
                timecode_to_frames(&tc, Rational::FPS_29_97),
                Some(f),
                "roundtrip 29.97 DF frame {f} -> {tc}"
            );
        }
        // Drop-frame 59.94 minute boundary (skips 00..03 at minute 1, keeps 00 at minute 10)
        assert_eq!(frames_to_timecode(3599, Rational::FPS_59_94), "00;00;59;59");
        assert_eq!(frames_to_timecode(3600, Rational::FPS_59_94), "00;01;00;04");
        assert_eq!(
            frames_to_timecode(35_964, Rational::FPS_59_94),
            "00;10;00;00"
        );
        assert_eq!(
            timecode_to_frames("00;01;00;04", Rational::FPS_59_94),
            Some(3600)
        );
        // Drop-frame 29.97 round-trip at 1 hour (107,892 frames)
        let df_1h = frames_to_timecode(107_892, Rational::FPS_29_97);
        assert_eq!(df_1h, "01;00;00;00");
        assert_eq!(
            timecode_to_frames(&df_1h, Rational::FPS_29_97),
            Some(107_892)
        );
    }

    #[test]
    fn fcpxml_rational_strings() {
        assert_eq!(Rational::FPS_24.frames_to_fcpxml(0), "0s");
        assert_eq!(Rational::FPS_24.frames_to_fcpxml(24), "1s");
        assert_eq!(Rational::FPS_23_976.frames_to_fcpxml(10), "1001/2400s");
        assert_eq!(Rational::ZERO.frames_to_fcpxml(10), "0s");
    }

    #[test]
    fn rational_hardening_against_zero_negative_and_overflow() {
        // Huge Adobe frame ticks must never produce Rational::ZERO
        let r = Rational::from_adobe_frame_ticks(1_000_000_000_000_000);
        assert!(r.num > 0 && r.den > 0);
        let _ = r.frames_to_adobe_ticks(10);
        let _ = r.frame_duration();
        let _ = r.frames_to_fcpxml(10);

        // Zero / invalid deserialized rationals must not panic
        let bad = Rational { num: 0, den: 0 };
        assert_eq!(bad.adobe_ticks_to_frames(1000), 0);
        assert_eq!(bad.frames_to_adobe_ticks(10), 0);
        assert_eq!(bad.frame_duration(), Rational::new(1, 30));
        assert_eq!(bad.frames_to_fcpxml(10), "0s");
        assert_eq!(frames_to_timecode(100, bad), "00:00:03:10");

        // Negative frames round symmetrically
        assert_eq!(Rational::FPS_25.frames_to_adobe_ticks(-1), -10_160_640_000);
        assert_eq!(Rational::FPS_25.frames_to_adobe_ticks(-25), -ADOBE_TICKS_PER_SECOND);

        // Overflowing timecode strings return None instead of panicking
        assert_eq!(
            timecode_to_frames("9999999999999999:00:00:00", Rational::FPS_25),
            None
        );

        // i64::MIN in Rational::new must not panic
        let _ = Rational::new(i64::MIN, -1);
        let _ = Rational::new(1, i64::MIN);

        // Extreme Rational / frame combinations must saturate instead of overflowing i128
        let huge = Rational {
            num: 1,
            den: i64::MAX,
        };
        assert_eq!(huge.frames_to_adobe_ticks(100_000_000), i64::MAX);
        assert_eq!(huge.frames_to_adobe_ticks(-100_000_000), i64::MIN);
        let huge_unit = Rational {
            num: i64::MAX,
            den: i64::MAX,
        };
        assert_eq!(huge_unit.frames_to_adobe_ticks(1), ADOBE_TICKS_PER_SECOND);

        // Overflowing 3-way i128 products in convert_frames must saturate safely without panicking
        let clamped = convert_frames(
            i64::MAX,
            Rational::new(1, 1001),
            Rational::new(i64::MAX, 1),
        );
        assert_eq!(clamped, i64::MAX);

        // 119.88 fps snaps to canonical 120000/1001
        assert_eq!(
            Rational::from_fps_approx(119.88),
            Rational {
                num: 120000,
                den: 1001
            }
        );
    }
}

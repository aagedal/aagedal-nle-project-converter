use serde::{Deserialize, Serialize};

/// Boolean combination mode for a mask layer on an effect or clip.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MaskBlendMode {
    /// Positive / additive mask (default — e.g. face blur region).
    #[default]
    Add,
    /// Negative / subtractive exclusion mask (e.g. foreground wall punching a hole out of a face mask).
    Subtract,
    /// Intersection with preceding masks.
    Intersect,
}

/// Source NLE AI-segmentation mask family (cache-backed, requires re-tracking in target NLE).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiMaskKind {
    /// DaVinci Resolve Magic Mask (`Corrector 2`).
    MagicMask,
    /// Adobe Premiere Pro 2026 Object Mask (`AE.ADBE AEMask2`, `Type=4`).
    ObjectMask,
    /// Final Cut Pro Magnetic Mask (`FFSegmentationMask`).
    MagneticMask,
    /// Final Cut Pro Auto Mask (`FFSemanticMask`, e.g. Person/Subject).
    AutoMask,
}

impl AiMaskKind {
    pub fn display_name(self) -> &'static str {
        match self {
            Self::MagicMask => "Magic Mask (Resolve)",
            Self::ObjectMask => "Object Mask (Premiere)",
            Self::MagneticMask => "Magnetic Mask (FCP)",
            Self::AutoMask => "Auto Mask (FCP)",
        }
    }
}

/// A single user click/stroke prompt point for an AI mask in normalized `[0..1]` frame coords (`+Y` down).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AiMaskPrompt {
    pub time_sec: f64,
    pub x: f64,
    pub y: f64,
    /// `true` = positive include stroke, `false` = negative exclude stroke.
    #[serde(default = "default_true")]
    pub positive: bool,
}

fn default_true() -> bool {
    true
}

fn default_opacity() -> f64 {
    100.0
}

/// A cubic Bezier vertex in canonical normalized `[0..1]` frame coordinates (`+X` right, `+Y` down).
/// `in_x`/`in_y` and `out_x`/`out_y` are absolute handle positions in the same `[0..1]` space.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BezierVertex {
    pub x: f64,
    pub y: f64,
    pub in_x: f64,
    pub in_y: f64,
    pub out_x: f64,
    pub out_y: f64,
    #[serde(default)]
    pub smooth: bool,
}

/// Base mask shape geometry in canonical normalized `[0..1]` frame coordinates (`+X` right, `+Y` down).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MaskGeometry {
    /// Parametric ellipse (Resolve Circle Window, Premiere `Type=1` Ellipse, FCP `Curvature=1` Shape Mask).
    Ellipse {
        center_x: f64,
        center_y: f64,
        /// Horizontal semi-axis as fraction of frame width (`0.0..=1.0`).
        radius_x: f64,
        /// Vertical semi-axis as fraction of frame height (`0.0..=1.0`).
        radius_y: f64,
        /// Clockwise rotation in degrees.
        #[serde(default)]
        rotation_deg: f64,
    },
    /// Arbitrary 4-corner quadrilateral (Resolve Linear Window, Premiere `Type=2` Quad/Rect, FCP `Curvature=0` Shape Mask).
    /// Corners are in normalized `[0..1]` coordinates (`+Y` down), typically `[TL, TR, BR, BL]`.
    Quad { corners: [(f64, f64); 4] },
    /// General closed or open cubic Bezier path.
    Bezier {
        vertices: Vec<BezierVertex>,
        #[serde(default = "default_true")]
        closed: bool,
    },
    /// Cache-backed AI segmentation mask (Magic Mask / Object Mask / Magnetic Mask / Auto Mask).
    AiMask {
        ai_kind: AiMaskKind,
        #[serde(default)]
        prompts: Vec<AiMaskPrompt>,
        /// Optional semantic label or hint (e.g. `"Person"` for FCP Auto Mask Type 10).
        #[serde(default)]
        subject_hint: Option<String>,
    },
}

/// One keyframe or tracked sample along a mask's motion path.
/// `time_sec` is 0-based clip-local timeline seconds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MaskKeyframe {
    pub time_sec: f64,
    /// Center position in normalized `[0..1]` frame coordinates (`+X` right, `+Y` down).
    pub center_x: f64,
    pub center_y: f64,
    /// Horizontal & vertical semi-axes (normalized by frame width/height).
    pub radius_x: f64,
    pub radius_y: f64,
    /// Clockwise rotation in degrees.
    #[serde(default)]
    pub rotation_deg: f64,
    /// Optional animated feather (fraction of frame width).
    #[serde(default)]
    pub feather: Option<f64>,
    /// Optional row-major 3×3 projective homography in canonical normalized `[0..1]` (`+Y` down)
    /// coordinates mapping the mask's `geometry` at the reference frame to this keyframe.
    #[serde(default)]
    pub homography: Option<[f64; 9]>,
}

/// Canonical mask layer attached to an `EffectInstance` (e.g. Gaussian Blur, Mosaic, Redact Anonymizer).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MaskLayer {
    pub name: String,
    #[serde(default)]
    pub blend_mode: MaskBlendMode,
    #[serde(default)]
    pub inverted: bool,
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Mask opacity `0.0..=100.0`.
    #[serde(default = "default_opacity")]
    pub opacity: f64,
    /// Edge softness / feather as fraction of frame width (`0.0` = hard edge).
    #[serde(default)]
    pub feather: f64,
    /// Mask expansion / contraction as fraction of frame width (`0.0` = neutral).
    #[serde(default)]
    pub expansion: f64,
    pub geometry: MaskGeometry,
    /// Optional clip-local animation / tracking keyframes.
    #[serde(default)]
    pub keyframes: Vec<MaskKeyframe>,
}

impl MaskLayer {
    pub fn is_ai_mask(&self) -> bool {
        matches!(self.geometry, MaskGeometry::AiMask { .. })
    }

    pub fn is_tracked(&self) -> bool {
        self.keyframes.len() > 1
    }

    /// Normalize boolean algebra quirks across NLEs:
    /// - `Intersect + inverted=true` is mathematically equivalent to `Subtract + inverted=false`.
    pub fn normalized_blend_and_invert(&self) -> (MaskBlendMode, bool) {
        if self.blend_mode == MaskBlendMode::Intersect && self.inverted {
            (MaskBlendMode::Subtract, false)
        } else {
            (self.blend_mode, self.inverted)
        }
    }
}

/// Cubic Bezier circle approximation constant `4/3 * (sqrt(2) - 1)`.
pub const BEZIER_CIRCLE_KAPPA: f64 = 0.552_284_749_830_793_6;

impl MaskGeometry {
    /// Center `(cx, cy)` and approximate semi-axes `(rx, ry)` in normalized `[0..1]` coords
    /// (assuming square frame aspect; prefer [`Self::bounding_center_and_radii_in_frame`] when
    /// frame dimensions are known).
    pub fn bounding_center_and_radii(&self) -> (f64, f64, f64, f64, f64) {
        self.bounding_center_and_radii_in_frame(1.0, 1.0)
    }

    /// Center `(cx, cy)`, semi-axes `(rx, ry)` in normalized `[0..1]` coords, and clockwise
    /// pixel-space rotation `rot_deg`, properly accounting for frame aspect ratio `frame_w / frame_h`.
    pub fn bounding_center_and_radii_in_frame(
        &self,
        frame_w: f64,
        frame_h: f64,
    ) -> (f64, f64, f64, f64, f64) {
        let fw = frame_w.max(1.0);
        let fh = frame_h.max(1.0);
        match self {
            Self::Ellipse {
                center_x,
                center_y,
                radius_x,
                radius_y,
                rotation_deg,
            } => (*center_x, *center_y, *radius_x, *radius_y, *rotation_deg),
            Self::Quad { corners } => {
                let cx = corners.iter().map(|c| c.0).sum::<f64>() * 0.25;
                let cy = corners.iter().map(|c| c.1).sum::<f64>() * 0.25;
                // Measure top edge (0->1) and left edge (0->3) in isotropic pixel space so
                // rotation angle and semi-axes are not skewed by non-square frame aspect ratios.
                let top_dx_px = (corners[1].0 - corners[0].0) * fw;
                let top_dy_px = (corners[1].1 - corners[0].1) * fh;
                let left_dx_px = (corners[3].0 - corners[0].0) * fw;
                let left_dy_px = (corners[3].1 - corners[0].1) * fh;
                let w_px = top_dx_px.hypot(top_dy_px);
                let h_px = left_dx_px.hypot(left_dy_px);
                let rot = top_dy_px.atan2(top_dx_px).to_degrees();
                if w_px > 1e-6 && h_px > 1e-6 {
                    (cx, cy, (w_px / fw) * 0.5, (h_px / fh) * 0.5, rot)
                } else {
                    let min_x = corners.iter().map(|c| c.0).fold(f64::INFINITY, f64::min);
                    let max_x = corners
                        .iter()
                        .map(|c| c.0)
                        .fold(f64::NEG_INFINITY, f64::max);
                    let min_y = corners.iter().map(|c| c.1).fold(f64::INFINITY, f64::min);
                    let max_y = corners
                        .iter()
                        .map(|c| c.1)
                        .fold(f64::NEG_INFINITY, f64::max);
                    (cx, cy, (max_x - min_x) * 0.5, (max_y - min_y) * 0.5, 0.0)
                }
            }
            Self::Bezier { vertices, .. } if !vertices.is_empty() => {
                let min_x = vertices.iter().map(|v| v.x).fold(f64::INFINITY, f64::min);
                let max_x = vertices
                    .iter()
                    .map(|v| v.x)
                    .fold(f64::NEG_INFINITY, f64::max);
                let min_y = vertices.iter().map(|v| v.y).fold(f64::INFINITY, f64::min);
                let max_y = vertices
                    .iter()
                    .map(|v| v.y)
                    .fold(f64::NEG_INFINITY, f64::max);
                (
                    (min_x + max_x) * 0.5,
                    (min_y + max_y) * 0.5,
                    (max_x - min_x) * 0.5,
                    (max_y - min_y) * 0.5,
                    0.0,
                )
            }
            _ => (0.5, 0.5, 0.1, 0.1, 0.0),
        }
    }

    /// Convert any vector mask geometry to closed cubic Bezier vertices in normalized `[0..1]`
    /// coordinates (`+Y` down), suitable for Premiere `AE.ADBE AEMask2` `Path` serialization.
    /// `aspect = frame_width / frame_height` is used when rotating ellipses accurately.
    pub fn to_bezier_vertices(&self, frame_w: f64, frame_h: f64) -> Option<Vec<BezierVertex>> {
        let w = frame_w.max(1.0);
        let h = frame_h.max(1.0);
        match self {
            Self::Ellipse {
                center_x,
                center_y,
                radius_x,
                radius_y,
                rotation_deg,
            } => {
                let rad = rotation_deg.to_radians();
                let (sin_r, cos_r) = rad.sin_cos();
                // Rotate in pixel space around (center_x, center_y), then normalize back to [0..1].
                let rot_pt = |dx_n: f64, dy_n: f64| -> (f64, f64) {
                    let px = dx_n * w;
                    let py = dy_n * h;
                    let rx = px * cos_r - py * sin_r;
                    let ry = px * sin_r + py * cos_r;
                    (center_x + rx / w, center_y + ry / h)
                };
                let kx = radius_x * BEZIER_CIRCLE_KAPPA;
                let ky = radius_y * BEZIER_CIRCLE_KAPPA;
                // Top, Right, Bottom, Left (clockwise in +Y down space, matching Premiere AEMask2)
                let pts = [
                    ((0.0, -*radius_y), (-kx, -*radius_y), (kx, -*radius_y)),
                    ((*radius_x, 0.0), (*radius_x, -ky), (*radius_x, ky)),
                    ((0.0, *radius_y), (kx, *radius_y), (-kx, *radius_y)),
                    ((-*radius_x, 0.0), (-*radius_x, ky), (-*radius_x, -ky)),
                ];
                Some(
                    pts.into_iter()
                        .map(|(p, ip, op)| {
                            let (x, y) = rot_pt(p.0, p.1);
                            let (ix, iy) = rot_pt(ip.0, ip.1);
                            let (ox, oy) = rot_pt(op.0, op.1);
                            BezierVertex {
                                x,
                                y,
                                in_x: ix,
                                in_y: iy,
                                out_x: ox,
                                out_y: oy,
                                smooth: true,
                            }
                        })
                        .collect(),
                )
            }
            Self::Quad { corners } => Some(
                corners
                    .iter()
                    .map(|&(x, y)| BezierVertex {
                        x,
                        y,
                        in_x: x,
                        in_y: y,
                        out_x: x,
                        out_y: y,
                        smooth: false,
                    })
                    .collect(),
            ),
            Self::Bezier { vertices, .. } if !vertices.is_empty() => Some(vertices.clone()),
            _ => None,
        }
    }
}

/// Multiply two row-major 3×3 matrices `a * b`.
pub fn mat3_mul(a: &[f64; 9], b: &[f64; 9]) -> [f64; 9] {
    let mut out = [0.0; 9];
    for r in 0..3 {
        for c in 0..3 {
            out[r * 3 + c] = a[r * 3] * b[c] + a[r * 3 + 1] * b[3 + c] + a[r * 3 + 2] * b[6 + c];
        }
    }
    out
}

/// Invert a row-major 3×3 matrix (returns `None` if singular).
pub fn mat3_inv(m: &[f64; 9]) -> Option<[f64; 9]> {
    let c00 = m[4] * m[8] - m[5] * m[7];
    let c01 = -(m[3] * m[8] - m[5] * m[6]);
    let c02 = m[3] * m[7] - m[4] * m[6];
    let c10 = -(m[1] * m[8] - m[2] * m[7]);
    let c11 = m[0] * m[8] - m[2] * m[6];
    let c12 = -(m[0] * m[7] - m[1] * m[6]);
    let c20 = m[1] * m[5] - m[2] * m[4];
    let c21 = -(m[0] * m[5] - m[2] * m[3]);
    let c22 = m[0] * m[4] - m[1] * m[3];
    let det = m[0] * c00 + m[1] * c01 + m[2] * c02;
    if det.abs() < 1e-12 || !det.is_finite() {
        return None;
    }
    let inv = 1.0 / det;
    let out = [
        c00 * inv,
        c10 * inv,
        c20 * inv,
        c01 * inv,
        c11 * inv,
        c21 * inv,
        c02 * inv,
        c12 * inv,
        c22 * inv,
    ];
    out.iter().all(|v| v.is_finite()).then_some(out)
}

/// Transpose a 3×3 matrix (converts between row-major and column-major layout).
pub fn mat3_transpose(m: &[f64; 9]) -> [f64; 9] {
    [m[0], m[3], m[6], m[1], m[4], m[7], m[2], m[5], m[8]]
}

/// Apply a row-major 3×3 projective homography to 2D point `(x, y)`.
pub fn mat3_apply_point(h: &[f64; 9], x: f64, y: f64) -> (f64, f64) {
    let xp = h[0] * x + h[1] * y + h[2];
    let yp = h[3] * x + h[4] * y + h[5];
    let wp = h[6] * x + h[7] * y + h[8];
    if wp.abs() > 1e-9 {
        (xp / wp, yp / wp)
    } else {
        (x, y)
    }
}

/// Convert a row-major 3×3 homography from Resolve centered-pixel space (`+X` right, `+Y` up)
/// to canonical normalized `[0..1]` space (`+X` right, `+Y` down).
pub fn homography_resolve_px_to_norm(h_px: &[f64; 9], frame_w: f64, frame_h: f64) -> [f64; 9] {
    let w = frame_w.max(1.0);
    let h = frame_h.max(1.0);
    let p = [w, 0.0, -0.5 * w, 0.0, -h, 0.5 * h, 0.0, 0.0, 1.0];
    let p_inv = [1.0 / w, 0.0, 0.5, 0.0, -1.0 / h, 0.5, 0.0, 0.0, 1.0];
    mat3_mul(&p_inv, &mat3_mul(h_px, &p))
}

/// Convert a row-major 3×3 homography from canonical normalized `[0..1]` space (`+Y` down)
/// to Resolve centered-pixel space (`+X` right, `+Y` up).
pub fn homography_norm_to_resolve_px(h_norm: &[f64; 9], frame_w: f64, frame_h: f64) -> [f64; 9] {
    let w = frame_w.max(1.0);
    let h = frame_h.max(1.0);
    let p = [w, 0.0, -0.5 * w, 0.0, -h, 0.5 * h, 0.0, 0.0, 1.0];
    let p_inv = [1.0 / w, 0.0, 0.5, 0.0, -1.0 / h, 0.5, 0.0, 0.0, 1.0];
    mat3_mul(&p, &mat3_mul(h_norm, &p_inv))
}

/// Decompose a canonical normalized `[0..1]` homography `h_norm` applied to an ellipse centered at
/// `(cx0, cy0)` with semi-axes `(rx0, ry0)` and initial clockwise rotation `rot0_deg` into
/// approximate tracked `(cx, cy, rx, ry, rot_deg)`.
#[allow(clippy::too_many_arguments)]
pub fn decompose_homography_for_ellipse(
    h_norm: &[f64; 9],
    cx0: f64,
    cy0: f64,
    rx0: f64,
    ry0: f64,
    rot0_deg: f64,
    frame_w: f64,
    frame_h: f64,
) -> (f64, f64, f64, f64, f64) {
    let w = frame_w.max(1.0);
    let h = frame_h.max(1.0);
    let eval = |x: f64, y: f64| -> Option<(f64, f64)> {
        let wp = h_norm[6] * x + h_norm[7] * y + h_norm[8];
        if !wp.is_finite() || wp.abs() <= 1e-9 {
            return None;
        }
        let xp = (h_norm[0] * x + h_norm[1] * y + h_norm[2]) / wp;
        let yp = (h_norm[3] * x + h_norm[4] * y + h_norm[5]) / wp;
        (xp.is_finite() && yp.is_finite()).then_some((xp, yp))
    };
    let (sin0, cos0) = rot0_deg.to_radians().sin_cos();
    let rx_px = rx0 * w;
    let ry_px = ry0 * h;
    let r_tip_x = cx0 + (rx_px * cos0) / w;
    let r_tip_y = cy0 + (rx_px * sin0) / h;
    let b_tip_x = cx0 - (ry_px * sin0) / w;
    let b_tip_y = cy0 + (ry_px * cos0) / h;

    let (Some((cx, cy)), Some((px_r, py_r)), Some((px_b, py_b))) =
        (eval(cx0, cy0), eval(r_tip_x, r_tip_y), eval(b_tip_x, b_tip_y))
    else {
        return (cx0, cy0, rx0.max(1e-4), ry0.max(1e-4), rot0_deg);
    };
    let dx_r_px = (px_r - cx) * w;
    let dy_r_px = (py_r - cy) * h;
    let dx_b_px = (px_b - cx) * w;
    let dy_b_px = (py_b - cy) * h;
    let rx = (dx_r_px.hypot(dy_r_px) / w).max(1e-4);
    let ry = (dx_b_px.hypot(dy_b_px) / h).max(1e-4);
    let rot_deg = dy_r_px.atan2(dx_r_px).to_degrees();
    if !rx.is_finite() || !ry.is_finite() || !rot_deg.is_finite() {
        return (cx0, cy0, rx0.max(1e-4), ry0.max(1e-4), rot0_deg);
    }
    (cx, cy, rx, ry, rot_deg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn homography_round_trip_resolve_norm() {
        let h_px = [
            1.4346, 0.27912, 620.995, -0.02546, 0.83263, 4.87507, 0.000435, -4.21e-6, 1.26111,
        ];
        let h_norm = homography_resolve_px_to_norm(&h_px, 1920.0, 1080.0);
        let back = homography_norm_to_resolve_px(&h_norm, 1920.0, 1080.0);
        for (a, b) in h_px.iter().zip(back.iter()) {
            assert!((a - b).abs() < 1e-6, "expected {a}, got {b}");
        }
        // Verify point mapping matches Resolve Cloud Tracker frame 709!
        let nx0 = 0.5 + (-592.188 / 1920.0);
        let ny0 = 0.5 - (334.002 / 1080.0);
        let (nx1, ny1) = mat3_apply_point(&h_norm, nx0, ny0);
        let px1 = (nx1 - 0.5) * 1920.0;
        let py1 = (0.5 - ny1) * 1080.0;
        assert!((px1 - (-135.06)).abs() < 0.2, "px1={px1}");
        assert!((py1 - 297.46).abs() < 0.2, "py1={py1}");
    }

    #[test]
    fn ellipse_to_bezier_matches_kappa() {
        let geom = MaskGeometry::Ellipse {
            center_x: 0.3,
            center_y: 0.75,
            radius_x: 0.06,
            radius_y: 0.16,
            rotation_deg: 0.0,
        };
        let verts = geom.to_bezier_vertices(1920.0, 1080.0).unwrap();
        assert_eq!(verts.len(), 4);
        assert!(verts[0].smooth);
        assert!((verts[0].x - 0.3).abs() < 1e-9);
        assert!((verts[0].y - (0.75 - 0.16)).abs() < 1e-9);
        assert!((verts[0].out_x - (0.3 + 0.06 * BEZIER_CIRCLE_KAPPA)).abs() < 1e-9);
    }

    #[test]
    fn intersect_inverted_normalizes_to_subtract() {
        let mask = MaskLayer {
            name: "Wall".into(),
            blend_mode: MaskBlendMode::Intersect,
            inverted: true,
            enabled: true,
            opacity: 100.0,
            feather: 0.0,
            expansion: 0.0,
            geometry: MaskGeometry::Quad {
                corners: [(0.5, 0.2), (0.8, 0.2), (0.8, 0.8), (0.5, 0.8)],
            },
            keyframes: Vec::new(),
        };
        assert_eq!(
            mask.normalized_blend_and_invert(),
            (MaskBlendMode::Subtract, false)
        );
    }

    #[test]
    fn quad_aspect_and_homography_preserve_rotation_on_16_9() {
        // 200x200 pixel square rotated 45° CW at center of 1920x1080 frame
        let w = 1920.0;
        let h = 1080.0;
        let (s, c) = 45.0_f64.to_radians().sin_cos();
        let half = 100.0;
        let rot = |dx: f64, dy: f64| -> (f64, f64) {
            let rx = dx * c - dy * s;
            let ry = dx * s + dy * c;
            (0.5 + rx / w, 0.5 + ry / h)
        };
        let quad = MaskGeometry::Quad {
            corners: [
                rot(-half, -half),
                rot(half, -half),
                rot(half, half),
                rot(-half, half),
            ],
        };
        let (cx, cy, rx, ry, rot_deg) = quad.bounding_center_and_radii_in_frame(w, h);
        assert!((cx - 0.5).abs() < 1e-6);
        assert!((cy - 0.5).abs() < 1e-6);
        assert!((rx * w - half).abs() < 1e-4);
        assert!((ry * h - half).abs() < 1e-4);
        assert!((rot_deg - 45.0).abs() < 1e-4, "expected 45 deg, got {rot_deg}");

        let ident = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
        let (dcx, dcy, drx, dry, drot) =
            decompose_homography_for_ellipse(&ident, 0.4, 0.6, 0.08, 0.12, 33.0, w, h);
        assert!((dcx - 0.4).abs() < 1e-6);
        assert!((dcy - 0.6).abs() < 1e-6);
        assert!((drx - 0.08).abs() < 1e-6);
        assert!((dry - 0.12).abs() < 1e-6);
        assert!((drot - 33.0).abs() < 1e-4, "expected 33 deg, got {drot}");
    }
}

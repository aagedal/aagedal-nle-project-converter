//! Pure-Rust Avid Media Composer (`.avp` / `.avb` / project folder) reader.
//!
//! Decodes Avid `DomainDJBO` / `AObjDoc` binary project & bin files directly without
//! Media Composer or AAF exports, extracting:
//! - Project & bin hierarchy (`.avp`, `Settings.xml`, nested `.avb` bins)
//! - Full `MasterMob → FileMob → ImportMob` media paths, interlaced/progressive raster sizes,
//!   source timecodes, and multi-channel audio metadata
//! - Multi-track video & individually trimmed mono audio tracks (`A1..AN`, exact `audio_channel` mapping)
//! - Video & audio transitions (`EFF2_BLEND_DISSOLVE`, `BLEND_AUDIO_DISSOLVE`, wipes/dips) with
//!   frame-accurate cut-point handle trimming
//! - Audio clip gain, pan (`PVOL`), and volume automation keyframes (`CTRL`)
//! - Avid Titler+ titles (`AVUP` `AvidAVX1003000000` database + `_TTEXT` UTF-8 fallback)
//! - Avid Paint / Blur Effect masks (`BZFX` Bezier / Ellipse / Quad) and 2D tracker curves
//!   (`TKMN` / `TKPA` / `TKDA` / `PRCL`, including negative pre-trim frame offsets)
//! - Avid Color Correction (`EFF2_RGB_COLOR_CORRECTION`) primary grades

pub mod aobj;
pub mod effects;
pub mod reader;

pub use reader::{
    AvidReader, is_avid_project_dir, parse_avb_bytes, read_avid_bin_file, read_avid_project,
};

#[cfg(test)]
mod tests {
    use super::*;
    use nle_core::{ClipSourceKind, MaskGeometry, MediaKind, NleFormat, TextAlignment};

    /// Minimal little-endian `DomainDJBO` / `AObjDoc` builder for deterministic pure-Rust tests.
    struct AvbBuilder {
        objects: Vec<([u8; 4], Vec<u8>)>,
    }

    impl AvbBuilder {
        fn new() -> Self {
            Self {
                objects: Vec::new(),
            }
        }

        fn add(&mut self, class_id: &[u8; 4], body: Vec<u8>) -> u32 {
            self.objects.push((*class_id, body));
            self.objects.len() as u32 // 1-indexed
        }

        fn finish(&self, root_type: &[u8; 4]) -> Vec<u8> {
            let mut out = Vec::new();
            out.extend_from_slice(&6u16.to_le_bytes());
            out.extend_from_slice(b"Domain");
            out.extend_from_slice(b"DJBO");
            out.extend_from_slice(&7u16.to_le_bytes());
            out.extend_from_slice(b"AObjDoc");
            out.push(4);
            let ts = b"2026/11/30 13:24:51";
            out.extend_from_slice(&(ts.len() as u16).to_le_bytes());
            out.extend_from_slice(ts);
            let cnt = self.objects.len() as u32;
            out.extend_from_slice(&cnt.to_le_bytes());
            out.extend_from_slice(&cnt.to_le_bytes());
            out.extend_from_slice(b"IIII");
            out.extend_from_slice(&[0u8; 8]);
            let mut rt = *root_type;
            rt.reverse();
            out.extend_from_slice(&rt);
            out.extend_from_slice(b"evTA");
            let app = b"Media Composer 26.8.0.58987   ";
            out.extend_from_slice(&(app.len() as u16).to_le_bytes());
            out.extend_from_slice(app);
            out.extend_from_slice(&[0u8; 16]);
            for (cid, body) in &self.objects {
                let mut rev = *cid;
                rev.reverse();
                out.extend_from_slice(&rev);
                out.extend_from_slice(&(body.len() as u32).to_le_bytes());
                out.extend_from_slice(body);
            }
            out
        }
    }

    fn write_opt_str(buf: &mut Vec<u8>, s: Option<&str>) {
        match s {
            None => buf.extend_from_slice(&0xffffu16.to_le_bytes()),
            Some(v) => {
                buf.extend_from_slice(&(v.len() as u16).to_le_bytes());
                buf.extend_from_slice(v.as_bytes());
            }
        }
    }

    fn write_cpnt(
        buf: &mut Vec<u8>,
        mk: u16,
        fps: u32,
        name: Option<&str>,
        eff: Option<&str>,
        attrs_ref: u32,
        prls_prop: Option<u32>,
    ) {
        buf.extend_from_slice(&[0x02, 0x03]);
        buf.extend_from_slice(&0u32.to_le_bytes());
        buf.extend_from_slice(&0u32.to_le_bytes());
        buf.extend_from_slice(&mk.to_le_bytes());
        buf.extend_from_slice(&fps.to_le_bytes());
        buf.extend_from_slice(&0u16.to_le_bytes());
        write_opt_str(buf, name);
        write_opt_str(buf, eff);
        buf.extend_from_slice(&attrs_ref.to_le_bytes());
        buf.extend_from_slice(&0u32.to_le_bytes());
        buf.extend_from_slice(&0u32.to_le_bytes());
        if let Some(prls) = prls_prop {
            buf.extend_from_slice(&[0x01, 0x01, 0x48]);
            buf.extend_from_slice(&(prls as i32).to_le_bytes());
        } else {
            buf.extend_from_slice(&[0x01, 0x01, 0x48, 0, 0, 0, 0]);
        }
    }

    enum TestAttr<'a> {
        Int(&'a str, i32),
        Str(&'a str, &'a str),
        Bytes(&'a str, &'a [u8]),
    }

    fn build_attr(items: &[TestAttr<'_>]) -> Vec<u8> {
        let mut b = vec![0x02, 0x01];
        b.extend_from_slice(&(items.len() as u32).to_le_bytes());
        for it in items {
            match *it {
                TestAttr::Int(k, v) => {
                    b.extend_from_slice(&1u32.to_le_bytes());
                    b.extend_from_slice(&(k.len() as u16).to_le_bytes());
                    b.extend_from_slice(k.as_bytes());
                    b.extend_from_slice(&v.to_le_bytes());
                }
                TestAttr::Str(k, v) => {
                    b.extend_from_slice(&2u32.to_le_bytes());
                    b.extend_from_slice(&(k.len() as u16).to_le_bytes());
                    b.extend_from_slice(k.as_bytes());
                    b.extend_from_slice(&(v.len() as u16).to_le_bytes());
                    b.extend_from_slice(v.as_bytes());
                }
                TestAttr::Bytes(k, v) => {
                    b.extend_from_slice(&4u32.to_le_bytes());
                    b.extend_from_slice(&(k.len() as u16).to_le_bytes());
                    b.extend_from_slice(k.as_bytes());
                    b.extend_from_slice(&(v.len() as u32).to_le_bytes());
                    b.extend_from_slice(v);
                }
            }
        }
        b.push(0x03);
        b
    }

    fn build_file(path: &str) -> Vec<u8> {
        let mut b = vec![0x02, 0x02, 0x00, 0x00];
        b.extend_from_slice(&[0x01, 0x02, 0x4c]);
        b.extend_from_slice(&(path.len() as u32).to_le_bytes());
        b.extend_from_slice(path.as_bytes());
        b.push(0x03);
        b
    }

    fn build_cdci(loc_ref: u32, w: u32, field_h: u32, fps: u32, len: u32, interlaced: bool) -> Vec<u8> {
        let mut b = vec![0x02, 0x03, 0x01];
        b.extend_from_slice(&loc_ref.to_le_bytes());
        b.extend_from_slice(&0u32.to_le_bytes());
        b.push(0);
        b.extend_from_slice(&[0x02, 0x03]);
        b.extend_from_slice(&fps.to_le_bytes());
        b.extend_from_slice(&0u16.to_le_bytes());
        b.extend_from_slice(&len.to_le_bytes());
        b.extend_from_slice(&0u32.to_le_bytes());
        b.extend_from_slice(&6u16.to_le_bytes());
        b.extend_from_slice(&[0x02, 0x02]);
        for v in [field_h, w, field_h, w, 0, 0, field_h, w, 0, 0] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        let layout: u16 = if interlaced { 1 } else { 0 };
        b.extend_from_slice(&layout.to_le_bytes());
        b.push(0x03);
        b
    }

    fn build_pcma(loc_ref: u32, sample_rate: u32, samples: u32) -> Vec<u8> {
        let mut b = vec![0x02, 0x03, 0x01];
        b.extend_from_slice(&loc_ref.to_le_bytes());
        b.extend_from_slice(&0u32.to_le_bytes());
        b.push(0);
        b.extend_from_slice(&[0x02, 0x03]);
        b.extend_from_slice(&sample_rate.to_le_bytes());
        b.extend_from_slice(&0u16.to_le_bytes());
        b.extend_from_slice(&samples.to_le_bytes());
        b.push(0x03);
        b
    }

    fn build_mdes(loc_ref: u32) -> Vec<u8> {
        let mut b = vec![0x02, 0x03, 0x05];
        b.extend_from_slice(&loc_ref.to_le_bytes());
        b.extend_from_slice(&0u32.to_le_bytes());
        b.push(0);
        b.push(0x03);
        b
    }

    fn build_sclp(mk: u16, len: u32, mob_id: [u8; 8], track_id: u16, start_time: i32) -> Vec<u8> {
        let mut b = Vec::new();
        write_cpnt(&mut b, mk, 25, None, None, 0, None);
        b.extend_from_slice(&[0x02, 0x01]);
        b.extend_from_slice(&len.to_le_bytes());
        b.extend_from_slice(&[0x02, 0x03]);
        b.extend_from_slice(&mob_id);
        b.extend_from_slice(&track_id.to_le_bytes());
        b.extend_from_slice(&start_time.to_le_bytes());
        b.push(0x03);
        b
    }

    fn build_fill(mk: u16, len: u32) -> Vec<u8> {
        let mut b = Vec::new();
        write_cpnt(&mut b, mk, 25, None, None, 0, None);
        b.extend_from_slice(&[0x02, 0x01]);
        b.extend_from_slice(&len.to_le_bytes());
        b.push(0x03);
        b
    }

    fn build_tccp(len: u32, start_tc: i32, fps: u16) -> Vec<u8> {
        let mut b = Vec::new();
        write_cpnt(&mut b, 3, fps as u32, None, None, 0, None);
        b.extend_from_slice(&[0x02, 0x01]);
        b.extend_from_slice(&len.to_le_bytes());
        b.extend_from_slice(&[0x02, 0x01]);
        b.extend_from_slice(&start_tc.to_le_bytes());
        b.extend_from_slice(&fps.to_le_bytes());
        b.push(0);
        b.push(0x03);
        b
    }

    fn build_sequ(mk: u16, comps: &[u32]) -> Vec<u8> {
        let mut b = Vec::new();
        write_cpnt(&mut b, mk, 25, None, None, 0, None);
        b.extend_from_slice(&[0x02, 0x03]);
        b.extend_from_slice(&(comps.len() as u32).to_le_bytes());
        for c in comps {
            b.extend_from_slice(&c.to_le_bytes());
        }
        b.push(0x03);
        b
    }

    fn build_cmpo(
        name: Option<&str>,
        mob_id: [u8; 8],
        mob_type: u8,
        len: u32,
        desc_ref: u32,
        attrs_ref: u32,
        tracks: &[(u16, u32, u32)], // (label, comp_ref, track_attrs_ref)
    ) -> Vec<u8> {
        let mut b = Vec::new();
        write_cpnt(&mut b, 0, 25, name, None, attrs_ref, None);
        b.extend_from_slice(&[0x02, 0x08, 0x00]);
        b.extend_from_slice(&len.to_le_bytes());
        b.extend_from_slice(&0u32.to_le_bytes());
        b.extend_from_slice(&(tracks.len() as u32).to_le_bytes());
        for &(label, comp_ref, t_attr) in tracks {
            let flags: u16 = if t_attr != 0 { 0x0205 } else { 0x0005 };
            b.extend_from_slice(&flags.to_le_bytes());
            b.extend_from_slice(&label.to_le_bytes());
            if t_attr != 0 {
                b.extend_from_slice(&t_attr.to_le_bytes());
            }
            b.extend_from_slice(&comp_ref.to_le_bytes());
        }
        b.extend_from_slice(&[0x02, 0x02]);
        b.extend_from_slice(&mob_id);
        b.extend_from_slice(&0u32.to_le_bytes());
        b.push(mob_type);
        b.extend_from_slice(&0u32.to_le_bytes()); // usage_code
        b.extend_from_slice(&desc_ref.to_le_bytes());
        b.push(0x03);
        b
    }

    fn build_tnfx(mk: u16, eff: &str, len: u32, cut_point: u32) -> Vec<u8> {
        let mut b = Vec::new();
        write_cpnt(&mut b, mk, 25, None, Some(eff), 0, None);
        b.extend_from_slice(&[0x02, 0x08, 0x01]);
        b.extend_from_slice(&len.to_le_bytes());
        b.extend_from_slice(&0u32.to_le_bytes());
        b.extend_from_slice(&0u32.to_le_bytes());
        b.extend_from_slice(&[0x02, 0x01]);
        b.extend_from_slice(&cut_point.to_le_bytes());
        b.push(0x03);
        b
    }

    fn build_tkfx(
        eff: &str,
        len: u32,
        inner_comp: u32,
        attrs_ref: u32,
        fxps_ref: u32,
        tkmn_ref: u32,
        prls_ref: Option<u32>,
    ) -> Vec<u8> {
        let mut b = Vec::new();
        write_cpnt(&mut b, 1, 25, None, Some(eff), attrs_ref, prls_ref);
        b.extend_from_slice(&[0x02, 0x08, 0x00]);
        b.extend_from_slice(&len.to_le_bytes());
        b.extend_from_slice(&0u32.to_le_bytes());
        b.extend_from_slice(&1u32.to_le_bytes());
        b.extend_from_slice(&0x0005u16.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&inner_comp.to_le_bytes());
        b.extend_from_slice(&[0x02, 0x06]);
        b.extend_from_slice(&[0u8; 24]);
        b.extend_from_slice(&fxps_ref.to_le_bytes());
        b.extend_from_slice(&0u16.to_le_bytes());
        b.extend_from_slice(&[0x01, 0x02, 0x48]);
        b.extend_from_slice(&(tkmn_ref as i32).to_le_bytes());
        b.push(0x03);
        b
    }

    fn build_pvol(
        len: u32,
        inner_sclp: u32,
        ctrl_ref: Option<u32>,
        gain_raw: u32,
        pan_raw: u32,
        has_gain: bool,
        has_pan: bool,
    ) -> Vec<u8> {
        let mut b = Vec::new();
        write_cpnt(&mut b, 2, 25, None, Some("Audio Pan Volume"), 0, None);
        b.extend_from_slice(&[0x02, 0x08, 0x00]);
        b.extend_from_slice(&len.to_le_bytes());
        b.extend_from_slice(&0u32.to_le_bytes());
        let ntracks: u32 = if ctrl_ref.is_some() { 2 } else { 1 };
        b.extend_from_slice(&ntracks.to_le_bytes());
        b.extend_from_slice(&0x0005u16.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&inner_sclp.to_le_bytes());
        if let Some(cr) = ctrl_ref {
            b.extend_from_slice(&0x0024u16.to_le_bytes());
            b.extend_from_slice(&cr.to_le_bytes());
            b.extend_from_slice(&1000u16.to_le_bytes());
        }
        b.extend_from_slice(&[0x02, 0x06]);
        b.extend_from_slice(&[0u8; 30]);
        b.extend_from_slice(&[0x02, 0x05]);
        b.extend_from_slice(&gain_raw.to_le_bytes());
        b.extend_from_slice(&pan_raw.to_le_bytes());
        b.push(0);
        b.push(u8::from(has_gain));
        b.push(u8::from(has_pan));
        b.push(0x03);
        b
    }

    fn build_ctrl(len: u32, pts: &[(i32, u32, u32)]) -> Vec<u8> {
        let mut b = Vec::new();
        write_cpnt(&mut b, 10, 25, None, None, 0, None);
        b.extend_from_slice(&[0x02, 0x01]);
        b.extend_from_slice(&len.to_le_bytes());
        b.extend_from_slice(&[0x02, 0x03]);
        b.extend_from_slice(&3u32.to_le_bytes());
        b.extend_from_slice(&(pts.len() as u32).to_le_bytes());
        for &(num, den, val) in pts {
            b.extend_from_slice(&num.to_le_bytes());
            b.extend_from_slice(&den.to_le_bytes());
            b.extend_from_slice(&1u32.to_le_bytes());
            b.push(1);
            b.extend_from_slice(&val.to_le_bytes());
            b.extend_from_slice(&[1, 0, 0, 0, 0, 0]);
        }
        b.push(0x03);
        b
    }

    fn build_prit_f64(uuid_str: &str, val: f64) -> Vec<u8> {
        let mut b = vec![0x02, 0x02];
        let u = uuid::Uuid::parse_str(uuid_str).unwrap();
        b.extend_from_slice(&u.to_bytes_le());
        b.extend_from_slice(&2u16.to_le_bytes());
        b.extend_from_slice(&val.to_le_bytes());
        write_opt_str(&mut b, None);
        b.push(1);
        b.extend_from_slice(&0u32.to_le_bytes());
        b.push(0x03);
        b
    }

    fn build_prit_ref(uuid_str: &str, obj_ref: u32) -> Vec<u8> {
        let mut b = vec![0x02, 0x02];
        let u = uuid::Uuid::parse_str(uuid_str).unwrap();
        b.extend_from_slice(&u.to_bytes_le());
        b.extend_from_slice(&4u16.to_le_bytes());
        b.extend_from_slice(&obj_ref.to_le_bytes());
        write_opt_str(&mut b, None);
        b.push(1);
        b.extend_from_slice(&0u32.to_le_bytes());
        b.push(0x03);
        b
    }

    fn build_prls(prits: &[u32]) -> Vec<u8> {
        let mut b = vec![0x02, 0x01];
        b.extend_from_slice(&(prits.len() as u32).to_le_bytes());
        for r in prits {
            b.extend_from_slice(&r.to_le_bytes());
        }
        b.push(0x03);
        b
    }

    fn build_avup(text: &str) -> Vec<u8> {
        let mut b = vec![0x02, 0x01, b'I', b'I'];
        b.extend_from_slice(&[0u8; 16]);
        let payload = text.as_bytes();
        b.extend_from_slice(&((payload.len() + 4) as u32).to_le_bytes());
        b.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        b.extend_from_slice(payload);
        b.push(0x03);
        b
    }

    fn build_bzfx_fxps(shape_id: u32, blur: f64) -> Vec<u8> {
        let mut bz = vec![0u8; 0x120 + 4 * 62];
        bz[0..4].copy_from_slice(b"BZFX");
        bz[0x10..0x14].copy_from_slice(&shape_id.to_be_bytes());
        bz[0x23..0x2b].copy_from_slice(&100.0f64.to_be_bytes());
        bz[0x45..0x4d].copy_from_slice(&blur.to_be_bytes());
        bz[0x4d..0x55].copy_from_slice(&blur.to_be_bytes());
        bz[0x118..0x11c].copy_from_slice(&4u32.to_be_bytes());

        // 4-vertex oval centered at (50, 0) with rx=100, ry=60 in Avid [-500..+500] space
        let verts: [(f64, f64, f64, f64, f64, f64); 4] = [
            (50.0, -60.0, -55.0, 0.0, 55.0, 0.0),
            (150.0, 0.0, 0.0, -33.0, 0.0, 33.0),
            (50.0, 60.0, 55.0, 0.0, -55.0, 0.0),
            (-50.0, 0.0, 0.0, 33.0, 0.0, -33.0),
        ];
        for (i, (x, y, ix, iy, ox, oy)) in verts.into_iter().enumerate() {
            let vp = 0x120 + i * 62;
            bz[vp + 9] = 2;
            bz[vp + 10..vp + 18].copy_from_slice(&x.to_be_bytes());
            bz[vp + 18..vp + 26].copy_from_slice(&y.to_be_bytes());
            bz[vp + 26..vp + 34].copy_from_slice(&ix.to_be_bytes());
            bz[vp + 34..vp + 42].copy_from_slice(&iy.to_be_bytes());
            bz[vp + 42..vp + 50].copy_from_slice(&ox.to_be_bytes());
            bz[vp + 50..vp + 58].copy_from_slice(&oy.to_be_bytes());
        }
        bz.push(0x03);
        bz
    }

    fn build_prcl(len: u32, pts: &[(i32, u32, f64)]) -> Vec<u8> {
        let mut b = Vec::new();
        write_cpnt(&mut b, 10, 25, None, None, 0, None);
        b.extend_from_slice(&[0x02, 0x01]);
        b.extend_from_slice(&len.to_le_bytes());
        b.extend_from_slice(&[0x02, 0x01]);
        b.extend_from_slice(&3u32.to_le_bytes());
        b.extend_from_slice(&2u16.to_le_bytes());
        b.extend_from_slice(&(pts.len() as u32).to_le_bytes());
        for &(num, den, val) in pts {
            b.extend_from_slice(&num.to_le_bytes());
            b.extend_from_slice(&den.to_le_bytes());
            b.extend_from_slice(&1u32.to_le_bytes());
            b.extend_from_slice(&val.to_le_bytes());
            b.extend_from_slice(&0u16.to_le_bytes());
        }
        b.push(0x03);
        b
    }

    #[test]
    fn parses_synthetic_avid_bin_with_title_tracked_blur_color_audio_trims_and_transitions() {
        let mut b = AvbBuilder::new();

        // Media asset: /Media/ShotA.MXF (1920x1080i @ 25fps, 2 mono audio channels, start TC 00:01:00:00 = 1500)
        let file_a = b.add(b"FILE", build_file("/Media/ShotA.MXF"));
        let mdes_a = b.add(b"MDES", build_mdes(file_a));
        let tccp_a = b.add(b"TCCP", build_tccp(1000, 1500, 25));
        let import_mob_id = [1, 2, 3, 4, 5, 6, 7, 8];
        let _import_mob = b.add(
            b"CMPO",
            build_cmpo(
                Some("ShotA.MXF"),
                import_mob_id,
                3,
                1000,
                mdes_a,
                0,
                &[(1, tccp_a, 0)],
            ),
        );

        let cdci_a = b.add(b"CDCI", build_cdci(0, 1920, 540, 25, 300, true));
        let sclp_v_to_imp = b.add(b"SCLP", build_sclp(1, 300, import_mob_id, 1, 0));
        let file_mob_v_id = [11, 12, 13, 14, 15, 16, 17, 18];
        let _file_mob_v = b.add(
            b"CMPO",
            build_cmpo(None, file_mob_v_id, 3, 300, cdci_a, 0, &[(1, sclp_v_to_imp, 0)]),
        );

        let pcma_1 = b.add(b"PCMA", build_pcma(0, 48000, 576000));
        let sclp_a1_to_imp = b.add(b"SCLP", build_sclp(2, 300, import_mob_id, 1, 0));
        let file_mob_a1_id = [21, 22, 23, 24, 25, 26, 27, 28];
        let _file_mob_a1 = b.add(
            b"CMPO",
            build_cmpo(None, file_mob_a1_id, 3, 300, pcma_1, 0, &[(1, sclp_a1_to_imp, 0)]),
        );

        let pcma_2 = b.add(b"PCMA", build_pcma(0, 48000, 576000));
        let sclp_a2_to_imp = b.add(b"SCLP", build_sclp(2, 300, import_mob_id, 2, 0));
        let file_mob_a2_id = [31, 32, 33, 34, 35, 36, 37, 38];
        let _file_mob_a2 = b.add(
            b"CMPO",
            build_cmpo(None, file_mob_a2_id, 3, 300, pcma_2, 0, &[(2, sclp_a2_to_imp, 0)]),
        );

        // MasterClip CMPO
        let master_id = [41, 42, 43, 44, 45, 46, 47, 48];
        let m_sclp_v = b.add(b"SCLP", build_sclp(1, 300, file_mob_v_id, 1, 0));
        let m_sclp_a1 = b.add(b"SCLP", build_sclp(2, 300, file_mob_a1_id, 1, 0));
        let m_sclp_a2 = b.add(b"SCLP", build_sclp(2, 300, file_mob_a2_id, 2, 0));
        let _master = b.add(
            b"CMPO",
            build_cmpo(
                Some("ShotA"),
                master_id,
                2,
                300,
                0,
                0,
                &[(1, m_sclp_v, 0), (1, m_sclp_a1, 0), (2, m_sclp_a2, 0)],
            ),
        );

        // V1 clip 1: Color Correction (80 + 10 handle = 90 frames, start=10)
        let cc_bright = b.add(b"PRIT", build_prit_f64("016edd14-cc9e-4bbd-91f7-670f2e5d2515", -10.0));
        let cc_gamma = b.add(b"PRIT", build_prit_f64("312db8ed-a40f-42f4-b57b-df89f720a324", 1.2));
        let cc_prls = b.add(b"PRLS", build_prls(&[cc_bright, cc_gamma]));
        let v1_sclp1 = b.add(b"SCLP", build_sclp(1, 90, master_id, 1, 10));
        let v1_sequ1 = b.add(b"SEQU", build_sequ(1, &[v1_sclp1]));
        let v1_cc = b.add(
            b"TKFX",
            build_tkfx("EFF2_RGB_COLOR_CORRECTION", 90, v1_sequ1, 0, 0, 0, Some(cc_prls)),
        );

        // V1 Transition: Cross Dissolve len=20, cut_point=10 (so clip1 ends at 80, clip2 starts at 80)
        let v1_dissolve = b.add(b"TNFX", build_tnfx(1, "EFF2_BLEND_DISSOLVE", 20, 10));

        // V1 clip 2: Tracked Blur Mask (10 handle + 50 visible = 60 frames, with negative pre-trim tracker frames!)
        let shape_id = 0x015e_9575;
        let blur_fxps = b.add(b"FXPS", build_bzfx_fxps(shape_id, 25.0));
        let prcl_x = b.add(
            b"PRCL",
            build_prcl(60, &[(-10, 1, 0.40), (0, 1, 0.45), (59, 1, 0.65)]),
        );
        let prcl_y = b.add(
            b"PRCL",
            build_prcl(60, &[(-10, 1, 0.50), (0, 1, 0.48), (59, 1, 0.30)]),
        );
        // TKPA linking shape_id
        let mut tkpa_body = vec![0u8; 20];
        tkpa_body[0..2].copy_from_slice(&[0x02, 0x01]);
        tkpa_body[14..18].copy_from_slice(&shape_id.to_le_bytes());
        tkpa_body[19] = 0x03;
        let tkpa = b.add(b"TKPA", tkpa_body);
        // TKPS pointing to TKPA
        let mut tkps_body = vec![0x02, 0x01, 4, 0, 0, 0, 0, 0];
        tkps_body.extend_from_slice(&1u32.to_le_bytes());
        tkps_body.extend_from_slice(&tkpa.to_le_bytes());
        tkps_body.push(0x03);
        let tkps = b.add(b"TKPS", tkps_body);
        // TKDA pointing to prcl_x, prcl_y with point name "Point A"
        let mut tkda_body = vec![0u8; 4 + 32 + 4 + 2 + 8 + 1];
        tkda_body[0..4].copy_from_slice(&[0x02, 0x01, 32, 0]);
        tkda_body[4 + 18..4 + 20].copy_from_slice(&7u16.to_le_bytes());
        tkda_body[4 + 20..4 + 27].copy_from_slice(b"Point A");
        let loff = 4 + 32 + 4;
        tkda_body[loff..loff + 2].copy_from_slice(&2u16.to_le_bytes());
        tkda_body[loff + 2..loff + 6].copy_from_slice(&prcl_x.to_le_bytes());
        tkda_body[loff + 6..loff + 10].copy_from_slice(&prcl_y.to_le_bytes());
        tkda_body[loff + 10] = 0x03;
        let tkda = b.add(b"TKDA", tkda_body);
        let mut tkds_body = vec![0x02, 0x01];
        tkds_body.extend_from_slice(&1u32.to_le_bytes());
        tkds_body.extend_from_slice(&tkda.to_le_bytes());
        tkds_body.push(0x03);
        let tkds = b.add(b"TKDS", tkds_body);
        let mut tkmn_body = vec![0x02, 0x01];
        tkmn_body.extend_from_slice(&tkds.to_le_bytes());
        tkmn_body.extend_from_slice(&tkps.to_le_bytes());
        tkmn_body.push(0x03);
        let tkmn = b.add(b"TKMN", tkmn_body);

        let v1_sclp2 = b.add(b"SCLP", build_sclp(1, 60, master_id, 1, 100));
        let v1_sequ2 = b.add(b"SEQU", build_sequ(1, &[v1_sclp2]));
        let v1_blur = b.add(
            b"TKFX",
            build_tkfx("EFF_PAINT_BLUR", 60, v1_sequ2, 0, blur_fxps, tkmn, None),
        );
        let v1_track = b.add(b"SEQU", build_sequ(1, &[v1_cc, v1_dissolve, v1_blur]));

        // V2: Avid Titler+ ("Hello World æøå" using both `Text =` and `Character = { Code = ... }`)
        let titler_db = r#"Version = AvidAVX1003000000
PropCache = {
	Text.Font.Name = {
		Value = {Open Sans}
	}
	Text.Font.Size = {
		Value = 0.0833333358
	}
	Shadow.Enable = {
		Value = True
	}
}
Scene = {
	Layer = {
		Flow = {
			Paragraph = {
				Info = {
					Column = {
						Justify = Center
					}
				}
			}
			Text = H
			Character = {
				Code = e
			}
			Character = {
				Code = l
			}
			Character = {
				Code = l
			}
			Character = {
				Code = o
			}
			Character = {
				Code = { }
			}
			Character = {
				Code = æ
			}
			Character = {
				Code = ø
			}
			Character = {
				Code = å
			}
		}
	}
}
"#;
        let avup = b.add(b"AVUP", build_avup(titler_db));
        let t_prit = b.add(b"PRIT", build_prit_ref("67a614ac-29b6-4afe-b9cc-8107a5dd3468", avup));
        let t_prls = b.add(b"PRLS", build_prls(&[t_prit]));
        let t_attr = b.add(
            b"ATTR",
            build_attr(&[
                TestAttr::Str("_EFFECT_PLUGIN_NAME", "Avid Titler+"),
                TestAttr::Str("_EFFECT_PLUGIN_CLASS", "Title"),
                TestAttr::Bytes("_TTEXT", b"\x00\x00T+: Hello \xc3\xa6\xc3\xb8\xc3\xa5 \x00"),
            ]),
        );
        let t_fill_inner = b.add(b"FILL", build_fill(1, 50));
        let t_tkfx = b.add(
            b"TKFX",
            build_tkfx(
                "E4EEBB07-AFAA-4122-BFA8-0A838BB40A8C",
                50,
                t_fill_inner,
                t_attr,
                0,
                0,
                Some(t_prls),
            ),
        );
        let v2_gap = b.add(b"FILL", build_fill(1, 20));
        let v2_track = b.add(b"SEQU", build_sequ(1, &[v2_gap, t_tkfx]));

        // A1: individually trimmed clip with PVOL (-2.0 dB) + CTRL volume keyframes (0 dB -> -6 dB)
        let a1_sclp = b.add(b"SCLP", build_sclp(2, 80, master_id, 1, 15));
        let minus_2db_raw = (10f64.powf(-2.0 / 20.0) * 536_870_912.0).round() as u32;
        let minus_6db_raw = (10f64.powf(-6.0 / 20.0) * 536_870_912.0).round() as u32;
        let a1_ctrl = b.add(b"CTRL", build_ctrl(80, &[(10, 1, 0x2000_0000), (50, 1, minus_6db_raw)]));
        let a1_pvol = b.add(
            b"PVOL",
            build_pvol(80, a1_sclp, Some(a1_ctrl), minus_2db_raw, 0x4000, true, false),
        );
        let a1_track = b.add(b"SEQU", build_sequ(2, &[a1_pvol]));

        // A2: individually trimmed (12f leading gap, 70f clip with pan +25%, audio dissolve into clip 2)
        let a2_gap = b.add(b"FILL", build_fill(2, 12));
        let a2_sclp1 = b.add(b"SCLP", build_sclp(2, 74, master_id, 2, 27));
        let a2_pvol1 = b.add(
            b"PVOL",
            build_pvol(74, a2_sclp1, None, 0x2000_0000, 16384 + 4096, false, true),
        );
        let a2_dissolve = b.add(b"TNFX", build_tnfx(2, "BLEND_AUDIO_DISSOLVE", 12, 6));
        let a2_sclp2 = b.add(b"SCLP", build_sclp(2, 56, master_id, 2, 104));
        let a2_track = b.add(
            b"SEQU",
            build_sequ(2, &[a2_gap, a2_pvol1, a2_dissolve, a2_sclp2]),
        );

        let seq_tccp = b.add(b"TCCP", build_tccp(130, 90000, 25)); // 01:00:00:00
        let seq_attr = b.add(
            b"ATTR",
            build_attr(&[
                TestAttr::Str("SEQUERNCE_FORMAT_STRING", "HD 1080i/50"),
                TestAttr::Int("_IN", 10),
                TestAttr::Int("_OUT", 120),
            ]),
        );
        let a2_tr_attr = b.add(
            b"ATTR",
            build_attr(&[TestAttr::Int("AudioMixerCompMute", 1)]),
        );
        let _seq = b.add(
            b"CMPO",
            build_cmpo(
                Some("Test Interlaced50i"),
                [91, 92, 93, 94, 95, 96, 97, 98],
                1,
                130,
                0,
                seq_attr,
                &[
                    (1, seq_tccp, 0),
                    (1, v1_track, 0),
                    (2, v2_track, 0),
                    (1, a1_track, 0),
                    (2, a2_track, a2_tr_attr),
                ],
            ),
        );

        let raw = b.finish(b"ATob");
        let project = parse_avb_bytes(&raw, "Test Bin").expect("parse synthetic avb");

        assert_eq!(project.source_format, NleFormat::AvidMediaComposer);
        assert_eq!(project.media_assets.len(), 1);
        let asset = &project.media_assets[0];
        assert_eq!(asset.path, "/Media/ShotA.MXF");
        assert_eq!(asset.width, 1920);
        assert_eq!(asset.height, 1080); // doubled from 540i!
        assert_eq!(asset.audio_channels, 2);
        assert_eq!(asset.source_tc_frame, 1500);
        assert_eq!(asset.media_kind, MediaKind::Video);

        assert_eq!(project.sequences.len(), 1);
        let seq = &project.sequences[0];
        assert_eq!(seq.name, "Test Interlaced50i");
        assert_eq!(seq.width, 1920);
        assert_eq!(seq.height, 1080);
        assert_eq!(seq.start_tc_frame, 90000);
        assert_eq!(seq.mark_in, Some(10));
        assert_eq!(seq.mark_out, Some(120));
        assert_eq!(seq.video_tracks.len(), 2);
        assert_eq!(seq.audio_tracks.len(), 2);

        // V1: Clip 1 (Color Correction) + Dissolve + Clip 2 (Tracked Blur Mask)
        let v1 = &seq.video_tracks[0];
        assert_eq!(v1.clips.len(), 2);
        assert_eq!(v1.transitions.len(), 1);
        assert_eq!(v1.transitions[0].name, "Cross Dissolve");
        assert_eq!(v1.transitions[0].start_frame, 70);
        assert_eq!(v1.transitions[0].end_frame, 90);
        // Clip 1 trimmed back from 90 -> 80 at cut point
        assert_eq!(v1.clips[0].start_frame, 0);
        assert_eq!(v1.clips[0].end_frame, 80);
        assert_eq!(v1.clips[0].source_in_frame, 10);
        assert_eq!(v1.clips[0].source_out_frame, 90);
        assert_eq!(v1.clips[0].lumetri_effects.len(), 1);
        assert!(v1.clips[0].lumetri_effects[0].exposure.unwrap() < -0.1);
        assert!(v1.clips[0].lumetri_effects[0].midtones_wheel.is_some());

        // Clip 2 trimmed in by 10 -> starts at 80, ends at 130, carries tracked Ellipse blur mask
        assert_eq!(v1.clips[1].start_frame, 80);
        assert_eq!(v1.clips[1].end_frame, 130);
        assert_eq!(v1.clips[1].source_in_frame, 110);
        assert_eq!(v1.clips[1].effects.len(), 1);
        let blur = &v1.clips[1].effects[0];
        assert_eq!(blur.match_name, "EFF_PAINT_BLUR");
        assert_eq!(blur.masks.len(), 1);
        let mask = &blur.masks[0];
        assert!(mask.is_tracked());
        // 60-frame segment trimmed in by 10 frames -> 50 visible keyframes starting at t=0.0
        assert_eq!(mask.keyframes.len(), 50);
        assert!(mask.keyframes[0].time_sec.abs() < 1e-6);
        match mask.geometry {
            MaskGeometry::Ellipse {
                center_x,
                center_y,
                radius_x,
                radius_y,
                ..
            } => {
                // Base center (0.55, 0.50) + pre-trim delta (+0.05, -0.02) = (0.60, 0.48)
                assert!((center_x - 0.60).abs() < 1e-3, "cx={center_x}");
                assert!((center_y - 0.48).abs() < 1e-3, "cy={center_y}");
                assert!((radius_x - 0.10).abs() < 1e-3);
                assert!((radius_y - 0.06).abs() < 1e-3);
            }
            ref other => panic!("Expected Ellipse mask, got {other:?}"),
        }

        // V2: Avid Titler+ with Unicode text & Open Sans 90pt
        let v2 = &seq.video_tracks[1];
        assert_eq!(v2.clips.len(), 1);
        assert_eq!(v2.clips[0].source_kind, ClipSourceKind::Title);
        assert_eq!(v2.clips[0].start_frame, 20);
        assert_eq!(v2.clips[0].end_frame, 70);
        let td = v2.clips[0].title_data.as_ref().expect("title_data");
        assert_eq!(td.text, "Hello æøå");
        assert_eq!(td.style.font_family.as_deref(), Some("Open Sans"));
        assert!((td.style.font_size.unwrap() - 90.0).abs() < 0.5);
        assert_eq!(td.style.alignment, TextAlignment::Center);
        assert!(td.style.shadow_enabled);

        // A1: volume keyframes folded with -2 dB static clip gain
        let a1 = &seq.audio_tracks[0];
        assert_eq!(a1.audio_channels, 1);
        assert_eq!(a1.clips.len(), 1);
        assert_eq!(a1.clips[0].audio_channel, 1);
        assert_eq!(a1.clips[0].volume_keyframes.len(), 2);
        assert!((a1.clips[0].volume_keyframes[0].value - (-2.0)).abs() < 0.05);
        assert!((a1.clips[0].volume_keyframes[1].value - (-8.0)).abs() < 0.05);

        // A2: muted track, individual trim (starts at 12, cut at 80), pan +25%, Constant Power dissolve
        let a2 = &seq.audio_tracks[1];
        assert!(a2.muted);
        assert_eq!(a2.clips.len(), 2);
        assert_eq!(a2.clips[0].start_frame, 12);
        assert_eq!(a2.clips[0].end_frame, 80);
        assert_eq!(a2.clips[0].audio_channel, 2);
        assert!((a2.clips[0].pan - 25.0).abs() < 0.2);
        assert_eq!(a2.clips[1].start_frame, 80);
        assert_eq!(a2.clips[1].end_frame, 130);
        assert_eq!(a2.clips[1].source_in_frame, 110);
        assert_eq!(a2.transitions.len(), 1);
        assert_eq!(a2.transitions[0].name, "Constant Power");
        assert_eq!(a2.transitions[0].start_frame, 74);
        assert_eq!(a2.transitions[0].end_frame, 86);
    }

    #[test]
    fn parse_fxps_bzfx_shapes_retains_multiple_shapes_and_deduplicates_keyframes() {
        let make_bzfx = |shape_id: u32, x: f64| {
            let mut b = vec![0u8; 0x120 + 62];
            b[0..4].copy_from_slice(b"BZFX");
            b[0x10..0x14].copy_from_slice(&shape_id.to_be_bytes());
            b[0x23..0x2b].copy_from_slice(&100.0_f64.to_be_bytes());
            b[0x45..0x4d].copy_from_slice(&20.0_f64.to_be_bytes());
            b[0x4d..0x55].copy_from_slice(&20.0_f64.to_be_bytes());
            b[0x118..0x11c].copy_from_slice(&1_u32.to_be_bytes());
            b[0x120 + 10..0x120 + 18].copy_from_slice(&x.to_be_bytes());
            b
        };
        let mut body = Vec::new();
        body.extend_from_slice(&make_bzfx(1, -100.0));
        body.extend_from_slice(&make_bzfx(2, 100.0));
        // Duplicate end-keyframe copy of shape 1 should be deduplicated
        body.extend_from_slice(&make_bzfx(1, 200.0));

        let shapes = effects::parse_fxps_bzfx_shapes(&body);
        assert_eq!(shapes.len(), 2);
        assert_eq!(shapes[0].shape_id, 1);
        assert!((shapes[0].vertices[0].x - 0.4).abs() < 1e-6);
        assert_eq!(shapes[1].shape_id, 2);
        assert!((shapes[1].vertices[0].x - 0.6).abs() < 1e-6);
    }
}

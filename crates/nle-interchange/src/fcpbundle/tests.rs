use super::bplist::PlistValue;
use super::retiming::{
    BundleSpatialConform, apply_bundle_spatial_conform, offset_bundle_speed_keyframes,
    parse_ozml_retiming,
};
use super::sqlite::SqlValue;
use super::titles::parse_ozml_solid_color;
use super::*;
use crate::fcpxml::time::FcpTime;
use nle_core::*;
use nle_core::ConversionOptions;

// ── Minimal Pure-Rust bplist00 & SQLite 3 Test Fixture Builder ────────

fn encode_bplist(root: &PlistValue) -> Vec<u8> {
    let mut objs: Vec<Vec<u8>> = Vec::new();
    fn emit(val: &PlistValue, objs: &mut Vec<Vec<u8>>) -> u16 {
        let idx = objs.len() as u16;
        objs.push(Vec::new());
        let mut buf = Vec::new();
        match val {
            PlistValue::Null => buf.push(0x00),
            PlistValue::Bool(false) => buf.push(0x08),
            PlistValue::Bool(true) => buf.push(0x09),
            PlistValue::Int(v) => {
                buf.push(0x13); // 8-byte big-endian signed int
                buf.extend_from_slice(&v.to_be_bytes());
            }
            PlistValue::Float(f) => {
                buf.push(0x23); // 8-byte IEEE f64
                buf.extend_from_slice(&f.to_be_bytes());
            }
            PlistValue::Data(bytes) => {
                push_len_marker(&mut buf, 0x40, bytes.len());
                buf.extend_from_slice(bytes);
            }
            PlistValue::String(s) => {
                let b = s.as_bytes();
                push_len_marker(&mut buf, 0x50, b.len());
                buf.extend_from_slice(b);
            }
            PlistValue::Array(items) => {
                let refs: Vec<u16> = items.iter().map(|it| emit(it, objs)).collect();
                push_len_marker(&mut buf, 0xA0, refs.len());
                for r in refs {
                    buf.extend_from_slice(&r.to_be_bytes());
                }
            }
            PlistValue::Dict(map) => {
                let mut k_refs = Vec::with_capacity(map.len());
                let mut v_refs = Vec::with_capacity(map.len());
                for (k, v) in map {
                    k_refs.push(emit(&PlistValue::String(k.clone()), objs));
                    v_refs.push(emit(v, objs));
                }
                push_len_marker(&mut buf, 0xD0, map.len());
                for r in k_refs {
                    buf.extend_from_slice(&r.to_be_bytes());
                }
                for r in v_refs {
                    buf.extend_from_slice(&r.to_be_bytes());
                }
            }
            PlistValue::Uid(u) => {
                buf.push(0x81);
                buf.extend_from_slice(&(*u as u16).to_be_bytes());
            }
        }
        objs[idx as usize] = buf;
        idx
    }
    fn push_len_marker(buf: &mut Vec<u8>, kind: u8, len: usize) {
        if len < 15 {
            buf.push(kind | (len as u8));
        } else {
            buf.push(kind | 0x0f);
            buf.push(0x12); // 4-byte uint length
            buf.extend_from_slice(&(len as u32).to_be_bytes());
        }
    }

    let top = emit(root, &mut objs) as u64;
    let mut out = b"bplist00".to_vec();
    let mut offsets: Vec<u32> = Vec::with_capacity(objs.len());
    for obj in &objs {
        offsets.push(out.len() as u32);
        out.extend_from_slice(obj);
    }
    let offset_table_offset = out.len() as u64;
    for off in &offsets {
        out.extend_from_slice(&off.to_be_bytes());
    }
    // 32-byte trailer: 6 unused, offset_int_size=4, object_ref_size=2, num_objects, top, table_off
    out.extend_from_slice(&[0u8; 6]);
    out.push(4);
    out.push(2);
    out.extend_from_slice(&(objs.len() as u64).to_be_bytes());
    out.extend_from_slice(&top.to_be_bytes());
    out.extend_from_slice(&offset_table_offset.to_be_bytes());
    out
}

fn write_varint(v: u64, out: &mut Vec<u8>) {
    let mut tmp = [0u8; 9];
    let mut val = v;
    let mut len = 0usize;
    tmp[0] = (val & 0x7f) as u8;
    val >>= 7;
    len += 1;
    while val > 0 && len < 9 {
        tmp[len] = ((val & 0x7f) as u8) | 0x80;
        val >>= 7;
        len += 1;
    }
    for i in (0..len).rev() {
        out.push(tmp[i]);
    }
}

fn encode_sql_record(cols: &[SqlValue]) -> Vec<u8> {
    let mut st_buf = Vec::new();
    let mut data_buf = Vec::new();
    for c in cols {
        match c {
            SqlValue::Null => write_varint(0, &mut st_buf),
            SqlValue::Int(v) => {
                write_varint(6, &mut st_buf);
                data_buf.extend_from_slice(&v.to_be_bytes());
            }
            SqlValue::Float(f) => {
                write_varint(7, &mut st_buf);
                data_buf.extend_from_slice(&f.to_be_bytes());
            }
            SqlValue::Text(s) => {
                let b = s.as_bytes();
                write_varint((b.len() as u64) * 2 + 13, &mut st_buf);
                data_buf.extend_from_slice(b);
            }
            SqlValue::Blob(b) => {
                write_varint((b.len() as u64) * 2 + 12, &mut st_buf);
                data_buf.extend_from_slice(b);
            }
        }
    }
    // header length includes its own varint size
    let mut hdr_len = st_buf.len() + 1;
    let mut hl_buf = Vec::new();
    write_varint(hdr_len as u64, &mut hl_buf);
    if hl_buf.len() != 1 {
        hdr_len = st_buf.len() + hl_buf.len();
        hl_buf.clear();
        write_varint(hdr_len as u64, &mut hl_buf);
    }
    let mut rec = hl_buf;
    rec.extend_from_slice(&st_buf);
    rec.extend_from_slice(&data_buf);
    rec
}

fn build_leaf_page(page_no: u32, rows: &[(i64, Vec<SqlValue>)]) -> Vec<u8> {
    const PAGE_SIZE: usize = 65536;
    let mut page = vec![0u8; PAGE_SIZE];
    let hdr_off = if page_no == 1 {
        page[0..16].copy_from_slice(b"SQLite format 3\0");
        page[16..18].copy_from_slice(&1u16.to_be_bytes()); // 1 => 65536 bytes
        page[18] = 1;
        page[19] = 1;
        page[21] = 64;
        page[22] = 32;
        page[23] = 32;
        100
    } else {
        0
    };
    page[hdr_off] = 0x0d; // leaf table B-tree
    page[hdr_off + 3..hdr_off + 5].copy_from_slice(&(rows.len() as u16).to_be_bytes());

    let mut write_pos = PAGE_SIZE;
    let mut ptrs = Vec::with_capacity(rows.len());
    for (rowid, cols) in rows {
        let payload = encode_sql_record(cols);
        let mut cell = Vec::new();
        write_varint(payload.len() as u64, &mut cell);
        write_varint(*rowid as u64, &mut cell);
        cell.extend_from_slice(&payload);
        write_pos -= cell.len();
        page[write_pos..write_pos + cell.len()].copy_from_slice(&cell);
        ptrs.push(write_pos as u16);
    }
    for (i, ptr) in ptrs.iter().enumerate() {
        let off = hdr_off + 8 + i * 2;
        page[off..off + 2].copy_from_slice(&ptr.to_be_bytes());
    }
    page
}

struct MockFcpEventDb {
    next_pk: i64,
    collections: Vec<(i64, Vec<SqlValue>)>,
    metadata: Vec<(i64, Vec<SqlValue>)>,
    edges: Vec<(i64, Vec<SqlValue>)>,
}

impl MockFcpEventDb {
    fn new() -> Self {
        Self {
            next_pk: 1,
            collections: Vec::new(),
            metadata: Vec::new(),
            edges: Vec::new(),
        }
    }

    fn add_node(
        &mut self,
        ztype: &str,
        zname: &str,
        zident: &str,
        plist: Option<PlistValue>,
    ) -> i64 {
        let pk = self.next_pk;
        self.next_pk += 1;
        let md_pk = if let Some(pl) = plist {
            let mpk = self.next_pk;
            self.next_pk += 1;
            let blob = encode_bplist(&pl);
            self.metadata.push((
                mpk,
                vec![
                    SqlValue::Int(mpk),
                    SqlValue::Int(1),
                    SqlValue::Int(1),
                    SqlValue::Int(pk),
                    SqlValue::Text(zident.to_string()),
                    SqlValue::Blob(blob),
                ],
            ));
            SqlValue::Int(mpk)
        } else {
            SqlValue::Null
        };
        self.collections.push((
            pk,
            vec![
                SqlValue::Int(pk),
                SqlValue::Int(3),
                SqlValue::Int(1),
                SqlValue::Int(0),
                SqlValue::Null,
                md_pk,
                SqlValue::Text(zident.to_string()),
                SqlValue::Text(zname.to_string()),
                SqlValue::Text(ztype.to_string()),
            ],
        ));
        pk
    }

    fn add_relation(
        &mut self,
        parent_pk: i64,
        rel_name: &str,
        child_pks: &[i64],
        order_idents: Option<&[&str]>,
    ) {
        let pl = order_idents.map(|ids| {
            let mut m = BTreeMap::new();
            m.insert(
                "$order".into(),
                    PlistValue::Array(
                        ids.iter()
                            .map(|s| PlistValue::String((*s).to_string()))
                            .collect(),
                    ),
                );
                PlistValue::Dict(m)
            });
            let rel_pk = self.add_node("NSArray", rel_name, "", pl);
        self.add_edge(parent_pk, rel_pk);
        for &cpk in child_pks {
            self.add_edge(rel_pk, cpk);
        }
    }

    fn add_edge(&mut self, parent_pk: i64, child_pk: i64) {
        let rowid = (self.edges.len() + 1) as i64;
        self.edges.push((
            rowid,
            vec![SqlValue::Int(parent_pk), SqlValue::Int(child_pk)],
        ));
    }

    fn write_to(&self, path: &Path) {
        let master_rows = vec![
            (
                1,
                vec![
                    SqlValue::Text("table".into()),
                    SqlValue::Text("ZCOLLECTION".into()),
                    SqlValue::Text("ZCOLLECTION".into()),
                    SqlValue::Int(2),
                    SqlValue::Text("CREATE TABLE ZCOLLECTION (Z_PK INTEGER)".into()),
                ],
            ),
            (
                2,
                vec![
                    SqlValue::Text("table".into()),
                    SqlValue::Text("ZCOLLECTIONMD".into()),
                    SqlValue::Text("ZCOLLECTIONMD".into()),
                    SqlValue::Int(3),
                    SqlValue::Text("CREATE TABLE ZCOLLECTIONMD (Z_PK INTEGER)".into()),
                ],
            ),
            (
                3,
                vec![
                    SqlValue::Text("table".into()),
                    SqlValue::Text("Z_3CHILDCOLLECTIONS".into()),
                    SqlValue::Text("Z_3CHILDCOLLECTIONS".into()),
                    SqlValue::Int(4),
                    SqlValue::Text(
                        "CREATE TABLE Z_3CHILDCOLLECTIONS (P INTEGER, C INTEGER)".into(),
                    ),
                ],
            ),
        ];
        let mut bytes = Vec::with_capacity(65536 * 4);
        bytes.extend_from_slice(&build_leaf_page(1, &master_rows));
        bytes.extend_from_slice(&build_leaf_page(2, &self.collections));
        bytes.extend_from_slice(&build_leaf_page(3, &self.metadata));
        bytes.extend_from_slice(&build_leaf_page(4, &self.edges));
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, bytes).unwrap();
    }
}

fn pdict(entries: Vec<(&str, PlistValue)>) -> PlistValue {
    let mut m = BTreeMap::new();
    for (k, v) in entries {
        m.insert(k.to_string(), v);
    }
    PlistValue::Dict(m)
}

fn video_props_1080p25() -> PlistValue {
    pdict(vec![
        ("PB", PlistValue::String("{{0, 0}, {1920, 1080}}".into())),
        (
            "FRD",
            pdict(vec![
                ("value", PlistValue::Int(100)),
                ("timescale", PlistValue::Int(2500)),
            ]),
        ),
        ("CSE", PlistValue::Int(0x01_01_01)),
    ])
}

#[test]
fn reads_fcpbundle_with_compound_clips_multicam_secondary_storyline_and_ozml_fx() {
    let dir = std::env::temp_dir().join("aagedal_nle_fcpbundle_compound_mc_test");
    let _ = fs::remove_dir_all(&dir);
    let bundle = dir.join("StudioEdit.fcpbundle");
    let event_dir = bundle.join("Shoot_Day_1");
    let proj_dir = event_dir.join("Main_Cut");
    fs::create_dir_all(&proj_dir).unwrap();

    // 1. Build Event CurrentVersion.fcpevent with 2 assets, 1 Compound Clip, and 1 2-angle Multicam Clip
    let mut ev = MockFcpEventDb::new();

    // Assets + MediaReps
    ev.add_node(
        "FFMediaRep",
        "",
        "rep-a",
        Some(pdict(vec![
            ("md5Seed", PlistValue::String("asset-a".into())),
            ("repType", PlistValue::String("originalMediaRep".into())),
            (
                "projectRelativePath",
                PlistValue::String("Original Media/CamA.mov".into()),
            ),
        ])),
    );
    ev.add_node(
        "FFMediaRep",
        "",
        "rep-b",
        Some(pdict(vec![
            ("md5Seed", PlistValue::String("asset-b".into())),
            ("repType", PlistValue::String("originalMediaRep".into())),
            (
                "projectRelativePath",
                PlistValue::String("Original Media/CamB.mov".into()),
            ),
        ])),
    );
    ev.add_node(
        "FFAsset",
        "CamA.mov",
        "asset-a",
        Some(pdict(vec![
            ("mediaIdentifier", PlistValue::String("asset-a".into())),
            ("displayName", PlistValue::String("CamA.mov".into())),
            ("mediaRange", PlistValue::String("{(0/1),(250/25)}".into())),
            ("hasAudio", PlistValue::Bool(true)),
            ("audioSampleRate", PlistValue::Float(48000.0)),
            (
                "videoFormatName",
                PlistValue::String("FFVideoFormat1080p25".into()),
            ),
            ("reel", PlistValue::String("A001".into())),
            ("scene", PlistValue::String("12".into())),
        ])),
    );
    ev.add_node(
        "FFAsset",
        "CamB.mov",
        "asset-b",
        Some(pdict(vec![
            ("mediaIdentifier", PlistValue::String("asset-b".into())),
            ("displayName", PlistValue::String("CamB.mov".into())),
            ("mediaRange", PlistValue::String("{(0/1),(250/25)}".into())),
            ("hasAudio", PlistValue::Bool(true)),
            ("audioSampleRate", PlistValue::Float(48000.0)),
            (
                "videoFormatName",
                PlistValue::String("FFVideoFormat1080p25".into()),
            ),
        ])),
    );

    // Compound clip definition in Event DB
    let cc_ref_a = ev.add_node(
        "FFAssetRef",
        "",
        "cc-ref-a",
        Some(pdict(vec![(
            "mediaIdentifier",
                PlistValue::String("asset-a".into()),
        )])),
    );
    let cc_comp_v = ev.add_node(
        "FFAnchoredMediaComponent",
        "",
        "cc-v1",
        Some(pdict(vec![(
            "providerSourceKey",
            PlistValue::String("v1".into()),
        )])),
    );
    ev.add_relation(cc_comp_v, "media", &[cc_ref_a], None);
    let cc_inner_clip = ev.add_node(
        "FFAnchoredCollection",
        "CamA_Inside_CC",
        "cc-inner-1",
        Some(pdict(vec![
            ("displayName", PlistValue::String("CamA_Inside_CC".into())),
            ("clippedRange", PlistValue::String("{(0/1),(50/25)}".into())),
        ])),
    );
    ev.add_relation(cc_inner_clip, "containedItems", &[cc_comp_v], None);
    let cc_root = ev.add_node(
        "FFAnchoredCollection",
        "Intro_Compound",
        "compound-uid-1",
        Some(pdict(vec![
            ("displayName", PlistValue::String("Intro_Compound".into())),
            (
                "mediaIdentifier",
                    PlistValue::String("compound-uid-1".into()),
            ),
            ("isCompoundClip", PlistValue::Bool(true)),
            ("videoProps", video_props_1080p25()),
        ])),
    );
    ev.add_relation(cc_root, "containedItems", &[cc_inner_clip], None);

    // Multicam clip definition (2 angles: Camera A = CamA.mov, Camera B = CamB.mov)
    let mc_ref_a = ev.add_node(
        "FFAssetRef",
        "",
        "mc-ref-a",
        Some(pdict(vec![(
            "mediaIdentifier",
                PlistValue::String("asset-a".into()),
        )])),
    );
    let mc_cv_a = ev.add_node(
        "FFAnchoredMediaComponent",
        "",
        "mc-va",
        Some(pdict(vec![(
            "providerSourceKey",
            PlistValue::String("v1".into()),
        )])),
    );
    ev.add_relation(mc_cv_a, "media", &[mc_ref_a], None);
    let mc_clip_a = ev.add_node(
        "FFAnchoredCollection",
        "CamA",
        "mc-ca",
        Some(pdict(vec![
            ("displayName", PlistValue::String("CamA.mov".into())),
            (
                "clippedRange",
                PlistValue::String("{(0/1),(200/25)}".into()),
            ),
        ])),
    );
    ev.add_relation(mc_clip_a, "containedItems", &[mc_cv_a], None);
    let angle_a = ev.add_node(
        "FFAnchoredAngle",
        "Camera A",
        "ang-a",
        Some(pdict(vec![
            ("displayName", PlistValue::String("Camera A".into())),
            ("angleID", PlistValue::String("ang-a".into())),
        ])),
    );
    ev.add_relation(angle_a, "containedItems", &[mc_clip_a], None);

    let mc_ref_b = ev.add_node(
        "FFAssetRef",
        "",
        "mc-ref-b",
        Some(pdict(vec![(
            "mediaIdentifier",
                PlistValue::String("asset-b".into()),
        )])),
    );
    let mc_cv_b = ev.add_node(
        "FFAnchoredMediaComponent",
        "",
        "mc-vb",
        Some(pdict(vec![(
            "providerSourceKey",
            PlistValue::String("v1".into()),
        )])),
    );
    ev.add_relation(mc_cv_b, "media", &[mc_ref_b], None);
    let mc_clip_b = ev.add_node(
        "FFAnchoredCollection",
        "CamB",
        "mc-cb",
        Some(pdict(vec![
            ("displayName", PlistValue::String("CamB.mov".into())),
            (
                "clippedRange",
                PlistValue::String("{(0/1),(200/25)}".into()),
            ),
        ])),
    );
    ev.add_relation(mc_clip_b, "containedItems", &[mc_cv_b], None);
    let angle_b = ev.add_node(
        "FFAnchoredAngle",
        "Camera B",
        "ang-b",
        Some(pdict(vec![
            ("displayName", PlistValue::String("Camera B".into())),
            ("angleID", PlistValue::String("ang-b".into())),
        ])),
    );
    ev.add_relation(angle_b, "containedItems", &[mc_clip_b], None);

    let mc_root = ev.add_node(
        "FFMulticamMedia",
        "Interview_MC",
        "mc-uid-1",
        Some(pdict(vec![
            ("displayName", PlistValue::String("Interview_MC".into())),
            ("mediaIdentifier", PlistValue::String("mc-uid-1".into())),
            ("videoProps", video_props_1080p25()),
        ])),
    );
    ev.add_relation(
        mc_root,
        "angles",
        &[angle_a, angle_b],
        Some(&["ang-a", "ang-b"]),
    );

    ev.write_to(&event_dir.join("CurrentVersion.fcpevent"));

    // 2. Build Project CurrentVersion.fcpevent referencing:
    //    - Compound clip (0..50f) with OZML Crop + Transform + Blend Mode
    //    - Transition (Cross Dissolve, 20f)
    //    - Multicam clip cut 1 (50..100f, Camera A)
    //    - Multicam clip cut 2 (100..150f, Camera B) with anchored Secondary Storyline on lane 1
    let mut pr = MockFcpEventDb::new();

    // Spine item 1: Reference to Event Compound Clip + OZML Crop & Transform
    let sp1_ref = pr.add_node(
        "FFSequenceRef",
        "",
        "sp1-ref",
        Some(pdict(vec![(
            "mediaIdentifier",
                PlistValue::String("compound-uid-1".into()),
        )])),
    );
    let sp1_mc = pr.add_node(
        "FFAnchoredMediaComponent",
        "",
        "sp1-v1",
        Some(pdict(vec![(
            "providerSourceKey",
            PlistValue::String("v1".into()),
        )])),
    );
    pr.add_relation(sp1_mc, "media", &[sp1_ref], None);
    let ozml_crop = br#"<ozml><parameter name="Left"><curve value="17.7778"/></parameter><parameter name="Top"><curve value="5.0"/></parameter></ozml>"#.to_vec();
    let crop_fx = pr.add_node(
        "FFHeCropEffect",
        "",
        "fx-crop",
        Some(pdict(vec![("channelData", PlistValue::Data(ozml_crop))])),
    );
    let vfx_stack = pr.add_node("FFEffectStack", "", "fx-stack-1", None);
    pr.add_relation(vfx_stack, "intrinsicEffects", &[crop_fx], None);
    let sp1 = pr.add_node(
        "FFAnchoredCollection",
        "Intro_Compound",
        "sp-item-1",
        Some(pdict(vec![
            ("displayName", PlistValue::String("Intro_Compound".into())),
            ("clippedRange", PlistValue::String("{(0/1),(50/25)}".into())),
        ])),
    );
    pr.add_relation(sp1, "containedItems", &[sp1_mc], None);
    pr.add_relation(sp1, "videoEffects", &[vfx_stack], None);

    // Transition between item 1 and item 2
    let tr1 = pr.add_node(
        "FFAnchoredTransition",
        "Cross Dissolve",
        "sp-tr-1",
        Some(pdict(vec![
            ("displayName", PlistValue::String("Cross Dissolve".into())),
            ("clippedRange", PlistValue::String("{(0/1),(20/25)}".into())),
        ])),
    );

    // Spine item 2: Multicam cut 1 (Camera A)
    let mc1_ref = pr.add_node(
        "FFAssetRef",
        "",
        "mc1-ref",
        Some(pdict(vec![(
            "mediaIdentifier",
                PlistValue::String("mc-uid-1".into()),
        )])),
    );
    let mc1_comp = pr.add_node(
        "FFAnchoredMulticamComponent",
        "",
        "mc1-comp",
        Some(pdict(vec![(
            "activeVideoAngle",
            PlistValue::String("ang-a".into()),
        )])),
    );
    pr.add_relation(mc1_comp, "media", &[mc1_ref], None);
    let sp2 = pr.add_node(
        "FFAnchoredCollection",
        "Interview_MC",
        "sp-item-2",
        Some(pdict(vec![
            ("displayName", PlistValue::String("Interview_MC".into())),
            ("clippedRange", PlistValue::String("{(0/1),(50/25)}".into())),
        ])),
    );
    pr.add_relation(sp2, "containedItems", &[mc1_comp], None);

    // Spine item 3: Multicam cut 2 (Camera B) + anchored Secondary Storyline on lane 1
    let mc2_ref = pr.add_node(
        "FFAssetRef",
        "",
        "mc2-ref",
        Some(pdict(vec![(
            "mediaIdentifier",
                PlistValue::String("mc-uid-1".into()),
        )])),
    );
    let mc2_comp = pr.add_node(
        "FFAnchoredMulticamComponent",
        "",
        "mc2-comp",
        Some(pdict(vec![(
            "activeVideoAngle",
            PlistValue::String("ang-b".into()),
        )])),
    );
    pr.add_relation(mc2_comp, "media", &[mc2_ref], None);

    // Connected secondary storyline (lane 1) containing B-roll clip
    let sec_ref = pr.add_node(
        "FFAssetRef",
        "",
        "sec-ref",
        Some(pdict(vec![(
            "mediaIdentifier",
                PlistValue::String("asset-b".into()),
        )])),
    );
    let sec_mc = pr.add_node(
        "FFAnchoredMediaComponent",
        "",
        "sec-v1",
        Some(pdict(vec![(
            "providerSourceKey",
            PlistValue::String("v1".into()),
        )])),
    );
    pr.add_relation(sec_mc, "media", &[sec_ref], None);
    let sec_clip = pr.add_node(
        "FFAnchoredCollection",
        "Broll_In_Storyline",
        "sec-clip-1",
        Some(pdict(vec![
            (
                "displayName",
                PlistValue::String("Broll_In_Storyline".into()),
            ),
            ("clippedRange", PlistValue::String("{(0/1),(25/25)}".into())),
        ])),
    );
    pr.add_relation(sec_clip, "containedItems", &[sec_mc], None);
    let storyline = pr.add_node(
        "FFAnchoredCollection",
        "Secondary_Storyline",
        "sec-storyline",
        Some(pdict(vec![
            ("anchoredLane", PlistValue::Int(1)),
            ("clippedRange", PlistValue::String("{(0/1),(25/25)}".into())),
            ("anchorPair", PlistValue::String("{(0/1),(60/25)}".into())),
        ])),
    );
    pr.add_relation(storyline, "containedItems", &[sec_clip], None);

    let sp3 = pr.add_node(
        "FFAnchoredCollection",
        "Interview_MC",
        "sp-item-3",
        Some(pdict(vec![
            ("displayName", PlistValue::String("Interview_MC".into())),
            (
                "clippedRange",
                PlistValue::String("{(50/25),(50/25)}".into()),
            ),
        ])),
    );
    pr.add_relation(sp3, "containedItems", &[mc2_comp], None);
    pr.add_relation(sp3, "anchoredItems", &[storyline], None);

    // Root project collection
    pr.add_node(
        "FFAnchoredSequence",
        "Main_Cut",
        "main-seq-uid",
        Some(pdict(vec![(
            "displayName",
            PlistValue::String("Main_Cut".into()),
        )])),
    );
    let root_col = pr.add_node(
        "FFAnchoredCollection",
        "Main_Cut",
        "root-col-uid",
        Some(pdict(vec![
            ("isProject", PlistValue::Bool(true)),
            ("displayName", PlistValue::String("Main_Cut".into())),
            ("videoProps", video_props_1080p25()),
        ])),
    );
    pr.add_relation(
        root_col,
        "containedItems",
        &[sp1, tr1, sp2, sp3],
        Some(&["sp-item-1", "sp-tr-1", "sp-item-2", "sp-item-3"]),
    );

    pr.write_to(&proj_dir.join("CurrentVersion.fcpevent"));

    // 3. Parse the .fcpbundle!
    let project = read_fcpbundle_file(&bundle).expect("read synthetic .fcpbundle");
    assert_eq!(project.name, "StudioEdit");
    assert_eq!(project.media_assets.len(), 2);
    assert_eq!(
        project.media_assets[0]
            .metadata
            .get("Tape Name")
            .map(String::as_str),
        Some("A001")
    );
    assert_eq!(
        project.media_assets[0]
            .metadata
            .get("Scene")
            .map(String::as_str),
        Some("12")
    );

    // Should have Main_Cut (Timeline) + Intro_Compound (CompoundClip) + Interview_MC (MulticamClip)
    assert_eq!(project.sequences.len(), 3);
    let main = project
        .sequences
        .iter()
        .find(|s| s.kind == SequenceKind::Timeline)
        .expect("main timeline");
    let comp = project
        .sequences
        .iter()
        .find(|s| s.kind == SequenceKind::CompoundClip)
        .expect("compound sequence");
    let mc = project
        .sequences
        .iter()
        .find(|s| s.kind == SequenceKind::MulticamClip)
        .expect("multicam sequence");

    assert_eq!(comp.name, "Intro_Compound");
    assert_eq!(comp.video_tracks[0].clips.len(), 1);
    assert_eq!(mc.name, "Interview_MC");
    assert_eq!(mc.video_tracks.len(), 2);
    assert_eq!(mc.video_tracks[0].name, "Camera A");
    assert_eq!(mc.video_tracks[1].name, "Camera B");

    // Verify primary spine clips on Main_Cut
    assert_eq!(main.video_tracks[0].clips.len(), 3);
    assert_eq!(main.video_tracks[0].transitions.len(), 1);

    let c0 = &main.video_tracks[0].clips[0];
    assert_eq!(c0.source_kind, ClipSourceKind::CompoundClip);
    assert_eq!(c0.media_id, comp.id);
    assert!((c0.motion.crop_left - 10.0).abs() < 0.05);
    assert!((c0.motion.crop_top - 5.0).abs() < 0.05);

    let c1 = &main.video_tracks[0].clips[1];
    assert_eq!(c1.source_kind, ClipSourceKind::MulticamClip);
    assert_eq!(c1.media_id, mc.id);
    assert_eq!(c1.active_angle.as_deref(), Some("Camera A"));

    let c2 = &main.video_tracks[0].clips[2];
    assert_eq!(c2.source_kind, ClipSourceKind::MulticamClip);
    assert_eq!(c2.media_id, mc.id);
    assert_eq!(c2.active_angle.as_deref(), Some("Camera B"));

    // Verify connected Secondary Storyline clip landed on V2 at frame 110..135
    assert_eq!(main.video_tracks.len(), 2);
    assert_eq!(main.video_tracks[1].clips.len(), 1);
    let broll = &main.video_tracks[1].clips[0];
    assert_eq!(broll.name, "Broll_In_Storyline");
    assert_eq!(broll.start_frame, 110);
    assert_eq!(broll.end_frame, 135);

    // Verify full export to FCPXML & OTIO (auto-flattening compound + multicam!)
    let fcpxml_out = dir.join("from_bundle.fcpxml");
    let fcp_rep =
        crate::fcpxml::write_fcpxml_file(&project, &fcpxml_out, &ConversionOptions::default())
            .expect("export .fcpbundle -> .fcpxml");
    assert_eq!(fcp_rep.sequences_converted, 1);
    let fcp_text = fs::read_to_string(&fcpxml_out).unwrap();
    assert!(fcp_text.contains("<ref-clip"));
    assert!(fcp_text.contains("<mc-clip"));

    let otio_out = dir.join("from_bundle.otio");
    crate::otio::write_otio_file(&project, &otio_out, &ConversionOptions::default())
        .expect("export .fcpbundle -> .otio");
    let otio_text = fs::read_to_string(&otio_out).unwrap();
    assert!(otio_text.contains("CamA.mov") && otio_text.contains("CamB.mov"));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn parses_ozml_ffretiming_speed_ramp_tangents_interpolation_and_preserve_pitch() {
    let ozml_video = br#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE ozxmlscene>
<ozml version="5.15">
<parameter name="Retiming" id="1">
  <parameter name="Time Map" id="1002">
    <curve type="1" default="0" value="0">
      <numberOfKeypoints>4</numberOfKeypoints>
      <keypoint interpolation="18" flags="128">
        <time>0 600 1 0</time>
        <value>0</value>
        <inputTangentTime>0</inputTangentTime><inputTangentValue>-1</inputTangentValue>
        <outputTangentTime>0</outputTangentTime><outputTangentValue>-1</outputTangentValue>
      </keypoint>
      <keypoint interpolation="18" flags="128">
        <time>6000 600 1 0</time>
        <value>10</value>
        <inputTangentTime>0</inputTangentTime><inputTangentValue>0.1</inputTangentValue>
        <outputTangentTime>0</outputTangentTime><outputTangentValue>0.2</outputTangentValue>
      </keypoint>
      <keypoint interpolation="18" flags="128">
        <time>9000 600 1 0</time>
        <value>11.5</value>
        <inputTangentTime>0</inputTangentTime><inputTangentValue>0.2</inputTangentValue>
        <outputTangentTime>0</outputTangentTime><outputTangentValue>-1</outputTangentValue>
      </keypoint>
      <keypoint interpolation="18" flags="128">
        <time>12000 600 1 0</time>
        <value>11.5</value>
        <inputTangentTime>0</inputTangentTime><inputTangentValue>-1</inputTangentValue>
        <outputTangentTime>0</outputTangentTime><outputTangentValue>-1</outputTangentValue>
      </keypoint>
    </curve>
  </parameter>
  <parameter name="Advanced" id="1009">
    <parameter name="Frame Sampling" id="1003">
      <curve type="0" default="0" value="6"/>
    </parameter>
  </parameter>
</parameter>
</ozml>"#;

    let (knots, interp, pitch) =
        parse_ozml_retiming(ozml_video).expect("parse FFRetimingVideoEffect OZML");
    assert_eq!(interp, RetimeInterpolation::OpticalFlow);
    assert_eq!(pitch, None);
    assert_eq!(knots.len(), 4);
    // kp[1]: t=10s, dt_in=10s * 0.1 = 1.0s ease_in; dt_out=5s * 0.2 = 1.0s ease_out
    assert!((knots[1].timeline_sec - 10.0).abs() < 1e-6);
    assert!((knots[1].ease_in_sec - 1.0).abs() < 1e-6);
    assert!((knots[1].ease_out_sec - 1.0).abs() < 1e-6);
    // kp[2]: t=15s, dt_in=5s * 0.2 = 1.0s ease_in; out=-1 -> 0.0s sharp into 0% hold
    assert!((knots[2].ease_in_sec - 1.0).abs() < 1e-6);
    assert!(knots[2].ease_out_sec.abs() < 1e-6);

    // Slice to [5s, 20s] (15s clip spanning 100% -> 50% -> 0% hold)
    let sliced = slice_speed_curve(&knots, 5.0, 15.0).expect("slice");
    assert_eq!(sliced.speed_keyframes.len(), 4);
    assert!((sliced.speed_keyframes[0].source_sec - 5.0).abs() < 1e-6);
    assert!((sliced.speed_keyframes[1].timeline_sec - 5.0).abs() < 1e-6);
    assert!((sliced.speed_keyframes[2].timeline_sec - 10.0).abs() < 1e-6);
    assert!((sliced.speed_keyframes[3].source_sec - 11.5).abs() < 1e-6);

    let ozml_audio = br#"<?xml version="1.0" encoding="UTF-8"?>
<ozml version="5.15">
<parameter name="Retiming" id="1">
  <parameter name="Time Map" id="1002">
    <curve type="1" default="0" value="0">
      <keypoint><time>0 600 1 0</time><value>0</value></keypoint>
      <keypoint><time>12000 600 1 0</time><value>10</value></keypoint>
    </curve>
  </parameter>
  <parameter name="Preserve Pitch" id="1016">
    <curve type="0" default="1" value="1"/>
  </parameter>
</parameter>
</ozml>"#;
    let (_, _, audio_pitch) =
        parse_ozml_retiming(ozml_audio).expect("parse FFRetimingAudioEffect OZML");
    assert_eq!(audio_pitch, Some(true));
}

#[test]
fn reads_real_fcp11_is_multi_angle_anchored_angle_clip_video_effects_dict_and_retimed_audio() {
    let dir = std::env::temp_dir().join("aagedal_nle_fcp11_multicam_real_schema_test");
    let _ = fs::remove_dir_all(&dir);
    let bundle = dir.join("RealMC.fcpbundle");
    let ev_dir = bundle.join("MultiCam");
    let proj_dir = ev_dir.join("MultiCam Timeline");
    fs::create_dir_all(&proj_dir).unwrap();

    let vp_1080 = || {
        pdict(vec![
            ("PB", PlistValue::String("{{0, 0}, {1920, 1080}}".into())),
            (
                "FRD",
                pdict(vec![
                    ("value", PlistValue::Int(100)),
                    ("timescale", PlistValue::Int(2500)),
                ]),
            ),
        ])
    };

    // 1. Event DB: 2 assets + real FCP 11 isMultiAngle multicam + real compound with retimed clip
    let mut ev = MockFcpEventDb::new();
    for (id, name, rel_path, ch) in [
        ("asset-1", "Cam1.mp4", "Original Media/Cam1.mp4", 2),
        ("asset-2", "Cam2.mxf", "Original Media/Cam2.mxf", 8),
    ] {
        ev.add_node(
            "FFMediaRep",
            "",
            &format!("rep-{id}"),
            Some(pdict(vec![
                ("md5Seed", PlistValue::String(id.into())),
                ("repType", PlistValue::String("originalMediaRep".into())),
                ("projectRelativePath", PlistValue::String(rel_path.into())),
            ])),
        );
        ev.add_node(
            "FFAsset",
            name,
            id,
            Some(pdict(vec![
                ("mediaIdentifier", PlistValue::String(id.into())),
                    ("displayName", PlistValue::String(name.into())),
                ("mediaRange", PlistValue::String("{(0/1),(2500/25)}".into())),
                ("hasAudio", PlistValue::Bool(true)),
                ("audioChannelCount", PlistValue::Int(ch)),
                ("audioSampleRate", PlistValue::Float(48000.0)),
                (
                    "videoFormatName",
                    PlistValue::String("FFVideoFormat1080p25".into()),
                ),
            ])),
        );
    }

    // Multicam Angle 1 spine (anchoredLane=1, leading 4s Gap + Cam1)
    let a1_ref = ev.add_node(
        "FFAssetRef",
        "",
        "mc-a1-ref",
        Some(pdict(vec![(
            "mediaIdentifier",
                PlistValue::String("asset-1".into()),
        )])),
    );
    let a1_v = ev.add_node(
        "FFAnchoredMediaComponent",
        "",
        "mc-a1-v1",
        Some(pdict(vec![
            ("providerSourceKey", PlistValue::String("v1".into())),
            ("clippedRange", PlistValue::String("{(0/1),(500/25)}".into())),
        ])),
    );
    ev.add_relation(a1_v, "media", &[a1_ref], None);
    let a1_clip = ev.add_node(
        "FFAnchoredCollection",
        "",
        "mc-a1-clip",
        Some(pdict(vec![
            ("displayName", PlistValue::String("Cam1".into())),
            ("clippedRange", PlistValue::String("{(0/1),(500/25)}".into())),
            ("videoProps", vp_1080()),
        ])),
    );
    ev.add_relation(a1_clip, "containedItems", &[a1_v], Some(&["mc-a1-v1"]));
    let a1_gap = ev.add_node(
        "FFAnchoredGapGeneratorComponent",
        "",
        "mc-a1-gap",
        Some(pdict(vec![
            ("displayName", PlistValue::String("Gap".into())),
            (
                "clippedRange",
                PlistValue::String("{(3600/1),(100/25)}".into()),
            ),
        ])),
    );
    let a1_spine = ev.add_node(
        "FFAnchoredCollection",
        "",
        "mc-angle-1-spine",
        Some(pdict(vec![
            ("displayName", PlistValue::String("Cam1_Angle".into())),
            ("anchoredLane", PlistValue::Int(1)),
            ("isSpine", PlistValue::Bool(true)),
            ("angleID", PlistValue::String("aid-cam1".into())),
            ("anchorPair", PlistValue::String("{(0/1),(3600/1)}".into())),
            ("videoProps", vp_1080()),
        ])),
    );
    ev.add_relation(
        a1_spine,
        "containedItems",
        &[a1_gap, a1_clip],
        Some(&["mc-a1-gap", "mc-a1-clip"]),
    );

    // Multicam Angle 2 spine (anchoredLane=2, Cam2 starting at 0)
    let a2_ref = ev.add_node(
        "FFAssetRef",
        "",
        "mc-a2-ref",
        Some(pdict(vec![(
            "mediaIdentifier",
                PlistValue::String("asset-2".into()),
        )])),
    );
    let a2_v = ev.add_node(
        "FFAnchoredMediaComponent",
        "",
        "mc-a2-v1",
        Some(pdict(vec![
            ("providerSourceKey", PlistValue::String("v1".into())),
            ("clippedRange", PlistValue::String("{(0/1),(600/25)}".into())),
        ])),
    );
    ev.add_relation(a2_v, "media", &[a2_ref], None);
    let a2_clip = ev.add_node(
        "FFAnchoredCollection",
        "",
        "mc-a2-clip",
        Some(pdict(vec![
            ("displayName", PlistValue::String("Cam2".into())),
            ("clippedRange", PlistValue::String("{(0/1),(600/25)}".into())),
            ("videoProps", vp_1080()),
        ])),
    );
    ev.add_relation(a2_clip, "containedItems", &[a2_v], Some(&["mc-a2-v1"]));
    let a2_spine = ev.add_node(
        "FFAnchoredCollection",
        "",
        "mc-angle-2-spine",
        Some(pdict(vec![
            ("displayName", PlistValue::String("Cam2_Angle".into())),
            ("anchoredLane", PlistValue::Int(2)),
            ("isSpine", PlistValue::Bool(true)),
            ("angleID", PlistValue::String("aid-cam2".into())),
            ("anchorPair", PlistValue::String("{(0/1),(3600/1)}".into())),
            ("videoProps", vp_1080()),
        ])),
    );
    ev.add_relation(a2_spine, "containedItems", &[a2_clip], Some(&["mc-a2-clip"]));

    // Gap holding both angle spines, inside FFAnchoredCollection(isMultiAngle=true), wrapped by FFAnchoredSequence(primaryObject)
    let mc_gap = ev.add_node(
        "FFAnchoredGapGeneratorComponent",
        "",
        "mc-root-gap",
        Some(pdict(vec![
            ("displayName", PlistValue::String("Gap".into())),
            (
                "clippedRange",
                PlistValue::String("{(3600/1),(600/25)}".into()),
            ),
        ])),
    );
    ev.add_relation(mc_gap, "anchoredItems", &[a2_spine, a1_spine], None);
    let mc_coll = ev.add_node(
        "FFAnchoredCollection",
        "",
        "mc-coll",
        Some(pdict(vec![
            ("displayName", PlistValue::String("Studio Multicam".into())),
            ("isCompoundClip", PlistValue::Bool(true)),
            ("isMultiAngle", PlistValue::Bool(true)),
            ("unclippedStart", PlistValue::String("0/1".into())),
            ("videoProps", vp_1080()),
        ])),
    );
    ev.add_relation(mc_coll, "containedItems", &[mc_gap], Some(&["mc-root-gap"]));
    let mc_seq = ev.add_node(
        "FFAnchoredSequence",
        "",
        "mc-seq-node",
        Some(pdict(vec![
            ("displayName", PlistValue::String("Studio Multicam".into())),
            ("mediaIdentifier", PlistValue::String("mc-media-id".into())),
        ])),
    );
    ev.add_relation(mc_seq, "primaryObject", &[mc_coll], None);

    // Compound clip definition with a 200%-speed retimed clip (10s timeline = 20s source)
    let cc_ref = ev.add_node(
        "FFAssetRef",
        "",
        "cc-ref",
        Some(pdict(vec![(
            "mediaIdentifier",
                PlistValue::String("asset-1".into()),
        )])),
    );
    let cc_v = ev.add_node(
        "FFAnchoredMediaComponent",
        "",
        "cc-v1",
        Some(pdict(vec![
            ("providerSourceKey", PlistValue::String("v1".into())),
            ("clippedRange", PlistValue::String("{(0/1),(500/25)}".into())),
        ])),
    );
    ev.add_relation(cc_v, "media", &[cc_ref], None);
    let cc_retime_ozml = br#"<ozml version="5.15"><parameter name="Retiming" id="1"><parameter name="Time Map" id="1002"><curve type="1"><keypoint><time>0 600 1 0</time><value>0</value></keypoint><keypoint><time>6000 600 1 0</time><value>20</value></keypoint></curve></parameter></parameter></ozml>"#;
    let cc_retime = ev.add_node(
        "FFRetimingVideoEffect",
        "",
        "cc-retime",
        Some(pdict(vec![(
            "channelData",
            PlistValue::Data(cc_retime_ozml.to_vec()),
        )])),
    );
    let cc_vfx = ev.add_node("FFEffectStack", "", "cc-vfx", None);
    ev.add_relation(cc_vfx, "intrinsicEffects", &[cc_retime], Some(&["cc-retime"]));
    let cc_inner = ev.add_node(
        "FFAnchoredCollection",
        "",
        "cc-inner",
            Some(pdict(vec![
                ("displayName", PlistValue::String("Cam1".into())),
            ("clippedRange", PlistValue::String("{(0/1),(250/25)}".into())),
            ("videoProps", vp_1080()),
        ])),
    );
    ev.add_relation(cc_inner, "containedItems", &[cc_v], Some(&["cc-v1"]));
    ev.add_relation(cc_inner, "videoEffects", &[cc_vfx], None);
    let cc_coll = ev.add_node(
        "FFAnchoredCollection",
        "",
        "cc-coll",
        Some(pdict(vec![
            ("displayName", PlistValue::String("Speed Compound".into())),
            ("isCompoundClip", PlistValue::Bool(true)),
            ("unclippedStart", PlistValue::String("0/1".into())),
            ("videoProps", vp_1080()),
        ])),
    );
    ev.add_relation(cc_coll, "containedItems", &[cc_inner], Some(&["cc-inner"]));
        let cc_seq = ev.add_node(
            "FFAnchoredSequence",
        "",
        "cc-seq-node",
        Some(pdict(vec![
            ("displayName", PlistValue::String("Speed Compound".into())),
            ("mediaIdentifier", PlistValue::String("cc-media-id".into())),
        ])),
    );
    ev.add_relation(cc_seq, "primaryObject", &[cc_coll], None);
    ev.write_to(&ev_dir.join("CurrentVersion.fcpevent"));

    // 2. Project DB: MultiCam Timeline with 2 FFAnchoredAngle cuts (cut 2 retimed via videoEffectsDict
    //    with split audioAngle!) + 1 FFAnchoredClip referencing Speed Compound with FFNoiseReduction
    let mut pr = MockFcpEventDb::new();
    let mc_clip_ref1 = pr.add_node(
        "FFClipRef",
        "",
        "pr-mc-ref1",
        Some(pdict(vec![(
            "mediaIdentifier",
                PlistValue::String("mc-media-id".into()),
        )])),
    );
    let cut1 = pr.add_node(
        "FFAnchoredAngle",
        "",
        "pr-cut1",
        Some(pdict(vec![
            ("displayName", PlistValue::String("Studio Multicam".into())),
            (
                "clippedRange",
                PlistValue::String("{(125/25),(100/25)}".into()),
            ),
            ("videoAngle", PlistValue::String("aid-cam1".into())),
            (
                "audioAngles",
                PlistValue::Array(vec![PlistValue::String("aid-cam1".into())]),
            ),
        ])),
    );
    pr.add_relation(cut1, "media", &[mc_clip_ref1], None);

    let mc_clip_ref2 = pr.add_node(
        "FFClipRef",
        "",
        "pr-mc-ref2",
        Some(pdict(vec![(
            "mediaIdentifier",
                PlistValue::String("mc-media-id".into()),
        )])),
    );
    // Cut 2: videoAngle = Cam2, audioAngles = [Cam1] (split A/V!), 50% speed in videoEffectsDict
    let cut2_retime_ozml = br#"<ozml version="5.15"><parameter name="Retiming" id="1"><parameter name="Time Map" id="1002"><curve type="1"><keypoint><time>0 600 1 0</time><value>0</value></keypoint><keypoint><time>24000 600 1 0</time><value>20</value></keypoint></curve></parameter></parameter></ozml>"#;
    let cut2_retime = pr.add_node(
        "FFRetimingVideoEffect",
        "",
        "pr-cut2-retime",
        Some(pdict(vec![(
            "channelData",
            PlistValue::Data(cut2_retime_ozml.to_vec()),
        )])),
    );
    let cut2_stack = pr.add_node("FFEffectStack", "", "pr-cut2-stack", None);
    pr.add_relation(
        cut2_stack,
        "intrinsicEffects",
        &[cut2_retime],
        Some(&["pr-cut2-retime"]),
    );
    let cut2_kv = pr.add_node(
        "FFObjectDictKeyValue",
        "",
        "pr-cut2-kv",
        Some(pdict(vec![("key", PlistValue::String("aid-cam2".into()))])),
    );
    pr.add_relation(cut2_kv, "value", &[cut2_stack], None);
    let cut2_dict = pr.add_node("FFObjectDict", "", "pr-cut2-dict", None);
    pr.add_relation(cut2_dict, "value", &[cut2_kv], None);
    let cut2 = pr.add_node(
        "FFAnchoredAngle",
        "",
        "pr-cut2",
        Some(pdict(vec![
            ("displayName", PlistValue::String("Studio Multicam".into())),
            (
                "clippedRange",
                PlistValue::String("{(250/25),(200/25)}".into()),
            ),
            ("videoAngle", PlistValue::String("aid-cam2".into())),
            (
                "audioAngles",
                PlistValue::Array(vec![PlistValue::String("aid-cam1".into())]),
            ),
        ])),
    );
    pr.add_relation(cut2, "media", &[mc_clip_ref2], None);
    pr.add_relation(cut2, "videoEffectsDict", &[cut2_dict], None);

    // Compound clip instance with FFNoiseReduction
    let cc_clip_ref = pr.add_node(
        "FFClipRef",
        "",
        "pr-cc-ref",
        Some(pdict(vec![(
            "mediaIdentifier",
                PlistValue::String("cc-media-id".into()),
        )])),
    );
    let nr_fx = pr.add_node(
        "FFNoiseReduction",
        "",
        "pr-nr",
            Some(pdict(vec![
                ("displayName", PlistValue::String("Noise Reduction".into())),
            ("effectID", PlistValue::String("HENoiseReduction".into())),
            ("effectType", PlistValue::String("effect.video.filter".into())),
            ])),
        );
        let cc_vfx_stack = pr.add_node("FFEffectStack", "", "pr-cc-vfx", None);
    pr.add_relation(cc_vfx_stack, "effects", &[nr_fx], Some(&["pr-nr"]));
        let cc_inst = pr.add_node(
            "FFAnchoredClip",
        "",
        "pr-cc-inst",
        Some(pdict(vec![
            ("displayName", PlistValue::String("Speed Compound".into())),
            ("clippedRange", PlistValue::String("{(0/1),(250/25)}".into())),
        ])),
    );
    pr.add_relation(cc_inst, "media", &[cc_clip_ref], None);
    pr.add_relation(cc_inst, "videoEffects", &[cc_vfx_stack], None);

    let root_coll = pr.add_node(
        "FFAnchoredCollection",
        "",
        "pr-root",
        Some(pdict(vec![
            ("displayName", PlistValue::String("MultiCam Timeline".into())),
            ("isProject", PlistValue::Bool(true)),
            ("isCompoundClip", PlistValue::Bool(true)),
            ("unclippedStart", PlistValue::String("0/1".into())),
            ("videoProps", vp_1080()),
        ])),
    );
    pr.add_relation(
        root_coll,
        "containedItems",
        &[cut1, cut2, cc_inst],
        Some(&["pr-cut1", "pr-cut2", "pr-cc-inst"]),
    );
    let root_seq = pr.add_node(
        "FFAnchoredSequence",
        "",
        "pr-seq",
        Some(pdict(vec![(
            "displayName",
            PlistValue::String("MultiCam Timeline".into()),
        )])),
    );
    pr.add_relation(root_seq, "primaryObject", &[root_coll], None);
    pr.write_to(&proj_dir.join("CurrentVersion.fcpevent"));

    // 3. Parse and verify!
    let project = read_fcpbundle_file(&bundle).expect("read FCP 11 multicam bundle");
    // Must have exactly 3 sequences (Timeline + Multicam + Compound) — NO bogus angle-spine compounds!
    assert_eq!(project.sequences.len(), 3);
    let main = project
        .sequences
        .iter()
        .find(|s| s.kind == SequenceKind::Timeline)
        .expect("timeline");
    let mc = project
        .sequences
        .iter()
        .find(|s| s.kind == SequenceKind::MulticamClip)
        .expect("multicam");
    let cc = project
        .sequences
        .iter()
        .find(|s| s.kind == SequenceKind::CompoundClip)
        .expect("compound");

    // Multicam angles sorted by anchoredLane (1 then 2), Angle 1 starts after 100f gap
    assert_eq!(mc.video_tracks.len(), 2);
    assert_eq!(mc.video_tracks[0].name, "Cam1_Angle");
    assert_eq!(mc.video_tracks[0].clips[0].start_frame, 100);
    assert_eq!(mc.video_tracks[1].name, "Cam2_Angle");
    assert_eq!(mc.video_tracks[1].clips[0].start_frame, 0);
    assert_eq!(mc.audio_tracks[0].name, "Cam1_Angle");
    assert_eq!(mc.audio_tracks[1].name, "Cam2_Angle");

    // Compound retimed audio duration matches video (250f, NOT 125f double-retimed!)
    assert_eq!(cc.video_tracks[0].clips[0].duration_frames(), 250);
    assert_eq!(cc.audio_tracks[0].clips[0].duration_frames(), 250);
    assert!((cc.video_tracks[0].clips[0].speed_percent - 200.0).abs() < 0.5);

    // Timeline cuts: 2 FFAnchoredAngle + 1 FFAnchoredClip
    assert_eq!(main.video_tracks[0].clips.len(), 3);
    let v0 = &main.video_tracks[0].clips[0];
    let v1 = &main.video_tracks[0].clips[1];
    let v2 = &main.video_tracks[0].clips[2];
    assert_eq!(v0.source_kind, ClipSourceKind::MulticamClip);
    assert_eq!(v0.active_angle.as_deref(), Some("Cam1_Angle"));
    assert_eq!(v1.source_kind, ClipSourceKind::MulticamClip);
    assert_eq!(v1.active_angle.as_deref(), Some("Cam2_Angle"));
    assert!((v1.speed_percent - 50.0).abs() < 0.5);
    // Split audio angle on cut 2!
    assert_eq!(
        main.audio_tracks[0].clips[1].active_angle.as_deref(),
        Some("Cam1_Angle")
    );
    // Compound clip instance with FFNoiseReduction!
    assert_eq!(v2.source_kind, ClipSourceKind::CompoundClip);
    assert_eq!(v2.media_id, cc.id);
    assert!(v2
        .effects
        .iter()
        .any(|fx| fx.match_name == "fcp.Noise Reduction:HENoiseReduction"));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn reads_fcpbundle_proxy_media_rep_with_distinct_md5_seed() {
    let dir = std::env::temp_dir().join("aagedal_nle_fcpbundle_proxy_rep_test");
    let _ = fs::remove_dir_all(&dir);
    let bundle = dir.join("ProxyLib.fcpbundle");
    let event_dir = bundle.join("2026-11-27");
    fs::create_dir_all(&event_dir).unwrap();

    let mut ev = MockFcpEventDb::new();
    let orig_rep_pk = ev.add_node(
        "FFMediaRep",
        "",
        "orig-rep-1",
        Some(pdict(vec![
            ("md5Seed", PlistValue::String("ORIG_MD5_1".into())),
            ("repType", PlistValue::String("originalMediaRep".into())),
            (
                "projectRelativePath",
                PlistValue::String("Original Media/C2PA_20251212_TRA_MOV_0224.mp4".into()),
            ),
        ])),
    );
    // Real FCP 11.x proxyMediaRep carries the proxy file's OWN md5Seed, linked via FFAsset -> NSSet("proxyMediaRep") -> FFMediaRep
    let proxy_rep_pk = ev.add_node(
        "FFMediaRep",
        "",
        "proxy-rep-1",
        Some(pdict(vec![
            ("md5Seed", PlistValue::String("PROXY_MD5_DIFFERENT".into())),
            ("repType", PlistValue::String("proxyMediaRep".into())),
            (
                "projectRelativePath",
                PlistValue::String(
                    "Transcoded Media/Proxy Media/C2PA_20251212_TRA_MOV_0224.mov".into(),
                ),
            ),
        ])),
    );
    let orig_set_pk = ev.add_node("NSSet", "originalMediaRep", "set-orig", None);
    let proxy_set_pk = ev.add_node("NSSet", "proxyMediaRep", "set-proxy", None);
    let asset_pk = ev.add_node(
        "FFAsset",
        "",
        "asset-guid-1",
        Some(pdict(vec![
            ("mediaIdentifier", PlistValue::String("ORIG_MD5_1".into())),
            (
                "displayName",
                PlistValue::String("C2PA_20251212_TRA_MOV_0224".into()),
            ),
            ("mediaRange", PlistValue::String("{(0/50000),(240000/50000)}".into())),
            ("hasAudio", PlistValue::Bool(true)),
            ("audioChannelCount", PlistValue::Int(2)),
            ("audioSampleRate", PlistValue::Float(48000.0)),
            (
                "videoFormatName",
                PlistValue::String("FFVideoFormat3840x2160p50".into()),
            ),
        ])),
    );
    ev.add_edge(asset_pk, orig_set_pk);
    ev.add_edge(orig_set_pk, orig_rep_pk);
    ev.add_edge(asset_pk, proxy_set_pk);
    ev.add_edge(proxy_set_pk, proxy_rep_pk);
    ev.write_to(&event_dir.join("CurrentVersion.fcpevent"));

    let project = read_fcpbundle_file(&bundle).expect("read fcpbundle with proxyMediaRep");
    assert_eq!(project.media_assets.len(), 1);
    let a = &project.media_assets[0];
    assert!(
        a.path
            .replace('\\', "/")
            .ends_with("2026-11-27/Original Media/C2PA_20251212_TRA_MOV_0224.mp4"),
        "unexpected original path: {}",
        a.path
    );
    assert!(
        a.proxy_path.as_deref().is_some_and(|p| {
            p.replace('\\', "/").ends_with(
                "2026-11-27/Transcoded Media/Proxy Media/C2PA_20251212_TRA_MOV_0224.mov",
            )
        }),
        "expected proxy_path to resolve via proxyMediaRep graph edge, got {:?}",
        a.proxy_path
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn fcpbundle_clamps_pathological_audio_channel_counts() {
    let dir = std::env::temp_dir().join(format!(
        "nle_fcpbundle_audio_clamp_{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    let bundle = dir.join("Clamp.fcpbundle");
    let event_dir = bundle.join("Event1");
    fs::create_dir_all(&event_dir).unwrap();

    let mut ev = MockFcpEventDb::new();
    ev.add_node(
        "FFAsset",
        "",
        "asset-huge-ch",
        Some(pdict(vec![
            ("mediaIdentifier", PlistValue::String("HUGE_CH".into())),
            ("displayName", PlistValue::String("HugeAudio".into())),
            ("mediaRange", PlistValue::String("{(0/25),(100/25)}".into())),
            ("hasAudio", PlistValue::Bool(true)),
            ("audioSourceCount", PlistValue::Int(1_i64 << 32)),
            ("audioChannelCount", PlistValue::Int(i64::MAX)),
            ("audioSampleRate", PlistValue::Float(48000.0)),
            ("videoFormatName", PlistValue::String("FFVideoFormat1080p25".into())),
        ])),
    );
    ev.write_to(&event_dir.join("CurrentVersion.fcpevent"));

    let project = read_fcpbundle_file(&bundle).expect("read fcpbundle with huge channel counts");
    assert_eq!(project.media_assets.len(), 1);
    let a = &project.media_assets[0];
    assert!(a.audio_channels <= 64, "audio_channels must be clamped <= 64, got {}", a.audio_channels);
    assert!(
        a.audio_stream_channels.len() <= 64,
        "audio_stream_channels len must be clamped <= 64, got {}",
        a.audio_stream_channels.len()
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn parse_ozml_solid_color_reads_rgb_channels_and_vector_fallback() {
    let ozml_rgb = br#"<?xml version="1.0" encoding="UTF-8"?>
<ozml version="5.15">
  <parameter name="Color" id="1">
    <parameter name="Red" id="1"><curve type="1" default="0" value="1"/></parameter>
    <parameter name="Green" id="2"><curve type="1" default="0" value="0.5"/></parameter>
    <parameter name="Blue" id="3"><curve type="1" default="0" value="0.25"/></parameter>
    <parameter name="Alpha" id="4"><curve type="1" default="1" value="0.75"/></parameter>
  </parameter>
</ozml>"#;
    let sc = parse_ozml_solid_color(ozml_rgb).expect("parse RGB OZML solid color");
        assert_eq!(sc.color_rgb, [255, 128, 64]);
        assert!((sc.alpha - 0.75).abs() < 1e-6);

        let ozml_vec = br#"<?xml version="1.0" encoding="UTF-8"?>
<ozml version="5.15">
  <parameter name="Color" id="1"><curve type="1" value="0 1 0.5 0.5"/></parameter>
</ozml>"#;
    let sc2 = parse_ozml_solid_color(ozml_vec).expect("parse vector OZML solid color");
        assert_eq!(sc2.color_rgb, [0, 255, 128]);
        assert!((sc2.alpha - 0.5).abs() < 1e-6);
    }

    #[test]
    fn fcpbundle_enforces_sandbox_and_normalizes_4k_fit_scale_and_speed_kf_offset() {
        let dir = std::env::temp_dir().join(format!(
            "nle_fcpbundle_sandbox_fit_{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    let allowed = dir.join("allowed");
    let outside = dir.join("outside");
    fs::create_dir_all(&allowed).unwrap();
    fs::create_dir_all(&outside).unwrap();

    let outside_bundle = outside.join("Secret.fcpbundle");
    let outside_ev = outside_bundle.join("Event1");
    fs::create_dir_all(&outside_ev).unwrap();
    MockFcpEventDb::new().write_to(&outside_ev.join("CurrentVersion.fcpevent"));

    // 1. Sandbox allowlist blocks reading .fcpbundle outside allowed roots
    let err = nle_core::with_local_media_probe_roots(vec![allowed.clone()], || {
        read_fcpbundle_file(&outside_bundle)
    });
    assert!(err.is_err(), "sandbox must block .fcpbundle outside allowed roots");

    // 2. Spatial conform scales 4K clip into 1080p at 50% and speed_keyframes subtract asset start TC
    let mut m = MotionTransform::default();
    apply_bundle_spatial_conform(&mut m, BundleSpatialConform::Fit, 3840, 2160, 1920, 1080);
    assert!((m.scale - 50.0).abs() < 1e-4);

    let kfs = vec![SpeedKeyframe {
        timeline_sec: 0.0,
        source_sec: 3605.0,
        ease_in_sec: 0.0,
        ease_out_sec: 0.0,
    }];
    let rel = offset_bundle_speed_keyframes(&kfs, FcpTime::new(3600, 1));
    assert!((rel[0].source_sec - 5.0).abs() < 1e-4);

    let _ = fs::remove_dir_all(&dir);
}

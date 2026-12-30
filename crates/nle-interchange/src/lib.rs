pub mod aaf;
pub mod avid;
pub mod capcut;
pub mod edl;
pub mod fcp7xml;
pub mod fcpbundle;
pub mod fcpxml;
pub mod filmcraft;
pub mod kdenlive;
pub mod nleproject;
pub mod openshot;
pub mod otio;
pub mod shotcut;

/// Hardened `roxmltree` parsing options used alongside [`nle_core::strip_safe_xml_doctype`]:
/// DTD expansion is completely disabled (`allow_dtd: false`) and node count is bounded to
/// prevent entity-expansion and DOM-size OOM attacks.
pub(crate) const SAFE_XML_OPTIONS: roxmltree::ParsingOptions = roxmltree::ParsingOptions {
    allow_dtd: false,
    nodes_limit: 4_000_000,
};

pub(crate) const MAX_INTERCHANGE_FILE_BYTES: usize = 256 * 1024 * 1024;

pub(crate) fn read_file_bytes_bounded(
    path: &std::path::Path,
    context: &str,
) -> nle_core::NleResult<Vec<u8>> {
    if std::fs::symlink_metadata(path).is_ok() && !nle_core::local_media_probe_allowed(path) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            format!(
                "{context}: path '{}' is outside allowed root directories",
                path.display()
            ),
        )
        .into());
    }
    let mut f = std::fs::File::open(path)?;
    nle_core::read_to_end_bounded(&mut f, MAX_INTERCHANGE_FILE_BYTES, context)
}

pub(crate) fn read_file_string_bounded(
    path: &std::path::Path,
    context: &str,
) -> nle_core::NleResult<String> {
    if std::fs::symlink_metadata(path).is_ok() && !nle_core::local_media_probe_allowed(path) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            format!(
                "{context}: path '{}' is outside allowed root directories",
                path.display()
            ),
        )
        .into());
    }
    let mut f = std::fs::File::open(path)?;
    nle_core::read_to_string_bounded(&mut f, MAX_INTERCHANGE_FILE_BYTES, context)
}

pub use aaf::{AafReader, AafWriter, parse_aaf_bytes, read_aaf_file, write_aaf_file};
pub use avid::{
    AvidReader, is_avid_project_dir, parse_avb_bytes, read_avid_bin_file, read_avid_project,
};
pub use capcut::{
    CAPCUT_DRAFT_JSON_FILENAMES, CapCutDiscoveryResult, CapCutProjectEntry, CapCutReader,
    default_capcut_draft_roots, discover_capcut_projects_in_root, discover_local_capcut_projects,
    inspect_capcut_project_dir, is_capcut_draft_file, is_capcut_draft_root, is_capcut_project_dir,
    parse_capcut_draft_str, read_capcut_project, resolve_capcut_draft_json,
};
pub use edl::{EdlReader, EdlWriter, parse_edl_str, read_edl_file, write_edl_file};
pub use fcp7xml::{
    Fcp7XmlReader, Fcp7XmlWriter, parse_fcp7_xml_str, read_fcp7_xml_file, write_fcp7_xml_file,
};
pub use fcpbundle::{FcpBundleReader, read_fcpbundle_file};
pub use fcpxml::{
    FcpXmlReader, FcpXmlWriter, parse_fcpxml_str, read_fcpxml_file, write_fcpxml_file,
};
pub use filmcraft::{
    FILMCRAFT_FORMAT_ID, FILMCRAFT_SCHEMA_VERSION, FilmCraftReader, FilmCraftWriter,
    encode_filmcraft_str, parse_filmcraft_str, read_filmcraft_file, write_filmcraft_file,
};
pub use kdenlive::{
    KdenliveReader, KdenliveWriter, parse_kdenlive_str, read_kdenlive_file, write_kdenlive_file,
};
pub use nleproject::{
    NLEPROJECT_FORMAT_ID, NLEPROJECT_SCHEMA_VERSION, NleProjectDocument, NleProjectReader,
    NleProjectWriter, PortableMediaRef, nleproject_json_schema, parse_nleproject_document_str,
    parse_nleproject_str, read_nleproject_document, read_nleproject_file, read_nleprojz_sidecars,
    write_nleproject_file, write_nleproject_with_extensions,
};
pub use openshot::{
    LIBOPENSHOT_VERSION, OPENSHOT_QT_VERSION, OpenShotReader, OpenShotWriter, encode_openshot_str,
    parse_openshot_str, read_openshot_file, write_openshot_file,
};
pub use shotcut::{
    ShotcutReader, ShotcutWriter, encode_shotcut_str, is_shotcut_mlt_str, parse_shotcut_str,
    read_shotcut_file, write_shotcut_file,
};
pub use otio::{
    OtioReader, OtioWriter, extract_otioz_media, parse_otio_str, read_otio_file, write_otio_file,
};

/// Fast root-element tag sniffer that skips UTF-8 BOM, XML declarations (`<?...?>`),
/// comments (`<!--...-->`), and `<!DOCTYPE ...>` without constructing a full XML DOM.
fn sniff_xml_root_tag(raw: &str) -> Option<&str> {
    let bytes = raw.as_bytes();
    let mut i = if raw.starts_with('\u{feff}') { 3 } else { 0 };
    while i < bytes.len() {
        // Skip whitespace
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'<' {
            return None;
        }
        let rest = &raw[i..];
        if rest.starts_with("<?") {
            let end = rest.find("?>")?;
            i += end + 2;
        } else if rest.starts_with("<!--") {
            let end = rest.find("-->")?;
            i += end + 3;
        } else if rest.starts_with("<!") {
            // Skip <!DOCTYPE ... [ ... ]> or simple <!DOCTYPE ...>
            let mut j = i + 2;
            let mut in_bracket = false;
            while j < bytes.len() {
                match bytes[j] {
                    b'[' => in_bracket = true,
                    b']' => in_bracket = false,
                    b'>' if !in_bracket => {
                        j += 1;
                        break;
                    }
                    _ => {}
                }
                j += 1;
            }
            i = j;
        } else {
            let name_start = i + 1;
            let mut name_end = name_start;
            while name_end < bytes.len()
                && !matches!(
                    bytes[name_end],
                    b'>' | b'/' | b' ' | b'\t' | b'\r' | b'\n'
                )
            {
                name_end += 1;
            }
            return (name_end > name_start).then_some(&raw[name_start..name_end]);
        }
    }
    None
}

/// Read an `.xml` interchange file, auto-detecting FCP7 XMEML (`<xmeml>`), Final Cut Pro XML (`<fcpxml>`), or MLT (`<mlt>`, Shotcut or Kdenlive).
pub fn read_xml_interchange_file(path: &std::path::Path) -> nle_core::NleResult<nle_core::Project> {
    let raw = read_file_string_bounded(path, ".xml interchange file")?;
    let default_name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("XML Project");
    let root_tag = sniff_xml_root_tag(&raw).ok_or_else(|| {
        nle_core::NleError::Xml("Invalid XML document: could not locate root element".into())
    })?;
    let mut project = match root_tag {
        "xmeml" => parse_fcp7_xml_str(&raw, default_name)?,
        "fcpxml" => parse_fcpxml_str(&raw, default_name)?,
        "mlt" if shotcut::is_shotcut_mlt_str(&raw) => {
            shotcut::reader::parse_shotcut_str_with_base(&raw, default_name, Some(path))?
        }
        "mlt" => kdenlive::reader::parse_kdenlive_str_with_base(&raw, default_name, Some(path))?,
        other => {
            return Err(nle_core::NleError::InvalidFormat(format!(
                "Unsupported XML root element <{other}>. Expected <xmeml> (FCP7 XML), <fcpxml> (Final Cut Pro XML), or <mlt> (Shotcut / Kdenlive)."
            )));
        }
    };
    project.source_path = Some(path.to_string_lossy().into_owned());
    Ok(project)
}

#[cfg(test)]
mod tests {
    use super::*;
    use nle_core::*;
    use std::collections::BTreeMap;

    fn sample_interchange_project() -> Project {
        Project {
            name: "InterchangeFidelity".into(),
            source_format: NleFormat::PremierePro,
            sequences: vec![Sequence {
                id: "s1".into(),
                name: "Main".into(),
                kind: SequenceKind::Timeline,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                duration_frames: 150,
                start_tc_frame: 0,
                mark_in: None,
                mark_out: None,
                video_tracks: vec![Track {
                    index: 1,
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
                    clips: vec![
                        Clip {
                            id: "c1".into(),
                            name: "SlowMo.mov".into(),
                            media_id: "m1".into(),
                            media_path: "/Media/SlowMo.mov".into(),
                            media_kind: MediaKind::Video,
                            source_kind: ClipSourceKind::Media,
                            active_angle: None,
                            start_frame: 0,
                            end_frame: 50,
                            source_in_frame: 0,
                            source_out_frame: 25,
                            start_ticks: None,
                            end_ticks: None,
                            source_in_ticks: None,
                            source_out_ticks: None,
                            source_fps: Rational::FPS_25,
                            source_width: 1920,
                            source_height: 1080,
                            speed_percent: 50.0,
                            reversed: false,
                            speed_keyframes: vec![],
                            retime_interpolation: RetimeInterpolation::OpticalFlow,
                            enabled: true,
                            audio_channel: 0,
                            audio_source_channels: Vec::new(),
                            link_group_id: None,
                            label_name: None,
                            label_preset_index: None,
                            motion: MotionTransform::default(),
                            opacity: 100.0,
                            blend_mode: BlendMode::Normal,
                            lumetri_effects: vec![],
                            effects: vec![],
                            markers: vec![Marker {
                                frame: 10,
                                duration_frames: 5,
                                name: "Beat".into(),
                                comment: "Slow down here".into(),
                                color: "Green".into(),
                                scope: MarkerScope::Clip,
                                ..Default::default()
                            }],
                            ..Default::default()
                        },
                        Clip {
                            id: "c2".into(),
                            name: "FreezeDisabled.mov".into(),
                            media_id: "m1".into(),
                            media_path: "/Media/SlowMo.mov".into(),
                            media_kind: MediaKind::Video,
                            source_kind: ClipSourceKind::Media,
                            active_angle: None,
                            start_frame: 50,
                            end_frame: 100,
                            source_in_frame: 25,
                            source_out_frame: 25,
                            start_ticks: None,
                            end_ticks: None,
                            source_in_ticks: None,
                            source_out_ticks: None,
                            source_fps: Rational::FPS_25,
                            source_width: 1920,
                            source_height: 1080,
                            speed_percent: 0.0,
                            reversed: false,
                            speed_keyframes: vec![],
                            retime_interpolation: RetimeInterpolation::Default,
                            enabled: false,
                            audio_channel: 0,
                            audio_source_channels: Vec::new(),
                            link_group_id: None,
                            label_name: None,
                            label_preset_index: None,
                            motion: MotionTransform::default(),
                            opacity: 100.0,
                            blend_mode: BlendMode::Normal,
                            lumetri_effects: vec![],
                            effects: vec![],
                            markers: vec![],
                            ..Default::default()
                        },
                    ],
                    transitions: vec![Transition {
                        name: "Cross Dissolve".into(),
                        effect_id: "AE.ADBE Cross Dissolve".into(),
                        start_frame: 40,
                        end_frame: 60,
                        alignment: "center".into(),
                        ..Default::default()
                    }],
                    markers: vec![],
                }],
                audio_tracks: vec![],
                subtitle_tracks: Vec::new(),
                audio_buses: vec![],
                markers: vec![Marker {
                    frame: 25,
                    duration_frames: 1,
                    name: "Seq Marker".into(),
                    comment: "Notes".into(),
                    color: "Blue".into(),
                    scope: MarkerScope::Sequence,
                    ..Default::default()
                }],
                metadata: BTreeMap::new(),
            }],
            ..Default::default()
        }
    }

    #[test]
    fn otio_exports_transitions_clip_markers_timewarps_and_respects_include_markers() {
        let proj = sample_interchange_project();
        let dir = std::env::temp_dir().join("aagedal_nle_otio_fidelity_test");
        let _ = std::fs::create_dir_all(&dir);

        let otio_with = dir.join("with_markers.otio");
        let rep = write_otio_file(&proj, &otio_with, &ConversionOptions::default()).unwrap();
        assert_eq!(rep.markers_written, 2);
        let text = std::fs::read_to_string(&otio_with).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&text).unwrap();
        let children = parsed["tracks"]["children"][0]["children"]
            .as_array()
            .unwrap();
        assert!(children.iter().any(|c| c["OTIO_SCHEMA"] == "Transition.1"));
        assert!(text.contains("LinearTimeWarp.1"));
        assert!(text.contains("FreezeFrame.1"));
        assert!(text.contains("Slow down here"));

        let otio_no_mk = dir.join("no_markers.otio");
        let opts_no = ConversionOptions {
            include_markers: false,
            ..Default::default()
        };
        let rep_no = write_otio_file(&proj, &otio_no_mk, &opts_no).unwrap();
        assert_eq!(rep_no.markers_written, 0);
        let text_no = std::fs::read_to_string(&otio_no_mk).unwrap();
        assert!(!text_no.contains("Seq Marker"));
        assert!(!text_no.contains("Slow down here"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn fcp7xml_exports_transitions_speed_disabled_clips_and_respects_include_markers() {
        let proj = sample_interchange_project();
        let dir = std::env::temp_dir().join("aagedal_nle_fcp7_fidelity_test");
        let _ = std::fs::create_dir_all(&dir);

        let xml_with = dir.join("with_markers.xml");
        let rep = write_fcp7_xml_file(&proj, &xml_with, &ConversionOptions::default()).unwrap();
        assert_eq!(rep.markers_written, 2);
        let text = std::fs::read_to_string(&xml_with).unwrap();
        assert!(text.contains("<transitionitem>"));
        assert!(text.contains("<enabled>FALSE</enabled>"));
        assert!(text.contains("<effectid>timeremap</effectid>"));
        assert!(text.contains("<value>50.00</value>"));
        assert!(text.contains("<name>Beat</name>"));

        let xml_no = dir.join("no_markers.xml");
        let opts_no = ConversionOptions {
            include_markers: false,
            ..Default::default()
        };
        let rep_no = write_fcp7_xml_file(&proj, &xml_no, &opts_no).unwrap();
        assert_eq!(rep_no.markers_written, 0);
        let text_no = std::fs::read_to_string(&xml_no).unwrap();
        assert!(!text_no.contains("<marker>"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn xml_readers_reject_dtd_entity_expansion_and_bound_recursion_and_nb_streams() {
        // 1. Internal DTD subset / Billion Laughs rejected across FCPXML, FCP7, Kdenlive
        let dtd_fcpxml = r#"<?xml version="1.0"?>
<!DOCTYPE fcpxml [
  <!ENTITY a "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA">
  <!ENTITY b "&a;&a;&a;&a;&a;&a;&a;&a;&a;&a;">
]>
<fcpxml version="1.11"><resources/><library><event name="&b;"/></library></fcpxml>"#;
        assert!(parse_fcpxml_str(dtd_fcpxml, "bomb").is_err());

        let dtd_fcp7 = r#"<?xml version="1.0"?>
<!DOCTYPE xmeml [<!ENTITY a "AAAA">]>
<xmeml version="5"><sequence><name>&a;</name></sequence></xmeml>"#;
        assert!(parse_fcp7_xml_str(dtd_fcp7, "bomb").is_err());

        let dtd_kdenlive = r#"<?xml version="1.0"?>
<!DOCTYPE mlt [<!ENTITY a "AAAA">]>
<mlt><producer id="p1"><property name="resource">&a;</property></producer></mlt>"#;
        assert!(parse_kdenlive_str(dtd_kdenlive, "bomb").is_err());

        // 2. Kdenlive `meta.media.nb_streams = u64::MAX` must finish immediately without hanging
        let huge_streams_kdenlive = r#"<?xml version="1.0"?>
<mlt>
  <producer id="p1">
    <property name="resource">/media/clip.mov</property>
    <property name="meta.media.nb_streams">18446744073709551615</property>
  </producer>
</mlt>"#;
        let _ = parse_kdenlive_str(huge_streams_kdenlive, "huge_streams");

        // 3. Deeply nested FCPXML `<audition>` + `lane="-2147483648"`:
        //    - 100 levels tests the DOM-walker depth cap + i32::MIN lane fix without panicking
        //    - 2000 levels is rejected cleanly by the pre-parse XML nesting depth guard
        let build_fcpxml = |nesting: usize| {
            let mut s = String::from(
                r#"<?xml version="1.0"?><!DOCTYPE fcpxml><fcpxml version="1.11">
<resources><format id="r1" frameDuration="1/25s" width="1920" height="1080"/><asset id="r2" name="a.mov" src="file:///a.mov" start="0s" duration="10s" hasVideo="1" hasAudio="1"/></resources>
<library><event name="E"><project name="P"><sequence format="r1" duration="10s"><spine>
<gap offset="0s" duration="10s"><asset-clip ref="r2" lane="-2147483648" offset="0s" duration="2s"/></gap>"#,
            );
            for _ in 0..nesting {
                s.push_str("<audition>");
            }
            s.push_str(r#"<gap offset="0s" duration="1s"/>"#);
            for _ in 0..nesting {
                s.push_str("</audition>");
            }
            s.push_str("</spine></sequence></project></event></library></fcpxml>");
            s
        };
        assert!(parse_fcpxml_str(&build_fcpxml(100), "mid_deep").is_ok());
        assert!(parse_fcpxml_str(&build_fcpxml(2000), "very_deep").is_err());

        // 4. Deeply nested FCP7 `<bin>` (100 levels bounded cleanly; 2000 levels rejected before roxmltree)
        let build_fcp7 = |nesting: usize| {
            let mut s = String::from(
                r#"<?xml version="1.0"?><!DOCTYPE xmeml><xmeml version="5"><project><name>P</name><children>"#,
            );
            for _ in 0..nesting {
                s.push_str("<bin><name>B</name><children>");
            }
            for _ in 0..nesting {
                s.push_str("</children></bin>");
            }
            s.push_str("</children></project></xmeml>");
            s
        };
        assert!(parse_fcp7_xml_str(&build_fcp7(100), "mid_deep7").is_ok());
        assert!(parse_fcp7_xml_str(&build_fcp7(2000), "very_deep7").is_err());
    }

    #[test]
    fn bplist_dag_byte_budget_prevents_oom_amplification() {
        // Build a valid bplist00 with a 1 MiB Data blob referenced through a 15-level binary DAG of arrays.
        // Without a cumulative byte budget, 2^15 * 1 MiB = 32 GiB would OOM; with the 64 MiB cap it terminates fast.
        let mut buf = Vec::new();
        buf.extend_from_slice(b"bplist00");
        let mut offsets: Vec<usize> = Vec::new();

        // Object 0: 1 MiB Data blob (0x4F, int 0x12 + u32 len)
        offsets.push(buf.len());
        let blob_len: usize = 1024 * 1024;
        buf.push(0x4F);
        buf.push(0x12); // 4-byte integer length
        buf.extend_from_slice(&(blob_len as u32).to_be_bytes());
        buf.resize(buf.len() + blob_len, 0x41);

        // Objects 1..=15: 2-element arrays each referencing the previous object twice (2^15 leaves)
        for level in 1u8..=15 {
            offsets.push(buf.len());
            buf.push(0xA2); // Array of 2 items
            buf.push(level - 1);
            buf.push(level - 1);
        }

        let offset_table_off = buf.len();
        for &off in &offsets {
            buf.extend_from_slice(&(off as u32).to_be_bytes());
        }
        // 32-byte trailer: 6 unused, offset_int_size=4, object_ref_size=1, num_objects=16, top=15, offset_table_off
        buf.extend_from_slice(&[0u8; 6]);
        buf.push(4);
        buf.push(1);
        buf.extend_from_slice(&(offsets.len() as u64).to_be_bytes());
        buf.extend_from_slice(&15u64.to_be_bytes());
        buf.extend_from_slice(&(offset_table_off as u64).to_be_bytes());

        // Must complete rapidly without OOM!
        let parsed = fcpbundle::bplist::parse_bplist(&buf);
        assert!(parsed.is_some());
    }
}

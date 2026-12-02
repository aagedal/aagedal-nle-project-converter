pub mod aaf;
pub mod avid;
pub mod edl;
pub mod fcp7xml;
pub mod fcpbundle;
pub mod fcpxml;
pub mod kdenlive;
pub mod nleproject;
pub mod otio;

pub use aaf::{AafReader, AafWriter, parse_aaf_bytes, read_aaf_file, write_aaf_file};
pub use avid::{
    AvidReader, is_avid_project_dir, parse_avb_bytes, read_avid_bin_file, read_avid_project,
};
pub use edl::{EdlReader, EdlWriter, parse_edl_str, read_edl_file, write_edl_file};
pub use fcp7xml::{
    Fcp7XmlReader, Fcp7XmlWriter, parse_fcp7_xml_str, read_fcp7_xml_file, write_fcp7_xml_file,
};
pub use fcpbundle::{FcpBundleReader, read_fcpbundle_file};
pub use fcpxml::{
    FcpXmlReader, FcpXmlWriter, parse_fcpxml_str, read_fcpxml_file, write_fcpxml_file,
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

/// Read an `.xml` interchange file, auto-detecting FCP7 XMEML (`<xmeml>`), Final Cut Pro XML (`<fcpxml>`), or Kdenlive MLT (`<mlt>`).
pub fn read_xml_interchange_file(path: &std::path::Path) -> nle_core::NleResult<nle_core::Project> {
    let raw = std::fs::read_to_string(path)?;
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
        "mlt" => kdenlive::reader::parse_kdenlive_str_with_base(&raw, default_name, Some(path))?,
        other => {
            return Err(nle_core::NleError::InvalidFormat(format!(
                "Unsupported XML root element <{other}>. Expected <xmeml> (FCP7 XML), <fcpxml> (Final Cut Pro XML), or <mlt> (Kdenlive)."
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
}

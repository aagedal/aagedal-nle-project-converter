use super::production::decode_prodset_bytes;
use super::*;
use std::fs;

fn sample_v45_sparse_xml() -> &'static str {
    r#"<?xml version="1.0" encoding="UTF-8" ?>
<PremiereData Version="3">
	<Project ObjectRef="1"/>
	<Project ObjectID="1" ClassID="62ad66dd-0dcd-42da-a660-6d8fbde94876" Version="45">
		<Node Version="1"/>
	</Project>
	<VideoComponentParam ObjectID="10" ClassID="fe47129e-6c94-4fc0-95d5-c056a517aaf3" Version="9">
		<Node Version="1"/>
		<Name>Scale</Name>
		<ParameterID>2</ParameterID>
		<StartKeyframe>-91445760000000000,100,0,0,0,0,0,0</StartKeyframe>
	</VideoComponentParam>
	<VideoComponentParam ObjectID="11" ClassID="0fde4e9f-f895-4ba3-b0fe-9a6feafda583" Version="9">
		<Node Version="1"/>
		<Name>Tint Color</Name>
		<ParameterID>5</ParameterID>
	</VideoComponentParam>
	<VideoComponentParam ObjectID="12" ClassID="fe47129e-6c94-4fc0-95d5-c056a517aaf3" Version="9">
		<Node Version="1"/>
		<LowerBound>0</LowerBound>
		<UpperBound>100</UpperBound>
		<Name>Opacity</Name>
	</VideoComponentParam>
</PremiereData>
"#
}

#[test]
fn resolves_release_names_aliases_and_versions() {
    assert_eq!(resolve_premiere_release("2026").unwrap(), 45);
    assert_eq!(resolve_premiere_release("2025").unwrap(), 43);
    assert_eq!(resolve_premiere_release("Premiere Pro 2024").unwrap(), 42);
    assert_eq!(resolve_premiere_release("cc2019").unwrap(), 35);
    assert_eq!(resolve_premiere_release("CS4").unwrap(), 22);
    assert_eq!(resolve_premiere_release("v43").unwrap(), 43);
    assert_eq!(resolve_premiere_release("41").unwrap(), 41);
    assert!(resolve_premiere_release("1999").is_err());
    assert_eq!(previous_premiere_release(45).unwrap().project_version, 43);
    assert_eq!(previous_premiere_release(46).unwrap().project_version, 45);
    assert_eq!(previous_premiere_release(32).unwrap().project_version, 30);
    assert!(previous_premiere_release(22).is_none());
}

#[test]
fn downgrades_v45_sparse_xml_to_v43_with_bounds_and_lumetri_override() {
    let res = downgrade_prproj_xml(sample_v45_sparse_xml(), None).expect("downgrade v45->v43");
    assert_eq!(res.source_version, 45);
    assert_eq!(res.target_version, 43);
    assert_eq!(detect_prproj_version_from_xml(&res.xml).unwrap(), 43);
    assert_eq!(res.fields_reinserted.get("VideoComponentParam/LowerBound"), Some(&2));
    assert_eq!(res.fields_reinserted.get("VideoComponentParam/UpperBound"), Some(&2));

    // Param 10 got false/true sentinels
    assert!(res.xml.contains("\t\t<LowerBound>false</LowerBound>\n\t\t<UpperBound>true</UpperBound>\n\t</VideoComponentParam>"));
    // Param 11 (Lumetri Color selector) got false / 18446744073709551615
    assert!(res.xml.contains("\t\t<LowerBound>false</LowerBound>\n\t\t<UpperBound>18446744073709551615</UpperBound>\n\t</VideoComponentParam>"));
    // Param 12 already had bounds and remained byte-identical
    assert!(res.xml.contains("\t\t<LowerBound>0</LowerBound>\n\t\t<UpperBound>100</UpperBound>\n\t\t<Name>Opacity</Name>\n\t</VideoComponentParam>"));
}

#[test]
fn dense_to_dense_and_sparse_to_sparse_skip_field_reinsertion() {
    // v46 (2027) -> v45 (2026): both sparse, no reinsertion
    let v46_xml = sample_v45_sparse_xml().replace("Version=\"45\"", "Version=\"46\"");
    let res = downgrade_prproj_xml(&v46_xml, Some(45)).expect("v46->v45");
    assert!(res.fields_reinserted.is_empty());
    assert!(!res.xml.contains("<LowerBound>false</LowerBound>"));
    assert_eq!(detect_prproj_version_from_xml(&res.xml).unwrap(), 45);

    // v43 (2025) -> v41 (2023): both dense, no reinsertion
    let v43_xml = sample_v45_sparse_xml().replace("Version=\"45\"", "Version=\"43\"");
    let res = downgrade_prproj_xml(&v43_xml, Some(41)).expect("v43->v41");
    assert!(res.fields_reinserted.is_empty());
    assert_eq!(detect_prproj_version_from_xml(&res.xml).unwrap(), 41);
}

#[test]
fn rejects_same_or_newer_target_version() {
    let err = downgrade_prproj_xml(sample_v45_sparse_xml(), Some(45)).unwrap_err();
    assert!(err.to_string().contains("not older"));
    let err2 = downgrade_prproj_xml(sample_v45_sparse_xml(), Some(46)).unwrap_err();
    assert!(err2.to_string().contains("not older"));
}

#[test]
fn downgrades_prodset_utf8_to_utf16le_and_preserves_embedded_xml() {
    let prodset_json = r#"{"mIngestSettingsStr":"<Ingest attr=\"1\" & \"mProjectVersion\": 99/>","mMinCompatibleProjectVersion":45,"mProjectVersion":45}"#;
    let (encoded, rep) =
        downgrade_prodset_bytes(prodset_json.as_bytes(), Some(43)).expect("downgrade prodset");
    assert_eq!(rep.source_version, 45);
    assert_eq!(rep.target_version, 43);
    assert!(rep.min_compatible_updated);
    assert!(rep.encoded_as_utf16_le);
    // Must be BOM-less UTF-16LE starting with '{', 0x00
    assert_eq!(&encoded[0..2], &[b'{', 0x00]);
    let (decoded, was_utf16) = decode_prodset_bytes(&encoded).unwrap();
    assert!(was_utf16);
    assert!(decoded.contains(r#""mProjectVersion":43"#));
    assert!(decoded.contains(r#""mMinCompatibleProjectVersion":43"#));
    // Embedded XML untouched (not re-escaped to \u003c)
    assert!(decoded.contains(r#"<Ingest attr=\"1\" & \"mProjectVersion\": 99/>"#));
}

#[test]
fn refuses_production_below_premiere_2020_1() {
    let prodset_json = r#"{"mMinCompatibleProjectVersion":43,"mProjectVersion":43}"#;
    let err = downgrade_prodset_bytes(prodset_json.as_bytes(), Some(37)).unwrap_err();
    assert!(err.to_string().contains("2020.1"));
}

#[test]
fn downgrades_production_folder_end_to_end() {
    let base = std::env::temp_dir().join(format!(
        "nle_premiere_prod_downgrade_test_{}",
        uuid::Uuid::new_v4()
    ));
    let src = base.join("MyShow");
    let dst = base.join("MyShow_2025");
    fs::create_dir_all(src.join("Episodes")).unwrap();

    let prodset_json = r#"{"mMinCompatibleProjectVersion":45,"mProjectVersion":45}"#;
    fs::write(src.join("MyShow.prodset"), prodset_json).unwrap();
    fs::write(src.join("Episodes/Ep01.prproj"), sample_v45_sparse_xml()).unwrap();
    let older_proj = sample_v45_sparse_xml().replace("Version=\"45\"", "Version=\"42\"");
    fs::write(src.join("Episodes/Legacy.prproj"), older_proj).unwrap();
    fs::write(src.join("notes.txt"), "keep verbatim").unwrap();

    let rep = downgrade_production_dir(&src, &dst, Some(43)).expect("downgrade production");
    assert_eq!(rep.source_version, 45);
    assert_eq!(rep.target_version, 43);
    assert_eq!(rep.prodset_renamed_to, "MyShow_2025.prodset");
    assert_eq!(rep.projects_downgraded, 1);
    assert_eq!(rep.projects_copied_unchanged, 1);
    assert_eq!(rep.other_files_copied, 1);
    assert!(dst.join("MyShow_2025.prodset").exists());
    assert!(!dst.join("MyShow.prodset").exists());
    assert_eq!(
        detect_prproj_version_file(&dst.join("Episodes/Ep01.prproj")).unwrap(),
        43
    );
    assert_eq!(
        detect_prproj_version_file(&dst.join("Episodes/Legacy.prproj")).unwrap(),
        42
    );
    assert_eq!(
        fs::read_to_string(dst.join("notes.txt")).unwrap(),
        "keep verbatim"
    );

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn writer_retargets_generated_prproj_to_older_premiere_version() {
    let sample_xml = crate::sample_prproj_xml();
    let project = crate::parse_prproj_xml(&sample_xml, "WriterTargetTest").unwrap();
    assert_eq!(
        project.metadata.get("premiere_project_version").map(String::as_str),
        Some("45")
    );

    let opts = nle_core::ConversionOptions {
        target_format: nle_core::NleFormat::PremierePro,
        premiere_target_version: Some(43),
        ..Default::default()
    };
    let (xml_2025, report) = crate::build_prproj_xml(&project, &opts).expect("build v43 prproj");
    assert_eq!(detect_prproj_version_from_xml(&xml_2025).unwrap(), 43);
    assert!(report.messages.iter().any(|m| m.code == "premiere_target_version"));
    // Re-parsing our generated v43 .prproj succeeds and preserves sequences & version metadata
    let reparsed = crate::parse_prproj_xml(&xml_2025, "WriterTargetTest").unwrap();
    assert_eq!(
        reparsed.metadata.get("premiere_project_version").map(String::as_str),
        Some("43")
    );
    assert_eq!(reparsed.sequences.len(), project.sequences.len());
}

#[test]
fn preview_detects_version_gated_features_without_zero_crop_false_positives() {
    let rich_v45_xml = r#"<?xml version="1.0" encoding="UTF-8" ?>
<PremiereData Version="3">
	<Project ObjectRef="1"/>
	<Project ObjectID="1" ClassID="62ad66dd-0dcd-42da-a660-6d8fbde94876" Version="45">
		<Node Version="1">
			<Properties Version="1">
				<ColorManagementSettings>{"enableLogColorManagement":2,"autoToneMapEnabled":true}</ColorManagementSettings>
				<ESP.RestorationSection.9>60</ESP.RestorationSection.9>
			</Properties>
		</Node>
	</Project>
	<VideoComponentParam ObjectID="10" ClassID="fe47129e-6c94-4fc0-95d5-c056a517aaf3" Version="9">
		<Name>Crop Left</Name>
		<StartKeyframe>-91445760000000000,0,0,0,0,0,0,0</StartKeyframe>
	</VideoComponentParam>
	<VideoComponentParam ObjectID="11" ClassID="fe47129e-6c94-4fc0-95d5-c056a517aaf3" Version="9">
		<Name>Crop Right</Name>
		<StartKeyframe>-91445760000000000,12.5,0,0,0,0,0,0</StartKeyframe>
	</VideoComponentParam>
	<VideoComponentParam ObjectID="20" ClassID="6e02e8bb-2569-46b2-8ab1-4ab11c43e9c8" Version="9">
		<ParameterID>22</ParameterID>
		<StartKeyframe>-91445760000000000,4,0,0,0,0,0,0</StartKeyframe>
	</VideoComponentParam>
	<VideoComponentParam ObjectID="21" ClassID="6e02e8bb-2569-46b2-8ab1-4ab11c43e9c8" Version="9">
		<ParameterID>22</ParameterID>
		<StartKeyframe>-91445760000000000,1,0,0,0,0,0,0</StartKeyframe>
	</VideoComponentParam>
	<VideoFilterComponent ObjectID="30">
		<MatchName>AE.ADBE AEMask2</MatchName>
		<Component><Params><Param Index="0" ObjectRef="20"/></Params></Component>
	</VideoFilterComponent>
	<VideoFilterComponent ObjectID="31">
		<MatchName>AE.ADBE AEMask2</MatchName>
		<Component><Params><Param Index="0" ObjectRef="21"/></Params></Component>
	</VideoFilterComponent>
	<VideoFilterComponent ObjectID="32">
		<MatchName>AE.Impact_Blur_FX</MatchName>
		<DisplayName>Gaussian Blur</DisplayName>
	</VideoFilterComponent>
	<VideoFilterComponent ObjectID="33">
		<MatchName>AE.ADBE Text</MatchName>
	</VideoFilterComponent>
	<VideoFilterComponent ObjectID="34">
		<MatchName>AE.ADBE Lumetri</MatchName>
	</VideoFilterComponent>
	<CaptionDataClipTrack ObjectUID="cap-1"/>
	<CaptionDataClipTrackItem ObjectID="cap-item-1"/>
	<TranscriptClip ObjectID="tc-1"/>
</PremiereData>
"#;

    // Downgrading 2026 -> 2025 (v43): only 2026-introduced features + sparse bounds should appear
    let p25 = preview_prproj_downgrade_xml(rich_v45_xml, Some(43)).expect("preview v43");
    let codes_25: Vec<&str> = p25.items.iter().map(|i| i.code.as_str()).collect();
    assert!(codes_25.contains(&"aemask2_object_mask"));
    assert!(codes_25.contains(&"aemask2_shape_mask"));
    assert!(codes_25.contains(&"film_impact_fx"));
    assert!(codes_25.contains(&"motion_intrinsic_crop"));
    assert!(codes_25.contains(&"sparse_bounds_reconstructed"));
    // Non-zero crop only (Crop Left=0 must NOT be counted!)
    let crop_item = p25
        .items
        .iter()
        .find(|i| i.code == "motion_intrinsic_crop")
        .unwrap();
    assert_eq!(crop_item.count, 1);
    // Features from 2025 and earlier must NOT be flagged when targeting 2025
    assert!(!codes_25.contains(&"color_management_v2"));
    assert!(!codes_25.contains(&"enhance_speech"));
    assert!(!codes_25.contains(&"modern_captions_track"));
    assert!(!codes_25.contains(&"essential_graphics"));
    assert!(!codes_25.contains(&"lumetri_color"));

    // Downgrading 2026 -> CC 2014 (v27): flags everything down to Lumetri Color
    let p14 = preview_prproj_downgrade_xml(rich_v45_xml, Some(27)).expect("preview v27");
    let codes_14: Vec<&str> = p14.items.iter().map(|i| i.code.as_str()).collect();
    assert!(codes_14.contains(&"color_management_v2"));
    assert!(codes_14.contains(&"enhance_speech"));
    assert!(codes_14.contains(&"text_based_editing_transcripts"));
    assert!(codes_14.contains(&"modern_captions_track"));
    assert!(codes_14.contains(&"essential_graphics"));
    assert!(codes_14.contains(&"lumetri_color"));
    assert!(p14.loss_count >= 7);
    assert!(p14.partial_count >= 2);
    assert_eq!(p14.auto_handled_count, 1);
}

#[test]
fn downgrade_ignores_comments_cdata_and_rejects_zero_or_nested_dst() {
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<PremiereData Version="3">
<!-- <Project ObjectID="1" Version="45" /> -->
<Project ObjectID="1" ClassID="62ad66dd-0dcd-42da-a660-6d8fbde94876" Version="45">
    <Note><![CDATA[<Project ObjectID="1" Version="45"> > ]]></Note>
</Project>
<VideoComponentParam ObjectID="10" ClassID="fe47129e-6c94-4fc0-95d5-c056a517aaf3" Version="9">
    <Name>Opacity</Name>
    <ParameterID>1</ParameterID>
</VideoComponentParam>
</PremiereData>"#;
    assert!(downgrade_prproj_xml(xml, Some(0)).is_err());
    let res = downgrade_prproj_xml(xml, Some(43)).expect("downgrade with comment & cdata");
    assert_eq!(res.target_version, 43);
    assert!(res.xml.contains("<![CDATA[<Project ObjectID=\"1\" Version=\"45\"> > ]]>"));

    // Nested dst_dir inside src_dir must fail WITHOUT creating subdirectories inside src_dir.
    let src = std::env::temp_dir().join("aagedal_prod_nested_dst_test");
    let _ = fs::remove_dir_all(&src);
    fs::create_dir_all(&src).unwrap();
    let prodset_json = r#"{"mMinCompatibleProjectVersion":45,"mProjectVersion":45}"#;
    fs::write(src.join("Show.prodset"), prodset_json).unwrap();
    let nested_dst = src.join("sub_should_not_exist").join("out");
    assert!(downgrade_production_dir(&src, &nested_dst, Some(43)).is_err());
    assert!(!src.join("sub_should_not_exist").exists());
    let _ = fs::remove_dir_all(&src);
}

#[test]
fn downgrade_supports_reordered_project_attrs_and_unicode_tags() {
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<PremiereData Version="3">
<Project ClassID="62ad66dd-0dcd-42da-a660-6d8fbde94876" ObjectID="1" Version="45">
    <Node><Properties><ÆØÅ_Prop>ok</ÆØÅ_Prop></Properties></Node>
</Project>
<VideoComponentParam ObjectID="10" ClassID="fe47129e-6c94-4fc0-95d5-c056a517aaf3" Version="9">
    <Node><Properties><Café>1</Café></Properties></Node>
    <Name>Opacity</Name>
    <ParameterID>1</ParameterID>
</VideoComponentParam>
</PremiereData>"#;
    let res = downgrade_prproj_xml(xml, Some(43)).expect("downgrade reordered attrs + unicode");
    assert_eq!(res.target_version, 43);
    assert!(res.xml.contains("Version=\"43\""));
    assert!(res.xml.contains("<Café>1</Café>"));
}

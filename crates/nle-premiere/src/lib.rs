pub mod downgrade;
pub mod fixture;
pub mod lumetri;
pub mod masks;
pub mod reader;
pub mod text;
pub mod writer;

pub use downgrade::{
    DEFAULT_WRITER_PROJECT_VERSION, DowngradeCompatibilityItem, DowngradeImpact,
    DowngradedPrprojXml, FIRST_PRODUCTION_PROJECT_VERSION, FIRST_UTF8_PRODSET_VERSION,
    LAST_DENSE_SERIALIZATION_VERSION, PREMIERE_RELEASES, PremiereDowngradePreview,
    PremiereRelease, PremiereVersionInfo, ProdsetDowngradeReport, ProdsetVersionInfo,
    ProductionDowngradeReport, PrprojDowngradeReport, default_downgraded_prodset_path,
    default_downgraded_production_dir, default_downgraded_prproj_path,
    detect_prodset_version_file, detect_prproj_version_file, detect_prproj_version_from_xml,
    downgrade_prodset_bytes, downgrade_prodset_file, downgrade_production_dir,
    downgrade_prproj_file, downgrade_prproj_xml, find_top_level_prodset, format_premiere_version,
    inspect_premiere_version, is_premiere_production_dir, known_release_names,
    needs_field_reinsertion, newest_known_project_version, premiere_releases,
    preview_prodset_downgrade_file, preview_production_downgrade_dir,
    preview_project_premiere_compatibility, preview_prproj_downgrade_file,
    preview_prproj_downgrade_xml, previous_premiere_release, release_for_project_version,
    resolve_premiere_release,
};
pub use fixture::{sample_prproj_xml, write_sample_prproj};
pub use reader::{PremiereReader, parse_prproj_xml, read_prproj_file};
pub use writer::{PremiereWriter, build_prproj_xml, write_prproj_file};

/// Unescape Premiere Pro `<Node><Properties>` XML tag escapes like `_95_` (`_`) and `_45_` (`-`).
///
/// Premiere encodes characters outside `[A-Za-z0-9.]` inside `<Properties>` element tag names
/// as `_{decimal_ascii}_` (e.g. `Custom_Integer_Property` → `Custom_95_Integer_95_Property`).
pub(crate) fn unescape_premiere_prop_tag(tag: &str) -> String {
    let bytes = tag.as_bytes();
    let mut out = String::with_capacity(tag.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'_' {
            let mut j = i + 1;
            while j < bytes.len() && bytes[j].is_ascii_digit() && j - (i + 1) < 3 {
                j += 1;
            }
            if j > i + 1
                && j < bytes.len()
                && bytes[j] == b'_'
                && let Ok(code) = tag[i + 1..j].parse::<u8>()
                && (32..=126).contains(&code)
            {
                out.push(code as char);
                i = j + 1;
                continue;
            }
        }
        let ch = tag[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Escape a custom metadata property key for Premiere Pro `<Node><Properties>` XML tags.
///
/// Matches Premiere Pro 2026 (`MetadataSample.prproj`): keeps `[A-Za-z0-9.]` as-is
/// (e.g. `External.Item.Id`) and escapes `_` → `_95_`, `-` → `_45_`, space → `_32_`, etc.
pub(crate) fn escape_premiere_prop_tag(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 8);
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() || ch == '.' {
            out.push(ch);
        } else if ch.is_ascii() {
            out.push_str(&format!("_{}_", ch as u8));
        } else {
            out.push(ch);
        }
    }
    out
}

/// Strip Adobe's `$$$/.../path=Display Label` localization wrapper when present.
pub(crate) fn unwrap_adobe_localized_label(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.starts_with("$$$/")
        && let Some((_, label)) = trimmed.split_once('=')
        && !label.trim().is_empty()
    {
        return label.trim().to_string();
    }
    trimmed.to_string()
}

/// Parse a Premiere label string like `"BE.Prefs.LabelColors.7"` into its `0..=15` preset index.
pub(crate) fn parse_premiere_label_preset(raw: &str) -> Option<u8> {
    let trimmed = raw.trim();
    let suffix = trimmed.strip_prefix("BE.Prefs.LabelColors.")?;
    let idx: u8 = suffix.parse().ok()?;
    (idx <= 15).then_some(idx)
}

#[cfg(test)]
mod tests {
    use super::*;
    use nle_core::Rational;

    #[test]
    fn parses_synthetic_prproj_end_to_end() {
        let xml = sample_prproj_xml();
        let project = parse_prproj_xml(&xml, "Studio Demo").expect("parse sample prproj");
        assert_eq!(project.name, "Studio Demo");
        assert_eq!(
            project.color_config.working_space.as_deref(),
            Some("Rec. 709")
        );
        assert_eq!(project.bins.len(), 2);
        assert_eq!(project.sequences.len(), 1);

        let seq = &project.sequences[0];
        assert_eq!(seq.name, "Main_Edit_v03");
        assert_eq!(seq.width, 1920);
        assert_eq!(seq.height, 1080);
        assert_eq!(seq.frame_rate, Rational::FPS_25);
        assert_eq!(seq.video_tracks.len(), 1);
        assert_eq!(seq.audio_tracks.len(), 1);
        assert_eq!(seq.video_tracks[0].clips.len(), 2);
        assert_eq!(seq.markers.len(), 1);
        assert_eq!(seq.markers[0].name, "Intro Cut");

        let c1 = &seq.video_tracks[0].clips[0];
        assert_eq!(c1.start_frame, 0);
        assert_eq!(c1.end_frame, 125);
        assert!((c1.motion.scale - 55.0).abs() < 1e-6);
        assert_eq!(c1.lumetri_effects.len(), 1);
        assert_eq!(c1.lumetri_effects[0].exposure, Some(0.45));
        assert_eq!(c1.effects.len(), 1);
        assert_eq!(c1.effects[0].match_name, "AE.ADBE Ultra Key");

        let c2 = &seq.video_tracks[0].clips[1];
        assert_eq!(c2.speed_percent, 50.0);
        assert_eq!(c2.effects.len(), 3);
    }

    #[test]
    fn handles_object_id_collisions_transitions_audio_channels_and_essential_sound() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<PremiereData Version="3">
  <Project ObjectID="1">
    <Node><Properties>
      <ColumnList ObjectID="10"><StringColumn ObjectID="20"/></ColumnList>
    </Properties></Node>
  </Project>
  <Sequence ObjectID="2" ObjectUID="seq-uid-1">
    <Name>Broadcast Edit</Name>
    <TrackGroups>
      <TrackGroup><Second ObjectRef="3"/></TrackGroup>
      <TrackGroup><Second ObjectRef="4"/></TrackGroup>
    </TrackGroups>
  </Sequence>
  <VideoTrackGroup ObjectID="3">
    <FrameRect>0,0,1920,1080</FrameRect>
    <TrackGroup><FrameRate>5080320000</FrameRate><Tracks><Track ObjectRef="5"/></Tracks></TrackGroup>
  </VideoTrackGroup>
  <AudioTrackGroup ObjectID="4">
    <TrackGroup><Tracks><Track ObjectRef="6"/></Tracks></TrackGroup>
  </AudioTrackGroup>
  <VideoClipTrack ObjectID="5">
    <ClipTrack>
      <ClipItems><TrackItems><TrackItem ObjectRef="7"/></TrackItems></ClipItems>
      <TransitionItems><TrackItems><TrackItem ObjectRef="8"/></TrackItems></TransitionItems>
    </ClipTrack>
  </VideoClipTrack>
  <AudioClipTrack ObjectID="6">
    <ClipTrack>
      <ClipItems><TrackItems><TrackItem ObjectRef="9"/></TrackItems></ClipItems>
      <TransitionItems><TrackItems><TrackItem ObjectRef="11"/></TrackItems></TransitionItems>
    </ClipTrack>
  </AudioClipTrack>
  <VideoClipTrackItem ObjectID="7">
    <ClipTrackItem>
      <TrackItem><Start>0</Start><End>508032000000</End></TrackItem>
      <SubClip ObjectRef="12"/>
    </ClipTrackItem>
  </VideoClipTrackItem>
  <VideoTransitionTrackItem ObjectID="8">
    <TransitionTrackItem>
      <TrackItem><Start>482630400000</Start><End>533433600000</End></TrackItem>
      <HasOutgoingClip>true</HasOutgoingClip>
      <HasIncomingClip>true</HasIncomingClip>
      <DisplayName>Whip</DisplayName>
      <MatchName>AE.Impact_Whip</MatchName>
    </TransitionTrackItem>
  </VideoTransitionTrackItem>
  <AudioClipTrackItem ObjectID="9">
    <ClipTrackItem>
      <TrackItem>
        <Node><Properties>
          <ESP.AdjustmentsModeID>dialog</ESP.AdjustmentsModeID>
          <ESP.RestorationSection.9>60</ESP.RestorationSection.9>
        </Properties></Node>
        <Start>0</Start><End>508032000000</End>
      </TrackItem>
      <SubClip ObjectRef="13"/>
    </ClipTrackItem>
  </AudioClipTrackItem>
  <AudioTransitionTrackItem ObjectID="11">
    <TransitionTrackItem>
      <TrackItem><End>35562240000</End></TrackItem>
      <HasOutgoingClip>false</HasOutgoingClip>
      <HasIncomingClip>true</HasIncomingClip>
      <DisplayName>Constant Power</DisplayName>
      <MatchName>Constant Power</MatchName>
    </TransitionTrackItem>
  </AudioTransitionTrackItem>
  <SubClip ObjectID="12"><Name>CameraA.mp4</Name><Clip ObjectRef="14"/></SubClip>
  <SubClip ObjectID="13"><Name>CameraA.mp4</Name><Clip ObjectRef="15"/></SubClip>
  <VideoClip ObjectID="14"><Clip><Source ObjectRef="20"/><InPoint>0</InPoint><OutPoint>508032000000</OutPoint></Clip></VideoClip>
  <AudioClip ObjectID="15">
    <Clip><Source ObjectRef="21"/><InPoint>0</InPoint><OutPoint>508032000000</OutPoint></Clip>
    <SecondaryContents><SecondaryContentItem Index="0" ObjectRef="16"/></SecondaryContents>
  </AudioClip>
  <SecondaryContent ObjectID="16"><ChannelIndex>1</ChannelIndex></SecondaryContent>
  <VideoMediaSource ObjectID="20"><MediaSource><Media ObjectURef="media-uid-1"/></MediaSource></VideoMediaSource>
  <AudioMediaSource ObjectID="21"><MediaSource><Media ObjectURef="media-uid-1"/></MediaSource></AudioMediaSource>
  <Media ObjectUID="media-uid-1">
    <ActualMediaFilePath>/Volumes/Media/CameraA.mp4</ActualMediaFilePath>
  </Media>
</PremiereData>"#;

        let project = parse_prproj_xml(xml, "CollisionTest").expect("parse prproj");
        assert_eq!(project.media_assets.len(), 1);
        let seq = &project.sequences[0];
        assert_eq!(seq.frame_rate, Rational::FPS_50);
        // VideoMediaSource ObjectID="20" must NOT be shadowed by nested StringColumn ObjectID="20"
        let vclip = &seq.video_tracks[0].clips[0];
        assert_eq!(vclip.media_path, "/Volumes/Media/CameraA.mp4");
        assert_eq!(seq.video_tracks[0].transitions.len(), 1);
        assert_eq!(
            seq.video_tracks[0].transitions[0].effect_id,
            "AE.Impact_Whip"
        );

        // Audio clip channel index (0-based 1 -> 1-based 2), Essential Sound, and omitted Start=0 transition
        let aclip = &seq.audio_tracks[0].clips[0];
        assert_eq!(aclip.audio_channel, 2);
        assert_eq!(aclip.effects.len(), 1);
        assert_eq!(
            aclip.effects[0].match_name,
            "Premiere.EssentialSound.dialog"
        );
        assert_eq!(seq.audio_tracks[0].transitions.len(), 1);
        assert_eq!(seq.audio_tracks[0].transitions[0].start_frame, 0);
        assert_eq!(seq.audio_tracks[0].transitions[0].end_frame, 7);
        assert_eq!(seq.audio_tracks[0].transitions[0].alignment, "start");
    }

    #[test]
    fn parses_reverse_interpret_fps_nested_sequence_and_multicam() {
        use nle_core::{ClipSourceKind, SequenceKind};

        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<PremiereData Version="3">
  <Sequence ObjectID="1" ObjectUID="mc-src-uid">
    <Name>MC_3Cam_Source</Name>
    <TrackGroups>
      <TrackGroup><Second ObjectRef="2"/></TrackGroup>
    </TrackGroups>
  </Sequence>
  <VideoTrackGroup ObjectID="2">
    <FrameRect>0,0,1920,1080</FrameRect>
    <TrackGroup><FrameRate>10160640000</FrameRate><Tracks/></TrackGroup>
  </VideoTrackGroup>

  <Sequence ObjectID="10" ObjectUID="sub-seq-uid">
    <Name>Sub_B_Roll</Name>
    <TrackGroups>
      <TrackGroup><Second ObjectRef="11"/></TrackGroup>
    </TrackGroups>
  </Sequence>
  <VideoTrackGroup ObjectID="11">
    <FrameRect>0,0,1920,1080</FrameRect>
    <TrackGroup><FrameRate>10160640000</FrameRate><Tracks/></TrackGroup>
  </VideoTrackGroup>

  <Sequence ObjectID="20" ObjectUID="main-seq-uid">
    <Name>Main_Edit</Name>
    <TrackGroups>
      <TrackGroup><Second ObjectRef="21"/></TrackGroup>
    </TrackGroups>
  </Sequence>
  <VideoTrackGroup ObjectID="21">
    <FrameRect>0,0,1920,1080</FrameRect>
    <TrackGroup><FrameRate>10160640000</FrameRate><Tracks><Track ObjectRef="22"/></Tracks></TrackGroup>
  </VideoTrackGroup>
  <VideoClipTrack ObjectID="22">
    <ClipTrack>
      <ClipItems><TrackItems>
        <TrackItem ObjectRef="30"/>
        <TrackItem ObjectRef="31"/>
        <TrackItem ObjectRef="32"/>
      </TrackItems></ClipItems>
    </ClipTrack>
  </VideoClipTrack>

  <VideoClipTrackItem ObjectID="30">
    <ClipTrackItem>
      <TrackItem><Start>0</Start><End>1016064000000</End></TrackItem>
      <SubClip ObjectRef="40"/>
    </ClipTrackItem>
  </VideoClipTrackItem>
  <VideoClipTrackItem ObjectID="31">
    <ClipTrackItem>
      <TrackItem><Start>1016064000000</Start><End>2032128000000</End></TrackItem>
      <SubClip ObjectRef="41"/>
    </ClipTrackItem>
  </VideoClipTrackItem>
  <VideoClipTrackItem ObjectID="32">
    <ClipTrackItem>
      <TrackItem><Start>2032128000000</Start><End>3048192000000</End></TrackItem>
      <SubClip ObjectRef="42"/>
    </ClipTrackItem>
  </VideoClipTrackItem>

  <SubClip ObjectID="40"><Name>ReverseClip.mov</Name><Clip ObjectRef="50"/></SubClip>
  <SubClip ObjectID="41"><Name>Sub_B_Roll</Name><Clip ObjectRef="51"/></SubClip>
  <SubClip ObjectID="42"><Name>MC_3Cam_Source</Name><Clip ObjectRef="52"/></SubClip>

  <VideoClip ObjectID="50">
    <Clip>
      <Source ObjectRef="60"/>
      <PlayBackwards>true</PlayBackwards>
      <InPoint>0</InPoint><OutPoint>1016064000000</OutPoint>
    </Clip>
  </VideoClip>
  <VideoClip ObjectID="51">
    <Clip>
      <Source ObjectRef="61"/>
      <InPoint>0</InPoint><OutPoint>1016064000000</OutPoint>
    </Clip>
  </VideoClip>
  <VideoClip ObjectID="52">
    <Clip>
      <Source ObjectRef="62"/>
      <SelectedTrackIndex>2</SelectedTrackIndex>
      <IsMulticam>true</IsMulticam>
      <InPoint>0</InPoint><OutPoint>1016064000000</OutPoint>
    </Clip>
  </VideoClip>

  <VideoMediaSource ObjectID="60"><MediaSource><Media ObjectURef="media-1"/></MediaSource></VideoMediaSource>
  <VideoSequenceSource ObjectID="61"><SequenceSource><Sequence ObjectURef="sub-seq-uid"/></SequenceSource></VideoSequenceSource>
  <VideoSequenceSource ObjectID="62"><SequenceSource><Sequence ObjectURef="mc-src-uid"/></SequenceSource></VideoSequenceSource>

  <Media ObjectUID="media-1">
    <ActualMediaFilePath>/Media/ReverseClip.mov</ActualMediaFilePath>
    <VideoStream ObjectRef="70"/>
  </Media>
  <VideoStream ObjectID="70">
    <IsFrameRateOverridden>true</IsFrameRateOverridden>
    <OveriddenFrameRate>10160640000</OveriddenFrameRate>
    <FrameRate>5080320000</FrameRate>
    <FrameRect>0,0,1920,1080</FrameRect>
  </VideoStream>
</PremiereData>"#;

        let project = parse_prproj_xml(xml, "Premiere2026SchemaTest").expect("parse prproj");
        // Only the actual media file should be in media_assets (not the nested/multicam sequences)
        assert_eq!(project.media_assets.len(), 1);
        assert_eq!(project.media_assets[0].frame_rate, Rational::FPS_25);

        let mc_seq = project
            .sequences
            .iter()
            .find(|s| s.id == "mc-src-uid")
            .unwrap();
        assert_eq!(mc_seq.kind, SequenceKind::MulticamClip);

        let main = project
            .sequences
            .iter()
            .find(|s| s.id == "main-seq-uid")
            .unwrap();
        let clips = &main.video_tracks[0].clips;
        assert_eq!(clips.len(), 3);

        // Clip 0: reversed -100% + interpret footage FPS override (50 -> 25)
        assert!(clips[0].reversed);
        assert!((clips[0].speed_percent - (-100.0)).abs() < 1e-6);
        assert_eq!(clips[0].source_fps, Rational::FPS_25);
        assert_eq!(clips[0].source_kind, ClipSourceKind::Media);

        // Clip 1: nested sequence
        assert_eq!(clips[1].source_kind, ClipSourceKind::NestedSequence);
        assert_eq!(clips[1].media_id, "sub-seq-uid");

        // Clip 2: multicam clip with SelectedTrackIndex=2 -> Camera 3
        assert_eq!(clips[2].source_kind, ClipSourceKind::MulticamClip);
        assert_eq!(clips[2].media_id, "mc-src-uid");
        assert_eq!(clips[2].active_angle.as_deref(), Some("Camera 3"));
    }

    #[test]
    fn writes_and_rereads_native_prproj_with_multicam_nested_markers_transitions_and_fx() {
        use nle_core::*;
        use std::collections::BTreeMap;

        let project = Project {
            name: "Resolve To Premiere RT".into(),
            source_format: NleFormat::DaVinciResolve,
            source_path: None,
            color_config: ColorConfig::default(),
            scale_to_frame_size: true,
            bins: vec![
                ProjectBin {
                    id: "bin-media".into(),
                    name: "01_Media".into(),
                    parent_id: None,
                    media_paths: vec!["/Media/ÖgonKrålærepø.mov".into()],
                    sequence_ids: vec![],
                    label_name: None,
                    label_preset_index: None,
                    metadata: BTreeMap::new(),
                    custom_metadata: BTreeMap::from([(
                        "External.Folder.Id".into(),
                        "folder-01".into(),
                    )]),
                },
                ProjectBin {
                    id: "bin-seqs".into(),
                    name: "02_Sequences".into(),
                    parent_id: None,
                    media_paths: vec![],
                    sequence_ids: vec!["seq-main".into(), "seq-mc".into()],
                    label_name: None,
                    label_preset_index: None,
                    metadata: BTreeMap::new(),
                    custom_metadata: BTreeMap::new(),
                },
            ],
            media_assets: vec![MediaAsset {
                id: "m1".into(),
                name: "ÖgonKrålærepø.mov".into(),
                path: "/Media/ÖgonKrålærepø.mov".into(),
                proxy_path: None,
                audio_stream_channels: Vec::new(),
                audio_track_mappings: Vec::new(),
                media_kind: MediaKind::Video,
                width: 3840,
                height: 2160,
                frame_rate: Rational::FPS_25,
                duration_frames: 500,
                source_tc_frame: 90_000,
                source_tc_string: "01:00:00:00".into(),
                audio_channels: 2,
                audio_sample_rate: 48_000,
                color_space: None,
                video_codec: None,
                audio_codec: None,
                alpha_mode: AlphaMode::Straight,
                data_levels: DataLevels::Auto,
                pixel_aspect_ratio: Some(1.3333),
                rotation_deg: None,
                label_name: None,
                label_preset_index: None,
                mark_in: None,
                mark_out: None,
                markers: Vec::new(),
                metadata: BTreeMap::from([
                    ("Description".into(), "Field interview".into()),
                    ("Comments".into(), "Keep audio".into()),
                    ("Scene".into(), "4B".into()),
                    ("Tape Name".into(), "CARD_A01".into()),
                ]),
                custom_metadata: BTreeMap::from([
                    (
                        "External.Item.Id".into(),
                        "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee".into(),
                    ),
                    (
                        "External.Artifact".into(),
                        r#"{"type":"Segment","id":"seg-1"}"#.into(),
                    ),
                ]),
            }],
            sequences: vec![
                Sequence {
                    id: "seq-mc".into(),
                    name: "MC_3Cam".into(),
                    kind: SequenceKind::MulticamClip,
                    width: 1920,
                    height: 1080,
                    frame_rate: Rational::FPS_25,
                    duration_frames: 200,
                    start_tc_frame: 0,
                    mark_in: None,
                    mark_out: None,
                    video_tracks: vec![Track {
                        index: 1,
                        kind: TrackKind::Video,
                        name: "Camera 1".into(),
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
                            id: "ang1".into(),
                            name: "ÖgonKrålærepø.mov".into(),
                            media_id: "m1".into(),
                            media_path: "/Media/ÖgonKrålærepø.mov".into(),
                            media_kind: MediaKind::Video,
                            source_kind: ClipSourceKind::Media,
                            active_angle: None,
                            start_frame: 0,
                            end_frame: 200,
                            source_in_frame: 0,
                            source_out_frame: 200,
                            start_ticks: None,
                            end_ticks: None,
                            source_in_ticks: None,
                            source_out_ticks: None,
                            source_fps: Rational::FPS_25,
                            source_width: 3840,
                            source_height: 2160,
                            speed_percent: 100.0,
                            reversed: false,
                            speed_keyframes: vec![],
                            retime_interpolation: RetimeInterpolation::Default,
                            enabled: true,
                            audio_channel: 1,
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
                        }],
                        transitions: vec![],
                        markers: vec![],
                    }],
                    audio_tracks: vec![],
                    subtitle_tracks: vec![],
                    audio_buses: vec![],
                    markers: vec![],
                    metadata: BTreeMap::new(),
                },
                Sequence {
                    id: "seq-main".into(),
                    name: "Main_Timeline".into(),
                    kind: SequenceKind::Timeline,
                    width: 1920,
                    height: 1080,
                    frame_rate: Rational::FPS_25,
                    duration_frames: 250,
                    start_tc_frame: 90_000, // 01:00:00:00 @ 25fps
                    mark_in: Some(10),
                    mark_out: Some(200),
                    video_tracks: vec![Track {
                        index: 1,
                        kind: TrackKind::Video,
                        name: "Main V1".into(),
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
                                id: "c-v1".into(),
                                name: "ÖgonKrålærepø.mov".into(),
                                media_id: "m1".into(),
                                media_path: "/Media/ÖgonKrålærepø.mov".into(),
                                media_kind: MediaKind::Video,
                                source_kind: ClipSourceKind::Media,
                                active_angle: None,
                                start_frame: 0,
                                end_frame: 100,
                                source_in_frame: 25,
                                source_out_frame: 75,
                                start_ticks: None,
                                end_ticks: None,
                                source_in_ticks: None,
                                source_out_ticks: None,
                                source_fps: Rational::FPS_25,
                                source_width: 3840,
                                source_height: 2160,
                                speed_percent: 50.0,
                                reversed: false,
                                speed_keyframes: vec![],
                                retime_interpolation: RetimeInterpolation::OpticalFlow,
                                enabled: true,
                                audio_channel: 1,
                                link_group_id: Some("grp-1".into()),
                                label_name: Some("BE.Prefs.LabelColors.8".into()),
                                label_preset_index: Some(8),
                                motion: MotionTransform {
                                    scale: 125.0,
                                    position_x: 0.1,
                                    position_y: -0.05,
                                    rotation: 4.5,
                                    crop_left: 5.0,
                                    ..Default::default()
                                },
                                opacity: 80.0,
                                blend_mode: BlendMode::Screen,
                                lumetri_effects: vec![LumetriData {
                                    order: 0,
                                    display_name: "Lumetri Color".into(),
                                    exposure: Some(0.5),
                                    contrast: Some(15.0),
                                    saturation: Some(110.0),
                                    ..Default::default()
                                }],
                                effects: vec![],
                                markers: vec![],
                                ..Default::default()
                            },
                            Clip {
                                id: "c-mc".into(),
                                name: "MC_3Cam".into(),
                                media_id: "seq-mc".into(),
                                media_path: String::new(),
                                media_kind: MediaKind::Video,
                                source_kind: ClipSourceKind::MulticamClip,
                                active_angle: Some("Camera 3".into()),
                                start_frame: 100,
                                end_frame: 200,
                                source_in_frame: 0,
                                source_out_frame: 100,
                                start_ticks: None,
                                end_ticks: None,
                                source_in_ticks: None,
                                source_out_ticks: None,
                                source_fps: Rational::FPS_25,
                                source_width: 1920,
                                source_height: 1080,
                                speed_percent: -100.0,
                                reversed: true,
                                speed_keyframes: vec![],
                                retime_interpolation: RetimeInterpolation::Default,
                                enabled: true,
                                audio_channel: 1,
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
                            effect_id: "Cross Dissolve".into(),
                            start_frame: 90,
                            end_frame: 110,
                            alignment: "center".into(),
                            ..Default::default()
                        }],
                        markers: vec![],
                    }],
                    audio_tracks: vec![Track {
                        index: 1,
                        kind: TrackKind::Audio,
                        name: "Dialogue".into(),
                        enabled: true,
                        locked: true,
                        muted: false,
                        solo: false,
                        audio_channels: 1,
                        output_bus_id: Some("bus-1".into()),
                        extra_output_bus_ids: Vec::new(),
                        send_bus_ids: Vec::new(),
                        volume_db: 0.0,
                        pan: 0.0,
                        clips: vec![Clip {
                            id: "c-a1".into(),
                            name: "ÖgonKrålærepø.mov".into(),
                            media_id: "m1".into(),
                            media_path: "/Media/ÖgonKrålærepø.mov".into(),
                            media_kind: MediaKind::Audio,
                            source_kind: ClipSourceKind::Media,
                            active_angle: None,
                            start_frame: 0,
                            end_frame: 100,
                            source_in_frame: 25,
                            source_out_frame: 75,
                            start_ticks: None,
                            end_ticks: None,
                            source_in_ticks: None,
                            source_out_ticks: None,
                            source_fps: Rational::FPS_25,
                            source_width: 0,
                            source_height: 0,
                            speed_percent: 50.0,
                            reversed: false,
                            speed_keyframes: vec![],
                            retime_interpolation: RetimeInterpolation::Default,
                            enabled: true,
                            audio_channel: 1,
                            link_group_id: Some("grp-1".into()),
                            label_name: None,
                            label_preset_index: None,
                            motion: MotionTransform::default(),
                            opacity: 100.0,
                            blend_mode: BlendMode::Normal,
                            lumetri_effects: vec![],
                            effects: vec![],
                            markers: vec![],
                            ..Default::default()
                        }],
                        transitions: vec![Transition {
                            name: "Cross Fade +3DB".into(),
                            effect_id: "Cross Fade +3DB".into(),
                            start_frame: 0,
                            end_frame: 12,
                            alignment: "start".into(),
                            ..Default::default()
                        }],
                        markers: vec![],
                    }],
                    subtitle_tracks: vec![],
                    audio_buses: vec![
                        AudioBus {
                            id: "bus-0".into(),
                            name: "MAIN MIX".into(),
                            channels: 2,
                            is_main: true,
                            parent_bus_id: None,
                        },
                        AudioBus {
                            id: "bus-1".into(),
                            name: "DIALOGUE".into(),
                            channels: 2,
                            is_main: false,
                            parent_bus_id: Some("bus-0".into()),
                        },
                    ],
                    markers: vec![Marker {
                        frame: 50,
                        duration_frames: 25,
                        name: "Review Cut".into(),
                        comment: "Check dissolve & multicam".into(),
                        color: "Purple".into(),
                        scope: MarkerScope::Sequence,
                        ..Default::default()
                    }],
                    metadata: BTreeMap::new(),
                },
            ],
            metadata: BTreeMap::new(),
            custom_metadata_schema: BTreeMap::from([
                ("External.Item.Id".into(), "External Item ID".into()),
                ("External.Artifact".into(), "External Artifact".into()),
                ("External.Folder.Id".into(), "External Folder ID".into()),
            ]),
            custom_metadata_types: BTreeMap::new(),
        };

        let out_path = std::env::temp_dir().join("aagedal_nle_prproj_writer_rt.prproj");
        let opts = ConversionOptions {
            target_format: NleFormat::PremierePro,
            ..Default::default()
        };
        let report = write_prproj_file(&project, &out_path, &opts).expect("write .prproj");
        assert_eq!(report.sequences_converted, 2);
        assert_eq!(report.video_clips_converted, 3);
        assert_eq!(report.audio_clips_converted, 1);
        assert_eq!(report.bins_created, 2);
        assert_eq!(report.markers_written, 1);
        assert_eq!(report.grades_attached, 1);

        let reread = read_prproj_file(&out_path).expect("reread generated .prproj");
        assert_eq!(reread.bins.len(), 2);
        assert_eq!(
            reread
                .bins
                .iter()
                .find(|b| b.name == "01_Media")
                .and_then(|b| b.custom_metadata.get("External.Folder.Id"))
                .map(String::as_str),
            Some("folder-01")
        );
        assert_eq!(reread.sequences.len(), 2);
        assert_eq!(reread.media_assets.len(), 1);
        assert_eq!(reread.media_assets[0].path, "/Media/ÖgonKrålærepø.mov");
        assert_eq!(
            reread.media_assets[0]
                .metadata
                .get("Description")
                .map(String::as_str),
            Some("Field interview")
        );
        assert_eq!(
            reread.media_assets[0]
                .metadata
                .get("Tape Name")
                .map(String::as_str),
            Some("CARD_A01")
        );
        assert_eq!(
            reread.media_assets[0]
                .custom_metadata
                .get("External.Item.Id")
                .map(String::as_str),
            Some("aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee")
        );
        assert_eq!(
            reread.media_assets[0]
                .custom_metadata
                .get("External.Artifact")
                .map(String::as_str),
            Some(r#"{"type":"Segment","id":"seg-1"}"#)
        );
        assert_eq!(
            reread
                .custom_metadata_schema
                .get("External.Item.Id")
                .map(String::as_str),
            Some("External Item ID")
        );

        let mc_seq = reread
            .sequences
            .iter()
            .find(|s| s.name == "MC_3Cam")
            .unwrap();
        assert_eq!(mc_seq.kind, SequenceKind::MulticamClip);

        let main = reread
            .sequences
            .iter()
            .find(|s| s.name == "Main_Timeline")
            .unwrap();
        assert_eq!(main.start_tc_frame, 90_000);
        assert_eq!(main.mark_in, Some(10));
        assert_eq!(main.mark_out, Some(200));
        assert_eq!(main.audio_buses.len(), 2);
        assert_eq!(main.audio_buses[0].name, "MAIN MIX");
        assert_eq!(main.audio_buses[1].name, "DIALOGUE");
        assert_eq!(main.audio_tracks[0].audio_channels, 1);
        assert_eq!(
            main.audio_tracks[0].output_bus_id.as_deref(),
            Some(main.audio_buses[1].id.as_str())
        );
        assert_eq!(main.markers.len(), 1);
        assert_eq!(main.markers[0].name, "Review Cut");
        assert_eq!(main.markers[0].comment, "Check dissolve & multicam");
        assert_eq!(main.markers[0].color, "Purple");
        assert_eq!(main.video_tracks[0].transitions.len(), 1);
        assert_eq!(
            main.video_tracks[0].transitions[0].effect_id,
            "AE.ADBE Cross Dissolve"
        );
        assert_eq!(main.audio_tracks[0].transitions.len(), 1);
        assert_eq!(
            main.audio_tracks[0].transitions[0].effect_id,
            "Constant Power"
        );
        assert!(main.audio_tracks[0].locked);

        let v0 = &main.video_tracks[0].clips[0];
        let a0 = &main.audio_tracks[0].clips[0];
        assert!((v0.speed_percent - 50.0).abs() < 1e-3);
        assert_eq!(v0.retime_interpolation, RetimeInterpolation::OpticalFlow);
        assert_eq!(reread.media_assets[0].alpha_mode, AlphaMode::Straight);
        assert!(
            reread.media_assets[0]
                .pixel_aspect_ratio
                .is_some_and(|p| (p - 1.3333).abs() < 1e-3)
        );
        assert!((v0.motion.scale - 125.0).abs() < 1e-4);
        assert!((v0.motion.position_x - 0.1).abs() < 1e-4);
        assert!((v0.motion.position_y - (-0.05)).abs() < 1e-4);
        assert!((v0.motion.rotation - 4.5).abs() < 1e-4);
        assert!((v0.motion.crop_left - 5.0).abs() < 1e-4);
        assert!((v0.opacity - 80.0).abs() < 1e-4);
        assert_eq!(v0.blend_mode, BlendMode::Screen);
        assert_eq!(v0.label_preset_index, Some(8));
        assert_eq!(v0.lumetri_effects.len(), 1);
        assert_eq!(v0.lumetri_effects[0].exposure, Some(0.5));
        assert!(v0.link_group_id.is_some());
        assert_eq!(v0.link_group_id, a0.link_group_id);

        let v1 = &main.video_tracks[0].clips[1];
        assert_eq!(v1.source_kind, ClipSourceKind::MulticamClip);
        assert_eq!(v1.active_angle.as_deref(), Some("Camera 3"));
        assert!(v1.reversed);
        assert!((v1.speed_percent - (-100.0)).abs() < 1e-3);

        let _ = std::fs::remove_file(&out_path);
    }

    #[test]
    fn roundtrips_clip_markers_and_colors_in_native_prproj() {
        use nle_core::*;
        use std::collections::BTreeMap;

        let project = Project {
            name: "ClipMarkersPr".into(),
            source_format: NleFormat::DaVinciResolve,
            media_assets: vec![MediaAsset {
                id: "m1".into(),
                name: "CamA.mov".into(),
                path: "/Media/CamA.mov".into(),
                proxy_path: None,
                audio_stream_channels: Vec::new(),
                audio_track_mappings: Vec::new(),
                media_kind: MediaKind::Video,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                duration_frames: 200,
                source_tc_frame: 0,
                source_tc_string: "00:00:00:00".into(),
                audio_channels: 2,
                audio_sample_rate: 48_000,
                color_space: None,
                video_codec: None,
                audio_codec: None,
                alpha_mode: AlphaMode::Default,
                data_levels: DataLevels::Auto,
                pixel_aspect_ratio: Some(1.3333),
                rotation_deg: None,
                label_name: None,
                label_preset_index: None,
                mark_in: None,
                mark_out: None,
                markers: Vec::new(),
                metadata: BTreeMap::new(),
                custom_metadata: BTreeMap::new(),
            }],
            sequences: vec![Sequence {
                id: "s1".into(),
                name: "Seq1".into(),
                kind: SequenceKind::Timeline,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                duration_frames: 100,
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
                    clips: vec![Clip {
                        id: "c1".into(),
                        name: "CamA.mov".into(),
                        media_id: "m1".into(),
                        media_path: "/Media/CamA.mov".into(),
                        media_kind: MediaKind::Video,
                        source_kind: ClipSourceKind::Media,
                        active_angle: None,
                        start_frame: 0,
                        end_frame: 100,
                        source_in_frame: 0,
                        source_out_frame: 100,
                        start_ticks: None,
                        end_ticks: None,
                        source_in_ticks: None,
                        source_out_ticks: None,
                        source_fps: Rational::FPS_25,
                        source_width: 1920,
                        source_height: 1080,
                        speed_percent: 100.0,
                        reversed: false,
                        speed_keyframes: vec![],
                        retime_interpolation: RetimeInterpolation::Default,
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
                            frame: 15,
                            duration_frames: 10,
                            name: "Audio Pop".into(),
                            comment: "Fix in mix".into(),
                            color: "Red".into(),
                            scope: MarkerScope::Clip,
                            ..Default::default()
                        }],
                        ..Default::default()
                    }],
                    transitions: vec![],
                    markers: vec![],
                }],
                audio_tracks: vec![],
                subtitle_tracks: vec![],
                audio_buses: vec![],
                markers: vec![Marker {
                    frame: 50,
                    duration_frames: 1,
                    name: "Chapter 1".into(),
                    comment: "Start".into(),
                    color: "Purple".into(),
                    scope: MarkerScope::Sequence,
                    ..Default::default()
                }],
                metadata: BTreeMap::new(),
            }],
            ..Default::default()
        };

        let out_path = std::env::temp_dir().join("aagedal_nle_pr_clip_markers.prproj");
        let opts = ConversionOptions {
            target_format: NleFormat::PremierePro,
            ..Default::default()
        };
        let rep = write_prproj_file(&project, &out_path, &opts).expect("write prproj");
        assert_eq!(rep.markers_written, 2);

        let reread = read_prproj_file(&out_path).expect("read prproj");
        assert_eq!(reread.sequences[0].markers.len(), 1);
        assert_eq!(reread.sequences[0].markers[0].color, "Purple");
        let clip_markers = &reread.sequences[0].video_tracks[0].clips[0].markers;
        assert_eq!(clip_markers.len(), 1);
        assert_eq!(clip_markers[0].name, "Audio Pop");
        assert_eq!(clip_markers[0].comment, "Fix in mix");
        assert_eq!(clip_markers[0].color, "Red");
        assert_eq!(clip_markers[0].frame, 15);
        assert_eq!(clip_markers[0].duration_frames, 10);

        let _ = std::fs::remove_file(&out_path);
    }

    #[test]
    fn roundtrips_non_uniform_scale_and_parses_time_remapping_speed_ramp() {
        use nle_core::*;
        use std::collections::BTreeMap;

        // 1. Non-uniform scale roundtrip (Scale Width = 80, Scale Height = 135)
        let project = Project {
            name: "NonUniformScale".into(),
            source_format: NleFormat::DaVinciResolve,
            media_assets: vec![MediaAsset {
                id: "m1".into(),
                name: "Shot.mov".into(),
                path: "/Media/Shot.mov".into(),
                proxy_path: None,
                audio_stream_channels: Vec::new(),
                audio_track_mappings: Vec::new(),
                media_kind: MediaKind::Video,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                duration_frames: 200,
                source_tc_frame: 0,
                source_tc_string: "00:00:00:00".into(),
                audio_channels: 2,
                audio_sample_rate: 48_000,
                color_space: None,
                video_codec: None,
                audio_codec: None,
                alpha_mode: AlphaMode::Default,
                data_levels: DataLevels::Auto,
                pixel_aspect_ratio: None,
                rotation_deg: None,
                label_name: None,
                label_preset_index: None,
                mark_in: None,
                mark_out: None,
                markers: Vec::new(),
                metadata: BTreeMap::new(),
                custom_metadata: BTreeMap::new(),
            }],
            sequences: vec![Sequence {
                id: "seq-1".into(),
                name: "ScaleTest".into(),
                kind: SequenceKind::Timeline,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                duration_frames: 100,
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
                    clips: vec![Clip {
                        id: "c1".into(),
                        name: "Shot.mov".into(),
                        media_id: "m1".into(),
                        media_path: "/Media/Shot.mov".into(),
                        media_kind: MediaKind::Video,
                        source_kind: ClipSourceKind::Media,
                        active_angle: None,
                        start_frame: 0,
                        end_frame: 100,
                        source_in_frame: 0,
                        source_out_frame: 100,
                        start_ticks: None,
                        end_ticks: None,
                        source_in_ticks: None,
                        source_out_ticks: None,
                        source_fps: Rational::FPS_25,
                        source_width: 1920,
                        source_height: 1080,
                        speed_percent: 100.0,
                        reversed: false,
                        speed_keyframes: vec![],
                        retime_interpolation: RetimeInterpolation::Default,
                        enabled: true,
                        audio_channel: 0,
                        link_group_id: None,
                        label_name: None,
                        label_preset_index: None,
                        motion: MotionTransform {
                            scale: 80.0,
                            scale_y: Some(135.0),
                            ..Default::default()
                        },
                        opacity: 100.0,
                        blend_mode: BlendMode::Normal,
                        lumetri_effects: vec![],
                        effects: vec![],
                        markers: vec![],
                        ..Default::default()
                    }],
                    transitions: vec![],
                    markers: vec![],
                }],
                audio_tracks: vec![],
                subtitle_tracks: vec![],
                audio_buses: vec![],
                markers: vec![],
                metadata: BTreeMap::new(),
            }],
            ..Default::default()
        };

        let (xml, _rep) = build_prproj_xml(
            &project,
            &ConversionOptions {
                target_format: NleFormat::PremierePro,
                ..Default::default()
            },
        )
        .expect("build prproj");
        let reread = parse_prproj_xml(&xml, "NonUniformScale").expect("reread prproj");
        let clip = &reread.sequences[0].video_tracks[0].clips[0];
        assert!(
            (clip.motion.scale - 80.0).abs() < 1e-4,
            "expected width scale 80, got {}",
            clip.motion.scale
        );
        assert_eq!(
            clip.motion.scale_y.map(|v| (v - 135.0).abs() < 1e-4),
            Some(true)
        );

        // 2. Parse Premiere AE.ADBE Time Remapping variable speed ramp keyframes
        // 4s clip at 25fps: 0s=50%, 2s=50% (1s source), 4s=250% (+3s source => 4s total source => 100% avg)
        let tr_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<PremiereData Version="3">
  <Sequence ObjectID="1" ObjectUID="seq-tr-1">
    <Name>SpeedRampSeq</Name>
    <TrackGroups><TrackGroup><Second ObjectRef="2"/></TrackGroup></TrackGroups>
  </Sequence>
  <VideoTrackGroup ObjectID="2">
    <FrameRect>0,0,1920,1080</FrameRect>
    <TrackGroup><FrameRate>10160640000</FrameRate><Tracks><Track ObjectRef="3"/></Tracks></TrackGroup>
  </VideoTrackGroup>
  <VideoClipTrack ObjectID="3">
    <ClipTrack><ClipItems><TrackItems><TrackItem ObjectRef="4"/></TrackItems></ClipItems></ClipTrack>
  </VideoClipTrack>
  <VideoClipTrackItem ObjectID="4">
    <ClipTrackItem>
      <ComponentOwner><Components ObjectRef="10"/></ComponentOwner>
      <TrackItem><Start>0</Start><End>1016064000000</End></TrackItem>
      <SubClip ObjectRef="5"/>
    </ClipTrackItem>
  </VideoClipTrackItem>
  <SubClip ObjectID="5"><Name>RampClip.mov</Name><Clip ObjectRef="6"/></SubClip>
  <VideoClip ObjectID="6"><Clip><Source ObjectRef="7"/><InPoint>0</InPoint><OutPoint>1016064000000</OutPoint></Clip></VideoClip>
  <VideoMediaSource ObjectID="7"><MediaSource><Media ObjectURef="m-tr-1"/></MediaSource></VideoMediaSource>
  <Media ObjectUID="m-tr-1"><FilePath>/Media/RampClip.mov</FilePath></Media>
  <VideoComponentChain ObjectID="10">
    <ComponentChain><Components><Component ObjectRef="11"/></Components></ComponentChain>
  </VideoComponentChain>
  <VideoFilterComponent ObjectID="11">
    <Component><DisplayName>Time Remapping</DisplayName><Params><Param ObjectRef="12"/></Params></Component>
    <MatchName>AE.ADBE Time Remapping</MatchName>
  </VideoFilterComponent>
  <VideoComponentParam ObjectID="12">
    <Name>Speed</Name>
    <ParameterID>1</ParameterID>
    <UnitsString>%</UnitsString>
    <IsTimeVarying>true</IsTimeVarying>
    <Keyframes>0,50.0,0,0,0,0,0,0;508032000000,50.0,0,0,0,0,0,0;1016064000000,250.0,0,0,0,0,0,0;</Keyframes>
  </VideoComponentParam>
</PremiereData>"#;

        let parsed = parse_prproj_xml(tr_xml, "SpeedRampTest").expect("parse time remapping");
        let rclip = &parsed.sequences[0].video_tracks[0].clips[0];
        assert!(
            rclip.effects.is_empty(),
            "Time Remapping should not leak into unmapped effects"
        );
        assert_eq!(rclip.speed_keyframes.len(), 6);
        assert!((rclip.speed_keyframes[0].timeline_sec - 0.0).abs() < 1e-6);
        assert!((rclip.speed_keyframes[1].timeline_sec - 2.0).abs() < 1e-6);
        assert!((rclip.speed_keyframes[1].source_sec - 1.0).abs() < 1e-6);
        // Parabolic midpoint at t=3.0s for 50% -> 250% ramp: 1.0 + 1.0*(0.5 + 0.5*1.0) = 2.0s (not 2.5s chord)
        assert!((rclip.speed_keyframes[3].timeline_sec - 3.0).abs() < 1e-6);
        assert!((rclip.speed_keyframes[3].source_sec - 2.0).abs() < 1e-6);
        assert!((rclip.speed_keyframes[5].timeline_sec - 4.0).abs() < 1e-6);
        assert!((rclip.speed_keyframes[5].source_sec - 4.0).abs() < 1e-6);
        assert!((rclip.speed_percent - 100.0).abs() < 1e-3);
    }

    #[test]
    fn roundtrips_motion_opacity_keyframes_fade_handles_and_reads_audio_volume() {
        use nle_core::*;
        use std::collections::BTreeMap;

        let project = Project {
            name: "KeyframeTest".into(),
            source_format: NleFormat::FinalCutPro,
            media_assets: vec![MediaAsset {
                id: "m1".into(),
                name: "Interview.mov".into(),
                path: "/Media/Interview.mov".into(),
                proxy_path: None,
                audio_stream_channels: Vec::new(),
                audio_track_mappings: Vec::new(),
                media_kind: MediaKind::Video,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                duration_frames: 300,
                source_tc_frame: 0,
                source_tc_string: "00:00:00:00".into(),
                audio_channels: 2,
                audio_sample_rate: 48_000,
                color_space: None,
                video_codec: None,
                audio_codec: None,
                alpha_mode: AlphaMode::Default,
                data_levels: DataLevels::Auto,
                pixel_aspect_ratio: None,
                rotation_deg: None,
                label_name: None,
                label_preset_index: None,
                mark_in: None,
                mark_out: None,
                markers: Vec::new(),
                metadata: BTreeMap::new(),
                custom_metadata: BTreeMap::new(),
            }],
            sequences: vec![Sequence {
                id: "seq-kf".into(),
                name: "KF_Seq".into(),
                kind: SequenceKind::Timeline,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                duration_frames: 100,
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
                    clips: vec![Clip {
                        id: "v1".into(),
                        name: "Interview.mov".into(),
                        media_id: "m1".into(),
                        media_path: "/Media/Interview.mov".into(),
                        media_kind: MediaKind::Video,
                        start_frame: 0,
                        end_frame: 100,
                        source_in_frame: 25,
                        source_out_frame: 125,
                        source_fps: Rational::FPS_25,
                        source_width: 1920,
                        source_height: 1080,
                        motion: MotionTransform {
                            position_x: -0.1,
                            position_y: 0.05,
                            scale: 100.0,
                            rotation: 0.0,
                            anchor_x: 0.05,
                            anchor_y: -0.05,
                            has_keyframes: true,
                            position_keyframes: vec![
                                PointKeyframe {
                                    time_sec: 0.0,
                                    x: -0.1,
                                    y: 0.05,
                                    interpolation: Default::default(),
                                },
                                PointKeyframe {
                                    time_sec: 2.0,
                                    x: 0.15,
                                    y: -0.05,
                                    interpolation: Default::default(),
                                },
                                PointKeyframe {
                                    time_sec: 4.0,
                                    x: 0.0,
                                    y: 0.0,
                                    interpolation: Default::default(),
                                },
                            ],
                            scale_keyframes: vec![
                                ScalarKeyframe {
                                    time_sec: 0.0,
                                    value: 100.0,
                                    interpolation: Default::default(),
                                },
                                ScalarKeyframe {
                                    time_sec: 4.0,
                                    value: 130.0,
                                    interpolation: Default::default(),
                                },
                            ],
                            rotation_keyframes: vec![
                                ScalarKeyframe {
                                    time_sec: 0.0,
                                    value: 0.0,
                                    interpolation: Default::default(),
                                },
                                ScalarKeyframe {
                                    time_sec: 4.0,
                                    value: 12.5,
                                    interpolation: Default::default(),
                                },
                            ],
                            anchor_keyframes: vec![
                                PointKeyframe {
                                    time_sec: 0.0,
                                    x: 0.05,
                                    y: -0.05,
                                    interpolation: Default::default(),
                                },
                                PointKeyframe {
                                    time_sec: 4.0,
                                    x: 0.10,
                                    y: 0.0,
                                    interpolation: Default::default(),
                                },
                            ],
                            ..Default::default()
                        },
                        opacity: 0.0,
                        opacity_keyframes: vec![
                            ScalarKeyframe {
                                time_sec: 0.0,
                                value: 0.0,
                                interpolation: Default::default(),
                            },
                            ScalarKeyframe {
                                time_sec: 1.0,
                                value: 100.0,
                                interpolation: Default::default(),
                            },
                            ScalarKeyframe {
                                time_sec: 4.0,
                                value: 50.0,
                                interpolation: Default::default(),
                            },
                        ],
                        fade_in_frames: 12,
                        fade_out_frames: 15,
                        ..Default::default()
                    }],
                    transitions: vec![],
                    markers: vec![],
                }],
                audio_tracks: vec![Track {
                    index: 1,
                    kind: TrackKind::Audio,
                    name: "A1".into(),
                    enabled: true,
                    locked: false,
                    muted: false,
                    solo: false,
                    audio_channels: 2,
                    output_bus_id: None,
                    extra_output_bus_ids: Vec::new(),
                    send_bus_ids: Vec::new(),
                    volume_db: 0.0,
                    pan: 0.0,
                    clips: vec![
                        Clip {
                            id: "a1".into(),
                            name: "Interview.mov".into(),
                            media_id: "m1".into(),
                            media_path: "/Media/Interview.mov".into(),
                            media_kind: MediaKind::Audio,
                            start_frame: 0,
                            end_frame: 100,
                            source_in_frame: 25,
                            source_out_frame: 125,
                            source_fps: Rational::FPS_25,
                            audio_channel: 1,
                            volume_db: -12.0,
                            volume_keyframes: vec![
                                ScalarKeyframe {
                                    time_sec: 0.0,
                                    value: -12.0,
                                    interpolation: Default::default(),
                                },
                                ScalarKeyframe {
                                    time_sec: 2.0,
                                    value: 3.5,
                                    interpolation: Default::default(),
                                },
                                ScalarKeyframe {
                                    time_sec: 4.0,
                                    value: -6.0,
                                    interpolation: Default::default(),
                                },
                            ],
                            fade_in_frames: 10,
                            fade_out_frames: 20,
                            ..Default::default()
                        },
                        Clip {
                            id: "a2".into(),
                            name: "Interview.mov".into(),
                            media_id: "m1".into(),
                            media_path: "/Media/Interview.mov".into(),
                            media_kind: MediaKind::Audio,
                            start_frame: 100,
                            end_frame: 150,
                            source_in_frame: 0,
                            source_out_frame: 50,
                            source_fps: Rational::FPS_25,
                            audio_channel: 1,
                            volume_db: -4.5,
                            ..Default::default()
                        },
                    ],
                    transitions: vec![],
                    markers: vec![],
                }],
                subtitle_tracks: vec![],
                audio_buses: vec![],
                markers: vec![],
                metadata: BTreeMap::new(),
            }],
            ..Default::default()
        };

        let (xml, report) = build_prproj_xml(
            &project,
            &ConversionOptions {
                target_format: NleFormat::PremierePro,
                ..Default::default()
            },
        )
        .expect("build prproj");
        assert!(
            !report
                .messages
                .iter()
                .any(|m| m.code == "CLIP_VOLUME_NOT_WRITTEN"),
            "clip audio volume should now be written natively without warning"
        );

        let reread = parse_prproj_xml(&xml, "KF_Reread").expect("reread prproj");
        let vseq = &reread.sequences[0];
        let vclip = &vseq.video_tracks[0].clips[0];
        assert_eq!(vclip.motion.position_keyframes.len(), 3);
        assert!((vclip.motion.position_keyframes[1].time_sec - 2.0).abs() < 1e-3);
        assert!((vclip.motion.position_keyframes[1].x - 0.15).abs() < 1e-4);
        assert!((vclip.motion.position_keyframes[1].y - (-0.05)).abs() < 1e-4);
        assert_eq!(vclip.motion.scale_keyframes.len(), 2);
        assert!((vclip.motion.scale_keyframes[1].value - 130.0).abs() < 1e-3);
        assert_eq!(vclip.motion.rotation_keyframes.len(), 2);
        assert!((vclip.motion.rotation_keyframes[1].value - 12.5).abs() < 1e-3);
        assert_eq!(vclip.motion.anchor_keyframes.len(), 2);
        assert!((vclip.motion.anchor_keyframes[1].x - 0.10).abs() < 1e-4);
        assert_eq!(vclip.opacity_keyframes.len(), 3);
        assert!((vclip.opacity_keyframes[0].value - 0.0).abs() < 1e-3);
        assert!((vclip.opacity_keyframes[1].value - 100.0).abs() < 1e-3);
        assert!((vclip.opacity_keyframes[2].value - 50.0).abs() < 1e-3);
        assert!(
            vclip.effects.is_empty(),
            "standard Opacity keyframes should not be flagged as unmapped"
        );

        // Native audio clip volume (both animated and static) round-trips cleanly
        let aclip1 = &vseq.audio_tracks[0].clips[0];
        assert!((aclip1.volume_db - (-12.0)).abs() < 0.05);
        assert_eq!(aclip1.volume_keyframes.len(), 3);
        assert!((aclip1.volume_keyframes[0].time_sec - 0.0).abs() < 1e-3);
        assert!((aclip1.volume_keyframes[0].value - (-12.0)).abs() < 0.05);
        assert!((aclip1.volume_keyframes[1].time_sec - 2.0).abs() < 1e-3);
        assert!((aclip1.volume_keyframes[1].value - 3.5).abs() < 0.05);
        assert!((aclip1.volume_keyframes[2].time_sec - 4.0).abs() < 1e-3);
        assert!((aclip1.volume_keyframes[2].value - (-6.0)).abs() < 0.05);

        let aclip2 = &vseq.audio_tracks[0].clips[1];
        assert!((aclip2.volume_db - (-4.5)).abs() < 0.05);
        assert!(aclip2.volume_keyframes.is_empty());

        // Video & audio fade handles synthesized into head/tail transitions
        assert_eq!(vseq.video_tracks[0].transitions.len(), 2);
        assert_eq!(vseq.video_tracks[0].transitions[0].end_frame, 12);
        assert_eq!(vseq.video_tracks[0].transitions[1].start_frame, 85);
        assert_eq!(vseq.audio_tracks[0].transitions.len(), 2);
        assert_eq!(vseq.audio_tracks[0].transitions[0].end_frame, 10);
        assert_eq!(vseq.audio_tracks[0].transitions[1].start_frame, 80);

        // Also test reading Premiere 2026 Internal Volume Stereo keyframes
        // (`0.177827941 = 0 dB`, `1.0 = +15 dB`, `0.044668359 = -12 dB`)
        let vol_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<PremiereData Version="3">
  <Sequence ObjectID="1" ObjectUID="seq-vol-1">
    <Name>VolSeq</Name>
    <TrackGroups><TrackGroup><Second ObjectRef="2"/></TrackGroup></TrackGroups>
  </Sequence>
  <AudioTrackGroup ObjectID="2">
    <TrackGroup><FrameRate>10160640000</FrameRate><Tracks><Track ObjectRef="3"/></Tracks></TrackGroup>
  </AudioTrackGroup>
  <AudioClipTrack ObjectID="3">
    <ClipTrack><ClipItems><TrackItems><TrackItem ObjectRef="4"/></TrackItems></ClipItems></ClipTrack>
  </AudioClipTrack>
  <AudioClipTrackItem ObjectID="4">
    <ClipTrackItem>
      <ComponentOwner><Components ObjectRef="10"/></ComponentOwner>
      <TrackItem><Start>0</Start><End>1016064000000</End></TrackItem>
      <SubClip ObjectRef="5"/>
    </ClipTrackItem>
  </AudioClipTrackItem>
  <SubClip ObjectID="5"><Name>Voice.wav</Name><Clip ObjectRef="6"/></SubClip>
  <AudioClip ObjectID="6"><Clip><Source ObjectRef="7"/><InPoint>0</InPoint><OutPoint>1016064000000</OutPoint></Clip></AudioClip>
  <AudioMediaSource ObjectID="7"><MediaSource><Media ObjectURef="m-vol-1"/></MediaSource></AudioMediaSource>
  <Media ObjectUID="m-vol-1"><FilePath>/Media/Voice.wav</FilePath></Media>
  <AudioComponentChain ObjectID="10">
    <ComponentChain><Components><Component ObjectRef="11"/></Components></ComponentChain>
  </AudioComponentChain>
  <AudioFilterComponent ObjectID="11">
    <AudioComponent><Component><Intrinsic>true</Intrinsic><Params><Param Index="0" ObjectRef="12"/></Params></Component></AudioComponent>
    <FilterMatchName>Internal Volume Stereo</FilterMatchName>
  </AudioFilterComponent>
  <AudioComponentParam ObjectID="12">
    <Name>Level</Name>
    <UnitsString>dB</UnitsString>
    <CurrentValue>0.177827941004</CurrentValue>
    <Keyframes>0,0.089125093813,0,0,0,0,0,0;508032000000,0.177827941004,0,0,0,0,0,0;1016064000000,1.0,0,0,0,0,0,0;</Keyframes>
  </AudioComponentParam>
</PremiereData>"#;
        let parsed_vol = parse_prproj_xml(vol_xml, "VolTest").expect("parse volume");
        let aclip = &parsed_vol.sequences[0].audio_tracks[0].clips[0];
        assert!((aclip.volume_db - (-6.0)).abs() < 0.05);
        assert_eq!(aclip.volume_keyframes.len(), 3);
        assert!((aclip.volume_keyframes[1].time_sec - 2.0).abs() < 1e-3);
        assert!((aclip.volume_keyframes[1].value - 0.0).abs() < 0.05);
        assert!((aclip.volume_keyframes[2].value - 15.0).abs() < 0.05);
    }

    #[test]
    fn roundtrips_time_remapping_flip_and_audio_pan_pitch() {
        use nle_core::*;
        use std::collections::BTreeMap;

        let project = Project {
            name: "PremiereRampFlipPanPitch".into(),
            source_format: NleFormat::DaVinciResolve,
            media_assets: vec![MediaAsset {
                id: "m1".into(),
                name: "Action.mov".into(),
                path: "/Media/Action.mov".into(),
                proxy_path: None,
                audio_stream_channels: Vec::new(),
                audio_track_mappings: Vec::new(),
                media_kind: MediaKind::Video,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                duration_frames: 500,
                source_tc_frame: 0,
                source_tc_string: "00:00:00:00".into(),
                audio_channels: 2,
                audio_sample_rate: 48_000,
                color_space: None,
                video_codec: None,
                audio_codec: None,
                alpha_mode: AlphaMode::Default,
                data_levels: DataLevels::Auto,
                pixel_aspect_ratio: None,
                rotation_deg: None,
                label_name: None,
                label_preset_index: None,
                mark_in: None,
                mark_out: None,
                markers: Vec::new(),
                metadata: BTreeMap::new(),
                custom_metadata: BTreeMap::new(),
            }],
            sequences: vec![Sequence {
                id: "seq-1".into(),
                name: "Main".into(),
                kind: SequenceKind::Timeline,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                duration_frames: 200,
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
                            id: "v1".into(),
                            name: "RampAndFlipH.mov".into(),
                            media_id: "m1".into(),
                            media_path: "/Media/Action.mov".into(),
                            media_kind: MediaKind::Video,
                            start_frame: 0,
                            end_frame: 100,
                            source_in_frame: 50,
                            source_out_frame: 175,
                            source_fps: Rational::FPS_25,
                            source_width: 1920,
                            source_height: 1080,
                            speed_percent: 125.0,
                            speed_keyframes: vec![
                                SpeedKeyframe::linear(0.0, 2.0),
                                SpeedKeyframe::linear(2.0, 3.0),
                                SpeedKeyframe::linear(4.0, 7.0),
                            ],
                            motion: MotionTransform {
                                flip_h: true,
                                ..Default::default()
                            },
                            ..Default::default()
                        },
                        Clip {
                            id: "v2".into(),
                            name: "FlipBothOnly.mov".into(),
                            media_id: "m1".into(),
                            media_path: "/Media/Action.mov".into(),
                            media_kind: MediaKind::Video,
                            start_frame: 100,
                            end_frame: 150,
                            source_in_frame: 0,
                            source_out_frame: 50,
                            source_fps: Rational::FPS_25,
                            source_width: 1920,
                            source_height: 1080,
                            motion: MotionTransform {
                                flip_h: true,
                                flip_v: true,
                                ..Default::default()
                            },
                            ..Default::default()
                        },
                    ],
                    transitions: vec![],
                    markers: vec![],
                }],
                audio_tracks: vec![Track {
                    index: 1,
                    kind: TrackKind::Audio,
                    name: "A1".into(),
                    enabled: true,
                    locked: false,
                    muted: false,
                    solo: false,
                    audio_channels: 2,
                    output_bus_id: None,
                    extra_output_bus_ids: Vec::new(),
                    send_bus_ids: Vec::new(),
                    volume_db: 0.0,
                    pan: 0.0,
                    clips: vec![
                        Clip {
                            id: "a1".into(),
                            name: "StaticPanPitch.mov".into(),
                            media_id: "m1".into(),
                            media_path: "/Media/Action.mov".into(),
                            media_kind: MediaKind::Audio,
                            start_frame: 0,
                            end_frame: 50,
                            source_in_frame: 0,
                            source_out_frame: 50,
                            source_fps: Rational::FPS_25,
                            audio_channel: 1,
                            volume_db: -4.0,
                            pan: -35.0,
                            pitch_semitones: 2.5,
                            ..Default::default()
                        },
                        Clip {
                            id: "a2".into(),
                            name: "AnimPanPitch.mov".into(),
                            media_id: "m1".into(),
                            media_path: "/Media/Action.mov".into(),
                            media_kind: MediaKind::Audio,
                            start_frame: 50,
                            end_frame: 150,
                            source_in_frame: 25,
                            source_out_frame: 125,
                            source_fps: Rational::FPS_25,
                            audio_channel: 1,
                            pan: -75.0,
                            pan_keyframes: vec![
                                ScalarKeyframe {
                                    time_sec: 0.0,
                                    value: -75.0,
                                    interpolation: Default::default(),
                                },
                                ScalarKeyframe {
                                    time_sec: 2.0,
                                    value: 0.0,
                                    interpolation: Default::default(),
                                },
                                ScalarKeyframe {
                                    time_sec: 4.0,
                                    value: 75.0,
                                    interpolation: Default::default(),
                                },
                            ],
                            pitch_semitones: -3.0,
                            ..Default::default()
                        },
                    ],
                    transitions: vec![],
                    markers: vec![],
                }],
                subtitle_tracks: vec![],
                audio_buses: vec![],
                markers: vec![],
                metadata: BTreeMap::new(),
            }],
            ..Default::default()
        };

        let (xml, report) = build_prproj_xml(
            &project,
            &ConversionOptions {
                target_format: NleFormat::PremierePro,
                ..Default::default()
            },
        )
        .expect("build prproj");
        assert!(
            report
                .messages
                .iter()
                .any(|m| m.code == "SPEED_RAMP_NATIVE" && m.severity == Severity::Info),
            "expected native Time Remapping info message"
        );
        assert!(
            !report.messages.iter().any(|m| m.code == "SPEED_RAMP"),
            "should not emit fallback SPEED_RAMP warning"
        );

        let reread = parse_prproj_xml(&xml, "Roundtrip").expect("reread prproj");
        let seq = &reread.sequences[0];

        let v1 = &seq.video_tracks[0].clips[0];
        assert!(
            v1.effects.is_empty(),
            "Flip/Time Remapping must not leak into unmapped effects"
        );
        assert!(v1.motion.flip_h);
        assert!(!v1.motion.flip_v);
        assert_eq!(v1.speed_keyframes.len(), 3);
        assert!((v1.speed_keyframes[0].timeline_sec - 0.0).abs() < 1e-4);
        assert!((v1.speed_keyframes[0].source_sec - 2.0).abs() < 1e-4);
        assert!((v1.speed_keyframes[1].timeline_sec - 2.0).abs() < 1e-4);
        assert!((v1.speed_keyframes[1].source_sec - 3.0).abs() < 1e-4);
        assert!((v1.speed_keyframes[2].timeline_sec - 4.0).abs() < 1e-4);
        assert!((v1.speed_keyframes[2].source_sec - 7.0).abs() < 1e-4);
        assert!((v1.speed_percent - 125.0).abs() < 1e-2);

        let v2 = &seq.video_tracks[0].clips[1];
        assert!(v2.motion.flip_h);
        assert!(v2.motion.flip_v);
        assert!(v2.effects.is_empty());

        let a1 = &seq.audio_tracks[0].clips[0];
        assert!(
            a1.effects.is_empty(),
            "Panner/PitchShifter must not leak into unmapped effects"
        );
        assert!((a1.volume_db - (-4.0)).abs() < 0.05);
        assert!((a1.pan - (-35.0)).abs() < 1e-3);
        assert!(a1.pan_keyframes.is_empty());
        assert!((a1.pitch_semitones - 2.5).abs() < 1e-3);

        let a2 = &seq.audio_tracks[0].clips[1];
        assert!(a2.effects.is_empty());
        assert!(a2.volume_db.abs() < 0.05);
        assert!((a2.pan - (-75.0)).abs() < 1e-3);
        assert_eq!(a2.pan_keyframes.len(), 3);
        assert!((a2.pan_keyframes[1].time_sec - 2.0).abs() < 1e-3);
        assert!((a2.pan_keyframes[1].value - 0.0).abs() < 1e-3);
        assert!((a2.pan_keyframes[2].value - 75.0).abs() < 1e-3);
        assert!((a2.pitch_semitones - (-3.0)).abs() < 1e-3);

        // Also verify a 2-keyframe smooth acceleration ramp (50% -> 250% over 4s) subdivides into a parabolic curve
        let two_kf_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<PremiereData Version="3">
  <Sequence ObjectID="1" ObjectUID="seq-tr2">
    <Name>TwoKfRamp</Name>
    <TrackGroups><TrackGroup><Second ObjectRef="2"/></TrackGroup></TrackGroups>
  </Sequence>
  <VideoTrackGroup ObjectID="2">
    <FrameRect>0,0,1920,1080</FrameRect>
    <TrackGroup><FrameRate>10160640000</FrameRate><Tracks><Track ObjectRef="3"/></Tracks></TrackGroup>
  </VideoTrackGroup>
  <VideoClipTrack ObjectID="3">
    <ClipTrack><ClipItems><TrackItems><TrackItem ObjectRef="4"/></TrackItems></ClipItems></ClipTrack>
  </VideoClipTrack>
  <VideoClipTrackItem ObjectID="4">
    <ClipTrackItem>
      <ComponentOwner><Components ObjectRef="10"/></ComponentOwner>
      <TrackItem><Start>0</Start><End>1016064000000</End></TrackItem>
      <SubClip ObjectRef="5"/>
    </ClipTrackItem>
  </VideoClipTrackItem>
  <SubClip ObjectID="5"><Name>SmoothRamp.mov</Name><Clip ObjectRef="6"/></SubClip>
  <VideoClip ObjectID="6"><Clip><Source ObjectRef="7"/><InPoint>0</InPoint><OutPoint>1524096000000</OutPoint></Clip></VideoClip>
  <VideoMediaSource ObjectID="7"><MediaSource><Media ObjectURef="m-tr2"/></MediaSource></VideoMediaSource>
  <Media ObjectUID="m-tr2"><FilePath>/Media/SmoothRamp.mov</FilePath></Media>
  <VideoComponentChain ObjectID="10">
    <ComponentChain><Components><Component ObjectRef="11"/></Components></ComponentChain>
  </VideoComponentChain>
  <VideoFilterComponent ObjectID="11">
    <Component><DisplayName>Time Remapping</DisplayName><Params><Param ObjectRef="12"/></Params></Component>
    <MatchName>AE.ADBE Time Remapping</MatchName>
  </VideoFilterComponent>
  <VideoComponentParam ObjectID="12">
    <Name>Speed</Name>
    <ParameterID>1</ParameterID>
    <UnitsString>%</UnitsString>
    <IsTimeVarying>true</IsTimeVarying>
    <Keyframes>0,50.0,0,0,0,0,0,0;1016064000000,250.0,0,0,0,0,0,0;</Keyframes>
  </VideoComponentParam>
</PremiereData>"#;
        let parsed2 = parse_prproj_xml(two_kf_xml, "SmoothRamp").expect("parse 2-kf ramp");
        let c2 = &parsed2.sequences[0].video_tracks[0].clips[0];
        assert_eq!(c2.speed_keyframes.len(), 5);
        // At t=2.0s (u=0.5): source_sec = 2.0 * (50 + 0.5*0.5*200)/100 = 2.0s; at t=4.0s: 6.0s (150% avg)
        assert!((c2.speed_keyframes[2].timeline_sec - 2.0).abs() < 1e-4);
        assert!((c2.speed_keyframes[2].source_sec - 2.0).abs() < 1e-4);
        assert!((c2.speed_keyframes[4].source_sec - 6.0).abs() < 1e-4);
        assert!((c2.speed_percent - 150.0).abs() < 1e-2);
    }

    #[test]
    fn parses_and_roundtrips_native_clip_time_remapping_ease_and_combined_static_reverse() {
        use nle_core::*;

        // Mirrors Premiere Pro 2026 Retime_v1.prproj:
        // - Clip 1: native <Clip><TimeRemapping> with type=7/8 split-ease transition (29% -> 100%)
        // - Clip 2: BOTH static PlaybackSpeed=0.938 + PlayBackwards=true AND <TimeRemapping> (100% -> 71% -> 100%)
        // - Audio clip: MaintainAudioPitch=true + AudioTimeScalerSettings
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<PremiereData Version="3">
  <Sequence ObjectID="1" ObjectUID="seq-native-tr">
    <Name>NativeRetime</Name>
    <TrackGroups>
      <TrackGroup><Second ObjectRef="2"/></TrackGroup>
      <TrackGroup><Second ObjectRef="3"/></TrackGroup>
    </TrackGroups>
  </Sequence>
  <VideoTrackGroup ObjectID="2">
    <FrameRect>0,0,1920,1080</FrameRect>
    <TrackGroup><FrameRate>5080320000</FrameRate><Tracks><Track ObjectRef="4"/></Tracks></TrackGroup>
  </VideoTrackGroup>
  <AudioTrackGroup ObjectID="3">
    <TrackGroup><FrameRate>5080320000</FrameRate><Tracks><Track ObjectRef="5"/></Tracks></TrackGroup>
  </AudioTrackGroup>
  <VideoClipTrack ObjectID="4">
    <ClipTrack><ClipItems><TrackItems>
      <TrackItem ObjectRef="10"/>
      <TrackItem ObjectRef="11"/>
    </TrackItems></ClipItems></ClipTrack>
  </VideoClipTrack>
  <AudioClipTrack ObjectID="5">
    <ClipTrack><ClipItems><TrackItems>
      <TrackItem ObjectRef="12"/>
    </TrackItems></ClipItems></ClipTrack>
  </AudioClipTrack>
  <VideoClipTrackItem ObjectID="10">
    <ClipTrackItem>
      <TrackItem><Start>0</Start><End>5126042880000</End></TrackItem>
      <SubClip ObjectRef="20"/>
    </ClipTrackItem>
  </VideoClipTrackItem>
  <VideoClipTrackItem ObjectID="11">
    <ClipTrackItem>
      <TrackItem><Start>6350400000000</Start><End>11293551360000</End></TrackItem>
      <SubClip ObjectRef="21"/>
    </ClipTrackItem>
  </VideoClipTrackItem>
  <AudioClipTrackItem ObjectID="12">
    <ClipTrackItem>
      <TrackItem><Start>6350400000000</Start><End>10607708160000</End></TrackItem>
      <SubClip ObjectRef="22"/>
    </ClipTrackItem>
  </AudioClipTrackItem>
  <SubClip ObjectID="20"><Name>EaseRamp.mov</Name><Clip ObjectRef="30"/></SubClip>
  <SubClip ObjectID="21"><Name>CombinedRevRamp.mov</Name><Clip ObjectRef="31"/></SubClip>
  <SubClip ObjectID="22"><Name>CombinedRevRamp.mov</Name><Clip ObjectRef="32"/></SubClip>
  <VideoClip ObjectID="30">
    <Clip>
      <Source ObjectRef="40"/>
      <TimeRemapping ObjectRef="50"/>
      <PlaybackSpeed>1</PlaybackSpeed>
      <InPoint>4155701760000</InPoint>
      <OutPoint>9281744640000</OutPoint>
    </Clip>
    <TimeInterpolationType>2</TimeInterpolationType>
  </VideoClip>
  <VideoClip ObjectID="31">
    <Clip>
      <Source ObjectRef="40"/>
      <TimeRemapping ObjectRef="51"/>
      <PlaybackSpeed>0.938</PlaybackSpeed>
      <PlayBackwards>true</PlayBackwards>
      <InPoint>2062831269911</InPoint>
      <OutPoint>6699507245589</OutPoint>
    </Clip>
    <TimeInterpolationType>1</TimeInterpolationType>
  </VideoClip>
  <AudioClip ObjectID="32">
    <Clip>
      <Source ObjectRef="41"/>
      <MaintainAudioPitch>true</MaintainAudioPitch>
      <PlaybackSpeed>0.938</PlaybackSpeed>
      <PlayBackwards>true</PlayBackwards>
      <InPoint>2062831269912</InPoint>
      <OutPoint>6056186323991</OutPoint>
    </Clip>
    <AudioTimeScalerSettings>{"m":2,"mp":true,"p":0,"t":0,"v":1}</AudioTimeScalerSettings>
  </AudioClip>
  <TimeRemapping ObjectID="50"><Keyframes ObjectRef="60"/></TimeRemapping>
  <TimeComponentParam ObjectID="60">
    <Name>Speed</Name>
    <IsTimeVarying>true</IsTimeVarying>
    <LowerBound>0</LowerBound>
    <UpperBound>30.896551401458964</UpperBound>
    <Keyframes>0,0.0,6,0,0,0,0,0;4158938939903,16.372744,6,0,0,0,0,0;4953620112646,17.28,7,0,0,0,0,0;5151752592646,17.7831,8,0,0,0,0,0;11105062041565,30.896551401458964,6,0,0,0,0,0;</Keyframes>
  </TimeComponentParam>
  <TimeRemapping ObjectID="51"><Keyframes ObjectRef="61"/></TimeRemapping>
  <TimeComponentParam ObjectID="61">
    <Name>Speed</Name>
    <IsTimeVarying>true</IsTimeVarying>
    <LowerBound>0</LowerBound>
    <UpperBound>30.896551401458964</UpperBound>
    <Keyframes>0,0.0,6,0,0,0,0,0;3384185618420,13.3227262,6,0,0,0,0,0;5599062030814,19.5135262,6,0,0,0,0,0;8490532560387,30.896551401458964,6,0,0,0,0,0;</Keyframes>
  </TimeComponentParam>
  <VideoMediaSource ObjectID="40"><MediaSource><Media ObjectURef="m-nat"/></MediaSource></VideoMediaSource>
  <AudioMediaSource ObjectID="41"><MediaSource><Media ObjectURef="m-nat"/></MediaSource></AudioMediaSource>
  <Media ObjectUID="m-nat"><FilePath>/Media/FaceTrack_Sample.MOV</FilePath></Media>
</PremiereData>"#;

        let parsed = parse_prproj_xml(xml, "NativeRetime").expect("parse native time remapping");
        let seq = &parsed.sequences[0];
        let v0 = &seq.video_tracks[0].clips[0];
        assert_eq!(v0.retime_interpolation, RetimeInterpolation::OpticalFlow);
        assert!(!v0.reversed);
        assert_eq!(v0.speed_keyframes.len(), 4);
        // Split-ease pair [19.5012s, 20.2812s] -> midpoint knot at clip-local 3.5312s with ease_in = ease_out = 0.39s
        assert!((v0.speed_keyframes[2].timeline_sec - 3.531213).abs() < 1e-3);
        assert!((v0.speed_keyframes[2].ease_in_sec - 0.39).abs() < 1e-3);
        assert!((v0.speed_keyframes[2].ease_out_sec - 0.39).abs() < 1e-3);

        // Clip 2: combined PlaybackSpeed=0.938 + PlayBackwards=true + TimeRemapping (100%->71%->100%)
        // -> reversed speed ramp (-93.8% -> -66.6% -> -93.8%) from 23.8457s down to 8.1209s.
        let v1 = &seq.video_tracks[0].clips[1];
        assert!(v1.reversed);
        assert!(v1.speed_percent < -75.0 && v1.speed_percent > -85.0);
        assert_eq!(v1.speed_keyframes.len(), 4);
        assert!((v1.speed_keyframes[0].source_sec - 23.8457).abs() < 1e-3);
        assert!((v1.speed_keyframes[3].source_sec - 8.1209).abs() < 1e-3);

        let a0 = &seq.audio_tracks[0].clips[0];
        assert_eq!(a0.maintain_audio_pitch, Some(true));
        assert!(a0.reversed);
        assert!((a0.speed_percent - (-93.8)).abs() < 0.05);

        // Round-trip back through native .prproj writer and verify XML uses native <TimeRemapping>
        let (out_xml, report) =
            build_prproj_xml(&parsed, &ConversionOptions::default()).expect("build native prproj");
        assert!(out_xml.contains("<TimeRemapping ObjectID="));
        assert!(out_xml.contains("<TimeComponentParam ObjectID="));
        assert!(out_xml.contains(",7,0,0,0,0,0;"));
        assert!(out_xml.contains(",8,0,0,0,0,0;"));
        assert!(out_xml.contains("<MaintainAudioPitch>true</MaintainAudioPitch>"));
        assert!(!out_xml.contains("AE.ADBE Time Remapping"));
        assert!(
            report
                .messages
                .iter()
                .any(|m| m.code == "SPEED_RAMP_NATIVE")
        );

        let reread = parse_prproj_xml(&out_xml, "NativeRetimeRT").expect("re-read native prproj");
        let rv0 = &reread.sequences[0].video_tracks[0].clips[0];
        assert_eq!(rv0.speed_keyframes.len(), 4);
        assert!((rv0.speed_keyframes[2].ease_in_sec - 0.39).abs() < 1e-3);
        assert!((rv0.speed_keyframes[2].ease_out_sec - 0.39).abs() < 1e-3);

        let rv1 = &reread.sequences[0].video_tracks[0].clips[1];
        assert!(rv1.reversed);
        assert_eq!(rv1.speed_keyframes.len(), 4);
        assert!((rv1.speed_keyframes[0].source_sec - 23.8457).abs() < 1e-3);
        assert!((rv1.speed_keyframes[3].source_sec - 8.1209).abs() < 1e-3);
        assert_eq!(
            reread.sequences[0].audio_tracks[0].clips[0].maintain_audio_pitch,
            Some(true)
        );
    }

    #[test]
    fn roundtrips_titles_captions_adjustment_layer_geometry2_and_multimono_audio() {
        use nle_core::{
            Clip, ClipSourceKind, ConversionOptions, MediaAsset, MediaKind, MotionTransform,
            NleFormat, Project, Sequence, SequenceKind, SubtitleCue, SubtitleTrack, TextAlignment,
            TextStyle, TitleData, TitleKind, Track, TrackKind,
        };
        use std::collections::BTreeMap;

        let asset = MediaAsset {
            id: "mxf-1".into(),
            name: "interview_4ch.mxf".into(),
            path: "/media/interview_4ch.mxf".into(),
            proxy_path: None,
            audio_stream_channels: Vec::new(),
            audio_track_mappings: Vec::new(),
            media_kind: MediaKind::Video,
            width: 1440,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 500,
            source_tc_frame: 0,
            source_tc_string: "00:00:00:00".into(),
            audio_channels: 4,
            audio_sample_rate: 48_000,
            color_space: None,
            video_codec: None,
            audio_codec: None,
            alpha_mode: nle_core::AlphaMode::Default,
            data_levels: nle_core::DataLevels::Auto,
            pixel_aspect_ratio: Some(4.0 / 3.0),
            rotation_deg: None,
            label_name: None,
            label_preset_index: None,
            mark_in: None,
            mark_out: None,
            markers: Vec::new(),
            metadata: BTreeMap::new(),
            custom_metadata: BTreeMap::new(),
        };

        let base_video = Clip {
            id: "v1".into(),
            name: "interview_4ch.mxf".into(),
            media_id: "mxf-1".into(),
            media_path: "/media/interview_4ch.mxf".into(),
            media_kind: MediaKind::Video,
            start_frame: 0,
            end_frame: 250,
            source_in_frame: 0,
            source_out_frame: 250,
            source_fps: Rational::FPS_25,
            source_width: 1440,
            source_height: 1080,
            link_group_id: Some("link-1".into()),
            ..Default::default()
        };

        let adj = Clip {
            id: "adj-1".into(),
            name: "Adjustment Clip".into(),
            source_kind: ClipSourceKind::AdjustmentLayer,
            start_frame: 50,
            end_frame: 200,
            source_fps: Rational::FPS_25,
            source_width: 1920,
            source_height: 1080,
            motion: MotionTransform {
                position_x: -0.02,
                position_y: -0.02,
                scale: 148.0,
                scale_y: Some(141.0),
                rotation: -4.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let title = Clip {
            id: "title-1".into(),
            name: "Hello Title".into(),
            source_kind: ClipSourceKind::Title,
            start_frame: 10,
            end_frame: 110,
            source_fps: Rational::FPS_25,
            source_width: 1920,
            source_height: 1080,
            title_data: Some(TitleData {
                text: "Hello Title".into(),
                kind: TitleKind::EssentialGraphic,
                style: TextStyle {
                    font_family: Some("Helvetica".into()),
                    font_size: Some(72.0),
                    alignment: TextAlignment::Center,
                    ..Default::default()
                },
            }),
            ..Default::default()
        };

        let mut audio_tracks = Vec::new();
        for ch in 1..=4u32 {
            let ac = Clip {
                id: format!("a{ch}"),
                name: "interview_4ch.mxf".into(),
                media_id: "mxf-1".into(),
                media_path: "/media/interview_4ch.mxf".into(),
                media_kind: MediaKind::Audio,
                start_frame: 0,
                end_frame: 250,
                source_in_frame: 0,
                source_out_frame: 250,
                source_fps: Rational::FPS_25,
                audio_channel: ch,
                enabled: ch != 3,
                link_group_id: Some("link-1".into()),
                ..Default::default()
            };
            audio_tracks.push(Track {
                index: ch as usize,
                name: format!("A{ch}"),
                kind: TrackKind::Audio,
                clips: vec![ac],
                enabled: true,
                locked: false,
                muted: false,
                solo: false,
                audio_channels: 1,
                output_bus_id: None,
                extra_output_bus_ids: Vec::new(),
                send_bus_ids: Vec::new(),
                volume_db: 0.0,
                pan: 0.0,
                transitions: Vec::new(),
                markers: Vec::new(),
            });
        }

        let seq = Sequence {
            id: "seq-1".into(),
            name: "Main".into(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 250,
            start_tc_frame: 0,
            mark_in: None,
            mark_out: None,
            video_tracks: vec![
                Track {
                    index: 1,
                    name: "V1".into(),
                    kind: TrackKind::Video,
                    clips: vec![base_video],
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
                    transitions: Vec::new(),
                    markers: Vec::new(),
                },
                Track {
                    index: 2,
                    name: "V2".into(),
                    kind: TrackKind::Video,
                    clips: vec![title, adj],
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
                    transitions: Vec::new(),
                    markers: Vec::new(),
                },
            ],
            audio_tracks,
            subtitle_tracks: vec![SubtitleTrack {
                index: 1,
                name: "ST1".into(),
                language: Some("en-us".into()),
                style: TextStyle {
                    font_family: Some("Helvetica".into()),
                    font_size: Some(48.0),
                    alignment: TextAlignment::Center,
                    ..Default::default()
                },
                cues: vec![SubtitleCue {
                    id: "c1".into(),
                    start_frame: 10,
                    end_frame: 80,
                    text: "Line one\nLine two".into(),
                    style_override: None,
                    enabled: true,
                }],
                enabled: true,
                locked: false,
            }],
            audio_buses: Vec::new(),
            markers: Vec::new(),
            metadata: BTreeMap::new(),
        };

        let proj = Project {
            name: "Test".into(),
            source_format: NleFormat::FinalCutPro,
            source_path: None,
            color_config: Default::default(),
            scale_to_frame_size: false,
            bins: Vec::new(),
            media_assets: vec![asset],
            sequences: vec![seq],
            metadata: BTreeMap::new(),
            custom_metadata_schema: BTreeMap::new(),
            custom_metadata_types: BTreeMap::new(),
        };

        let (xml, _report) =
            build_prproj_xml(&proj, &ConversionOptions::default()).expect("build prproj");

        // Adjustment Layer uses AE.ADBE Geometry2 (Transform), NOT intrinsic Motion, and is placed in Root Bin
        assert!(xml.contains("<MatchName>AE.ADBE Geometry2</MatchName>"));
        assert!(xml.contains("<DefaultMotion>true</DefaultMotion>"));
        assert!(xml.contains("<IsAdjustmentLayer>true</IsAdjustmentLayer>"));
        // Premiere Pro 2026 requires BinaryHash on base64 text/template/param blobs
        assert!(xml.contains("<FormattedTextData Encoding=\"base64\" BinaryHash=\""));
        assert!(xml.contains("<CaptionDataTemplateStyle Encoding=\"base64\" BinaryHash=\""));
        assert!(xml.contains("<StartKeyframeValue Encoding=\"base64\" BinaryHash=\""));
        // Anamorphic 1440x1080 MXF uses native OriginalPAR=4,3 on VideoStream and sequence FrameRect/1,1 on VCTI
        assert!(xml.contains("<OriginalPAR>4,3</OriginalPAR>"));
        assert!(!xml.contains("<IsPAROverridden>true</IsPAROverridden>"));
        assert!(!xml.contains("<PixelAspectRatio>13333,10000</PixelAspectRatio>"));
        // Multi-mono 4-channel MXF mapping
        assert!(xml.contains("<SecondaryIndex>1</SecondaryIndex>"));
        assert!(xml.contains("<SecondaryIndex>2</SecondaryIndex>"));
        assert!(xml.contains("<SecondaryIndex>3</SecondaryIndex>"));
        assert!(xml.contains("<OrigChGrp>3</OrigChGrp>"));
        assert!(xml.contains(r#"[{"channellabel":0},{"channellabel":0},{"channellabel":0},{"channellabel":0}]"#));

        let reread = parse_prproj_xml(&xml, "TestRT").expect("reread prproj");
        assert!(
            reread.media_assets[0]
                .pixel_aspect_ratio
                .is_some_and(|p| (p - 4.0 / 3.0).abs() < 1e-4)
        );
        let rseq = &reread.sequences[0];
        assert_eq!(rseq.subtitle_tracks.len(), 1);
        assert_eq!(rseq.subtitle_tracks[0].cues[0].text, "Line one\nLine two");
        let rtitle = rseq.video_tracks[1]
            .clips
            .iter()
            .find(|c| c.source_kind == ClipSourceKind::Title)
            .expect("title clip");
        assert_eq!(
            rtitle.title_data.as_ref().map(|t| t.text.as_str()),
            Some("Hello Title")
        );
        let rtitle_style = &rtitle.title_data.as_ref().unwrap().style;
        assert!(
            rtitle_style
                .position_x
                .is_some_and(|x| (x - 0.5).abs() < 1e-3),
            "expected centered title X ~0.5, got {:?}",
            rtitle_style.position_x
        );
        assert!(
            rtitle_style
                .position_y
                .is_some_and(|y| (y - 0.5).abs() < 1e-3),
            "expected centered title Y ~0.5, got {:?}",
            rtitle_style.position_y
        );
        let radj = rseq.video_tracks[1]
            .clips
            .iter()
            .find(|c| c.source_kind == ClipSourceKind::AdjustmentLayer)
            .expect("adjustment clip");
        assert!((radj.motion.scale - 148.0).abs() < 0.05);
        assert!((radj.motion.scale_y.unwrap() - 141.0).abs() < 0.05);
        assert!((radj.motion.rotation - (-4.0)).abs() < 0.05);
        assert!((radj.opacity - 100.0).abs() < 0.05);
        assert_eq!(rseq.audio_tracks.len(), 4);
        assert_eq!(rseq.audio_tracks[0].clips[0].audio_channel, 1);
        assert_eq!(rseq.audio_tracks[1].clips[0].audio_channel, 2);
        assert_eq!(rseq.audio_tracks[2].clips[0].audio_channel, 3);
        assert!(!rseq.audio_tracks[2].clips[0].enabled);
        assert_eq!(rseq.audio_tracks[3].clips[0].audio_channel, 4);

        // Verify exact Premiere Pro 2026 AE.ADBE Geometry2 ParameterIDs directly in XML
        // (prevents symmetric reader/writer drift where Uniform Scale=11 shifts Rotation onto Opacity=8).
        let doc = roxmltree::Document::parse(&xml).expect("parse generated prproj xml");
        let root = doc.root_element();
        let geom2 = root
            .children()
            .find(|n| {
                n.has_tag_name("VideoFilterComponent")
                    && n.children()
                        .any(|c| c.has_tag_name("MatchName") && c.text() == Some("AE.ADBE Geometry2"))
            })
            .expect("AE.ADBE Geometry2 component");
        let mut by_id = std::collections::HashMap::new();
        for node in root.children().filter(|n| n.is_element()) {
            if let Some(id) = node.attribute("ObjectID") {
                by_id.insert(id, node);
            }
        }
        let params: Vec<(u32, String, String)> = geom2
            .descendants()
            .filter(|n| n.has_tag_name("Param"))
            .map(|p_ref| {
                let oref = p_ref.attribute("ObjectRef").unwrap();
                let p = by_id[oref];
                let pid: u32 = p
                    .children()
                    .find(|c| c.has_tag_name("ParameterID"))
                    .and_then(|c| c.text())
                    .unwrap()
                    .parse()
                    .unwrap();
                let name = p
                    .children()
                    .find(|c| c.has_tag_name("Name"))
                    .and_then(|c| c.text())
                    .unwrap_or("")
                    .to_string();
                let sk = p
                    .children()
                    .find(|c| c.has_tag_name("StartKeyframe"))
                    .and_then(|c| c.text())
                    .unwrap_or("")
                    .split(',')
                    .nth(1)
                    .unwrap_or("")
                    .to_string();
                (pid, name, sk)
            })
            .collect();
        let pids: Vec<u32> = params.iter().map(|(pid, _, _)| *pid).collect();
        assert_eq!(
            pids,
            vec![1, 2, 11, 3, 4, 5, 6, 7, 8, 9, 10, 12],
            "AE.ADBE Geometry2 ParameterIDs must match Premiere Pro 2026 layout (Uniform Scale=11 at Index 2)"
        );
        assert_eq!(params[2].2, "false", "ParameterID 11 = Uniform Scale");
        assert_eq!(params[3].2, "141", "ParameterID 3 = Scale Height");
        assert_eq!(params[4].2, "148", "ParameterID 4 = Scale Width");
        assert_eq!(params[5].2, "0", "ParameterID 5 = Skew");
        assert_eq!(params[6].2, "0", "ParameterID 6 = Skew Axis");
        assert_eq!(params[7].2, "-4", "ParameterID 7 = Rotation");
        assert_eq!(params[8].2, "100", "ParameterID 8 = Opacity");
        assert_eq!(params[9].2, "true", "ParameterID 9 = Use Composition's Shutter Angle");
        assert_eq!(params[10].2, "0", "ParameterID 10 = Shutter Angle");
        assert_eq!(params[11].2, "0", "ParameterID 12 = Sampling");
    }

    #[test]
    fn geometry2_reads_native_premiere_2026_uniform_scale_and_opacity() {
        use nle_core::{
            Clip, ClipSourceKind, ConversionOptions, MotionTransform, NleFormat, Project, Rational,
            Sequence, SequenceKind, Track, TrackKind,
        };
        use std::collections::BTreeMap;

        // Build a valid adjustment-layer project, then patch its AE.ADBE Geometry2 opacity param
        // (ParameterID=8) to 65% and verify both uniform scale (ParameterID=11=true, ParameterID=3)
        // and Geometry2 Opacity (ParameterID=8) parse accurately.
        let adj = Clip {
            id: "adj-u".into(),
            name: "Adjustment Layer".into(),
            source_kind: ClipSourceKind::AdjustmentLayer,
            start_frame: 0,
            end_frame: 100,
            source_fps: Rational::FPS_25,
            source_width: 1920,
            source_height: 1080,
            motion: MotionTransform {
                scale: 125.0,
                rotation: 12.5,
                ..Default::default()
            },
            ..Default::default()
        };
        let seq = Sequence {
            id: "seq-g2".into(),
            name: "Main".into(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 100,
            start_tc_frame: 0,
            mark_in: None,
            mark_out: None,
            video_tracks: vec![Track {
                index: 1,
                name: "V1".into(),
                kind: TrackKind::Video,
                clips: vec![adj],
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
                transitions: Vec::new(),
                markers: Vec::new(),
            }],
            audio_tracks: Vec::new(),
            subtitle_tracks: Vec::new(),
            audio_buses: Vec::new(),
            markers: Vec::new(),
            metadata: BTreeMap::new(),
        };
        let proj = Project {
            name: "Geom2Test".into(),
            source_format: NleFormat::PremierePro,
            source_path: None,
            color_config: Default::default(),
            scale_to_frame_size: false,
            bins: Vec::new(),
            media_assets: Vec::new(),
            sequences: vec![seq],
            metadata: BTreeMap::new(),
            custom_metadata_schema: BTreeMap::new(),
            custom_metadata_types: BTreeMap::new(),
        };
        let (xml, _) = build_prproj_xml(&proj, &ConversionOptions::default()).expect("build");
        // Simulate a user lowering AE.ADBE Geometry2 Opacity (ParameterID=8) to 65% in Premiere.
        let patched = xml.replace(
            "<Name>Opacity</Name>\n\t\t<ParameterID>8</ParameterID>\n\t\t<StartKeyframe>-91445760000000000,100,0,0,0,0,0,0</StartKeyframe>",
            "<Name>Opacity</Name>\n\t\t<ParameterID>8</ParameterID>\n\t\t<StartKeyframe>-91445760000000000,65,0,0,0,0,0,0</StartKeyframe>",
        );
        assert_ne!(xml, patched, "expected Geometry2 Opacity ParameterID=8 in XML");

        let reread = parse_prproj_xml(&patched, "Geom2RT").expect("parse");
        let clip = &reread.sequences[0].video_tracks[0].clips[0];
        assert!((clip.motion.scale - 125.0).abs() < 0.05);
        assert!(clip.motion.scale_y.is_none());
        assert!((clip.motion.rotation - 12.5).abs() < 0.05);
        assert!((clip.opacity - 65.0).abs() < 0.05);
    }

    #[test]
    fn round_trips_51_surround_track_bus_good_take_and_lumetri_hdr_blur() {
        use nle_core::*;
        use std::collections::BTreeMap;
        let mut meta = BTreeMap::new();
        meta.insert("Good Take".into(), "true".into());
        meta.insert("Comments".into(), "Important comment".into());
        let asset = MediaAsset {
            id: "m51".into(),
            name: "SurroundClip.mkv".into(),
            path: "/Media/SurroundClip.mkv".into(),
            proxy_path: None,
            audio_stream_channels: Vec::new(),
            audio_track_mappings: Vec::new(),
            media_kind: MediaKind::Video,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_50,
            duration_frames: 200,
            source_tc_frame: 0,
            source_tc_string: "00:00:00:00".into(),
            audio_channels: 6,
            audio_sample_rate: 48_000,
            color_space: None,
            video_codec: None,
            audio_codec: None,
            alpha_mode: nle_core::AlphaMode::Default,
            data_levels: nle_core::DataLevels::Auto,
            pixel_aspect_ratio: None,
            rotation_deg: None,
            label_name: None,
            label_preset_index: None,
            mark_in: None,
            mark_out: None,
            markers: Vec::new(),
            metadata: meta,
            custom_metadata: BTreeMap::new(),
        };
        let lum = LumetriData {
            display_name: "Resolve Node".into(),
            order: 0,
            blur_radius_rgb: Some([-0.02, -0.02, -0.02]),
            curves: Some(nle_core::ColorCurves {
                red: vec![
                    nle_core::ColorCurvePoint { x: 0.0, y: 0.0 },
                    nle_core::ColorCurvePoint { x: 1.0, y: 0.9 },
                ],
                ..Default::default()
            }),
            hdr_grade: Some(nle_core::HdrGradeData {
                zones: vec![nle_core::HdrZoneData {
                    name: "Global".into(),
                    exposure: 0.75,
                    temp: Some(0.1),
                    tint: None,
                    saturation: None,
                }],
                ..Default::default()
            }),
            ..Default::default()
        };
        let seq = Sequence {
            id: "s51".into(),
            name: "SurroundPr".into(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_50,
            duration_frames: 200,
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
                clips: vec![Clip {
                    id: "v1".into(),
                    name: "SurroundClip.mkv".into(),
                    media_id: "m51".into(),
                    media_path: "/Media/SurroundClip.mkv".into(),
                    media_kind: MediaKind::Video,
                    start_frame: 0,
                    end_frame: 200,
                    source_in_frame: 0,
                    source_out_frame: 200,
                    source_fps: Rational::FPS_50,
                    source_width: 1920,
                    source_height: 1080,
                    lumetri_effects: vec![lum],
                    ..Default::default()
                }],
                transitions: Vec::new(),
                markers: Vec::new(),
            }],
            audio_tracks: vec![Track {
                index: 1,
                kind: TrackKind::Audio,
                name: "5.1 Bed".into(),
                enabled: true,
                locked: false,
                muted: false,
                solo: false,
                audio_channels: 6,
                output_bus_id: Some("bus-51".into()),
                extra_output_bus_ids: Vec::new(),
                send_bus_ids: Vec::new(),
                volume_db: 0.0,
                pan: 0.0,
                clips: vec![Clip {
                    id: "a1".into(),
                    name: "SurroundClip.mkv".into(),
                    media_id: "m51".into(),
                    media_path: "/Media/SurroundClip.mkv".into(),
                    media_kind: MediaKind::Audio,
                    start_frame: 0,
                    end_frame: 200,
                    source_in_frame: 0,
                    source_out_frame: 200,
                    source_fps: Rational::FPS_50,
                    audio_channel: 1,
                    ..Default::default()
                }],
                transitions: Vec::new(),
                markers: Vec::new(),
            }],
            subtitle_tracks: Vec::new(),
            audio_buses: vec![
                nle_core::AudioBus {
                    id: "bus-main".into(),
                    name: "MAIN".into(),
                    channels: 2,
                    is_main: true,
                    parent_bus_id: None,
                },
                nle_core::AudioBus {
                    id: "bus-51".into(),
                    name: "Surround".into(),
                    channels: 6,
                    is_main: false,
                    parent_bus_id: Some("bus-main".into()),
                },
            ],
            markers: Vec::new(),
            metadata: BTreeMap::new(),
        };
        let proj = Project {
            name: "Pr51Test".into(),
            source_format: NleFormat::DaVinciResolve,
            source_path: None,
            color_config: Default::default(),
            scale_to_frame_size: false,
            bins: Vec::new(),
            media_assets: vec![asset],
            sequences: vec![seq],
            metadata: BTreeMap::new(),
            custom_metadata_schema: BTreeMap::new(),
            custom_metadata_types: BTreeMap::new(),
        };

        let (xml, _report) = build_prproj_xml(&proj, &ConversionOptions::default()).expect("build");
        let parsed = parse_prproj_xml(&xml, "Pr51Test").expect("parse");
        let a_back = parsed
            .media_assets
            .iter()
            .find(|a| a.path.contains("SurroundClip"))
            .expect("asset");
        assert_eq!(
            a_back.metadata.get("Good Take").map(String::as_str),
            Some("true")
        );
        assert_eq!(
            a_back.metadata.get("Comments").map(String::as_str),
            Some("Important comment")
        );

        let s_back = &parsed.sequences[0];
        assert_eq!(s_back.audio_tracks[0].audio_channels, 6);
        let surr_bus = s_back
            .audio_buses
            .iter()
            .find(|b| b.name == "Surround")
            .expect("Surround submix bus");
        assert_eq!(surr_bus.channels, 6);

        let l_back = &s_back.video_tracks[0].clips[0].lumetri_effects[0];
        assert!((l_back.exposure.expect("hdr global exposure") - 0.75).abs() < 0.05);
        assert!((l_back.sharpen.expect("blur sharpen approximation") - 20.0).abs() < 0.5);
        let c_back = l_back.curves.as_ref().expect("RGB curves round-tripped natively");
        assert_eq!(c_back.red.len(), 2);
        assert!((c_back.red[1].y - 0.9).abs() < 1e-6);
    }

    #[test]
    fn inherits_nested_sequence_resolution_fps_fader_mute_and_mono_standard_tracks() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<PremiereData Version="3">
  <Project ObjectID="1"/>
  <Sequence ObjectID="2" ObjectUID="seq-parent">
    <Name>Parent1080p</Name>
    <TrackGroups>
      <TrackGroup><Second ObjectRef="10"/></TrackGroup>
      <TrackGroup><Second ObjectRef="11"/></TrackGroup>
    </TrackGroups>
  </Sequence>
  <VideoTrackGroup ObjectID="10">
    <FrameRect>0,0,1920,1080</FrameRect>
    <TrackGroup><FrameRate>5080320000</FrameRate><Tracks><Track ObjectRef="20"/></Tracks></TrackGroup>
  </VideoTrackGroup>
  <AudioTrackGroup ObjectID="11">
    <TrackGroup><Tracks><Track ObjectRef="21"/><Track ObjectRef="22"/></Tracks></TrackGroup>
  </AudioTrackGroup>
  <VideoClipTrack ObjectID="20">
    <ClipTrack><ClipItems><TrackItems><TrackItem ObjectRef="30"/></TrackItems></ClipItems></ClipTrack>
  </VideoClipTrack>
  <AudioClipTrack ObjectID="21">
    <ClipTrack><ClipItems><TrackItems><TrackItem ObjectRef="31"/></TrackItems></ClipItems></ClipTrack>
    <AudioTrack><ChannelType>0</ChannelType><ComponentOwner><Components ObjectRef="40"/></ComponentOwner></AudioTrack>
  </AudioClipTrack>
  <AudioClipTrack ObjectID="22">
    <ClipTrack><ClipItems><TrackItems><TrackItem ObjectRef="32"/></TrackItems></ClipItems></ClipTrack>
    <AudioTrack><ComponentOwner><Components ObjectRef="41"/></ComponentOwner></AudioTrack>
  </AudioClipTrack>
  <AudioComponentChain ObjectID="40">
    <ComponentChain><Components><Component ObjectRef="42"/></Components></ComponentChain>
  </AudioComponentChain>
  <AudioFader ObjectID="42">
    <AudioComponent><Component><Params><Param ObjectRef="43"/></Params></Component></AudioComponent>
  </AudioFader>
  <AudioComponentParam ObjectID="43">
    <Name>Mute</Name>
    <StartKeyframe>-91445760000000000,true,0,0,0,0,0,0</StartKeyframe>
  </AudioComponentParam>
  <AudioComponentChain ObjectID="41"><ComponentChain><Components/></ComponentChain></AudioComponentChain>
  <VideoClipTrackItem ObjectID="30">
    <ClipTrackItem>
      <TrackItem><Start>0</Start><End>508032000000</End></TrackItem>
      <SubClip ObjectRef="50"/>
    </ClipTrackItem>
  </VideoClipTrackItem>
  <SubClip ObjectID="50"><Name>Child4K</Name><Clip ObjectRef="51"/></SubClip>
  <VideoClip ObjectID="51">
    <Clip><Source ObjectRef="52"/><InPoint>0</InPoint><OutPoint>508032000000</OutPoint></Clip>
  </VideoClip>
  <VideoSequenceSource ObjectID="52">
    <SequenceSource><Sequence ObjectURef="seq-child-4k"/></SequenceSource>
    <OriginalDuration>5320189340510</OriginalDuration>
  </VideoSequenceSource>
  <AudioClipTrackItem ObjectID="31">
    <ClipTrackItem>
      <TrackItem><Start>0</Start><End>508032000000</End></TrackItem>
      <SubClip ObjectRef="60"/>
    </ClipTrackItem>
  </AudioClipTrackItem>
  <SubClip ObjectID="60"><Name>MonoClip</Name><Clip ObjectRef="61"/></SubClip>
  <AudioClip ObjectID="61">
    <Clip><Source ObjectRef="52"/><InPoint>0</InPoint><OutPoint>508032000000</OutPoint></Clip>
    <AudioChannelLayout>[{"channellabel":0}]</AudioChannelLayout>
  </AudioClip>
  <AudioClipTrackItem ObjectID="32">
    <ClipTrackItem>
      <TrackItem><Start>0</Start><End>508032000000</End></TrackItem>
      <SubClip ObjectRef="62"/>
    </ClipTrackItem>
  </AudioClipTrackItem>
  <SubClip ObjectID="62"><Name>StereoClip</Name><Clip ObjectRef="63"/></SubClip>
  <AudioClip ObjectID="63">
    <Clip><Source ObjectRef="52"/><InPoint>0</InPoint><OutPoint>508032000000</OutPoint></Clip>
    <AudioChannelLayout>[{"channellabel":100},{"channellabel":101}]</AudioChannelLayout>
  </AudioClip>
  <Sequence ObjectID="3" ObjectUID="seq-child-4k">
    <Name>Child4K</Name>
    <TrackGroups><TrackGroup><Second ObjectRef="70"/></TrackGroup></TrackGroups>
  </Sequence>
  <VideoTrackGroup ObjectID="70">
    <FrameRect>0,0,3840,2160</FrameRect>
    <TrackGroup><FrameRate>5091090278</FrameRate><Tracks/></TrackGroup>
  </VideoTrackGroup>
</PremiereData>"#;

        let proj = parse_prproj_xml(xml, "NestedGeoTest").expect("parse");
        let parent = proj
            .sequences
            .iter()
            .find(|s| s.name == "Parent1080p")
            .expect("parent seq");
        let v_clip = &parent.video_tracks[0].clips[0];
        assert_eq!(v_clip.source_width, 3840);
        assert_eq!(v_clip.source_height, 2160);
        assert!((v_clip.source_fps.as_f64() - 49.894).abs() < 0.01);
        assert_eq!(parent.audio_tracks[0].audio_channels, 1);
        assert!(parent.audio_tracks[0].muted);
        assert_eq!(parent.audio_tracks[1].audio_channels, 2);
        assert!(!parent.audio_tracks[1].muted);
    }

    #[test]
    fn roundtrips_video_orientation_and_mono_track_default_panner() {
        use nle_core::*;
        use std::collections::BTreeMap;
        let mut proj = Project {
            name: "OrientationAndMono".into(),
            source_format: NleFormat::DaVinciResolve,
            media_assets: vec![
                MediaAsset {
                    id: "rot180".into(),
                    name: "FaceTrack_Sample.MOV".into(),
                    path: "/Media/FaceTrack_Sample.MOV".into(),
                    proxy_path: None,
                    media_kind: MediaKind::Video,
                    width: 3840,
                    height: 2160,
                    frame_rate: Rational::FPS_60,
                    duration_frames: 300,
                    source_tc_frame: 0,
                    source_tc_string: "00:00:00:00".into(),
                    audio_channels: 6,
                    audio_sample_rate: 48_000,
                    audio_stream_channels: Vec::new(),
                    audio_track_mappings: Vec::new(),
                    color_space: None,
                    video_codec: None,
                    audio_codec: None,
                    alpha_mode: AlphaMode::None,
                    data_levels: DataLevels::Auto,
                    pixel_aspect_ratio: None,
                    rotation_deg: Some(180),
                    label_name: None,
                    label_preset_index: None,
                    mark_in: None,
                    mark_out: None,
                    markers: Vec::new(),
                    metadata: BTreeMap::new(),
                    custom_metadata: BTreeMap::new(),
                },
                MediaAsset {
                    id: "rot90".into(),
                    name: "IMG_0151.MOV".into(),
                    path: "/Media/IMG_0151.MOV".into(),
                    proxy_path: None,
                    media_kind: MediaKind::Video,
                    width: 2160,
                    height: 3840,
                    frame_rate: Rational::FPS_60,
                    duration_frames: 150,
                    source_tc_frame: 0,
                    source_tc_string: "00:00:00:00".into(),
                    audio_channels: 2,
                    audio_sample_rate: 48_000,
                    audio_stream_channels: Vec::new(),
                    audio_track_mappings: Vec::new(),
                    color_space: None,
                    video_codec: None,
                    audio_codec: None,
                    alpha_mode: AlphaMode::None,
                    data_levels: DataLevels::Auto,
                    pixel_aspect_ratio: None,
                    rotation_deg: Some(90),
                    label_name: None,
                    label_preset_index: None,
                    mark_in: None,
                    mark_out: None,
                    markers: Vec::new(),
                    metadata: BTreeMap::new(),
                    custom_metadata: BTreeMap::new(),
                },
            ],
            sequences: vec![Sequence {
                id: "s1".into(),
                name: "OrientSeq".into(),
                kind: SequenceKind::Timeline,
                width: 3840,
                height: 2160,
                frame_rate: Rational::FPS_60,
                duration_frames: 200,
                start_tc_frame: 0,
                mark_in: None,
                mark_out: None,
                video_tracks: vec![Track {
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
                    clips: vec![
                        Clip {
                            id: "v1".into(),
                            name: "FaceTrack_Sample.MOV".into(),
                            media_id: "rot180".into(),
                            media_path: "/Media/FaceTrack_Sample.MOV".into(),
                            media_kind: MediaKind::Video,
                            start_frame: 0,
                            end_frame: 100,
                            source_in_frame: 0,
                            source_out_frame: 100,
                            source_fps: Rational::FPS_60,
                            source_width: 3840,
                            source_height: 2160,
                            ..Default::default()
                        },
                        Clip {
                            id: "v2".into(),
                            name: "IMG_0151.MOV".into(),
                            media_id: "rot90".into(),
                            media_path: "/Media/IMG_0151.MOV".into(),
                            media_kind: MediaKind::Video,
                            start_frame: 100,
                            end_frame: 200,
                            source_in_frame: 0,
                            source_out_frame: 100,
                            source_fps: Rational::FPS_60,
                            source_width: 2160,
                            source_height: 3840,
                            ..Default::default()
                        },
                    ],
                    transitions: Vec::new(),
                    markers: Vec::new(),
                }],
                audio_tracks: vec![Track {
                    index: 0,
                    kind: TrackKind::Audio,
                    name: "A1".into(),
                    enabled: true,
                    locked: false,
                    muted: false,
                    solo: false,
                    audio_channels: 1, // Mono track!
                    output_bus_id: None,
                    extra_output_bus_ids: Vec::new(),
                    send_bus_ids: Vec::new(),
                    volume_db: 0.0,
                    pan: 0.0,
                    clips: vec![Clip {
                        id: "a1".into(),
                        name: "FaceTrack_Sample.MOV".into(),
                        media_id: "rot180".into(),
                        media_path: "/Media/FaceTrack_Sample.MOV".into(),
                        media_kind: MediaKind::Audio,
                        start_frame: 0,
                        end_frame: 100,
                        source_in_frame: 0,
                        source_out_frame: 100,
                        source_fps: Rational::FPS_60,
                        audio_channel: 5,
                        ..Default::default()
                    }],
                    transitions: Vec::new(),
                    markers: Vec::new(),
                }],
                subtitle_tracks: Vec::new(),
                audio_buses: Vec::new(),
                markers: Vec::new(),
                metadata: BTreeMap::new(),
            }],
            ..Default::default()
        };
        proj.sequences[0].video_tracks[0].clips[1].motion.scale = 56.25;

        let out_path = std::env::temp_dir().join("nle_test_premiere_orient_mono.prproj");
        write_prproj_file(&proj, &out_path, &ConversionOptions::default()).expect("write prproj");

        // Verify raw XML: EXIF orientation 3 (180°) & 6 (90° CW) with coded FrameRect 3840x2160,
        // and NO StereoToStereoPanProcessor with ChannelType 0!
        let gz = std::fs::File::open(&out_path).expect("open");
        let mut dec = flate2::read::GzDecoder::new(gz);
        let mut xml = String::new();
        std::io::Read::read_to_string(&mut dec, &mut xml).expect("gunzip");
        assert!(xml.contains("<OriginalImageOrientationType>3</OriginalImageOrientationType>"));
        assert!(xml.contains("<OriginalImageOrientationType>6</OriginalImageOrientationType>"));
        assert!(
            !xml.contains("StereoToStereoPanProcessor"),
            "Mono track must use MonoToStereoPanProcessor, never StereoToStereoPanProcessor"
        );
        assert!(xml.contains("MonoToStereoPanProcessor"));
        assert!(xml.contains("<ChannelType>0</ChannelType>"));

        let back = read_prproj_file(&out_path).expect("read back prproj");
        let _ = std::fs::remove_file(&out_path);

        let a180 = back
            .media_assets
            .iter()
            .find(|a| a.name == "FaceTrack_Sample.MOV")
            .expect("rot180 asset");
        assert_eq!(a180.rotation_deg, Some(180));
        assert_eq!((a180.width, a180.height), (3840, 2160));

        let a90 = back
            .media_assets
            .iter()
            .find(|a| a.name == "IMG_0151.MOV")
            .expect("rot90 asset");
        assert_eq!(a90.rotation_deg, Some(90));
        assert_eq!((a90.width, a90.height), (2160, 3840));
        let v2_back = &back.sequences[0].video_tracks[0].clips[1];
        assert_eq!((v2_back.source_width, v2_back.source_height), (2160, 3840));
    }

    #[test]
    fn premiere_writer_guards_duplicate_cyclic_bins_and_nonfinite_floats() {
        use nle_core::*;
        use std::collections::BTreeMap;

        let proj = Project {
            name: "Safety".into(),
            bins: vec![
                ProjectBin {
                    id: "dup-bin".into(),
                    name: "Bin A".into(),
                    parent_id: Some("bin-b".into()),
                    media_paths: vec!["/Media/Clip.mov".into()],
                    sequence_ids: Vec::new(),
                    label_name: None,
                    label_preset_index: None,
                    metadata: BTreeMap::new(),
                    custom_metadata: BTreeMap::new(),
                },
                ProjectBin {
                    id: "dup-bin".into(), // duplicate bin ID
                    name: "Bin A Dup".into(),
                    parent_id: None,
                    media_paths: Vec::new(),
                    sequence_ids: Vec::new(),
                    label_name: None,
                    label_preset_index: None,
                    metadata: BTreeMap::new(),
                    custom_metadata: BTreeMap::new(),
                },
                ProjectBin {
                    id: "bin-b".into(),
                    name: "Bin B".into(),
                    parent_id: Some("dup-bin".into()), // cycle back to dup-bin
                    media_paths: Vec::new(),
                    sequence_ids: Vec::new(),
                    label_name: None,
                    label_preset_index: None,
                    metadata: BTreeMap::new(),
                    custom_metadata: BTreeMap::new(),
                },
            ],
            media_assets: vec![MediaAsset {
                id: "m1".into(),
                name: "Clip.mov".into(),
                path: "/Media/Clip.mov".into(),
                proxy_path: None,
                audio_stream_channels: Vec::new(),
                audio_track_mappings: Vec::new(),
                media_kind: MediaKind::Video,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                duration_frames: 100,
                source_tc_frame: 0,
                source_tc_string: "00:00:00:00".into(),
                audio_channels: 2,
                audio_sample_rate: 48_000,
                color_space: None,
                video_codec: None,
                audio_codec: None,
                alpha_mode: AlphaMode::Default,
                data_levels: DataLevels::Auto,
                pixel_aspect_ratio: Some(f64::NAN),
                rotation_deg: None,
                label_name: None,
                label_preset_index: None,
                mark_in: None,
                mark_out: None,
                markers: Vec::new(),
                metadata: BTreeMap::new(),
                custom_metadata: BTreeMap::new(),
            }],
            sequences: vec![Sequence {
                id: "s1".into(),
                name: "Main".into(),
                kind: SequenceKind::Timeline,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                duration_frames: 100,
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
                    clips: vec![Clip {
                        id: "c1".into(),
                        name: "Clip.mov".into(),
                        media_id: "m1".into(),
                        media_path: "/Media/Clip.mov".into(),
                        media_kind: MediaKind::Video,
                        start_frame: 0,
                        end_frame: 100,
                        source_in_frame: 0,
                        source_out_frame: 100,
                        source_fps: Rational::FPS_25,
                        source_width: 1920,
                        source_height: 1080,
                        opacity: f64::NAN,
                        opacity_keyframes: vec![
                            ScalarKeyframe {
                                time_sec: 0.0,
                                value: f64::NAN,
                                interpolation: Default::default(),
                            },
                            ScalarKeyframe {
                                time_sec: 1.0,
                                value: f64::INFINITY,
                                interpolation: Default::default(),
                            },
                        ],
                        ..Default::default()
                    }],
                    transitions: Vec::new(),
                    markers: Vec::new(),
                }],
                audio_tracks: Vec::new(),
                subtitle_tracks: Vec::new(),
                audio_buses: Vec::new(),
                markers: Vec::new(),
                metadata: BTreeMap::new(),
            }],
            ..Default::default()
        };

        let (xml, _report) = build_prproj_xml(&proj, &ConversionOptions::default()).expect("build");
        assert!(!xml.contains("NaN"), "Premiere XML must never contain NaN");
        assert!(!xml.contains("inf"), "Premiere XML must never contain inf");
        // Verify XML parses cleanly back
        let reread = parse_prproj_xml(&xml, "SafetyRT").expect("reread");
        assert_eq!(reread.sequences.len(), 1);

        // Verify AEMask2 binary decoders reject NaN vertices and tracker frames
        let nan_path = masks::encode_aemask2_path(
            &[BezierVertex {
                x: f64::NAN,
                y: 0.5,
                in_x: 0.0,
                in_y: 0.0,
                out_x: 0.0,
                out_y: 0.0,
                smooth: false,
            }],
            true,
        );
        assert!(masks::decode_aemask2_path(&nan_path).is_none());

        let nan_mat = [f64::NAN, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
        let nan_tracker = masks::encode_aemask2_tracker_frame(&nan_mat, 0.5, 0.5);
        assert!(masks::decode_aemask2_tracker_frame(&nan_tracker).is_none());
    }

    #[test]
    fn roundtrips_default_alpha_opacity_masks_untrimmed_keyframes_and_stereo_ch34() {
        use nle_core::*;
        use std::collections::BTreeMap;
        let mut proj = Project {
            name: "HighFixesRT".into(),
            source_format: NleFormat::PremierePro,
            media_assets: vec![MediaAsset {
                id: "m1".into(),
                name: "Overlay.mov".into(),
                path: "/media/Overlay.mov".into(),
                proxy_path: None,
                media_kind: MediaKind::Video,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                duration_frames: 250,
                source_tc_frame: 0,
                source_tc_string: "00:00:00:00".into(),
                audio_channels: 4,
                audio_sample_rate: 48_000,
                audio_stream_channels: Vec::new(),
                audio_track_mappings: Vec::new(),
                color_space: None,
                video_codec: None,
                audio_codec: None,
                alpha_mode: AlphaMode::Default,
                data_levels: DataLevels::Auto,
                pixel_aspect_ratio: None,
                rotation_deg: None,
                label_name: None,
                label_preset_index: None,
                mark_in: None,
                mark_out: None,
                markers: Vec::new(),
                metadata: BTreeMap::new(),
                custom_metadata: BTreeMap::new(),
            }],
            sequences: vec![Sequence {
                id: "s1".into(),
                name: "Main".into(),
                kind: SequenceKind::Timeline,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                duration_frames: 175,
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
                    clips: vec![Clip {
                        id: "v1".into(),
                        name: "Overlay".into(),
                        media_id: "m1".into(),
                        media_path: "/media/Overlay.mov".into(),
                        media_kind: MediaKind::Video,
                        start_frame: 50,  // 2.0s on timeline
                        end_frame: 175,   // 7.0s on timeline (5.0s duration)
                        source_in_frame: 0, // untrimmed!
                        source_out_frame: 125,
                        source_fps: Rational::FPS_25,
                        source_width: 1920,
                        source_height: 1080,
                        opacity: 100.0,
                        opacity_keyframes: vec![
                            ScalarKeyframe {
                                time_sec: 2.0,
                                value: 25.0,
                                interpolation: Default::default(),
                            },
                            ScalarKeyframe {
                                time_sec: 4.0,
                                value: 90.0,
                                interpolation: Default::default(),
                            },
                        ],
                        effects: vec![EffectInstance {
                            id: "op-mask".into(),
                            match_name: "AE.ADBE Opacity".into(),
                            display_name: "Opacity".into(),
                            category: EffectCategory::Transform,
                            media_kind: TrackKind::Video,
                            is_intrinsic: true,
                            is_animated: false,
                            enabled: true,
                            parameters: Vec::new(),
                            masks: vec![MaskLayer {
                                name: "Mask (1)".into(),
                                blend_mode: MaskBlendMode::Add,
                                inverted: false,
                                enabled: true,
                                opacity: 100.0,
                                feather: 0.01,
                                expansion: 0.0,
                                geometry: MaskGeometry::Ellipse {
                                    center_x: 0.5,
                                    center_y: 0.5,
                                    radius_x: 0.2,
                                    radius_y: 0.2,
                                    rotation_deg: 0.0,
                                },
                                keyframes: Vec::new(),
                            }],
                        }],
                        ..Default::default()
                    }],
                    transitions: Vec::new(),
                    markers: Vec::new(),
                }],
                audio_tracks: vec![Track {
                    index: 1,
                    kind: TrackKind::Audio,
                    name: "A1".into(),
                    enabled: true,
                    locked: false,
                    muted: false,
                    solo: false,
                    audio_channels: 2,
                    output_bus_id: None,
                    extra_output_bus_ids: Vec::new(),
                    send_bus_ids: Vec::new(),
                    volume_db: 0.0,
                    pan: 0.0,
                    clips: vec![Clip {
                        id: "a1".into(),
                        name: "Overlay Ch3-4".into(),
                        media_id: "m1".into(),
                        media_path: "/media/Overlay.mov".into(),
                        media_kind: MediaKind::Audio,
                        audio_channel: 3,
                        start_frame: 50,
                        end_frame: 175,
                        source_in_frame: 0,
                        source_out_frame: 125,
                        source_fps: Rational::FPS_25,
                        ..Default::default()
                    }],
                    transitions: Vec::new(),
                    markers: Vec::new(),
                }],
                subtitle_tracks: Vec::new(),
                audio_buses: Vec::new(),
                markers: Vec::new(),
                metadata: BTreeMap::new(),
            }],
            ..Default::default()
        };
        proj.media_assets[0].alpha_mode = AlphaMode::Default;

        let (xml, _rep) = build_prproj_xml(&proj, &ConversionOptions::default()).expect("build");
        assert!(xml.contains("<IgnoreAlpha>false</IgnoreAlpha>"));
        let reread = parse_prproj_xml(&xml, "HighFixesRT").expect("reread");
        // 1. AlphaMode::Default preserved
        assert_eq!(reread.media_assets[0].alpha_mode, AlphaMode::Default);
        let v = &reread.sequences[0].video_tracks[0].clips[0];
        // 2. Untrimmed clip keyframes stay at [2.0s, 4.0s] (not misclassified as timeline-domain [0s, 2s])
        assert_eq!(v.opacity_keyframes.len(), 2);
        assert!((v.opacity_keyframes[0].time_sec - 2.0).abs() < 1e-2);
        assert!((v.opacity_keyframes[1].time_sec - 4.0).abs() < 1e-2);
        // 3. Opacity mask survived round-trip
        assert!(
            v.effects
                .iter()
                .any(|e| e.match_name == "AE.ADBE Opacity" && !e.masks.is_empty()),
            "expected Opacity mask to round-trip"
        );
        // 4. Stereo audio clip on Ch 3-4 stayed stereo (not forced to Mono)
        assert_eq!(reread.sequences[0].audio_tracks[0].audio_channels, 2);
    }

    #[test]
    fn preserves_premiere_custom_clip_names_and_interlaced_sequence_flag() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<PremiereData Version="3">
  <Project ObjectRef="1"/>
  <Project ObjectID="1" ClassID="62ad66dd-0dcd-42da-a660-6d8fbde94876" Version="45">
    <Node Version="1"/>
  </Project>
  <ClipProjectItem ObjectID="cpi-vid">
    <ProjectItem><Name>Host Interview Wide</Name></ProjectItem>
    <MasterClip ObjectURef="mc-vid"/>
  </ClipProjectItem>
  <ClipProjectItem ObjectID="cpi-bin-only">
    <ProjectItem><Name>B-Roll Establishing</Name></ProjectItem>
    <MasterClip ObjectURef="mc-bin-only"/>
  </ClipProjectItem>
  <ClipProjectItem ObjectID="cpi-aud">
    <ProjectItem><Name>Boom Dialogue Take 3</Name></ProjectItem>
    <MasterClip ObjectURef="mc-aud"/>
  </ClipProjectItem>

  <VideoStream ObjectID="vs-1"><FrameRect>0,0,1920,1080</FrameRect></VideoStream>
  <Media ObjectUID="media-vid">
    <FilePath>/Media/Cards/C0001.MP4</FilePath>
    <Title>C0001.MP4</Title>
    <VideoStream ObjectRef="vs-1"/>
  </Media>
  <VideoClipSource ObjectID="src-vid">
    <MediaSource><Media ObjectURef="media-vid"/></MediaSource>
  </VideoClipSource>
  <VideoClip ObjectID="vc-1">
    <Clip><Source ObjectRef="src-vid"/><InPoint>0</InPoint><OutPoint>254016000000</OutPoint></Clip>
  </VideoClip>
  <MasterClip ObjectUID="mc-vid">
    <Name>Host Interview Wide</Name>
    <Clips><Clip ObjectRef="vc-1"/></Clips>
  </MasterClip>

  <VideoStream ObjectID="vs-2"><FrameRect>0,0,1920,1080</FrameRect></VideoStream>
  <Media ObjectUID="media-bin-only">
    <FilePath>/Media/Cards/C0002.MP4</FilePath>
    <Title>C0002.MP4</Title>
    <VideoStream ObjectRef="vs-2"/>
  </Media>
  <VideoClipSource ObjectID="src-bin-only">
    <MediaSource><Media ObjectURef="media-bin-only"/></MediaSource>
  </VideoClipSource>
  <VideoClip ObjectID="vc-2">
    <Clip><Source ObjectRef="src-bin-only"/></Clip>
  </VideoClip>
  <MasterClip ObjectUID="mc-bin-only">
    <Name>C0002.MP4</Name>
    <Clips><Clip ObjectRef="vc-2"/></Clips>
  </MasterClip>

  <Media ObjectUID="media-aud">
    <FilePath>/Media/Audio/T003.WAV</FilePath>
    <Title>T003.WAV</Title>
  </Media>
  <AudioClipSource ObjectID="src-aud">
    <MediaSource><Media ObjectURef="media-aud"/></MediaSource>
  </AudioClipSource>
  <AudioClip ObjectID="ac-1">
    <Clip><Source ObjectRef="src-aud"/><InPoint>0</InPoint><OutPoint>254016000000</OutPoint></Clip>
  </AudioClip>
  <MasterClip ObjectUID="mc-aud">
    <Name>Boom Dialogue Take 3</Name>
    <Clips><Clip ObjectRef="ac-1"/></Clips>
  </MasterClip>

  <SubClip ObjectID="sub-v1">
    <Name>Host Interview Wide</Name>
    <MasterClip ObjectURef="mc-vid"/>
    <Clip ObjectRef="vc-1"/>
  </SubClip>
  <VideoClipTrackItem ObjectID="vti-1">
    <TrackItem><Start>0</Start><End>254016000000</End></TrackItem>
    <SubClip ObjectRef="sub-v1"/>
  </VideoClipTrackItem>
  <VideoClipTrack ObjectID="vt-1">
    <ClipTrack><ClipItems><TrackItems><TrackItem ObjectRef="vti-1"/></TrackItems></ClipItems></ClipTrack>
  </VideoClipTrack>
  <VideoTrackGroup ObjectID="vtg-1">
    <FrameRect>0,0,1920,1080</FrameRect>
    <FieldType>1</FieldType>
    <TrackGroup><FrameRate>10160640000</FrameRate><Tracks><Track ObjectRef="vt-1"/></Tracks></TrackGroup>
  </VideoTrackGroup>
  <Sequence ObjectID="seq-1" ObjectUID="seq-uid-1">
    <Name>Broadcast 1080i</Name>
    <TrackGroups><TrackGroup><Second ObjectRef="vtg-1"/></TrackGroup></TrackGroups>
  </Sequence>
</PremiereData>"#;

        let proj = parse_prproj_xml(xml, "RenamedClips").expect("parse prproj");
        let vid_asset = proj
            .media_assets
            .iter()
            .find(|a| a.path.ends_with("C0001.MP4"))
            .expect("video asset");
        assert_eq!(vid_asset.name, "Host Interview Wide");

        let bin_asset = proj
            .media_assets
            .iter()
            .find(|a| a.path.ends_with("C0002.MP4"))
            .expect("unplaced bin asset");
        // ClipProjectItem/ProjectItem/Name takes precedence over MasterClip/Name & filename
        assert_eq!(bin_asset.name, "B-Roll Establishing");

        let aud_asset = proj
            .media_assets
            .iter()
            .find(|a| a.path.ends_with("T003.WAV"))
            .expect("audio asset");
        assert_eq!(aud_asset.name, "Boom Dialogue Take 3");

        let insp = nle_core::ProjectInspection::from_project(&proj);
        assert!(insp.sequences[0].interlaced);
    }

    #[test]
    fn reads_overridden_par_and_scale_to_frame_policy() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<PremiereData Version="3">
  <VideoStream ObjectID="vs-sd">
    <FrameRect>0,0,720,576</FrameRect>
    <OriginalPAR>768,702</OriginalPAR>
    <IsPAROverridden>true</IsPAROverridden>
    <OverriddenPAR>1024,702</OverriddenPAR>
    <FrameRate>10160640000</FrameRate>
  </VideoStream>
  <Media ObjectUID="media-sd">
    <FilePath>/Media/ArchiveSD.mov</FilePath>
    <Title>ArchiveSD.mov</Title>
    <VideoStream ObjectRef="vs-sd"/>
  </Media>
  <VideoMediaSource ObjectID="src-sd">
    <MediaSource><Media ObjectURef="media-sd"/></MediaSource>
  </VideoMediaSource>

  <VideoClip ObjectID="vc-scaled">
    <Clip><Source ObjectRef="src-sd"/><InPoint>0</InPoint><OutPoint>254016000000</OutPoint></Clip>
    <ScaleToFramePolicy>1</ScaleToFramePolicy>
  </VideoClip>
  <VideoClip ObjectID="vc-native">
    <Clip><Source ObjectRef="src-sd"/><InPoint>0</InPoint><OutPoint>254016000000</OutPoint></Clip>
    <ScaleToFramePolicy>0</ScaleToFramePolicy>
  </VideoClip>

  <SubClip ObjectID="sub-scaled"><Name>ScaledClip</Name><Clip ObjectRef="vc-scaled"/></SubClip>
  <SubClip ObjectID="sub-native"><Name>NativeClip</Name><Clip ObjectRef="vc-native"/></SubClip>

  <VideoComponentChain ObjectID="cc-1">
    <ComponentChain><Components><Component ObjectRef="mot-1"/></Components></ComponentChain>
  </VideoComponentChain>
  <VideoFilterComponent ObjectID="mot-1">
    <Component><DisplayName>Motion</DisplayName><Params><Param ObjectRef="scale-1"/></Params></Component>
    <MatchName>AE.ADBE Motion</MatchName>
  </VideoFilterComponent>
  <VideoComponentParam ObjectID="scale-1">
    <Name>Scale</Name>
    <ParameterID>2</ParameterID>
    <StartKeyframe>-91445760000000000,104.0,0,0,0,0,0,0</StartKeyframe>
  </VideoComponentParam>

  <VideoComponentChain ObjectID="cc-2">
    <ComponentChain><Components><Component ObjectRef="mot-2"/></Components></ComponentChain>
  </VideoComponentChain>
  <VideoFilterComponent ObjectID="mot-2">
    <Component><DisplayName>Motion</DisplayName><Params><Param ObjectRef="scale-2"/></Params></Component>
    <MatchName>AE.ADBE Motion</MatchName>
  </VideoFilterComponent>
  <VideoComponentParam ObjectID="scale-2">
    <Name>Scale</Name>
    <ParameterID>2</ParameterID>
    <StartKeyframe>-91445760000000000,104.0,0,0,0,0,0,0</StartKeyframe>
  </VideoComponentParam>

  <VideoClipTrackItem ObjectID="vti-1">
    <ClipTrackItem>
      <ComponentOwner><Components ObjectRef="cc-1"/></ComponentOwner>
      <TrackItem><Start>0</Start><End>254016000000</End></TrackItem>
      <SubClip ObjectRef="sub-scaled"/>
    </ClipTrackItem>
  </VideoClipTrackItem>
  <VideoClipTrackItem ObjectID="vti-2">
    <ClipTrackItem>
      <ComponentOwner><Components ObjectRef="cc-2"/></ComponentOwner>
      <TrackItem><Start>254016000000</Start><End>508032000000</End></TrackItem>
      <SubClip ObjectRef="sub-native"/>
    </ClipTrackItem>
  </VideoClipTrackItem>

  <VideoClipTrack ObjectID="vt-1">
    <ClipTrack><ClipItems><TrackItems><TrackItem ObjectRef="vti-1"/><TrackItem ObjectRef="vti-2"/></TrackItems></ClipItems></ClipTrack>
  </VideoClipTrack>
  <VideoTrackGroup ObjectID="vtg-1">
    <FrameRect>0,0,1920,1080</FrameRect>
    <TrackGroup><FrameRate>10160640000</FrameRate><Tracks><Track ObjectRef="vt-1"/></Tracks></TrackGroup>
  </VideoTrackGroup>
  <Sequence ObjectID="seq-1" ObjectUID="seq-uid-1">
    <Name>HD1080</Name>
    <TrackGroups><TrackGroup><Second ObjectRef="vtg-1"/></TrackGroup></TrackGroups>
  </Sequence>
</PremiereData>"#;

        let proj = parse_prproj_xml(xml, "OverriddenParAndScale").expect("parse prproj");
        let asset = proj
            .media_assets
            .iter()
            .find(|a| a.path.ends_with("ArchiveSD.mov"))
            .expect("SD asset");
        let expected_par = 1024.0 / 702.0;
        let par = asset
            .pixel_aspect_ratio
            .expect("OverriddenPAR should be read when IsPAROverridden=true");
        assert!(
            (par - expected_par).abs() < 1e-4,
            "expected OverriddenPAR {expected_par}, got {par}"
        );

        let clips = &proj.sequences[0].video_tracks[0].clips;
        assert_eq!(clips.len(), 2);
        let expected_fit = (1920.0 / (720.0 * expected_par)).min(1080.0 / 576.0);
        let expected_scaled = 104.0 * expected_fit;
        assert!(
            (clips[0].motion.scale - expected_scaled).abs() < 1e-2,
            "ScaleToFramePolicy=1 should pre-multiply motion scale by PAR-aware fit ({expected_scaled}), got {}",
            clips[0].motion.scale
        );
        assert!(
            (clips[1].motion.scale - 104.0).abs() < 1e-2,
            "ScaleToFramePolicy=0 should preserve raw motion scale 104.0, got {}",
            clips[1].motion.scale
        );
    }

    #[test]
    fn reads_multistream_4ch_audio_routing_and_mono_clips_on_stereo_track() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<PremiereData Version="3">
  <!-- 4x discrete mono PCM .mov: 4 Media elements sharing one FilePath on one MasterClip -->
  <VideoStream ObjectID="vs-4ch"><FrameRect>0,0,720,576</FrameRect><FrameRate>10160640000</FrameRate></VideoStream>
  <AudioStream ObjectID="as-1"><AudioChannelLayout>[{"channellabel":0}]</AudioChannelLayout><FrameRate>5292000</FrameRate></AudioStream>
  <AudioStream ObjectID="as-2"><AudioChannelLayout>[{"channellabel":0}]</AudioChannelLayout><FrameRate>5292000</FrameRate></AudioStream>
  <AudioStream ObjectID="as-3"><AudioChannelLayout>[{"channellabel":0}]</AudioChannelLayout><FrameRate>5292000</FrameRate></AudioStream>
  <AudioStream ObjectID="as-4"><AudioChannelLayout>[{"channellabel":0}]</AudioChannelLayout><FrameRate>5292000</FrameRate></AudioStream>
  <Media ObjectUID="m-4ch-1"><FilePath>/Media/Archive4Ch.mov</FilePath><VideoStream ObjectRef="vs-4ch"/><AudioStream ObjectRef="as-1"/></Media>
  <Media ObjectUID="m-4ch-2"><FilePath>/Media/Archive4Ch.mov</FilePath><AudioStream ObjectRef="as-2"/></Media>
  <Media ObjectUID="m-4ch-3"><FilePath>/Media/Archive4Ch.mov</FilePath><AudioStream ObjectRef="as-3"/></Media>
  <Media ObjectUID="m-4ch-4"><FilePath>/Media/Archive4Ch.mov</FilePath><AudioStream ObjectRef="as-4"/></Media>
  <VideoMediaSource ObjectID="vms-4ch"><MediaSource><Media ObjectURef="m-4ch-1"/></MediaSource></VideoMediaSource>
  <AudioMediaSource ObjectID="ams-4ch-1"><MediaSource><Media ObjectURef="m-4ch-1"/></MediaSource></AudioMediaSource>
  <AudioMediaSource ObjectID="ams-4ch-2"><MediaSource><Media ObjectURef="m-4ch-2"/></MediaSource></AudioMediaSource>
  <AudioMediaSource ObjectID="ams-4ch-3"><MediaSource><Media ObjectURef="m-4ch-3"/></MediaSource></AudioMediaSource>
  <AudioMediaSource ObjectID="ams-4ch-4"><MediaSource><Media ObjectURef="m-4ch-4"/></MediaSource></AudioMediaSource>
  <VideoClip ObjectID="mc-vc-4ch"><Clip><Source ObjectRef="vms-4ch"/></Clip></VideoClip>
  <AudioClip ObjectID="mc-ac-1"><Clip><Source ObjectRef="ams-4ch-1"/></Clip><AudioChannelLayout>[{"channellabel":0}]</AudioChannelLayout></AudioClip>
  <AudioClip ObjectID="mc-ac-2"><Clip><Source ObjectRef="ams-4ch-2"/></Clip><AudioChannelLayout>[{"channellabel":0}]</AudioChannelLayout></AudioClip>
  <AudioClip ObjectID="mc-ac-3"><Clip><Source ObjectRef="ams-4ch-3"/></Clip><AudioChannelLayout>[{"channellabel":0}]</AudioChannelLayout></AudioClip>
  <AudioClip ObjectID="mc-ac-4"><Clip><Source ObjectRef="ams-4ch-4"/></Clip><AudioChannelLayout>[{"channellabel":0}]</AudioChannelLayout></AudioClip>
  <MasterClip ObjectUID="mc-4ch">
    <Name>Archive4Ch</Name>
    <Clips><Clip ObjectRef="mc-vc-4ch"/><Clip ObjectRef="mc-ac-1"/><Clip ObjectRef="mc-ac-2"/><Clip ObjectRef="mc-ac-3"/><Clip ObjectRef="mc-ac-4"/></Clips>
  </MasterClip>

  <!-- Stereo MP4 used as Mono Ch 2 on a Standard Stereo track -->
  <AudioStream ObjectID="as-st"><AudioChannelLayout>[{"channellabel":100},{"channellabel":101}]</AudioChannelLayout><FrameRate>5292000</FrameRate></AudioStream>
  <Media ObjectUID="m-st"><FilePath>/Media/Interview.mp4</FilePath><AudioStream ObjectRef="as-st"/></Media>
  <AudioMediaSource ObjectID="ams-st"><MediaSource><Media ObjectURef="m-st"/></MediaSource></AudioMediaSource>
  <AudioClip ObjectID="mc-ac-st"><Clip><Source ObjectRef="ams-st"/></Clip><AudioChannelLayout>[{"channellabel":100},{"channellabel":101}]</AudioChannelLayout></AudioClip>
  <MasterClip ObjectUID="mc-st"><Name>Interview</Name><Clips><Clip ObjectRef="mc-ac-st"/></Clips></MasterClip>

  <!-- Mono WAV -->
  <AudioStream ObjectID="as-wav"><AudioChannelLayout>[{"channellabel":0}]</AudioChannelLayout><FrameRate>5292000</FrameRate></AudioStream>
  <Media ObjectUID="m-wav"><FilePath>/Media/Speak.wav</FilePath><AudioStream ObjectRef="as-wav"/></Media>
  <AudioMediaSource ObjectID="ams-wav"><MediaSource><Media ObjectURef="m-wav"/></MediaSource></AudioMediaSource>
  <AudioClip ObjectID="mc-ac-wav"><Clip><Source ObjectRef="ams-wav"/></Clip><AudioChannelLayout>[{"channellabel":0}]</AudioChannelLayout></AudioClip>
  <MasterClip ObjectUID="mc-wav"><Name>Speak.wav</Name><Clips><Clip ObjectRef="mc-ac-wav"/></Clips></MasterClip>

  <!-- Timeline clips -->
  <SecondaryContent ObjectID="sc-3"><Content ObjectRef="ams-4ch-3"/><ChannelIndex>0</ChannelIndex></SecondaryContent>
  <SecondaryContent ObjectID="sc-4"><Content ObjectRef="ams-4ch-4"/><ChannelIndex>0</ChannelIndex></SecondaryContent>
  <AudioClip ObjectID="tl-ac-4ch">
    <Clip><Source ObjectRef="ams-4ch-3"/><InPoint>0</InPoint><OutPoint>254016000000</OutPoint></Clip>
    <SecondaryContents><SecondaryContentItem ObjectRef="sc-3"/><SecondaryContentItem ObjectRef="sc-4"/></SecondaryContents>
    <AudioChannelLayout>[{"channellabel":100},{"channellabel":101}]</AudioChannelLayout>
  </AudioClip>
  <SubClip ObjectID="tl-sub-4ch"><Name>Archive4Ch</Name><MasterClip ObjectURef="mc-4ch"/><Clip ObjectRef="tl-ac-4ch"/></SubClip>
  <AudioClipTrackItem ObjectID="ati-1">
    <ClipTrackItem><TrackItem><Start>0</Start><End>254016000000</End></TrackItem><SubClip ObjectRef="tl-sub-4ch"/></ClipTrackItem>
  </AudioClipTrackItem>

  <SecondaryContent ObjectID="sc-st2"><Content ObjectRef="ams-st"/><ChannelIndex>1</ChannelIndex></SecondaryContent>
  <AudioClip ObjectID="tl-ac-st">
    <Clip><Source ObjectRef="ams-st"/><InPoint>0</InPoint><OutPoint>254016000000</OutPoint></Clip>
    <SecondaryContents><SecondaryContentItem ObjectRef="sc-st2"/></SecondaryContents>
    <AudioChannelLayout>[{"channellabel":0}]</AudioChannelLayout>
  </AudioClip>
  <SubClip ObjectID="tl-sub-st"><Name>Interview</Name><MasterClip ObjectURef="mc-st"/><Clip ObjectRef="tl-ac-st"/></SubClip>
  <AudioClipTrackItem ObjectID="ati-2">
    <ClipTrackItem><TrackItem><Start>254016000000</Start><End>508032000000</End></TrackItem><SubClip ObjectRef="tl-sub-st"/></ClipTrackItem>
  </AudioClipTrackItem>

  <SecondaryContent ObjectID="sc-wav"><Content ObjectRef="ams-wav"/><ChannelIndex>0</ChannelIndex></SecondaryContent>
  <AudioClip ObjectID="tl-ac-wav">
    <Clip><Source ObjectRef="ams-wav"/><InPoint>0</InPoint><OutPoint>254016000000</OutPoint></Clip>
    <SecondaryContents><SecondaryContentItem ObjectRef="sc-wav"/></SecondaryContents>
    <AudioChannelLayout>[{"channellabel":0}]</AudioChannelLayout>
  </AudioClip>
  <SubClip ObjectID="tl-sub-wav"><Name>Speak.wav</Name><MasterClip ObjectURef="mc-wav"/><Clip ObjectRef="tl-ac-wav"/></SubClip>
  <AudioClipTrackItem ObjectID="ati-3">
    <ClipTrackItem><TrackItem><Start>508032000000</Start><End>762048000000</End></TrackItem><SubClip ObjectRef="tl-sub-wav"/></ClipTrackItem>
  </AudioClipTrackItem>

  <AudioClipTrack ObjectID="at-1">
    <ClipTrack><ClipItems><TrackItems><TrackItem ObjectRef="ati-1"/><TrackItem ObjectRef="ati-2"/><TrackItem ObjectRef="ati-3"/></TrackItems></ClipItems></ClipTrack>
  </AudioClipTrack>
  <AudioTrackGroup ObjectID="atg-1">
    <TrackGroup><FrameRate>5292000</FrameRate><Tracks><Track ObjectRef="at-1"/></Tracks></TrackGroup>
  </AudioTrackGroup>
  <Sequence ObjectID="seq-1" ObjectUID="seq-uid-1">
    <Name>AudioRoutingTest</Name>
    <TrackGroups><TrackGroup><Second ObjectRef="atg-1"/></TrackGroup></TrackGroups>
  </Sequence>
</PremiereData>"#;

        let proj = parse_prproj_xml(xml, "AudioRouting").expect("parse prproj");
        // 4ch .mov must unify into ONE MediaAsset with [1, 1, 1, 1] physical streams
        let mov_assets: Vec<_> = proj
            .media_assets
            .iter()
            .filter(|a| a.path.ends_with("Archive4Ch.mov"))
            .collect();
        assert_eq!(mov_assets.len(), 1, "4x mono Media objects must unify to 1 asset");
        assert_eq!(mov_assets[0].audio_channels, 4);
        assert_eq!(mov_assets[0].audio_stream_channels, vec![1, 1, 1, 1]);

        let wav_asset = proj
            .media_assets
            .iter()
            .find(|a| a.path.ends_with("Speak.wav"))
            .expect("wav asset");
        assert_eq!(wav_asset.audio_channels, 1);
        assert_eq!(wav_asset.audio_stream_channels, vec![1]);

        let clips = &proj.sequences[0].audio_tracks[0].clips;
        assert_eq!(clips.len(), 3);
        // Clip 1: Stereo Ch 3 & 4 from discrete mono streams 3 & 4
        assert_eq!(clips[0].media_id, "m-4ch-1");
        assert_eq!(clips[0].audio_source_channels, vec![(3, 1), (4, 1)]);
        assert_eq!(clips[0].audio_channel, 3);
        // Clip 2: Mono Ch 2 from stereo MP4 on Standard stereo track
        assert_eq!(clips[1].audio_source_channels, vec![(1, 2)]);
        assert_eq!(clips[1].audio_channel, 2);
        // Clip 3: Mono WAV
        assert_eq!(clips[2].audio_source_channels, vec![(1, 1)]);
        assert_eq!(clips[2].audio_channel, 1);
    }

    #[test]
    fn roundtrips_open_sequences_and_cut_transition_alignments() {
        use nle_core::*;
        use std::collections::BTreeMap;

        let make_seq = |id: &str, name: &str, transitions: Vec<Transition>| Sequence {
            id: id.into(),
            name: name.into(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            frame_rate: Rational::FPS_25,
            duration_frames: 200,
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
                        id: format!("{id}-c1"),
                        name: "A.mov".into(),
                        media_id: "m1".into(),
                        media_path: "/tmp/A.mov".into(),
                        media_kind: MediaKind::Video,
                        start_frame: 0,
                        end_frame: 100,
                        source_in_frame: 0,
                        source_out_frame: 100,
                        source_fps: Rational::FPS_25,
                        source_width: 1920,
                        source_height: 1080,
                        ..Default::default()
                    },
                    Clip {
                        id: format!("{id}-c2"),
                        name: "A.mov".into(),
                        media_id: "m1".into(),
                        media_path: "/tmp/A.mov".into(),
                        media_kind: MediaKind::Video,
                        start_frame: 100,
                        end_frame: 200,
                        source_in_frame: 100,
                        source_out_frame: 200,
                        source_fps: Rational::FPS_25,
                        source_width: 1920,
                        source_height: 1080,
                        ..Default::default()
                    },
                ],
                transitions,
                markers: vec![],
            }],
            audio_tracks: vec![],
            subtitle_tracks: vec![],
            audio_buses: vec![],
            markers: vec![],
            metadata: BTreeMap::new(),
        };

        let mut proj = Project {
            name: "OpenSeqAlign".into(),
            source_format: NleFormat::PremierePro,
            media_assets: vec![MediaAsset {
                id: "m1".into(),
                name: "A.mov".into(),
                path: "/tmp/A.mov".into(),
                proxy_path: None,
                audio_stream_channels: vec![],
                audio_track_mappings: vec![],
                media_kind: MediaKind::Video,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                duration_frames: 300,
                source_tc_frame: 0,
                source_tc_string: "00:00:00:00".into(),
                audio_channels: 0,
                audio_sample_rate: 48_000,
                color_space: None,
                video_codec: None,
                audio_codec: None,
                alpha_mode: AlphaMode::Default,
                data_levels: DataLevels::Auto,
                pixel_aspect_ratio: None,
                rotation_deg: None,
                label_name: None,
                label_preset_index: None,
                mark_in: None,
                mark_out: None,
                markers: Vec::new(),
                metadata: BTreeMap::new(),
                custom_metadata: BTreeMap::new(),
            }],
            sequences: vec![
                make_seq(
                    "seq-closed",
                    "Archive Cut",
                    vec![Transition {
                        name: "Linear Wipe".into(),
                        effect_id: "AE.AE_Impact_Linear_Wipe".into(),
                        start_frame: 100,
                        end_frame: 125,
                        alignment: "start".into(),
                        ..Default::default()
                    }],
                ),
                make_seq(
                    "seq-open",
                    "Active Edit",
                    vec![Transition {
                        name: "Push".into(),
                        effect_id: "AE.AE_Impact_Push".into(),
                        start_frame: 75,
                        end_frame: 100,
                        alignment: "end".into(),
                        ..Default::default()
                    }],
                ),
            ],
            ..Default::default()
        };
        proj.set_active_sequence_id(Some("seq-open"));
        proj.set_open_sequence_ids(&["seq-open".to_string()]);

        let out = std::env::temp_dir().join(format!(
            "nle_pr_open_seq_align_{}.prproj",
            std::process::id()
        ));
        write_prproj_file(&proj, &out, &ConversionOptions::default()).expect("write prproj");
        let back = read_prproj_file(&out).expect("read prproj");
        let _ = std::fs::remove_file(&out);

        let open_ids = back.open_sequence_ids();
        assert_eq!(open_ids.len(), 1);
        let active_seq = back
            .sequences
            .iter()
            .find(|s| Some(s.id.as_str()) == back.active_sequence_id())
            .expect("active sequence restored");
        assert_eq!(active_seq.name, "Active Edit");
        assert_eq!(active_seq.video_tracks[0].transitions[0].alignment, "end");

        let closed_seq = back
            .sequences
            .iter()
            .find(|s| s.name == "Archive Cut")
            .expect("archive sequence");
        assert_eq!(
            closed_seq.video_tracks[0].transitions[0].alignment,
            "start"
        );
    }

    #[test]
    fn parses_ae_adbe_aecrop_into_motion_crop_without_unmapped_effect() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<PremiereData Version="3">
  <Project ObjectRef="1"/>
  <Project ObjectID="1" Version="45"><RootProjectItem ObjectURef="root"/></Project>
  <RootProjectItem ObjectUID="root"><ProjectItem><Name>CropTest</Name></ProjectItem></RootProjectItem>
  <Sequence ObjectUID="seq-1" ObjectID="10">
    <Name>Main</Name>
    <TrackGroups>
      <TrackGroup Index="0"><Second ObjectRef="11"/></TrackGroup>
    </TrackGroups>
  </Sequence>
  <VideoTrackGroup ObjectID="11">
    <FrameRect>0,0,1920,1080</FrameRect>
    <TrackGroup><FrameRate>10160640000</FrameRate><Tracks><Track ObjectRef="12"/></Tracks></TrackGroup>
  </VideoTrackGroup>
  <VideoClipTrack ObjectID="12">
    <ClipTrack><ClipItems><TrackItems><TrackItem ObjectRef="20"/></TrackItems></ClipItems></ClipTrack>
  </VideoClipTrack>
  <VideoClipTrackItem ObjectID="20">
    <ClipTrackItem>
      <TrackItem><Start>0</Start><End>508032000000</End></TrackItem>
      <SubClip ObjectRef="21"/>
      <ComponentOwner><Components ObjectRef="30"/></ComponentOwner>
    </ClipTrackItem>
  </VideoClipTrackItem>
  <SubClip ObjectID="21"><Name>Cropped.mov</Name><Clip ObjectRef="22"/></SubClip>
  <VideoClip ObjectID="22"><Clip><Source ObjectRef="23"/><InPoint>0</InPoint><OutPoint>508032000000</OutPoint></Clip></VideoClip>
  <VideoMediaSource ObjectID="23"><MediaSource><Media ObjectURef="m1"/></MediaSource></VideoMediaSource>
  <Media ObjectUID="m1"><Title>Cropped.mov</Title><FilePath>/Media/Cropped.mov</FilePath></Media>
  <VideoComponentChain ObjectID="30">
    <ComponentChain><Components><Component ObjectRef="31"/></Components></ComponentChain>
  </VideoComponentChain>
  <VideoFilterComponent ObjectID="31">
    <Component>
      <DisplayName>Crop</DisplayName>
      <Params>
        <Param ObjectRef="41"/>
        <Param ObjectRef="42"/>
        <Param ObjectRef="43"/>
        <Param ObjectRef="44"/>
        <Param ObjectRef="45"/>
        <Param ObjectRef="46"/>
      </Params>
    </Component>
    <MatchName>AE.ADBE AECrop</MatchName>
  </VideoFilterComponent>
  <VideoComponentParam ObjectID="41"><ParameterID>1</ParameterID><Name>Left</Name><StartKeyframe>-91445760000000000,4.5,0,0,0,0,0,0</StartKeyframe></VideoComponentParam>
  <VideoComponentParam ObjectID="42"><ParameterID>2</ParameterID><Name>Top</Name><StartKeyframe>-91445760000000000,2.0,0,0,0,0,0,0</StartKeyframe></VideoComponentParam>
  <VideoComponentParam ObjectID="43"><ParameterID>3</ParameterID><Name>Right</Name><StartKeyframe>-91445760000000000,6.0,0,0,0,0,0,0</StartKeyframe></VideoComponentParam>
  <VideoComponentParam ObjectID="44"><ParameterID>4</ParameterID><Name>Bottom</Name><StartKeyframe>-91445760000000000,1.5,0,0,0,0,0,0</StartKeyframe></VideoComponentParam>
  <VideoComponentParam ObjectID="45"><ParameterID>5</ParameterID><Name>Zoom</Name><StartKeyframe>-91445760000000000,false,0,0,0,0,0,0</StartKeyframe></VideoComponentParam>
  <VideoComponentParam ObjectID="46"><ParameterID>6</ParameterID><Name>Edge Feather</Name><StartKeyframe>-91445760000000000,12.5,0,0,0,0,0,0</StartKeyframe></VideoComponentParam>
</PremiereData>"#;
        let path = std::env::temp_dir().join(format!(
            "nle_pr_aecrop_{}.prproj",
            std::process::id()
        ));
        std::fs::write(&path, xml).unwrap();
        let proj = read_prproj_file(&path).expect("read aecrop prproj");
        let _ = std::fs::remove_file(&path);
        let clip = &proj.sequences[0].video_tracks[0].clips[0];
        assert!((clip.motion.crop_left - 4.5).abs() < 1e-4);
        assert!((clip.motion.crop_top - 2.0).abs() < 1e-4);
        assert!((clip.motion.crop_right - 6.0).abs() < 1e-4);
        assert!((clip.motion.crop_bottom - 1.5).abs() < 1e-4);
        assert!((clip.motion.crop_softness - (-12.5)).abs() < 1e-4);
        assert!(clip.effects.is_empty(), "AECrop should not leak as unmapped effect");
    }

    #[test]
    fn premiere_lumetri_extra_controls_and_transition_params_parsed() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8" ?>
<PremiereData Version="3">
  <Project ObjectID="1" Version="45"><RootProjectItem ObjectURef="root"/></Project>
  <RootProjectItem ObjectUID="root"><ProjectItem><Name>S2Extras</Name></ProjectItem></RootProjectItem>
  <Sequence ObjectUID="seq-1" ObjectID="2">
    <Name>Main</Name>
    <TrackGroups>
      <TrackGroup Index="0"><Second ObjectRef="10"/></TrackGroup>
      <TrackGroup Index="1"><Second ObjectRef="11"/></TrackGroup>
    </TrackGroups>
  </Sequence>
  <VideoTrackGroup ObjectID="10">
    <FrameRect>0,0,1920,1080</FrameRect>
    <TrackGroup><FrameRate>10160640000</FrameRate><Tracks><Track Index="0" ObjectRef="20"/></Tracks></TrackGroup>
  </VideoTrackGroup>
  <AudioTrackGroup ObjectID="11">
    <TrackGroup><FrameRate>10160640000</FrameRate><Tracks><Track Index="0" ObjectRef="21"/></Tracks></TrackGroup>
  </AudioTrackGroup>
  <VideoClipTrack ObjectID="20">
    <ClipTrack>
      <ClipItems><TrackItems><TrackItem Index="0" ObjectRef="30"/></TrackItems></ClipItems>
      <TransitionItems><TrackItems><TrackItem Index="0" ObjectRef="32"/></TrackItems></TransitionItems>
    </ClipTrack>
  </VideoClipTrack>
  <AudioClipTrack ObjectID="21">
    <ClipTrack>
      <TransitionItems><TrackItems><TrackItem Index="0" ObjectRef="33"/></TrackItems></TransitionItems>
    </ClipTrack>
  </AudioClipTrack>
  <VideoClipTrackItem ObjectID="30">
    <ClipTrackItem>
      <TrackItem><Start>0</Start><End>1016064000000</End></TrackItem>
      <SubClip ObjectRef="31"/>
      <ComponentOwner><Components ObjectRef="35"/></ComponentOwner>
    </ClipTrackItem>
  </VideoClipTrackItem>
  <SubClip ObjectID="31"><Name>Graded.mov</Name><Clip ObjectRef="34"/></SubClip>
  <VideoClip ObjectID="34"><Clip><Source ObjectRef="36"/><InPoint>0</InPoint><OutPoint>1016064000000</OutPoint></Clip></VideoClip>
  <VideoMediaSource ObjectID="36"><MediaSource><Media ObjectURef="m1"/></MediaSource></VideoMediaSource>
  <Media ObjectUID="m1"><Title>Graded.mov</Title><FilePath>/Media/Graded.mov</FilePath></Media>
  <VideoTransitionTrackItem ObjectID="32">
    <TransitionTrackItem>
      <TrackItem><Start>914457600000</Start><End>1117670400000</End></TrackItem>
      <MatchName>AE.Impact_Whip</MatchName>
      <DisplayName>Whip</DisplayName>
    </TransitionTrackItem>
    <BorderWidth>4</BorderWidth>
    <VideoFilterComponent ObjectRef="60"/>
  </VideoTransitionTrackItem>
  <AudioTransitionTrackItem ObjectID="33">
    <TransitionTrackItem>
      <TrackItem><Start>914457600000</Start><End>1117670400000</End></TrackItem>
      <MatchName>Custom Fade</MatchName>
      <DisplayName>Custom Fade</DisplayName>
    </TransitionTrackItem>
    <FadeShapeValue>-31</FadeShapeValue>
  </AudioTransitionTrackItem>
  <VideoComponentChain ObjectID="35">
    <ComponentChain><Components><Component Index="0" ObjectRef="40"/></Components></ComponentChain>
  </VideoComponentChain>
  <VideoFilterComponent ObjectID="40">
    <Component>
      <DisplayName>Lumetri Color</DisplayName>
      <Params>
        <Param ObjectRef="41"/>
        <Param ObjectRef="42"/>
        <Param ObjectRef="43"/>
        <Param ObjectRef="44"/>
        <Param ObjectRef="45"/>
        <Param ObjectRef="46"/>
        <Param ObjectRef="47"/>
      </Params>
    </Component>
    <MatchName>AE.ADBE Lumetri</MatchName>
  </VideoFilterComponent>
  <VideoComponentParam ObjectID="41"><ParameterID>23</ParameterID><Name> </Name><StartKeyframe>-91445760000000000,true,0,0,0,0,0,0</StartKeyframe></VideoComponentParam>
  <VideoComponentParam ObjectID="42"><ParameterID>28</ParameterID><Name>Faded Film</Name><StartKeyframe>-91445760000000000,15.,0,0,0,0,0,0</StartKeyframe></VideoComponentParam>
  <VideoComponentParam ObjectID="43"><ParameterID>31</ParameterID><Name>Saturation</Name><StartKeyframe>-91445760000000000,120.,0,0,0,0,0,0</StartKeyframe></VideoComponentParam>
  <VideoComponentParam ObjectID="44"><ParameterID>50</ParameterID><Name> </Name><StartKeyframe>-91445760000000000,true,0,0,0,0,0,0</StartKeyframe></VideoComponentParam>
  <VideoComponentParam ObjectID="45"><ParameterID>51</ParameterID><Name>Amount</Name><StartKeyframe>-91445760000000000,-1.5,0,0,0,0,0,0</StartKeyframe></VideoComponentParam>
  <VideoComponentParam ObjectID="46"><ParameterID>68</ParameterID><Name> </Name><StartKeyframe>-91445760000000000,true,0,0,0,0,0,0</StartKeyframe></VideoComponentParam>
  <VideoComponentParam ObjectID="47"><ParameterID>81</ParameterID><Name>Denoise</Name><StartKeyframe>-91445760000000000,3.,0,0,0,0,0,0</StartKeyframe></VideoComponentParam>
  <VideoFilterComponent ObjectID="60">
    <Component>
      <Params>
        <Param ObjectRef="61"/>
      </Params>
    </Component>
    <MatchName>AE.Impact_Whip</MatchName>
  </VideoFilterComponent>
  <VideoComponentParam ObjectID="61"><ParameterID>10</ParameterID><Name>Direction</Name><StartKeyframe>-91445760000000000,2,0,0,0,0,0,0</StartKeyframe></VideoComponentParam>
</PremiereData>"#;
        let path = std::env::temp_dir().join(format!(
            "nle_pr_s2_extras_{}.prproj",
            std::process::id()
        ));
        std::fs::write(&path, xml).unwrap();
        let proj = read_prproj_file(&path).expect("read s2 prproj");
        let _ = std::fs::remove_file(&path);
        let seq = &proj.sequences[0];
        let lum = &seq.video_tracks[0].clips[0].lumetri_effects[0];
        assert_eq!(lum.saturation, Some(120.0));
        assert!(lum.unmapped_controls.iter().any(|s| s == "Creative Faded Film"));
        assert!(lum.unmapped_controls.iter().any(|s| s == "Vignette"));
        assert!(lum.unmapped_controls.iter().any(|s| s == "HSL Secondary"));

        let vtr = &seq.video_tracks[0].transitions[0];
        assert_eq!(vtr.parameters.get("border_width").map(String::as_str), Some("4"));
        assert_eq!(vtr.parameters.get("Direction").map(String::as_str), Some("2"));

        let atr = &seq.audio_tracks[0].transitions[0];
        assert_eq!(atr.parameters.get("fade_shape").map(String::as_str), Some("-31"));
    }

    #[test]
    fn premiere_track_mixer_volume_and_pan_round_trip() {
        use nle_core::{
            AlphaMode, Clip, ConversionOptions, DataLevels, MediaAsset, MediaKind, NleFormat,
            Project, Sequence, SequenceKind, Track, TrackKind,
        };
        use std::collections::BTreeMap;
        let proj = Project {
            name: "TrackMixerTest".into(),
            source_format: NleFormat::PremierePro,
            media_assets: vec![MediaAsset {
                id: "a1".into(),
                name: "voice.wav".into(),
                path: "/tmp/voice.wav".into(),
                proxy_path: None,
                media_kind: MediaKind::Audio,
                width: 0,
                height: 0,
                frame_rate: Rational::FPS_25,
                duration_frames: 250,
                source_tc_frame: 0,
                source_tc_string: "00:00:00:00".into(),
                audio_channels: 2,
                audio_sample_rate: 48000,
                audio_stream_channels: vec![2],
                audio_track_mappings: Vec::new(),
                color_space: None,
                video_codec: None,
                audio_codec: None,
                alpha_mode: AlphaMode::Default,
                data_levels: DataLevels::Auto,
                pixel_aspect_ratio: None,
                rotation_deg: None,
                label_name: None,
                label_preset_index: None,
                mark_in: None,
                mark_out: None,
                markers: Vec::new(),
                metadata: BTreeMap::new(),
                custom_metadata: BTreeMap::new(),
            }],
            sequences: vec![Sequence {
                id: "s1".into(),
                name: "Main".into(),
                kind: SequenceKind::Timeline,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                start_tc_frame: 0,
                duration_frames: 100,
                mark_in: None,
                mark_out: None,
                video_tracks: Vec::new(),
                audio_tracks: vec![Track {
                    index: 1,
                    kind: TrackKind::Audio,
                    name: "A1".into(),
                    audio_channels: 2,
                    volume_db: -6.0,
                    pan: 40.0,
                    clips: vec![Clip {
                        id: "c1".into(),
                        name: "voice.wav".into(),
                        media_id: "a1".into(),
                        media_path: "/tmp/voice.wav".into(),
                        media_kind: MediaKind::Audio,
                        start_frame: 0,
                        end_frame: 100,
                        source_in_frame: 0,
                        source_out_frame: 100,
                        source_fps: Rational::FPS_25,
                        ..Default::default()
                    }],
                    ..Default::default()
                }],
                subtitle_tracks: Vec::new(),
                audio_buses: Vec::new(),
                markers: Vec::new(),
                metadata: BTreeMap::new(),
            }],
            ..Default::default()
        };
        let out = std::env::temp_dir().join(format!(
            "nle_pr_track_mixer_{}.prproj",
            std::process::id()
        ));
        write_prproj_file(&proj, &out, &ConversionOptions::default()).expect("write prproj");
        {
            let gz = std::fs::File::open(&out).expect("open");
            let mut dec = flate2::read::GzDecoder::new(gz);
            let mut xml = String::new();
            std::io::Read::read_to_string(&mut dec, &mut xml).expect("gunzip");
            assert!(
                xml.contains("<CurrentValue>0.300000</CurrentValue>"),
                "pan=+40% R with IsInverted=true must encode 0.300000"
            );
            assert!(xml.contains("<IsInverted>true</IsInverted>"));
        }
        let reread = read_prproj_file(&out).expect("read prproj");
        let _ = std::fs::remove_file(&out);
        let trk = &reread.sequences[0].audio_tracks[0];
        assert!((trk.volume_db - (-6.0)).abs() < 0.05, "got {}", trk.volume_db);
        assert!((trk.pan - 40.0).abs() < 0.5, "got {}", trk.pan);
    }

    #[test]
    fn premiere_mono_track_with_pan_uses_default_pan_processor() {
        use nle_core::{
            AlphaMode, Clip, ConversionOptions, DataLevels, MediaAsset, MediaKind, NleFormat,
            Project, Sequence, SequenceKind, Track, TrackKind,
        };
        use std::collections::BTreeMap;

        let proj = Project {
            name: "MonoPanTest".into(),
            source_format: NleFormat::PremierePro,
            media_assets: vec![MediaAsset {
                id: "m1".into(),
                name: "mono.wav".into(),
                path: "/tmp/mono.wav".into(),
                proxy_path: None,
                media_kind: MediaKind::Audio,
                width: 0,
                height: 0,
                frame_rate: Rational::FPS_25,
                duration_frames: 250,
                source_tc_frame: 0,
                source_tc_string: "00:00:00:00".into(),
                audio_channels: 1,
                audio_sample_rate: 48000,
                audio_stream_channels: vec![1],
                audio_track_mappings: Vec::new(),
                color_space: None,
                video_codec: None,
                audio_codec: None,
                alpha_mode: AlphaMode::Default,
                data_levels: DataLevels::Auto,
                pixel_aspect_ratio: None,
                rotation_deg: None,
                label_name: None,
                label_preset_index: None,
                mark_in: None,
                mark_out: None,
                markers: Vec::new(),
                metadata: BTreeMap::new(),
                custom_metadata: BTreeMap::new(),
            }],
            sequences: vec![Sequence {
                id: "s1".into(),
                name: "Main".into(),
                kind: SequenceKind::Timeline,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                start_tc_frame: 0,
                duration_frames: 100,
                mark_in: None,
                mark_out: None,
                video_tracks: Vec::new(),
                audio_tracks: vec![Track {
                    index: 1,
                    kind: TrackKind::Audio,
                    name: "A1".into(),
                    audio_channels: 1,
                    volume_db: 0.0,
                    pan: -50.0,
                    clips: vec![Clip {
                        id: "c1".into(),
                        name: "mono.wav".into(),
                        media_id: "m1".into(),
                        media_path: "/tmp/mono.wav".into(),
                        media_kind: MediaKind::Audio,
                        start_frame: 0,
                        end_frame: 100,
                        source_in_frame: 0,
                        source_out_frame: 100,
                        source_fps: Rational::FPS_25,
                        ..Default::default()
                    }],
                    ..Default::default()
                }],
                subtitle_tracks: Vec::new(),
                audio_buses: Vec::new(),
                markers: Vec::new(),
                metadata: BTreeMap::new(),
            }],
            ..Default::default()
        };

        let out = std::env::temp_dir().join(format!(
            "nle_pr_mono_pan_{}.prproj",
            std::process::id()
        ));
        write_prproj_file(&proj, &out, &ConversionOptions::default()).expect("write prproj");
        let gz = std::fs::File::open(&out).expect("open");
        let mut dec = flate2::read::GzDecoder::new(gz);
        let mut xml = String::new();
        std::io::Read::read_to_string(&mut dec, &mut xml).expect("gunzip");
        let back = read_prproj_file(&out).expect("read back prproj");
        let _ = std::fs::remove_file(&out);

        assert!(
            !xml.contains("StereoToStereoPanProcessor"),
            "Mono track with pan=-50 must never emit StereoToStereoPanProcessor"
        );
        assert!(xml.contains("MonoToStereoPanProcessor"));
        assert!(
            (back.sequences[0].audio_tracks[0].pan - (-50.0)).abs() < 0.1,
            "Mono track pan=-50 should round-trip via MonoToStereoPanProcessor, got {}",
            back.sequences[0].audio_tracks[0].pan
        );
    }

    #[test]
    fn premiere_track_mixer_pan_inverted_signed_percent_and_keyframes() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8" ?>
<PremiereData Version="3">
  <Project ObjectID="1" Version="45"><RootProjectItem ObjectURef="root"/></Project>
  <RootProjectItem ObjectUID="root"><ProjectItem><Name>MixerPanModes</Name></ProjectItem></RootProjectItem>
  <Sequence ObjectUID="seq-1" ObjectID="2">
    <Name>Main</Name>
    <TrackGroups>
      <TrackGroup Index="0"><Second ObjectRef="10"/></TrackGroup>
    </TrackGroups>
  </Sequence>
  <AudioTrackGroup ObjectID="10">
    <TrackGroup>
      <FrameRate>10160640000</FrameRate>
      <Tracks>
        <Track Index="0" ObjectRef="100"/>
        <Track Index="1" ObjectRef="200"/>
        <Track Index="2" ObjectRef="300"/>
        <Track Index="3" ObjectRef="400"/>
        <Track Index="4" ObjectRef="500"/>
      </Tracks>
    </TrackGroup>
  </AudioTrackGroup>

  <!-- Track 1: StereoToStereoPanProcessor IsInverted=true, 0.25 -> +50% R, Volume via Keyframes -->
  <AudioClipTrack ObjectID="100">
    <AudioTrack>
      <ComponentOwner><Components ObjectRef="110"/></ComponentOwner>
      <Panner ObjectRef="120"/>
    </AudioTrack>
    <ClipTrack><ClipItems><TrackItems/></ClipItems></ClipTrack>
  </AudioClipTrack>
  <AudioComponentChain ObjectID="110"><ComponentChain><Components><Component ObjectRef="111"/></Components></ComponentChain></AudioComponentChain>
  <AudioFader ObjectID="111"><AudioComponent><Component><Params><Param ObjectRef="112"/></Params></Component></AudioComponent></AudioFader>
  <AudioComponentParam ObjectID="112">
    <Name>Volume</Name>
    <StartKeyframe>-91445760000000000,1.0,0,0,0,0,0,0</StartKeyframe>
    <Keyframes>0,0.5,0,0,0,0,0,0;254016000000,0.25,0,0,0,0,0,0;</Keyframes>
  </AudioComponentParam>
  <StereoToStereoPanProcessor ObjectID="120"><PanProcessor><AudioComponent><Component><Params><Param ObjectRef="121"/></Params></Component></AudioComponent></PanProcessor></StereoToStereoPanProcessor>
  <AudioComponentParam ObjectID="121">
    <Name>Balance</Name>
    <IsInverted>true</IsInverted>
    <StartKeyframe>-91445760000000000,0.25,0,0,0,0,0,0</StartKeyframe>
  </AudioComponentParam>

  <!-- Track 2: StereoToStereoPanProcessor IsInverted=true, 0.75 -> -50% L -->
  <AudioClipTrack ObjectID="200">
    <AudioTrack><Panner ObjectRef="220"/></AudioTrack>
    <ClipTrack><ClipItems><TrackItems/></ClipItems></ClipTrack>
  </AudioClipTrack>
  <StereoToStereoPanProcessor ObjectID="220"><PanProcessor><AudioComponent><Component><Params><Param ObjectRef="221"/></Params></Component></AudioComponent></PanProcessor></StereoToStereoPanProcessor>
  <AudioComponentParam ObjectID="221">
    <Name>Balance</Name>
    <IsInverted>true</IsInverted>
    <StartKeyframe>-91445760000000000,0.75,0,0,0,0,0,0</StartKeyframe>
  </AudioComponentParam>

  <!-- Track 3: Signed [-1, 1] centered track pan (0.0 -> 0.0, NOT -100.0) -->
  <AudioClipTrack ObjectID="300">
    <AudioTrack><Panner ObjectRef="320"/></AudioTrack>
    <ClipTrack><ClipItems><TrackItems/></ClipItems></ClipTrack>
  </AudioClipTrack>
  <DefaultPanProcessor ObjectID="320"><PanProcessor><AudioComponent><Component><Params><Param ObjectRef="321"/></Params></Component></AudioComponent></PanProcessor></DefaultPanProcessor>
  <AudioComponentParam ObjectID="321">
    <Name>Pan</Name>
    <LowerBound>-1</LowerBound>
    <UpperBound>1</UpperBound>
    <StartKeyframe>-91445760000000000,0.0,0,0,0,0,0,0</StartKeyframe>
  </AudioComponentParam>

  <!-- Track 4: Percentage [-100, 100] track pan (40.0 -> 40.0, NOT 100.0) -->
  <AudioClipTrack ObjectID="400">
    <AudioTrack><Panner ObjectRef="420"/></AudioTrack>
    <ClipTrack><ClipItems><TrackItems/></ClipItems></ClipTrack>
  </AudioClipTrack>
  <DefaultPanProcessor ObjectID="420"><PanProcessor><AudioComponent><Component><Params><Param ObjectRef="421"/></Params></Component></AudioComponent></PanProcessor></DefaultPanProcessor>
  <AudioComponentParam ObjectID="421">
    <Name>Pan</Name>
    <UnitsString>%</UnitsString>
    <LowerBound>-100</LowerBound>
    <UpperBound>100</UpperBound>
    <StartKeyframe>-91445760000000000,40.0,0,0,0,0,0,0</StartKeyframe>
  </AudioComponentParam>

  <!-- Track 5: StereoToStereoPanProcessor IsInverted=true via Keyframes (0.0 -> +100% R) -->
  <AudioClipTrack ObjectID="500">
    <AudioTrack><Panner ObjectRef="520"/></AudioTrack>
    <ClipTrack><ClipItems><TrackItems/></ClipItems></ClipTrack>
  </AudioClipTrack>
  <StereoToStereoPanProcessor ObjectID="520"><PanProcessor><AudioComponent><Component><Params><Param ObjectRef="521"/></Params></Component></AudioComponent></PanProcessor></StereoToStereoPanProcessor>
  <AudioComponentParam ObjectID="521">
    <Name>Balance</Name>
    <IsInverted>true</IsInverted>
    <StartKeyframe>-91445760000000000,0.5,0,0,0,0,0,0</StartKeyframe>
    <Keyframes>0,0.0,0,0,0,0,0,0;254016000000,1.0,0,0,0,0,0,0;</Keyframes>
  </AudioComponentParam>
</PremiereData>"#;

        let path = std::env::temp_dir().join(format!(
            "nle_pr_track_pan_modes_{}.prproj",
            std::process::id()
        ));
        std::fs::write(&path, xml).unwrap();
        let proj = read_prproj_file(&path).expect("read prproj");
        let _ = std::fs::remove_file(&path);

        let tracks = &proj.sequences[0].audio_tracks;
        assert_eq!(tracks.len(), 5);
        // Track 1: 0.25 inverted -> +50% R; Keyframes Volume 0.5 -> ~ -6.02 dB
        assert!((tracks[0].pan - 50.0).abs() < 1e-3, "got {}", tracks[0].pan);
        assert!(
            (tracks[0].volume_db - (-6.0206)).abs() < 0.05,
            "got {}",
            tracks[0].volume_db
        );
        // Track 2: 0.75 inverted -> -50% L
        assert!((tracks[1].pan - (-50.0)).abs() < 1e-3, "got {}", tracks[1].pan);
        // Track 3: signed [-1, 1] 0.0 -> 0.0 center (not -100)
        assert!(tracks[2].pan.abs() < 1e-3, "got {}", tracks[2].pan);
        // Track 4: percent 40.0 -> 40.0 (not 100)
        assert!((tracks[3].pan - 40.0).abs() < 1e-3, "got {}", tracks[3].pan);
        // Track 5: Keyframes 0.0 inverted -> +100% R
        assert!((tracks[4].pan - 100.0).abs() < 1e-3, "got {}", tracks[4].pan);
    }

    #[test]
    fn premiere_roundtrips_edge_titles_adj_crop_mono_on_stereo_and_remap_kfs() {
        use nle_core::*;
        use std::collections::BTreeMap;
        let fps = Rational::FPS_25;
        let mut proj = Project {
            name: "Premiere_Fixes".into(),
            source_format: NleFormat::PremierePro,
            media_assets: vec![
                MediaAsset {
                    id: "vid-1".into(),
                    name: "vid.mov".into(),
                    path: "/media/vid.mov".into(),
                    proxy_path: None,
                    audio_stream_channels: Vec::new(),
                    audio_track_mappings: Vec::new(),
                    media_kind: MediaKind::Video,
                    frame_rate: fps,
                    width: 1080,
                    height: 1920,
                    duration_frames: 500,
                    source_tc_frame: 0,
                    source_tc_string: "00:00:00:00".into(),
                    audio_channels: 2,
                    audio_sample_rate: 48_000,
                    color_space: None,
                    video_codec: None,
                    audio_codec: None,
                    alpha_mode: AlphaMode::Default,
                    data_levels: DataLevels::Auto,
                    pixel_aspect_ratio: None,
                    rotation_deg: None,
                    label_name: None,
                    label_preset_index: None,
                    mark_in: None,
                    mark_out: None,
                    markers: Vec::new(),
                    metadata: BTreeMap::new(),
                    custom_metadata: BTreeMap::new(),
                },
                MediaAsset {
                    id: "mono-1".into(),
                    name: "voice.wav".into(),
                    path: "/media/voice.wav".into(),
                    proxy_path: None,
                    audio_stream_channels: Vec::new(),
                    audio_track_mappings: Vec::new(),
                    media_kind: MediaKind::Audio,
                    frame_rate: fps,
                    width: 0,
                    height: 0,
                    duration_frames: 250,
                    source_tc_frame: 0,
                    source_tc_string: "00:00:00:00".into(),
                    audio_channels: 1,
                    audio_sample_rate: 48_000,
                    color_space: None,
                    video_codec: None,
                    audio_codec: None,
                    alpha_mode: AlphaMode::Default,
                    data_levels: DataLevels::Auto,
                    pixel_aspect_ratio: None,
                    rotation_deg: None,
                    label_name: None,
                    label_preset_index: None,
                    mark_in: None,
                    mark_out: None,
                    markers: Vec::new(),
                    metadata: BTreeMap::new(),
                    custom_metadata: BTreeMap::new(),
                },
            ],
            sequences: vec![Sequence {
                id: "seq-1".into(),
                name: "Vertical_Test".into(),
                kind: SequenceKind::Timeline,
                width: 1080,
                height: 1920,
                frame_rate: fps,
                duration_frames: 200,
                start_tc_frame: 0,
                mark_in: None,
                mark_out: None,
                video_tracks: vec![
                    Track {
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
                        clips: vec![Clip {
                            id: "clip-ramp".into(),
                            name: "RampClip".into(),
                            media_id: "vid-1".into(),
                            media_path: "/media/vid.mov".into(),
                            media_kind: MediaKind::Video,
                            source_kind: ClipSourceKind::Media,
                            start_frame: 0,
                            end_frame: 100, // 4.0s
                            source_in_frame: 0,
                            source_out_frame: 200, // 8.0s -> 200% avg speed
                            source_fps: fps,
                            source_width: 1080,
                            source_height: 1920,
                            speed_percent: 200.0,
                            speed_keyframes: vec![
                                SpeedKeyframe::linear(0.0, 0.0),
                                SpeedKeyframe::linear(2.0, 2.0),
                                SpeedKeyframe::linear(4.0, 8.0),
                            ],
                            opacity: 0.0,
                            opacity_keyframes: vec![
                                ScalarKeyframe {
                                    time_sec: 0.0,
                                    value: 0.0,
                                    interpolation: Default::default(),
                                },
                                ScalarKeyframe {
                                    time_sec: 4.0,
                                    value: 100.0,
                                    interpolation: Default::default(),
                                },
                            ],
                            enabled: true,
                            ..Default::default()
                        }],
                        transitions: Vec::new(),
                        markers: Vec::new(),
                    },
                    Track {
                        index: 2,
                        kind: TrackKind::Video,
                        name: "V2".into(),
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
                                id: "title-edge".into(),
                                name: "EdgeTitle".into(),
                                media_kind: MediaKind::Video,
                                source_kind: ClipSourceKind::Title,
                                start_frame: 0,
                                end_frame: 50,
                                source_in_frame: 0,
                                source_out_frame: 50,
                                source_fps: fps,
                                source_width: 1080,
                                source_height: 1920,
                                enabled: true,
                                opacity: 100.0,
                                title_data: Some(TitleData {
                                    text: "Left Edge".into(),
                                    kind: TitleKind::EssentialGraphic,
                                    style: TextStyle {
                                        position_x: Some(0.20),
                                        position_y: Some(0.15),
                                        ..Default::default()
                                    },
                                }),
                                ..Default::default()
                            },
                            Clip {
                                id: "adj-crop".into(),
                                name: "AdjCrop".into(),
                                media_kind: MediaKind::Video,
                                source_kind: ClipSourceKind::AdjustmentLayer,
                                start_frame: 50,
                                end_frame: 100,
                                source_in_frame: 0,
                                source_out_frame: 50,
                                source_fps: fps,
                                source_width: 1080,
                                source_height: 1920,
                                enabled: true,
                                opacity: 100.0,
                                motion: MotionTransform {
                                    crop_left: 12.5,
                                    crop_bottom: 20.0,
                                    ..Default::default()
                                },
                                ..Default::default()
                            },
                        ],
                        transitions: Vec::new(),
                        markers: Vec::new(),
                    },
                ],
                audio_tracks: vec![Track {
                    index: 1,
                    kind: TrackKind::Audio,
                    name: "A1".into(),
                    enabled: true,
                    locked: false,
                    muted: false,
                    solo: false,
                    audio_channels: 2, // Stereo track hosting a 1-channel mono WAV
                    output_bus_id: None,
                    extra_output_bus_ids: Vec::new(),
                    send_bus_ids: Vec::new(),
                    volume_db: 0.0,
                    pan: 0.0,
                    clips: vec![Clip {
                        id: "aud-mono".into(),
                        name: "voice.wav".into(),
                        media_id: "mono-1".into(),
                        media_path: "/media/voice.wav".into(),
                        media_kind: MediaKind::Audio,
                        source_kind: ClipSourceKind::Media,
                        start_frame: 0,
                        end_frame: 100,
                        source_in_frame: 0,
                        source_out_frame: 100,
                        source_fps: fps,
                        audio_channel: 1,
                        enabled: true,
                        ..Default::default()
                    }],
                    transitions: Vec::new(),
                    markers: Vec::new(),
                }],
                subtitle_tracks: Vec::new(),
                audio_buses: Vec::new(),
                markers: Vec::new(),
                metadata: BTreeMap::new(),
            }],
            ..Default::default()
        };

        let (xml, _rep) =
            build_prproj_xml(&proj, &ConversionOptions::default()).expect("generate xml");
        // Mono WAV on Stereo track must NOT emit a 2nd SecondaryContentItem (out-of-bounds channel 1)
        let aud_clip_section = xml
            .split("<AudioClipTrackItem")
            .nth(1)
            .and_then(|s| s.split("</AudioClipTrackItem>").next())
            .expect("AudioClipTrackItem present");
        assert!(
            !aud_clip_section.contains("<SecondaryContentItem Index=\"1\""),
            "1-channel mono asset should not emit out-of-bounds SecondaryContentItem Index=1"
        );
        let rt = parse_prproj_xml(&xml, "Premiere_Fixes").expect("parse generated xml");
        let seq = &rt.sequences[0];

        // 1. Time-remapped clip keeps full 4.0s opacity fade (not squashed to 2.0s by 200% avg speed)
        let ramp_clip = &seq.video_tracks[0].clips[0];
        assert_eq!(ramp_clip.opacity_keyframes.len(), 2);
        assert!(
            (ramp_clip.opacity_keyframes[1].time_sec - 4.0).abs() < 0.05,
            "expected opacity keyframe at 4.0s, got {}",
            ramp_clip.opacity_keyframes[1].time_sec
        );

        // 2. Vertical sequence left-edge title preserves (0.20, 0.15) without clamping to box origin 0.0
        let title_clip = &seq.video_tracks[1].clips[0];
        let st = &title_clip.title_data.as_ref().expect("title_data").style;
        assert!(
            (st.position_x.unwrap() - 0.20).abs() < 0.01,
            "expected title x=0.20, got {:?}",
            st.position_x
        );
        assert!(
            (st.position_y.unwrap() - 0.15).abs() < 0.01,
            "expected title y=0.15, got {:?}",
            st.position_y
        );

        // 3. Adjustment Layer crop round-trips via AE.ADBE AECrop
        let adj_clip = &seq.video_tracks[1].clips[1];
        assert!((adj_clip.motion.crop_left - 12.5).abs() < 0.05);
        assert!((adj_clip.motion.crop_bottom - 20.0).abs() < 0.05);
        let _ = &mut proj;
    }

    #[test]
    fn premiere_audio_rate_crop_softness_ellipse_rotation_freeze_and_channel_routing() {
        use nle_core::*;
        use std::collections::BTreeMap;
        // 1. Standalone audio clip in 25fps sequence keeps source_fps=25 and sample_rate from MediaFrameRate
        let sample_xml = sample_prproj_xml();
        let parsed = parse_prproj_xml(&sample_xml, "Sample_AudioRate").expect("parse sample");
        let audio_clip = parsed.sequences[0]
            .audio_tracks
            .iter()
            .flat_map(|t| t.clips.iter())
            .find(|c| c.name.contains("Dialogue_Lav"))
            .expect("Dialogue_Lav audio clip");
        assert_eq!(
            audio_clip.source_fps, parsed.sequences[0].frame_rate,
            "standalone audio clip should keep sequence fps rather than defaulting to 30fps"
        );
        let audio_asset = parsed
            .media_assets
            .iter()
            .find(|a| a.path.contains("Dialogue_Lav"))
            .expect("Dialogue_Lav asset");
        assert_eq!(audio_asset.audio_sample_rate, 48_000);

        // 2. Roundtrip inward negative crop_softness, rotated Ellipse mask, freeze frame,
        //    Windows/POSIX mismatched path casing, and explicit audio_source_channels [(1,2),(1,1)]
        let fps = Rational::FPS_25;
        let proj = Project {
            name: "PremiereReviewFixes".into(),
            source_format: NleFormat::PremierePro,
            media_assets: vec![MediaAsset {
                id: "m1".into(),
                name: "ClipA.mov".into(),
                path: "C:\\Media\\ClipA.mov".into(),
                proxy_path: None,
                audio_stream_channels: vec![2],
                audio_track_mappings: Vec::new(),
                media_kind: MediaKind::Video,
                width: 1920,
                height: 1080,
                frame_rate: fps,
                duration_frames: 250,
                source_tc_frame: 0,
                source_tc_string: "00:00:00:00".into(),
                audio_channels: 2,
                audio_sample_rate: 48_000,
                color_space: None,
                video_codec: None,
                audio_codec: None,
                alpha_mode: AlphaMode::Default,
                data_levels: DataLevels::Auto,
                pixel_aspect_ratio: None,
                rotation_deg: None,
                label_name: None,
                label_preset_index: None,
                mark_in: None,
                mark_out: None,
                markers: Vec::new(),
                metadata: BTreeMap::new(),
                custom_metadata: BTreeMap::new(),
            }],
            sequences: vec![Sequence {
                id: "s1".into(),
                name: "Main".into(),
                kind: SequenceKind::Timeline,
                width: 1920,
                height: 1080,
                frame_rate: fps,
                duration_frames: 100,
                start_tc_frame: 0,
                mark_in: None,
                mark_out: None,
                video_tracks: vec![Track {
                    index: 1,
                    name: "V1".into(),
                    kind: TrackKind::Video,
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
                            id: "adj".into(),
                            name: "AdjCrop".into(),
                            source_kind: ClipSourceKind::AdjustmentLayer,
                            start_frame: 0,
                            end_frame: 50,
                            source_in_frame: 0,
                            source_out_frame: 50,
                            source_fps: fps,
                            motion: MotionTransform {
                                crop_left: 10.0,
                                crop_softness: -25.0,
                                ..Default::default()
                            },
                            ..Default::default()
                        },
                        Clip {
                            id: "freeze-mask".into(),
                            name: "FreezeMasked".into(),
                            media_path: "c:/media/clipa.mov".into(),
                            start_frame: 50,
                            end_frame: 100,
                            source_in_frame: 25,
                            source_out_frame: 26,
                            start_ticks: None,
                            end_ticks: None,
                            source_in_ticks: Some(fps.frames_to_adobe_ticks(25)),
                            source_out_ticks: Some(fps.frames_to_adobe_ticks(25) + 1),
                            source_fps: fps,
                            speed_percent: 0.0,
                            effects: vec![EffectInstance {
                                id: "blur".into(),
                                match_name: "AE.ADBE Gaussian Blur 2".into(),
                                display_name: "Gaussian Blur".into(),
                                category: EffectCategory::Blur,
                                media_kind: TrackKind::Video,
                                enabled: true,
                                is_intrinsic: false,
                                is_animated: false,
                                parameters: Vec::new(),
                                masks: vec![MaskLayer {
                                    name: "RotEllipse".into(),
                                    blend_mode: MaskBlendMode::Add,
                                    inverted: false,
                                    enabled: true,
                                    opacity: 100.0,
                                    feather: 0.0,
                                    expansion: 0.0,
                                    geometry: MaskGeometry::Ellipse {
                                        center_x: 0.5,
                                        center_y: 0.5,
                                        radius_x: 0.25,
                                        radius_y: 0.15,
                                        rotation_deg: 35.0,
                                    },
                                    keyframes: Vec::new(),
                                }],
                            }],
                            ..Default::default()
                        },
                    ],
                    transitions: Vec::new(),
                    markers: Vec::new(),
                }],
                audio_tracks: vec![Track {
                    index: 1,
                    name: "A1".into(),
                    kind: TrackKind::Audio,
                    enabled: true,
                    locked: false,
                    muted: false,
                    solo: false,
                    audio_channels: 2,
                    output_bus_id: None,
                    extra_output_bus_ids: Vec::new(),
                    send_bus_ids: Vec::new(),
                    volume_db: 0.0,
                    pan: 0.0,
                    clips: vec![Clip {
                        id: "aud-swapped".into(),
                        name: "ClipA.mov".into(),
                        media_id: "m1".into(),
                        media_path: "c:/media/clipa.mov".into(),
                        media_kind: MediaKind::Audio,
                        start_frame: 0,
                        end_frame: 50,
                        source_in_frame: 0,
                        source_out_frame: 50,
                        source_fps: fps,
                        audio_channel: 0,
                        audio_source_channels: vec![(1, 2), (1, 1)],
                        ..Default::default()
                    }],
                    transitions: Vec::new(),
                    markers: Vec::new(),
                }],
                subtitle_tracks: Vec::new(),
                audio_buses: Vec::new(),
                markers: Vec::new(),
                metadata: BTreeMap::new(),
            }],
            ..Default::default()
        };

        let (xml, _rep) =
            build_prproj_xml(&proj, &ConversionOptions::default()).expect("build prproj");
        // Normalized path keys must not synthesize a duplicate stub MediaAsset
        assert_eq!(
            xml.matches("<FilePath>C:\\Media\\ClipA.mov</FilePath>").count()
                + xml.matches("<FilePath>c:/media/clipa.mov</FilePath>").count(),
            1,
            "expected only 1 Media FilePath for ClipA (no duplicate stub for mixed-slash/case path)"
        );
        // Freeze frame must emit OutPoint = InPoint + round(dur_ticks * 0.005), not InPoint + 1
        let expected_in = fps.frames_to_adobe_ticks(25);
        let expected_span =
            ((fps.frames_to_adobe_ticks(50) as f64) * 0.005).round() as i64;
        assert!(
            xml.contains(&format!("<OutPoint>{}</OutPoint>", expected_in + expected_span)),
            "freeze frame should compute OutPoint from 0.005 playback speed span"
        );
        // Swapped stereo audio_source_channels [(1,2), (1,1)] must emit SecondaryContent channels 1 then 0
        let rt = parse_prproj_xml(&xml, "RT").expect("parse prproj");
        let rt_adj = &rt.sequences[0].video_tracks[0].clips[0];
        assert!(
            (rt_adj.motion.crop_softness - (-25.0)).abs() < 0.05,
            "expected inward crop_softness -25.0, got {}",
            rt_adj.motion.crop_softness
        );
        let rt_mask = &rt.sequences[0].video_tracks[0].clips[1].effects[0].masks[0];
        match rt_mask.geometry {
            MaskGeometry::Ellipse { rotation_deg, .. } => {
                assert!(
                    (rotation_deg - 35.0).abs() < 0.5,
                    "expected ellipse rotation_deg ~35.0, got {rotation_deg}"
                );
            }
            ref other => panic!("expected Ellipse geometry, got {other:?}"),
        }
        let rt_aud = &rt.sequences[0].audio_tracks[0].clips[0];
        assert_eq!(
            rt_aud.audio_source_channels,
            vec![(1, 2), (1, 1)],
            "explicit swapped stereo channels should roundtrip"
        );
    }

    #[test]
    fn writer_deduplicates_seq_bin_submix_ids_preserves_effective_ch_and_skips_synthetic_time_remap()
    {
        use nle_core::*;
        use std::collections::BTreeMap;
        let fps = Rational::FPS_25;
        let asset = MediaAsset {
            id: "m-mono-src".into(),
            name: "Audio.wav".into(),
            path: "/media/Audio.wav".into(),
            proxy_path: None,
            media_kind: MediaKind::Audio,
            width: 0,
            height: 0,
            frame_rate: fps,
            duration_frames: 100,
            source_tc_frame: 0,
            source_tc_string: "00:00:00:00".into(),
            audio_channels: 1, // reports 1, but placed clip requests channel 2
            audio_sample_rate: 48_000,
            audio_stream_channels: Vec::new(),
            audio_track_mappings: Vec::new(),
            color_space: None,
            video_codec: None,
            audio_codec: None,
            alpha_mode: AlphaMode::Default,
            data_levels: DataLevels::Auto,
            pixel_aspect_ratio: None,
            rotation_deg: None,
            label_name: None,
            label_preset_index: None,
            mark_in: None,
            mark_out: None,
            markers: Vec::new(),
            metadata: BTreeMap::new(),
            custom_metadata: BTreeMap::new(),
        };

        let synth_title = Clip {
            id: "t1".into(),
            name: "Adjustment".into(),
            source_kind: ClipSourceKind::AdjustmentLayer,
            media_kind: MediaKind::Video,
            start_frame: 0,
            end_frame: 50,
            source_in_frame: 0,
            source_out_frame: 50,
            source_fps: fps,
            speed_keyframes: vec![
                SpeedKeyframe {
                    timeline_sec: 0.0,
                    source_sec: 0.0,
                    ease_in_sec: 0.0,
                    ease_out_sec: 0.0,
                },
                SpeedKeyframe {
                    timeline_sec: 1.0,
                    source_sec: 0.5,
                    ease_in_sec: 0.0,
                    ease_out_sec: 0.0,
                },
                SpeedKeyframe {
                    timeline_sec: 2.0,
                    source_sec: 2.0,
                    ease_in_sec: 0.0,
                    ease_out_sec: 0.0,
                },
            ],
            ..Default::default()
        };

        let seq1 = Sequence {
            id: "dup-seq".into(),
            name: "Seq One".into(),
            kind: SequenceKind::Timeline,
            width: 1920,
            height: 1080,
            frame_rate: fps,
            duration_frames: 50,
            start_tc_frame: 0,
            mark_in: None,
            mark_out: None,
            video_tracks: vec![Track {
                index: 1,
                name: "V1".into(),
                kind: TrackKind::Video,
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
                clips: vec![synth_title],
                transitions: Vec::new(),
                markers: Vec::new(),
            }],
            audio_tracks: vec![Track {
                index: 1,
                name: "A1".into(),
                kind: TrackKind::Audio,
                enabled: true,
                locked: false,
                muted: false,
                solo: false,
                audio_channels: 2,
                output_bus_id: Some("submix-a".into()),
                extra_output_bus_ids: Vec::new(),
                send_bus_ids: Vec::new(),
                volume_db: 0.0,
                pan: 0.0,
                clips: vec![Clip {
                    id: "c-aud".into(),
                    name: "Audio.wav".into(),
                    media_id: "m-mono-src".into(),
                    media_path: "/media/Audio.wav".into(),
                    media_kind: MediaKind::Audio,
                    start_frame: 0,
                    end_frame: 50,
                    source_in_frame: 0,
                    source_out_frame: 50,
                    source_fps: fps,
                    audio_channel: 2,
                    ..Default::default()
                }],
                transitions: Vec::new(),
                markers: Vec::new(),
            }],
            subtitle_tracks: Vec::new(),
            audio_buses: vec![
                // Non-main bus with parent_bus_id=None BEFORE actual main bus, plus duplicate submix ID
                AudioBus {
                    id: "submix-a".into(),
                    name: "SFX Submix".into(),
                    channels: 2,
                    is_main: false,
                    parent_bus_id: None,
                },
                AudioBus {
                    id: "submix-a".into(),
                    name: "SFX Submix Dup".into(),
                    channels: 2,
                    is_main: false,
                    parent_bus_id: None,
                },
                AudioBus {
                    id: "main-bus".into(),
                    name: "Master".into(),
                    channels: 2,
                    is_main: true,
                    parent_bus_id: None,
                },
            ],
            markers: Vec::new(),
            metadata: BTreeMap::new(),
        };
        let mut seq2 = seq1.clone();
        seq2.name = "Seq Two".into();
        seq2.video_tracks[0].clips.clear();
        seq2.audio_tracks[0].clips.clear();

        let proj = Project {
            name: "DupAndEdge".into(),
            media_assets: vec![asset],
            sequences: vec![seq1, seq2],
            bins: vec![
                ProjectBin {
                    id: "550e8400-e29b-41d4-a716-446655440000".into(),
                    name: "BinLower".into(),
                    parent_id: None,
                    media_paths: Vec::new(),
                    sequence_ids: Vec::new(),
                    label_name: None,
                    label_preset_index: None,
                    metadata: BTreeMap::new(),
                    custom_metadata: BTreeMap::new(),
                },
                ProjectBin {
                    id: "550E8400-E29B-41D4-A716-446655440000".into(),
                    name: "BinUpper".into(),
                    parent_id: None,
                    media_paths: Vec::new(),
                    sequence_ids: Vec::new(),
                    label_name: None,
                    label_preset_index: None,
                    metadata: BTreeMap::new(),
                    custom_metadata: BTreeMap::new(),
                },
            ],
            ..Default::default()
        };

        let (xml, rep) =
            build_prproj_xml(&proj, &ConversionOptions::default()).expect("build prproj");
        // Synthetic title must not emit orphaned TimeRemapping or SPEED_RAMP_NATIVE
        assert!(!xml.contains("<TimeRemapping "));
        assert!(!rep.messages.iter().any(|m| m.code == "SPEED_RAMP_NATIVE"));

        // Every ObjectID and ObjectUID in the generated XML must be unique
        let doc = roxmltree::Document::parse(&xml).expect("valid xml");
        let mut seen_ids = std::collections::HashSet::new();
        let mut seen_uids = std::collections::HashSet::new();
        for node in doc.descendants().filter(|n| n.is_element()) {
            if let Some(id) = node.attribute("ObjectID") {
                assert!(seen_ids.insert(id), "duplicate ObjectID {id}");
            }
            if let Some(uid) = node.attribute("ObjectUID") {
                assert!(seen_uids.insert(uid), "duplicate ObjectUID {uid}");
            }
        }

        // Round-trip: both duplicate-ID sequences exist, main bus is Master, submix is SFX Submix (deduplicated)
        let rt = parse_prproj_xml(&xml, "RT").expect("parse prproj");
        assert_eq!(rt.sequences.len(), 2);
        assert_eq!(
            rt.media_assets
                .iter()
                .find(|a| a.path == "/media/Audio.wav")
                .expect("audio asset")
                .audio_channels,
            2
        );
        let submix_names: Vec<&str> = rt.sequences[0]
            .audio_buses
            .iter()
            .filter(|b| !b.is_main)
            .map(|b| b.name.as_str())
            .collect();
        assert_eq!(submix_names, vec!["SFX Submix"]);
    }

    #[test]
    fn roundtrips_premiere_logging_bool_columns_typed_custom_schema_bins_and_media_only() {
        use nle_core::{
            AlphaMode, ConversionOptions, CustomMetadataType, DataLevels, MediaAsset, MediaKind,
            NleFormat, Project, ProjectBin, Rational,
        };
        use std::collections::BTreeMap;

        // Verify Premiere tag escape / unescape & Adobe localized label unwrapping helpers directly
        assert_eq!(
            escape_premiere_prop_tag("Custom_Integer_Property"),
            "Custom_95_Integer_95_Property"
        );
        assert_eq!(
            unescape_premiere_prop_tag("Custom_95_Integer_95_Property"),
            "Custom_Integer_Property"
        );
        assert_eq!(escape_premiere_prop_tag("External.Item.Id"), "External.Item.Id");
        assert_eq!(
            unwrap_adobe_localized_label(
                "$$$/custom_xmp_schemas/Premiere20Project20Metadata/property_name/Custom20Text20Property=Custom Text Property"
            ),
            "Custom Text Property"
        );

        let proj = Project {
            name: "MediaOnlyMeta".into(),
            source_format: NleFormat::PremierePro,
            bins: vec![ProjectBin {
                id: "b1".into(),
                name: "Dailies".into(),
                parent_id: None,
                media_paths: vec!["/Media/Shot01.mov".into()],
                sequence_ids: Vec::new(),
                label_name: Some("BE.Prefs.LabelColors.4".into()),
                label_preset_index: Some(4),
                metadata: BTreeMap::from([("Hide".into(), "true".into())]),
                custom_metadata: BTreeMap::from([
                    ("Custom_Text_Property".into(), "Testing".into()),
                    ("Custom_Integer_Property".into(), "20".into()),
                ]),
            }],
            media_assets: vec![MediaAsset {
                id: "m1".into(),
                name: "Shot01.mov".into(),
                path: "/Media/Shot01.mov".into(),
                proxy_path: None,
                media_kind: MediaKind::Video,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                duration_frames: 250,
                source_tc_frame: 0,
                source_tc_string: "00:00:00:00".into(),
                audio_channels: 2,
                audio_sample_rate: 48_000,
                audio_stream_channels: Vec::new(),
                audio_track_mappings: Vec::new(),
                color_space: None,
                video_codec: None,
                audio_codec: None,
                alpha_mode: AlphaMode::Default,
                data_levels: DataLevels::Auto,
                pixel_aspect_ratio: None,
                rotation_deg: None,
                label_name: Some("BE.Prefs.LabelColors.9".into()),
                label_preset_index: Some(9),
                mark_in: None,
                mark_out: None,
                markers: Vec::new(),
                metadata: BTreeMap::from([
                    ("Description".into(), "Hero exterior".into()),
                    ("Log Note".into(), "Slight wind noise".into()),
                    ("Scene".into(), "16".into()),
                    ("Shot".into(), "5".into()),
                    ("Good Take".into(), "true".into()),
                    ("Hide".into(), "true".into()),
                    ("Language".into(), "nb-no".into()),
                ]),
                custom_metadata: BTreeMap::from([
                    ("Custom_Text_Property".into(), "Custom text here".into()),
                    ("Custom_Integer_Property".into(), "17".into()),
                    ("Custom_Real_Property".into(), "0.34".into()),
                    ("Custom_Boolean_Property".into(), "true".into()),
                ]),
            }],
            sequences: Vec::new(), // 0-sequence media-only logging project
            custom_metadata_schema: BTreeMap::from([
                ("Custom_Text_Property".into(), "Custom Text Property".into()),
                (
                    "Custom_Integer_Property".into(),
                    "Custom Integer Property".into(),
                ),
                ("Custom_Real_Property".into(), "Custom Real Property".into()),
                (
                    "Custom_Boolean_Property".into(),
                    "Custom Boolean Property".into(),
                ),
            ]),
            custom_metadata_types: BTreeMap::from([
                (
                    "Custom_Integer_Property".into(),
                    CustomMetadataType::Integer,
                ),
                ("Custom_Real_Property".into(), CustomMetadataType::Real),
                (
                    "Custom_Boolean_Property".into(),
                    CustomMetadataType::Boolean,
                ),
            ]),
            ..Project::default()
        };

        let opts = ConversionOptions {
            target_format: NleFormat::PremierePro,
            ..Default::default()
        };
        let (xml, rep) = build_prproj_xml(&proj, &opts).expect("build media-only prproj");
        assert_eq!(rep.sequences_converted, 0);
        assert!(xml.contains("<ShotTake>5</ShotTake>"));
        assert!(xml.contains("<Scene>16</Scene>"));
        assert!(xml.contains("<LogNote>Slight wind noise</LogNote>"));
        assert!(xml.contains("<Column.PropertyBool.Good>true</Column.PropertyBool.Good>"));
        assert!(xml.contains("<Column.PropertyBool.Hide>true</Column.PropertyBool.Hide>"));
        assert!(xml.contains("<Custom_95_Integer_95_Property>17</Custom_95_Integer_95_Property>"));
        assert!(xml.contains("type=&quot;integer&quot;"));
        assert!(xml.contains("type=&quot;real&quot;"));
        assert!(xml.contains("type=&quot;boolean&quot;"));

        let rt = parse_prproj_xml(&xml, "RT").expect("parse media-only prproj");
        assert_eq!(
            rt.custom_metadata_types.get("Custom_Integer_Property"),
            Some(&CustomMetadataType::Integer)
        );
        assert_eq!(
            rt.custom_metadata_types.get("Custom_Real_Property"),
            Some(&CustomMetadataType::Real)
        );
        assert_eq!(
            rt.custom_metadata_types.get("Custom_Boolean_Property"),
            Some(&CustomMetadataType::Boolean)
        );
        let rt_bin = rt.bins.iter().find(|b| b.name == "Dailies").expect("bin");
        assert_eq!(rt_bin.label_preset_index, Some(4));
        assert_eq!(rt_bin.metadata.get("Hide").map(String::as_str), Some("true"));
        assert_eq!(
            rt_bin
                .custom_metadata
                .get("Custom_Integer_Property")
                .map(String::as_str),
            Some("20")
        );
        let rt_asset = rt
            .media_assets
            .iter()
            .find(|a| a.path == "/Media/Shot01.mov")
            .expect("asset");
        assert_eq!(rt_asset.label_preset_index, Some(9));
        assert_eq!(
            rt_asset.metadata.get("Description").map(String::as_str),
            Some("Hero exterior")
        );
        assert_eq!(
            rt_asset.metadata.get("Log Note").map(String::as_str),
            Some("Slight wind noise")
        );
        assert_eq!(rt_asset.metadata.get("Scene").map(String::as_str), Some("16"));
        assert_eq!(rt_asset.metadata.get("Shot").map(String::as_str), Some("5"));
        assert_eq!(
            rt_asset.metadata.get("Good Take").map(String::as_str),
            Some("true")
        );
        assert_eq!(
            rt_asset.metadata.get("Hide").map(String::as_str),
            Some("true")
        );
        assert_eq!(
            rt_asset.metadata.get("Language").map(String::as_str),
            Some("nb-no")
        );
        assert_eq!(
            rt_asset
                .custom_metadata
                .get("Custom_Real_Property")
                .map(String::as_str),
            Some("0.34")
        );
    }

    #[test]
    fn roundtrips_premiere_source_clip_markers_abgr_colors_types_and_mark_in_out() {
        use nle_core::{
            AlphaMode, ConversionOptions, DataLevels, Marker, MarkerScope, MarkerType, MediaAsset,
            MediaKind, NleFormat, Project, Rational,
        };
        use std::collections::BTreeMap;

        let proj = Project {
            name: "PremiereSourceMarkers".into(),
            source_format: NleFormat::PremierePro,
            media_assets: vec![MediaAsset {
                id: "m-sm-1".into(),
                name: "MasterShot.mov".into(),
                path: "/Media/MasterShot.mov".into(),
                proxy_path: None,
                media_kind: MediaKind::Video,
                width: 1920,
                height: 1080,
                frame_rate: Rational::FPS_25,
                duration_frames: 1500,
                source_tc_frame: 90_000,
                source_tc_string: "01:00:00:00".into(),
                audio_channels: 2,
                audio_sample_rate: 48_000,
                audio_stream_channels: vec![2],
                audio_track_mappings: Vec::new(),
                color_space: None,
                video_codec: None,
                audio_codec: None,
                alpha_mode: AlphaMode::Default,
                data_levels: DataLevels::Auto,
                pixel_aspect_ratio: None,
                rotation_deg: None,
                label_name: None,
                label_preset_index: None,
                mark_in: Some(93),
                mark_out: Some(320),
                markers: vec![
                    Marker {
                        frame: 100,
                        duration_frames: 1,
                        name: "Chapter Point".into(),
                        comment: "Act 1".into(),
                        color: "Orange".into(),
                        scope: MarkerScope::Clip,
                        marker_type: MarkerType::Chapter,
                        ..Default::default()
                    },
                    Marker {
                        frame: 200,
                        duration_frames: 75,
                        name: "Default Green".into(),
                        comment: String::new(),
                        color: "Green".into(),
                        scope: MarkerScope::Clip,
                        ..Default::default()
                    },
                    Marker {
                        frame: 300,
                        duration_frames: 1,
                        name: "Web Link".into(),
                        comment: String::new(),
                        color: "Red".into(),
                        scope: MarkerScope::Clip,
                        marker_type: MarkerType::WebLink,
                        extra: BTreeMap::from([
                            ("location".into(), "https://example.com".into()),
                            ("target".into(), "_blank".into()),
                        ]),
                        ..Default::default()
                    },
                    Marker {
                        frame: 400,
                        duration_frames: 1,
                        name: "Cue Nav".into(),
                        comment: "Cue note".into(),
                        color: "Blue".into(),
                        scope: MarkerScope::Clip,
                        marker_type: MarkerType::CuePoint,
                        extra: BTreeMap::from([
                            ("cue_point_type".into(), "Navigation".into()),
                            ("cue:ParamA".into(), "ValueA".into()),
                        ]),
                        ..Default::default()
                    },
                ],
                metadata: BTreeMap::new(),
                custom_metadata: BTreeMap::new(),
            }],
            sequences: Vec::new(),
            ..Default::default()
        };

        let opts = ConversionOptions {
            target_format: NleFormat::PremierePro,
            include_unused_media: true,
            include_markers: true,
            ..Default::default()
        };
        let (xml, _rep) = build_prproj_xml(&proj, &opts).expect("build prproj");
        // Verify real Premiere Pro 2026 ABGR integers (Red=4281740498, Blue=4294741314, Orange=4280578025)
        assert!(xml.contains("4281740498"), "Red ABGR missing");
        assert!(xml.contains("4294741314"), "Blue ABGR missing");
        assert!(xml.contains("4280578025"), "Orange ABGR missing");

        let rt = parse_prproj_xml(&xml, "RT").expect("parse prproj");
        let a = rt
            .media_assets
            .iter()
            .find(|a| a.path == "/Media/MasterShot.mov")
            .expect("asset");
        assert_eq!(a.mark_in, Some(93));
        assert_eq!(a.mark_out, Some(320));
        assert_eq!(a.markers.len(), 4);
        assert_eq!(a.markers[0].marker_type, MarkerType::Chapter);
        assert_eq!(a.markers[0].color, "Orange");
        assert_eq!(a.markers[1].color, "Green");
        assert_eq!(a.markers[1].duration_frames, 75);
        assert_eq!(a.markers[2].marker_type, MarkerType::WebLink);
        assert_eq!(a.markers[2].color, "Red");
        assert_eq!(
            a.markers[2].extra.get("location").map(String::as_str),
            Some("https://example.com")
        );
        assert_eq!(a.markers[3].marker_type, MarkerType::CuePoint);
        assert_eq!(a.markers[3].color, "Blue");
        assert_eq!(
            a.markers[3].extra.get("cue_point_type").map(String::as_str),
            Some("Navigation")
        );
        assert_eq!(
            a.markers[3].extra.get("cue:ParamA").map(String::as_str),
            Some("ValueA")
        );
    }

    #[test]
    fn writes_overridden_par_for_sd_pal_widescreen_and_resolves_proxy_filename_cpi() {
        use nle_core::{ConversionOptions, MediaAsset, MediaKind, NleFormat, Project};
        use std::collections::BTreeMap;

        // 1. Writer emits exact Premiere PAL 16:9 (1024,702) with <IsPAROverridden>true</IsPAROverridden>
        // and <OverriddenPAR>1024,702</OverriddenPAR> so Premiere does not revert to the container's 4:3 PAR.
        let proj = Project {
            name: "SDPalPar".into(),
            source_format: NleFormat::DaVinciResolve,
            media_assets: vec![MediaAsset {
                id: "sd-1".into(),
                name: "Archive Interview SD".into(),
                path: "/Media/archive_sd_pal.mov".into(),
                proxy_path: None,
                audio_stream_channels: Vec::new(),
                audio_track_mappings: Vec::new(),
                media_kind: MediaKind::Video,
                width: 720,
                height: 576,
                frame_rate: Rational::FPS_25,
                duration_frames: 1467,
                source_tc_frame: 0,
                source_tc_string: "00:00:00:00".into(),
                audio_channels: 2,
                audio_sample_rate: 48_000,
                color_space: None,
                video_codec: None,
                audio_codec: None,
                alpha_mode: nle_core::AlphaMode::Default,
                data_levels: nle_core::DataLevels::Auto,
                pixel_aspect_ratio: Some(1024.0 / 702.0),
                rotation_deg: None,
                label_name: None,
                label_preset_index: None,
                mark_in: None,
                mark_out: None,
                markers: Vec::new(),
                metadata: BTreeMap::new(),
                custom_metadata: BTreeMap::new(),
            }],
            ..Default::default()
        };
        let opts = ConversionOptions {
            target_format: NleFormat::PremierePro,
            include_unused_media: true,
            ..Default::default()
        };
        let (xml, _) = build_prproj_xml(&proj, &opts).expect("build prproj");
        assert!(xml.contains("<OriginalPAR>1024,702</OriginalPAR>"));
        assert!(xml.contains("<OverriddenPAR>1024,702</OverriddenPAR>"));
        assert!(xml.contains("<IsPAROverridden>true</IsPAROverridden>"));

        let rt = parse_prproj_xml(&xml, "SDPalParRT").expect("parse prproj");
        let rt_par = rt.media_assets[0]
            .pixel_aspect_ratio
            .expect("roundtripped PAR");
        assert!((rt_par - 1024.0 / 702.0).abs() < 1e-4);

        // 2. Reader links <Content><ProxyMedia ObjectURef="..."/> and ignores a ClipProjectItem name
        // that equals the attached proxy filename, preferring <MasterClip><Name>.
        let mam_proxy_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<PremiereData Version="3">
  <Project ObjectRef="1"/>
  <Project ObjectID="1" ClassID="62ad66dd-0dcd-42da-a660-6d8fbde94876" Version="45"><Node Version="1"/></Project>
  <ClipProjectItem ObjectUID="cpi-1">
    <ProjectItem><Name>clip-uuid-proxy-seg0,29.mp4</Name></ProjectItem>
    <MasterClip ObjectURef="mc-1"/>
  </ClipProjectItem>
  <VideoStream ObjectID="vs-full">
    <FrameRect>0,0,720,576</FrameRect>
    <OriginalPAR>768,702</OriginalPAR>
    <IsPAROverridden>true</IsPAROverridden>
    <OverriddenPAR>1024,702</OverriddenPAR>
    <FrameRate>10160640000</FrameRate>
  </VideoStream>
  <VideoStream ObjectID="vs-proxy">
    <FrameRect>0,0,720,576</FrameRect>
    <OriginalPAR>1024,702</OriginalPAR>
    <FrameRate>10160640000</FrameRate>
  </VideoStream>
  <Media ObjectUID="media-full">
    <FilePath>/Media/clip-uuid.mov</FilePath>
    <Title>clip-uuid.mov</Title>
    <VideoStream ObjectRef="vs-full"/>
  </Media>
  <Media ObjectUID="media-proxy">
    <IsProxy>true</IsProxy>
    <FilePath>/Media/clip-uuid-proxy-seg0,29.mp4</FilePath>
    <Title>clip-uuid-proxy-seg0,29.mp4</Title>
    <VideoStream ObjectRef="vs-proxy"/>
  </Media>
  <VideoMediaSource ObjectID="vms-1">
    <MediaSource>
      <Content><ProxyMedia ObjectURef="media-proxy"/></Content>
      <Media ObjectURef="media-full"/>
    </MediaSource>
  </VideoMediaSource>
  <VideoClip ObjectID="vc-1">
    <Clip><Source ObjectRef="vms-1"/><InPoint>0</InPoint><OutPoint>254016000000</OutPoint></Clip>
  </VideoClip>
  <MasterClip ObjectUID="mc-1">
    <Name>Archive Interview SD</Name>
    <Clips><Clip ObjectRef="vc-1"/></Clips>
  </MasterClip>
</PremiereData>"#;
        let parsed = parse_prproj_xml(mam_proxy_xml, "MamProxy").expect("parse mam proxy xml");
        let asset = parsed
            .media_assets
            .iter()
            .find(|a| a.path.ends_with("clip-uuid.mov"))
            .expect("full-res asset");
        assert_eq!(asset.name, "Archive Interview SD");
        assert_eq!(
            asset.proxy_path.as_deref(),
            Some("/Media/clip-uuid-proxy-seg0,29.mp4")
        );
    }

    #[test]
    fn writes_proxy_media_audio_proxies_and_offline_reason_when_full_res_missing() {
        use nle_core::{ConversionOptions, MediaAsset, MediaKind, NleFormat, Project};
        use std::collections::BTreeMap;

        // Create a real temp proxy file on disk while pointing full-res to a non-existent volume.
        let tmp_proxy = std::env::temp_dir().join("nle_test_local_proxy_clip.mp4");
        std::fs::write(&tmp_proxy, b"fake proxy").expect("write temp proxy");
        let tmp_proxy_str = tmp_proxy.to_string_lossy().to_string();

        let proj = Project {
            name: "ProxyAndOffline".into(),
            source_format: NleFormat::DaVinciResolve,
            media_assets: vec![
                MediaAsset {
                    id: "m-offline".into(),
                    name: "CamA_001.MP4".into(),
                    path: "/Volumes/UnmountedShare/Media/cama_001_full.mp4".into(),
                    proxy_path: Some(tmp_proxy_str.clone()),
                    audio_stream_channels: Vec::new(),
                    audio_track_mappings: Vec::new(),
                    media_kind: MediaKind::Video,
                    width: 1920,
                    height: 1080,
                    frame_rate: Rational::FPS_25,
                    duration_frames: 500,
                    source_tc_frame: 0,
                    source_tc_string: "00:00:00:00".into(),
                    audio_channels: 2,
                    audio_sample_rate: 48_000,
                    color_space: None,
                    video_codec: None,
                    audio_codec: None,
                    alpha_mode: nle_core::AlphaMode::Default,
                    data_levels: nle_core::DataLevels::Auto,
                    pixel_aspect_ratio: None,
                    rotation_deg: None,
                    label_name: None,
                    label_preset_index: None,
                    mark_in: None,
                    mark_out: None,
                    markers: Vec::new(),
                    metadata: BTreeMap::new(),
                    custom_metadata: BTreeMap::new(),
                },
                MediaAsset {
                    id: "m-both-missing".into(),
                    name: "RemoteClip.mov".into(),
                    path: "/Volumes/OtherMachine/RemoteClip.mov".into(),
                    proxy_path: Some("/Volumes/OtherMachine/RemoteClip_proxy.mp4".into()),
                    audio_stream_channels: Vec::new(),
                    audio_track_mappings: Vec::new(),
                    media_kind: MediaKind::Video,
                    width: 1920,
                    height: 1080,
                    frame_rate: Rational::FPS_25,
                    duration_frames: 250,
                    source_tc_frame: 0,
                    source_tc_string: "00:00:00:00".into(),
                    audio_channels: 2,
                    audio_sample_rate: 48_000,
                    color_space: None,
                    video_codec: None,
                    audio_codec: None,
                    alpha_mode: nle_core::AlphaMode::Default,
                    data_levels: nle_core::DataLevels::Auto,
                    pixel_aspect_ratio: None,
                    rotation_deg: None,
                    label_name: None,
                    label_preset_index: None,
                    mark_in: None,
                    mark_out: None,
                    markers: Vec::new(),
                    metadata: BTreeMap::new(),
                    custom_metadata: BTreeMap::new(),
                },
            ],
            ..Default::default()
        };

        let opts = ConversionOptions {
            target_format: NleFormat::PremierePro,
            include_unused_media: true,
            ..Default::default()
        };
        let (xml, _) = build_prproj_xml(&proj, &opts).expect("build prproj");
        let _ = std::fs::remove_file(&tmp_proxy);

        // Native proxy tags emitted for both assets
        assert_eq!(xml.matches("<IsProxy>true</IsProxy>").count(), 2);
        assert_eq!(xml.matches("<ProxyMedia ObjectURef=").count(), 6); // 2 video + 4 audio (2ch each)
        assert_eq!(xml.matches("<AudioProxies Version=\"1\">").count(), 2);
        assert_eq!(xml.matches("<AudioProxy ObjectID=").count(), 4);

        // Full-res missing + local proxy on disk => <OfflineReason>1</OfflineReason> and <FilePath> omitted
        assert_eq!(xml.matches("<OfflineReason>1</OfflineReason>").count(), 1);
        assert!(xml.contains("<ActualMediaFilePath>/Volumes/UnmountedShare/Media/cama_001_full.mp4</ActualMediaFilePath>"));
        assert!(!xml.contains("<FilePath>/Volumes/UnmountedShare/Media/cama_001_full.mp4</FilePath>"));
        assert!(xml.contains(&format!("<FilePath>{tmp_proxy_str}</FilePath>")));

        // Neither path exists on disk => keep <FilePath> (no false OfflineReason on cross-machine conversion)
        assert!(xml.contains("<FilePath>/Volumes/OtherMachine/RemoteClip.mov</FilePath>"));

        // Round-trip through reader preserves both full-res paths, proxy paths, and display names
        let rt = parse_prproj_xml(&xml, "ProxyAndOfflineRT").expect("parse prproj");
        assert_eq!(rt.media_assets.len(), 2, "proxy <Media> must not duplicate assets");
        let a1 = rt
            .media_assets
            .iter()
            .find(|a| a.path == "/Volumes/UnmountedShare/Media/cama_001_full.mp4")
            .expect("offline asset");
        assert_eq!(a1.name, "CamA_001.MP4");
        assert_eq!(a1.proxy_path.as_deref(), Some(tmp_proxy_str.as_str()));
        let a2 = rt
            .media_assets
            .iter()
            .find(|a| a.path == "/Volumes/OtherMachine/RemoteClip.mov")
            .expect("remote asset");
        assert_eq!(a2.name, "RemoteClip.mov");
        assert_eq!(
            a2.proxy_path.as_deref(),
            Some("/Volumes/OtherMachine/RemoteClip_proxy.mp4")
        );
    }
}

use crate::*;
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

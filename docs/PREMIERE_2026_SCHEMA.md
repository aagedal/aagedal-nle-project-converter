# Adobe Premiere Pro 2026 Native `.prproj` Schema Reference

Verified directly against live **Adobe Premiere Pro 2026 (`26.5.3`)** using real-footage projects generated via `scripts/premiere/build_premiere_corpus.py`.

---

## 1. Nested Sequences & Multicam Clips

### Nested Sequences
When a sequence is placed onto a parent timeline, the clip's `<Clip><Source>` points to a `<VideoSequenceSource>` or `<AudioSequenceSource>` instead of a `<VideoMediaSource>` / `<AudioMediaSource>`:

```xml
<VideoClip ObjectID="...">
  <Clip Version="18">
    <Source ObjectRef="136" />
    <InPoint>121927680000</InPoint>
    <OutPoint>1392007680000</OutPoint>
  </Clip>
</VideoClip>

<VideoSequenceSource ObjectID="136">
  <SequenceSource Version="4">
    <Sequence ObjectURef="fd94d6ea-ccd6-4b56-836e-e98fbdae39d4" />
  </SequenceSource>
</VideoSequenceSource>
```

### Multicam Clips
Premiere represents a Multicam Source Sequence as a normal `<Sequence>` where each camera angle sits on its own video/audio track (`V1` = Camera 1, `V2` = Camera 2, `V3` = Camera 3). When enabled as multicam on an edit sequence, `<VideoClip><Clip>` adds:

```xml
<VideoClip ObjectID="...">
  <Clip Version="18">
    <Source ObjectRef="141" />
    <SelectedTrackIndex>0</SelectedTrackIndex>
    <InPoint>0</InPoint>
    <OutPoint>1270080000000</OutPoint>
    <IsMulticam>true</IsMulticam>
  </Clip>
</VideoClip>
```

- `<IsMulticam>true</IsMulticam>` marks the clip (and its target `<Sequence>`) as multicam.
- `<SelectedTrackIndex>` is the **0-based** track index of the active camera angle (`0` → `Camera 1`, `1` → `Camera 2`, `2` → `Camera 3`).
- Linked `<AudioClip>` instances reference `<AudioSequenceSource>` pointing to the same target `<Sequence ObjectURef="...">`. For Premiere's default fixed-camera / adaptive-bus multicam audio (`<AudioTrackGroup><NumAdaptiveChannels>8</NumAdaptiveChannels>`), `<AudioClip>` omits `<IsMulticam>` and selects discrete 1-based source channels via `<SecondaryContents><SecondaryContentItem>` → `<ChannelIndex>` (plus `<SecondaryIndex>`), while muted camera audio tracks inside the multicam source sequence store mute state on `<AudioTrack><ComponentOwner>` → `<AudioFader>` → `Param(Name="Mute")` (`StartKeyframe` `,true,`).
- Both nested sequences and multicam clips inherit their source resolution (`FrameRect`) and frame rate (`FrameRate`) from the referenced `<Sequence>`'s `<VideoTrackGroup>`, which is required to normalize Premiere pixel-native `Motion` scale (e.g. `50%` for a 4K multicam or nested sequence inside a 1080p timeline) against DaVinci Resolve and Final Cut Pro's Fit-relative scaling.
- Premiere "Standard" `<AudioClipTrack>`s omit `<AudioTrack><ChannelType>` and can hold mono or stereo clips; mono clips declare `<AudioChannelLayout>[{"channellabel":0}]</AudioChannelLayout>` (1 entry) vs. stereo `[{"channellabel":100},{"channellabel":101}]` (2 entries).

---

## 2. Respeed / Retiming & Time Interpolation

Premiere Pro has **two distinct retiming mechanisms** on `<Clip>` that can be used independently or **combined on the same clip** (verified against live Premiere Pro 2026 `Retime_v1.prproj`):

1. **Static whole-clip Speed/Duration (Video + Audio)**:
   - `<Clip><PlaybackSpeed>`: ratio (`0.5` = 50%, `0.938` = 93.8%, `2` = 200%; `1` or omitted at 100%).
   - `<Clip><PlayBackwards>true</PlayBackwards>`: reverses playback direction (`<PlaybackSpeed>` stays positive).
   - `<Clip><MaintainAudioPitch>true</MaintainAudioPitch>` + `<AudioClip><AudioTimeScalerSettings>{"m":2,"mp":true,"p":0,"t":0,"v":1}</AudioTimeScalerSettings>`: audio pitch preservation toggle.
   - `<VideoClip><TimeInterpolationType>`: `0` = Frame Sampling, `1` = Frame Blending, `2` = Optical Flow.

2. **Keyframed Time Remapping (Video only)**:
   - Stored as a direct child `<TimeRemapping ObjectRef="..."/>` inside `<VideoClip><Clip>` (not in `<Components>`), referencing:
     - `<TimeRemapping ClassID="ace5148e-9c9b-40ed-9f82-64cb67308464" Version="2"><Keyframes ObjectRef="..."/></TimeRemapping>`
     - `<TimeComponentParam ClassID="278ae1f9-ab7b-4dff-a53c-21029a399a9d" Version="9">` with `<Name>Speed</Name>`, `<LowerBound>0</LowerBound>`, `<UpperBound>{media_dur_sec}</UpperBound>`, `<ParameterID>-1</ParameterID>`, and `<Keyframes>u_ticks,source_sec,ktype,0,0,0,0,0;...</Keyframes>`.
   - **Coordinate semantics**: `u_ticks / 254_016_000_000` is remap-domain time `u` (seconds) spanning `[0, U_max]`, and the value is **source media time in seconds** spanning `[0, UpperBound]`.
   - **Keyframe interpolation types (`ktype`)**:
     - `6` = sharp linear speed-change corner.
     - `7` → `8` paired keyframes = smooth quadratic speed-ramp ease transition over `[u_a, u_b]` whose incoming/outgoing tangent lines intersect at the exact midpoint `u_mid = (u_a + u_b) / 2` with symmetric ease duration `half = (u_b - u_a) / 2`.
   - **Composition with static Speed/Duration**: `<Clip><InPoint>` and `<OutPoint>` trim in remap-domain `u`-space (`OutPoint - InPoint = clip_dur * PlaybackSpeed`). Forward clips evaluate `src(τ) = R(u_in + τ * PlaybackSpeed)` and reversed clips (`<PlayBackwards>true</PlayBackwards>`) evaluate `src(τ) = R(u_out - τ * PlaybackSpeed)`.

---

## 3. Interpret Footage / Clip Attributes (`<VideoStream>`)

When Interpret Footage overrides are set on a media item (`setOverrideFrameRate`, `setOverridePixelAspectRatio`, `setStartTime`):

```xml
<VideoStream ObjectID="293">
  <IsFrameRateOverridden>true</IsFrameRateOverridden>
  <OveriddenFrameRate>10160640000</OveriddenFrameRate>
  <IsPAROverridden>true</IsPAROverridden>
  <FrameRate>5080320000</FrameRate>
  <FrameRect>0,0,1920,1080</FrameRect>
  <AlphaType>3</AlphaType>
  <IgnoreAlpha>true</IgnoreAlpha>
</VideoStream>
```

> **Schema quirk:** Premiere Pro spells the overridden frame rate element `<OveriddenFrameRate>` (single `r`, double `d`), with values in Adobe ticks (`254,016,000,000 / fps`).

---

## 4. Resolve → Premiere via FCP7 XML Observations

Live import of Resolve 21.2's exported FCP7 `.xml` corpus into Premiere Pro 2026 (`ResolveToPremiere_ImportTest.prproj`) revealed:
- Basic multi-track clips, reverse (`<PlayBackwards>true</PlayBackwards>`), and constant speeds (`0.5`, `2.0`) import cleanly.
- **Sequence markers were dropped** (`0` markers imported across all 5 timelines).
- **Multicam metadata was lost** (`0` `<IsMulticam>` clips; Resolve's FCP7 XML flattened/detached multicam).
- **Freeze frames** imported as an extreme slow-down (`<PlaybackSpeed>0.00525124</PlaybackSpeed>`).

This confirms why a direct native `.drp → .prproj` writer will significantly outperform FCP7 XML interchange.

---

## 5. Native `.prproj` Writer Schema & Live Premiere Pro 2026 Verification

Implemented in `crates/nle-premiere/src/writer.rs` (`PremiereData Version="3"`, `Project Version="45"`):

- **Project scaffold & automatic media relinking**: Emitting `<Project>`, `<RootProjectItem>`, `<BinProjectItem>`, `<ProjectSettings>`, `<CompileSettings>`, `<ScratchDiskSettings>`, `<IngestSettings>`, `<WorkspaceSettings>`, `<DummyCaptureSettings>`, and `<DefaultSequenceSettings>` with valid Premiere 2026 `ClassID`s and omitting `<ImplementationID>` on `<Media>` allows Premiere Pro 2026 to auto-link CFR media silently on open without popping a modal Locate Media dialog. (Note: VFR `.mp4` assets whose exact average frame ticks differ from rounded CFR values, e.g. `49.894fps` vs `50.0fps`, may appear offline until relinked in Premiere.)
- **Timeline start timecode**: Stored under `<Sequence><Node><Properties><MZ.ZeroPoint>` in Adobe ticks (e.g. `914457600000000` for `01:00:00:00`).
- **Markers & Source Clip Mark In/Out (verified against Premiere Pro `26.5.3` `MetadataSample_SourceMarkers.prproj`)**:
  - Native `<Markers>` + `<Marker>` with `<DVAMarker>` JSON (`mName`, `mComment`, `mStartTime.ticks`, `mDuration.ticks`, `mType` = `"Comment"` / `"Chapter"` / `"Segmentation"` / `"WebLink"` / `"FLVCuePoint"`, `mLocation`, `mTarget`, `mCuePointType`, `mCuePointList`).
  - **Source clip markers** live on the shared `<MarkerOwner><Markers ObjectRef="..."/>` referenced by a `<MasterClip>`'s `<VideoClip>` and `<AudioClip>` (`mStartTime.ticks` is 0-based relative to media start, not offset by `<MediaInPoint>`).
  - **Source clip Mark In / Mark Out** live on `<MasterClip>`'s `<VideoClip>` / `<AudioClip>` `<Clip><InPoint>` and `<Clip><OutPoint>` (0-based exclusive Adobe ticks; omitted when unmarked on video/audio clips; still images default to `0..5s`).
  - **`mCuePointList` color encoding (`0xFF_BB_GG_RR` ABGR)**: Default **Green** omits the color entry; **Red** = `4281740498`, **Light Purple** = `4289825711`, **Orange** = `4280578025`, **Pastel Yellow** = `4281049552`, **White** = `4294967295`, **Blue** = `4294741314`, **Teal/Cyan** = `4292277273`.
- **Native Multicam, Compound & Nested Sequences**: Every sequence gets a `<VideoSequenceSource>`/`<AudioSequenceSource>` + `<MasterClip>` + `<ClipProjectItem>`. Resolve compound clips and nested timelines become native Premiere nested sequences; Resolve multicam clips emit `<IsMulticam>true</IsMulticam>` + 0-based `<SelectedTrackIndex>` and round-trip cleanly through Premiere save.
- **Transitions & Links**: `<VideoTransitionTrackItem>` (`AE.ADBE Cross Dissolve` etc., without an unnecessary empty `<VideoFilterComponent>`) and `<AudioTransitionTrackItem>` (`Constant Power` / `Constant Gain` / `Exponential Fade`) wired via `<HeadTransition>` / `<TailTransition>`, plus `<PersistentGroupContainer><LinkContainer><Links>` for linked video+audio clip groups.
- **Motion, Opacity, Lumetri & Warp Stabilizer**: Native `<VideoComponentChain>` emitting `AE.ADBE Motion` (Position, Scale, Scale Width, Uniform Scale, Rotation, Anchor Point, Crop Left/Top/Right/Bottom), `AE.ADBE Opacity`, `AE.ADBE Lumetri` (Basic Correction `ParameterID` `7, 8, 11–16, 20`, Creative Sharpen/Vibrance `29, 30`, section enable flags `3, 23, 46`, and Color Wheels & Match `ArbVideoComponentParam` `ParameterID=47` encoded as 96 bytes = 4 little-endian `f64` `(hue_deg, luma, saturation)` triplets `[Shadows, Midtones, Highlights, Specular]`, neutral `(0.0, 0.5, 0.0)` with standard HSL hue `0°=R, 120°=G, 240°=B`), and `AE.ADBE SubspaceStabilizer` (Warp Stabilizer attached unanalyzed when converting from Resolve Inspector Stabilization, ready to click **Analyze**) — verified intact after live Premiere Pro 2026 open + re-save on `Resolve21_Corpus.drp` (7 sequences, 18V/44A clips, 5 markers, 16 link groups, 3 multicam angle cuts) and `05_Respeed_And_ClipAttributes.drt` (4/4 media online, `50%`/`200%`/`-100%` reverse/freeze).
- **Project & Custom Clip Metadata (`Project.Metadata.Schema` / `ClipProjectItem` / `ClipLoggingInfo`, verified against Premiere Pro `26.5.3` `MetadataSample.prproj`)**:
  - Custom project metadata schemas (both user-created and MAM/third-party plugin columns) are declared in `<Project><Node><Properties><Project.Metadata.Schema>` as an XML-escaped `<xmp_definitions>` document under `http://ns.adobe.com/premierePrivateProjectMetaData/1.0/` (`<xmp_property category="external" name="..." type="text|integer|real|boolean" label="..." />`). User-created schema labels carry Adobe localization prefixes (`$$$/custom_xmp_schemas/...=Display Label`).
  - Per-clip and per-bin custom values live inside `<ClipProjectItem>` / `<BinProjectItem>` `<ProjectItem><Node><Properties>`, where characters outside `[A-Za-z0-9.]` in XML element tag names are escaped as `_{decimal_ascii}_` (e.g. `Custom_Integer_Property` → `<Custom_95_Integer_95_Property>17</Custom_95_Integer_95_Property>`).
  - Native logging columns live on `<MasterClip><LoggingInfo>` (`<ClipLoggingInfo>`): `<Description>`, `<LogNote>`, `<Scene>`, **`<ShotTake>`** (the UI `Shot` column; Panasonic P2 MXF clips auto-fill `<ShotTake>` with the 64-hex SMPTE UMID equal to `<ClipID>`, which is ignored on read), `<Comment>`, `<TapeName>`, and `<ClipName>`.
  - Boolean Project Panel columns live on `<ClipProjectItem>` and `<BinProjectItem>` `<Node><Properties>` as **`<Column.PropertyBool.Good>true</Column.PropertyBool.Good>`** and **`<Column.PropertyBool.Hide>true</Column.PropertyBool.Hide>`**; clip/bin labels live in `<Column.PropertyText.Label>` (`BE.Prefs.LabelColors.N`); audio clip language lives on `<AudioClip><Clip><Node><Properties><BE.Text.LanguageIdentifier>`.
  - Proxy `<Media>` elements carry `<IsProxy>true</IsProxy>` and are skipped when collecting project-level media assets so proxy files are not duplicated as standalone clips.
  - Custom/third-party metadata transfers directly between Premiere Pro and DaVinci Resolve (`BtMetadataLockableBlob` `ThirdPartyMetadata`), and is intentionally omitted when exporting to other NLE interchange formats (`.fcpxml`, `.otio`, FCP7 `.xml`).
- **Audio Submixes / Bus Routing & Stereo/Mono Tracks (`AudioTrackGroup`)**:
  - `<AudioTrackGroup>` holds `<MasterTrack ObjectRef="..."/>` (`<AudioMixTrack>` with `<SubType>3</SubType>`, `<Track><ID>1</ID>`) and optional `<SubMixTracks><SubMixTrack ObjectRef="..."/></SubMixTracks>` (`<AudioMixTrack>` with `<SubType>2</SubType>`, `<MZ.TrackName>`, `<Track><ID>`).
  - Each `<AudioClipTrack>` (and child `<AudioMixTrack>`) routes to a submix via `<AudioTrack><Assign>{submix_track_id}</Assign>` (omitted when routed to Master) and is registered as a `<Source>` inside the target `<AudioMixTrack>`'s `<AudioTrackInlet>`.
  - Track channel format uses `<AudioTrack><ChannelType>` (`0` = Mono, `1` / omitted = Stereo, `2` = 5.1, `3` = Adaptive), translating directly to/from DaVinci Resolve Fairlight FlexBus buses and stereo/mono tracks.
- **Clip Audio Volume (`AudioFilterComponent`, verified against live Premiere Pro 2026 `Keyframe_Test.prproj`)**:
  - Attached inside `<AudioComponentChain>` (`ClassID="3cb131d1-d3c0-47ae-a19a-bdf75ea11674"`, omitting `<DefaultVol>true</DefaultVol>` and keeping `<DefaultChannelVolumeComponentID>2</DefaultChannelVolumeComponentID>`) as `<AudioFilterComponent ClassID="d77a90a0-6c9e-44bf-9b20-de8c21168fe1" Version="4">` with `<ID>1</ID>`, `<Intrinsic>true</Intrinsic>`, and `<FilterMatchName>Internal Volume Stereo</FilterMatchName>` (or `Internal Volume Mono`).
  - `Param[0]` (`Mute`): `<AudioComponentParam ClassID="32657501-3aa4-445f-a49b-d09ecb9fa1ae" Version="10">`.
  - `Param[1]` (`Level`, `<UnitsString>dB</UnitsString>`): `<AudioComponentParam ClassID="a714635e-a628-4b27-9d59-77eba47dbc1a" Version="10">` — stores normalized amplitude with **`0.0 dB = 10^(-15/20) ≈ 0.177827941`** and **`+15.0 dB = 1.0`** (`db = 20 * log10(v) + 15.0`, `v = 10^((db - 15.0) / 20.0)`), distinct from track `AudioFader` `Volume` params which carry `<UpperBound>5.6234130859375</UpperBound>` (`1.0 = 0 dB`). Static values use `<StartKeyframe>-91445760000000000,{v},0,0,0,0,0,0</StartKeyframe>` + `<CurrentValue>` + `<IsTimeVarying>false</IsTimeVarying>`; animated curves use `<CurrentValue>` + `<Keyframes>ticks,v,0,0,0,0,0,0;...</Keyframes>` with `<IsTimeVarying>` omitted.
  - Premiere Pro 2026 also embeds intrinsic Crop (`Crop Left`, `Crop Top`, `Crop Right`, `Crop Bottom`) directly in `AE.ADBE Motion` (`Params[7..10]`, `ParameterID` `8..11`), and uses `<MatchName>AE.AE_Impact_Dissolve</MatchName>` for its default Cross Dissolve.

---

## 6. Premiere Pro 2026 Masks (`AE.ADBE AEMask2`), Tracking, Object Mask & Impact Blur/Mosaic

Verified directly against live **Adobe Premiere Pro 2026** exports (`MaskAndTrack_v1..v3.prproj`):

- **Built-in Censoring Effects**:
  - **Gaussian Blur**: `<MatchName>AE.Impact_Blur_FX</MatchName>` (`ParameterID=3` `Amount`, `4` `Thickness`, `5` `Uniform Blur`; legacy `AE.ADBE Gaussian Blur 2` `Blurriness` is also read).
  - **Mosaic**: `<MatchName>AE.Impact_Mosaic_FX</MatchName>` (`ParameterID=4` `Num. Tiles`, `16` `Tile Height`, `15` `Tile Roundness`; legacy `AE.ADBE Mosaic` is also read).
- **Mask Attachment (`<SubComponents>` — verified against `Lumetri_Masks.prproj`)**:
  - Masks attach under `<VideoFilterComponent><SubComponents Version="1"><SubComponent ObjectRef="..."/>` as `<VideoFilterComponent>` children with `<MatchName>AE.ADBE AEMask2</MatchName>`.
  - **Effect-assigned vs. Unassigned masks**: Effect-assigned `<SubComponent>` masks MUST omit `<ID>` and instead carry `<InstanceName>01</InstanceName>`, `<InstanceName>02</InstanceName>`, …, the 112-byte `kcin` `<PremiereFilterPrivateData>` (with `BinaryHash`), and all 35 `AEMask2` params (`Index="0"`..`Index="34"`) using `PointComponentParam` `ClassID="ca81d347-309b-44d2-acc7-1c572efb973c" Version="4"` and `ArbVideoComponentParam` `ClassID="313e54d4-6903-49ad-b0bf-8262cdd10f4e" Version="3"` (`ParameterControlType=22`). The parent filter records `<BE.VideoFilterComponent.NextComponentNumber>{count + 1}</BE.VideoFilterComponent.NextComponentNumber>`. Unassigned masks live in `<VideoClipTrackItem><SelectionComponents>` with `<ID>1</ID>` and `<Intrinsic>true</Intrinsic>`.
  - **`ParameterID = 21` (`Blend Mode`, `0..=2`)**: `0` = **Add**, `1` = **Subtract**, `2` = **Intersect**.
  - **`ParameterID = 17` (bool)**: **Inverted** (`true` / `false`). Note: `Intersect + Inverted` is mathematically equivalent to `Subtract`.
  - **`ParameterID = 22` (`Type`, `0..=4`)**: `1` = **Ellipse**, `2` = **Rectangle / Quad**, `3` = **Freeform / Pen Bezier**, `4` = **Object Mask (AI)**.
  - **Transform & Style**: `Position` (`9`), `Anchor Point` (`10`), `Scale` (`11`), `Rotation` (`12`), `Feather` (`14`), `Opacity` (`15`), `Expansion` (`16`), `Scale Height` (`26`), `Scale Width` (`27`), `Uniform Scale` (`28`).
- **`Path` Binary Format (`ArbVideoComponentParam`, `ParameterID = 7`)**:
  - 21-byte header: `u32le version(2)`, `u32le num_paths(1)`, `0x56` (`'V'`) + `u32le subpath_byte_len` (`8 + num_vertices * 28 + 1`, e.g. `0x79` for 4 vertices, `0x95` for 5 vertices), `u32le subpath_ver(2)`, `u32le num_vertices`.
  - Per vertex (28 bytes): `u32le smooth_flag` (`1` = cubic Bezier, `0` = sharp corner) + 6 × `f32le` `(x, y, in_x, in_y, out_x, out_y)` in **normalized `[0..1]` frame coordinates (`+X` right, `+Y` down)**, using absolute tangent handle positions (ellipses use $\kappa = 4(\sqrt{2}-1)/3 \approx 0.55228475$).
  - Trailing `u8 closed` (`1`).
- **`Tracker` Binary Format (`ArbVideoComponentParam`, `ParameterID = 6`)**:
  - Per tracked keyframe (`ticks,base64;...`): `104` bytes = `u32le version(1)` + 25 × `f32le`:
    - `flts[0..9]`: **column-major** 3×3 world matrix `m1` mapping raw `Path` normalized `[0..1]` vertices directly to tracked screen `[0..1]` coordinates.
    - `flts[9..18]`: **column-major** 3×3 tracker-delta matrix `m2` (without initial `Scale Width`/`Scale Height`, translation at `m2[6..8]` = tracked center).
    - `flts[18..25]`: reference-frame `(pos_x, pos_y, anchor_x, anchor_y, scale_w, scale_h, rot)`.
- **Object Mask (`Type = 4`)**:
  - `Arb[23]` (`User Interactions`) and `Arb[24]` (`Tracker`) store FlatBuffers payloads containing user click prompt pixel coordinates `(x, y)` + timestamp and local matte cache UUIDs.
- **`BinaryHash` Requirement & Deduplication (Live-Verified in Premiere Pro 2026)**:
  - Premiere Pro 2026's XML loader **requires** a `BinaryHash="<uuid>"` attribute on non-empty `Encoding="base64"` elements (`FormattedTextData`, `CaptionDataTemplateStyle`, `ArbVideoComponentParam/StartKeyframeValue`, `PremiereFilterPrivateData`). Omitting `BinaryHash` causes Premiere to ignore the payload (captions show `<Type your caption here>` and graphics show `<empty>`).
  - The 16-byte UUID consists of a 12-byte deterministic content digest followed by `(raw_len + 12)` as a big-endian `u32` in bytes `12..16`; Premiere accepts any deterministic hash following this layout.
  - Premiere deduplicates identical payloads by writing `<StartKeyframeValue Encoding="base64" BinaryHash="..."/>` with empty body on duplicated clips; readers must index decoded blobs by `BinaryHash`.

---

## 7. Captions (`CaptionDataClipTrack`), Essential Graphics (`AE.ADBE Text`), Adjustment Layers & Anamorphic PAR

Verified directly against live **Adobe Premiere Pro 2026** exports (`Title-Subtitle-Adjustmentlayer.prproj`) and live A/B/C imports:

- **Anamorphic Media (`<VideoStream>` vs `<VideoClipTrackItem>`)**:
  - Native anamorphic clips (e.g. `1440×1080` MXF 16:9) store `<OriginalPAR>4,3</OriginalPAR>` and `<FrameRect>0,0,1440,1080</FrameRect>` on `<VideoStream>` (without `<IsPAROverridden>true</IsPAROverridden>` or lossy `13333,10000` overrides).
  - `<VideoClipTrackItem>` always stores the **sequence** `<FrameRect>0,0,{seq_w},{seq_h}</FrameRect>` and `<PixelAspectRatio>1,1</PixelAspectRatio>`, NOT the clip's source dimensions/PAR.
- **Synthetic Media Importer (`ImplementationID="42008e7a-de6f-4270-96de-7e287abb9b4b"`)**:
  - `<Media>` with `<Infinite>true</Infinite>` and numeric FourCC `<FilePath>`:
    - `1112293707` (`'BLKK'`): Black Video / Adjustment Layer (`<VideoClip><AdjustmentLayer>true</AdjustmentLayer>` + `<MasterClip><IsAdjustmentLayer>true</IsAdjustmentLayer>`)
    - `1196574294` (`'GRFV'`): Essential Graphics clip (`<VideoStream><AlphaType>1</AlphaType>`)
    - `1396920390` (`'SCPF'`): SyntheticCaption (`<DataStream>` + `<DataMediaSource>` + `<TranscriptClip>`)
  - Synthetic media items are skipped from on-disk `MediaAsset` collection so they never report as missing media.
- **Universal Adobe `FormattedText` FlatBuffer (`[u64le fb_len][0x11223344][FlatBuffer]`)**:
  - Used identically in `<CaptionDataClipTrack><CaptionDataTemplateStyle>`, `<Block><FormattedTextData>`, and `<VideoFilterComponent MatchName="AE.ADBE Text">` Param `1` (`Source Text`, `ArbVideoComponentParam`):
    - Must be built bottom-up with deduplicated vtables (standard FlatBuffers wire order) AND paired with `BinaryHash`.
    - Root `f0` → `TextDocument` table: `f0` = vector of `TextRun` tables (`f0` = UTF-8 text using `\r` for line breaks, `f1` = `RunStyle` with `f0` font index, `f1` `f32` font size, `f21` RGB fill color table), `f1` = vector of font family strings, `f2`/`f3` = paragraph box width/height in sequence pixels (`1028×603` for titles), `f4` = horizontal alignment (`0` Left / `1` Right / `2` Center), `f9` = vertical text flag, `f10`/`f11` = shadow color/enable, `f17`/`f18` = background color/enable.
  - Implemented bidirectionally in `crates/nle-premiere/src/text.rs`.
- **Captions (`DataTrackGroup` → `CaptionDataClipTrack`)**:
  - Mounted on `<Sequence><TrackGroups><TrackGroup Index="2">` with `MediaType = d8143ffe-eec4-4d2a-a909-d5f7bf094dc5`.
  - `<CaptionDataClipTrack>` carries `<CaptionDataTemplateStyle>`, `<LanguageCodeISO>` (e.g. `nb-no`), and `<CaptionDataClipTrackItem>` items whose `<BlockVector><BlockVectorItem>` references `<Block><FormattedTextData>`.
- **Essential Graphics Titles (`AE.ADBE Text`)**:
  - Attached as `<VideoFilterComponent MatchName="AE.ADBE Text">` inside the Graphic clip's `<VideoComponentChain>` with `ParameterID=1` (`Source Text`, `ArbVideoComponentParam`) and `ParameterID=3` (`Position`, `PointComponentParam` normalized `[0..1]`).
  - When `TextDocument` defines a paragraph box (`f2=box_w, f3=box_h`, `Anchor Point = 0:0`), `Position` is the normalized **top-left corner** of that box: centering at `(cx, cy)` sets `Position = (cx - box_w / (2 * seq_w), cy - box_h / (2 * seq_h))`.
- **Adjustment Layer Spatial Transforms (`AE.ADBE Geometry2` / Distort → Transform)**:
  - Intrinsic `AE.ADBE Motion` on an Adjustment Layer only transforms the empty synthetic layer itself and does not affect tracks underneath; spatial transforms must be emitted on an applied `<VideoFilterComponent MatchName="AE.ADBE Geometry2">` (with `<DefaultMotion>true</DefaultMotion>`).
  - **Critical `ParameterID` quirk (verified against live Premiere Pro 2026 auto-save)**: Premiere Pro matches parameters strictly by `<ParameterID>` (ignoring `<Name>` and `<Param Index>`). Because `Uniform Scale` was added in v2 (`Geometry2`), it sits at **`Param Index="2"`** in the UI with **`ParameterID=11`**, while `Scale`/`Scale Height`..`Shutter Angle` occupy `ParameterID=3..10` and `Sampling` is `12`:
    - `Index="0"` → `ParameterID=1`: `Anchor Point` (`PointComponentParam`, normalized `[0..1]`, center `0.5:0.5`)
    - `Index="1"` → `ParameterID=2`: `Position` (`PointComponentParam`, normalized `[0..1]`, center `0.5:0.5`)
    - `Index="2"` → `ParameterID=11`: `Uniform Scale` (`bool` `ClassID="cc12343e-f113-4d3b-ae05-b287db77d461"`)
    - `Index="3"` → `ParameterID=3`: `Scale` (uniform) / `Scale Height` (non-uniform) (`float`, `LowerBound=-30000`, `UpperBound=30000`, `LowerUIBound=-200`, `UpperUIBound=200`)
    - `Index="4"` → `ParameterID=4`: ` ` (uniform) / `Scale Width` (non-uniform) (`float`, `LowerBound=-30000`, `UpperBound=30000`, `LowerUIBound=-200`, `UpperUIBound=200`)
    - `Index="5"` → `ParameterID=5`: `Skew` (`float`, `-70..70`)
    - `Index="6"` → `ParameterID=6`: `Skew Axis` (`float`, `ParameterControlType=3`, `-32768..32767`)
    - `Index="7"` → `ParameterID=7`: `Rotation` (`float`, `ParameterControlType=3`, `-32768..32767`)
    - `Index="8"` → `ParameterID=8`: `Opacity` (`float`, `0..100`)
    - `Index="9"` → `ParameterID=9`: `Use Composition's Shutter Angle` (`bool`)
    - `Index="10"` → `ParameterID=10`: `Shutter Angle` (`float`, `0..360`)
    - `Index="11"` → `ParameterID=12`: `Sampling` (`enum` `ClassID="6e02e8bb-2569-46b2-8ab1-4ab11c43e9c8"`, `0..1`, `DiscontinuousInterpolate=true`)

---

## 8. Version Gating, Premiere 2026 Sparse Serialization & Project/Production Downgrading

Implemented in `crates/nle-premiere/src/downgrade.rs`:

- **Root Version Gate**: The top-level `<Project ObjectID="1" ClassID="62ad66dd-0dcd-42da-a660-6d8fbde94876" Version="N">` attribute determines the minimum Premiere Pro release required to open the file (`CS4` = `22`, `CS5` = `23`, `CS5.5` = `24`, `CS6` = `25`, `CC` = `26`, `2014` = `27`/`28`, `2015` = `29`/`30`, `2017` = `32`, `2018` = `33`/`34`, `2019` = `35`/`36`, `2020` = `37`, `2020.1` = `38`, `2021` = `39`, `2022` = `40`, `2023` = `41`, `2024` = `42`, `2025` = `43`, `2026` = `45`, `2027` = `46`).
- **Premiere Pro 2026+ Sparse Serialization Boundary (`> 43` → `<= 43`)**:
  - Premiere Pro 2026 (`Version="45"`) omits `<LowerBound>` and `<UpperBound>` from `<VideoComponentParam>` definitions when they equal effect defaults. Premiere Pro 2025 (`Version="43"`) and older reject files missing those elements as damaged.
  - Downgrading across the `> 43 → <= 43` boundary re-inserts `<LowerBound>false</LowerBound>` and `<UpperBound>true</UpperBound>` sentinels (prompting older Premiere builds to repopulate exact parameter bounds from each effect definition), except for Lumetri Color selector `ClassID="0fde4e9f-f895-4ba3-b0fe-9a6feafda583"` whose `<UpperBound>` must be `18446744073709551615` (`u64::MAX`).
  - Reconstruction uses a formatting-preserving mini-DOM with byte-level render-fidelity and fixpoint self-verification before writing the gzip-compressed `.prproj`.
- **Premiere Pro Productions (`.prodset`, minimum `2020.1` / `v38`)**:
  - `.prodset` files are JSON objects carrying `mProjectVersion` and `mMinCompatibleProjectVersion`, encoded as **UTF-8** in Premiere Pro 2026+ (`>= 45`) and **BOM-less UTF-16LE** in Premiere Pro 2025 and older (`<= 43`).
  - Downgrading a Production mirrors the folder to a sibling directory, renames the top-level `.prodset` to match the new folder basename, textually updates version keys without re-escaping embedded XML strings, converts `.prodset` encoding across the v45 boundary, downgrades all newer `.prproj` files, and copies already-compatible `.prproj` files and all other assets verbatim.
- **Downgrade Compatibility Preview (`PremiereDowngradePreview`)**:
  - Scans `.prproj` XML (or Production folders / canonical IR exports) against the selected target release to report version-gated features (`Loss` / `Partial` / `AutoHandled`) with exact instance counts before saving: `AE.ADBE AEMask2` AI Object Masks & vector/tracked masks (`< v45`), built-in `AE.Impact_*` effects & transitions (`< v45`), non-zero intrinsic `AE.ADBE Motion` Crop (`< v45`), Log Color Management v2 / Auto Tone Mapping (`< v43`), Essential Sound Enhance Speech (`< v42`), Text-Based Editing `<TranscriptClip>` (`< v41`), Audio Remix (`< v40`), modern `CaptionDataClipTrack` captions (`< v39`), Auto Reframe (`< v37`), Lumetri selective Hue/Sat/Luma Curves & Color Wheels (`< v35`), Essential Graphics `AE.ADBE Text` / `Vector Motion` (`< v32`), and `AE.ADBE Lumetri` (`< v29`), alongside exact sparse-bound reconstruction and `.prodset` UTF-16LE counts.

# DaVinci Resolve 21.2 Native `.drp` / `.drt` Schema Reference

Verified directly against live **DaVinci Resolve Studio 21.2.0.6** (`DbAppVer="21.2.0.0006"`, `DbPrjVer="17"`) using real footage exports generated via `scripts/resolve/`.

---

## 1. Binary Envelope (`0x80` vs. `0x81` zstd)

Resolve wraps protobuf payloads in hex-encoded fields (`FieldsBlob`, `EffectFiltersBA`, `BtVideoInfo/Clip`, `SetupBA`, etc.) with a 9-byte header:

```text
[0..4]  u32be  wrapper version (2)
[4..8]  u32be  payload byte count (including flag byte)
[8]     u8     compression flag:
                 0x80 = raw uncompressed protobuf payload at [9..]
                 0x81 = Zstandard frame (magic 28 b5 2f fd ...) at [9..]
[9..]   bytes  payload
```

Implemented in `crates/nle-resolve/src/binary.rs` (`decode_wrapper_hex`, pure-Rust `ruzstd`).

---

## 2. Compound Clips, Nested Timelines & Multicam Clips

### Media Pool containers (`MediaPool/**/MpFolder.xml`)

| Container type | XML tag | Inner timeline |
|---|---|---|
| Regular / Nested Timeline | `<Sm2MpTimelineClip DbId="...">` | `<Sequence><Sm2Sequence DbId="..."/></Sequence>` → `SeqContainer/<uuid>.xml` |
| Compound Clip | `<Sm2MpCompoundClip DbId="...">` | `<Sequence><Sm2Sequence DbId="..."/></Sequence>` → `SeqContainer/<uuid>.xml` |
| Multicam Clip | `<Sm2MpMulticamClip DbId="...">` | `<Sequence><Sm2Sequence DbId="..."/></Sequence>` → `SeqContainer/<uuid>.xml` (1 video + 1 audio track per angle) |

### Timeline references (`SeqContainer/<uuid>.xml`)

On the parent timeline, compound clips, nested timelines, and multicam cuts are stored as ordinary `<Sm2TiVideoClip>` / `<Sm2TiAudioClip>` items with:
- `<MediaRef>` pointing to the `DbId` of the `<Sm2MpCompoundClip>`, `<Sm2MpTimelineClip>`, or `<Sm2MpMulticamClip>` (and `<MediaFilePath/>` left empty).
- `<In>` giving the source offset inside the referenced container.

### Multicam active angle & linked clip groups (`Sm2Ti*Clip/FieldsBlob`)

Inside the clip's `0x80` / `0x81` `FieldsBlob` protobuf:

```text
f1 (length-delimited message):
  f1.f1 (length-delimited message):
    f1.f1.f1 (bytes): version-1 keyed-dict ("0".."N" -> UTF-16BE linked sibling item DbId)
  f1.f3 (bytes, UTF-8): active multicam camera/angle name (e.g. "Camera 1", "Camera 3")
  f1.f4 (varint):       multicam active flag (1)
```

> **Note:** On Resolve 21.2 timelines, `<LinkedItemSync/>` is empty and the actual linked video/audio sibling group lives in `FieldsBlob` `f1.f1.f1`.

### FCPXML 1.10 export comparison (from Resolve 21.2)

- **Compound Clips** export as `<media id="rN"><sequence>...</sequence></media>` + `<ref-clip ref="rN"/>`.
- **Multicam Clips** export as `<media id="rN"><multicam><mc-angle angleID="..." name="...">...</mc-angle></multicam></media>` + `<mc-clip ref="rN"><mc-source angleID="..." srcEnable="all"/></mc-clip>`.
- **Nested Timelines** are **dropped to `<gap>`** by Resolve's own FCPXML exporter — direct `.drp` reading preserves the full `<MediaRef>` link to the nested `<Sm2MpTimelineClip>`.

---

## 3. Respeed / Retiming (`MediaTimemapBA`)

`MediaTimemapBA` has two representations:

1. **Identity (100% forward)**: compact binary starting with byte `0x02`, followed by 1 (audio) or 5 (video) big-endian `f64` duration/extent values.
2. **Retimed (`Sm2TimeMap`)**: version-1 keyed-dict (`decode_keyed_fields`) containing `YMin`, `YMax`, `XMax`, `UniqueId`, optional `Mode` (`0x02` `i32` = `2` for variable Retime Curves), optional `LastValidYOffset`, `KeyframesBA`, and `DbType = "Sm2TimeMap"`.

`KeyframesBA` starts with a 1-byte flags prefix — `0x80` (raw uncompressed protobuf) or **`0x81` (zstd-compressed protobuf, used by Resolve 21.2 for multi-keyframe speed ramps)** — followed by repeated protobuf field `1` (`Keyframe`) messages:
- `f1` (`fixed64`, `f64le`): record-domain time `x` in seconds (omitted when `0.0`).
- `f2` (`fixed64`, `f64le`): source media time `y` in seconds (omitted when `0.0`).
- `f3` (`bytes`, 48 bytes = 6 × `f64le`): optional `Mode = 2` smooth corner-rounding Bezier ease handles `(left_dx, left_dy, right_dx, right_dy, 0.0, 0.0)` where `left_dx <= 0` (`left_dy = left_dx * slope_in`) and `right_dx >= 0` (`right_dy = right_dx * slope_out`), all zeros for sharp linear corners.

| Mode | Keyframe 0 `(x0, y0)` | Keyframe 1 `(x1, y1)` | Wire pattern (`KeyframesBA`) |
|---|---|---|---|
| **Forward constant (`50%`, `200%`)** | `(0, 0)` | `(end_sec / speed, end_sec)` | `80 0a 00 0a 12 09 <x1> 11 <y1>` |
| **Reverse constant (`-100%`)** | `(0, end_sec)` | `(end_sec / \|speed\|, 0)` | `80 0a 09 11 <y0> 0a 09 09 <x1>` |
| **Freeze frame (`0%`)** | `(0, hold_sec)` | `(60000.0, hold_sec)` | `80 0a 09 11 <y> 0a 12 09 <60000.0> 11 <y>` |
| **Still image hold** | `(0, 0)` | `(60000.0, 0)` | `80 0a 00 0a 09 09 <60000.0>` |
| **Variable speed ramp (`Mode = 2`)** | `(0, 0)` | repeated `(x_i, y_i, f3[48])` | `80` or `81 <zstd>` + repeated `f1 { f1: x, f2: y, f3: 6×f64le }` |

Implemented for both encoding and decoding in `crates/nle-resolve/src/timemap.rs`.

---

## 4. Clip Inspector Filters, Keyframes & Fade Handles (`EffectFiltersBA`)

Unwrapping `EffectFiltersBA` (`0x80` or `0x81` zstd) yields repeated field `1` filter messages:
- Filter `f1` (varint) = Filter ID
- Filter `f9` (repeated bytes) = Parameter entries (`p.f1` = Param ID):
  - **Static (`p.f3`)**: Protobuf Curve message with repeated `c.f1` keyframes containing `k.f2` (`f64le`) or `k.f4` (enum varint) or `k.f5` (bool varint).
  - **Animated (`p.f10`)**: Compact binary keyframe array verified live on Resolve 21.2 (`Keyframes_Test.drp`, `MultiCam_Compound_Sample.drp`):
    - `[0..4]`: `-(body_len as u32)` in **big-endian** (e.g. `80 -> ff ff ff b0`, `96 -> ff ff ff a0`).
    - Followed by packed records with `[0..4] i32le source_frame` (matching `<In>` source-media frame coordinates), `[4..6] u16le 0`, `[6..8] u16le flags`:
      - Base value type (`flags & 0x003C`):
        - `0x000C`: scalar `f64le` at `[8..16]` (16 bytes base — `ZoomX`, `ZoomY`, `Pan`, `Tilt`, `RotationAngle`, `Opacity`, `AudioVolume`, `Crop*`, Dynamic Zoom `61`).
        - `0x0034`: 2D `(f64le x, f64le y)` at `[8..24]` (24 bytes base — `AnchorPoint` param `48`, Dynamic Zoom `60`).
      - Optional trailing payload bits:
        - `flags & 0x0001 != 0`: **+48 bytes** (6 × `f64le` Bezier tangent handles). Used by **AI Smart Reframe** (`Filter 4`, Params `40`/`41` `Pan`/`Tilt`, `flags = 0x000D`, 64 bytes/entry) and **Dynamic Zoom** (`Filter 118`, Param `60` `flags = 0x0035` 72 bytes/entry, Param `61` `flags = 0x000D` 64 bytes/entry).
        - `flags & 0x0200 != 0`: **+8 bytes** (`f64le` audio curve tension, e.g. `0.333333`). Used by **Audio Volume keyframes** (`Filter 124`, Param `95`, `flags = 0x020C`, 24 bytes/entry).

Verified Filter & Parameter IDs from Resolve 21.2:

| Filter ID | Section | Slot | Param ID | Meaning | Value encoding |
|---:|---|---:|---:|---|---|
| `2` | Composite | `0` | `0` | `CompositeMode` | varint enum (`5` = Screen) |
| `2` | Composite | `1` | `1` | `Opacity` | `f64le` (`0.0..=100.0`, `f3` or `f10`) |
| `4` | Transform | `0` | `42` | `ZoomX` | `f64le` (1.0 = 100%, `f3` or `f10`) |
| `4` | Transform | `1` | `43` | `ZoomY` | `f64le` (1.0 = 100%, `f3` or `f10`) |
| `4` | Transform | `3` | `40` | `Pan` | `f64le` (normalized by timeline width, `f3` or `f10`) |
| `4` | Transform | `4` | `41` | `Tilt` | `f64le` (normalized by timeline height, `f3` or `f10`) |
| `4` | Transform | `5` | `47` | `RotationAngle` | `f64le` (degrees, Resolve CCW sign, `f3` or `f10`) |
| `4` | Transform | `6` | `48` | `AnchorPoint` | 2D `(f64le, f64le)` (`f10` `0x0034`, normalized by W/H, `+right/+up`) |
| `4` | Transform | — | `50` | `FlipX` | bool varint (`1`) |
| `4` | Transform | — | `51` | `FlipY` | bool varint (`1`) |
| `6` | Cropping | `0..=3` | `54..=57` | `CropLeft`, `CropRight`, `CropTop`, `CropBottom` | `f64le` (fraction `0.0..=1.0` of frame width/height, `f3` or `f10` `0x000C`; e.g. `190.08px / 1920 = 0.099`) |
| `6` | Cropping | `4` | `58` | `CropSoftness` | `f64le` (direct UI units, `f3` or `f10` `0x000C`, e.g. `-11.45`) |
| `44` | Retime & Scaling | `0` | `91` | `RetimeProcess` | varint enum (`2` = Frame Blend, `3` = Optical Flow) |
| `44` | Retime & Scaling | — | `92` | `Scaling` | varint enum (`2` = Fit, `3` = Fill) |
| `44` | Retime & Scaling | — | `147` | `MotionEstimation` | varint enum (`5` = Speed Warp Better) |
| `72` | Video Fade Handles | `0` | `137` | `VideoFadeIn` | `f64le` (duration in sequence frames, `f3`) |
| `72` | Video Fade Handles | `1` | `138` | `VideoFadeOut` | `f64le` (duration in sequence frames, `f3`) |
| `124` | Audio Volume & Fades | `0` | `95` | `AudioVolume` | `f64le` (dB, `f3` or `f10`) |
| `124` | Audio Volume & Fades | `1` | `97` | `AudioFadeIn` | `f64le` (duration in sequence frames, `f3`) |
| `124` | Audio Volume & Fades | `2` | `98` | `AudioFadeOut` | `f64le` (duration in sequence frames, `f3`) |
| `144` | Audio Pan | `0` | `96` | `AudioPan` | `f64le` (`-100..=100`) |
| `134` | Audio Pitch | `0` | `140` | `AudioPitchSemiTones` | `f64le` (semitones) |

---

## 5. Media Pool Clip Attributes & Metadata (`Sm2MpVideoClip` / `BtMetadataLockableBlob`)

- **Interpret Footage `FPS` & `Start TC` override**: persisted directly in `BtVideoInfo/Time` keyed-dict (`FrameRate`, `StartFrame`, `Timecode`, `NumFrames`), and timeline clips using that media item automatically receive updated `MediaTimemapBA` extents.
- **Embedded Audio Track Layout (`BtAudioInfo/TracksBA`, `BtClip.f18`, & root `FieldsBlob` `f5`)**: each physical stream `"0".."S-1"` in `TracksBA` stores `IdxTrack`, `NumChannels`, and `ChannelLayout` (`1` = Mono, `2` = Stereo, `9` = 5.1), AND the Media Pool clip's root `<FieldsBlob>` (`f1.f1.f5` for `Sm2MpVideoClip`, `f1.f5` for `Sm2MpAudioClip`) stores one keyed-dict `"0".."S-1"` per physical stream with `Type` (`0` = Stereo, `3` = Adaptive, `4` = 5.1, omitted = Mono), `MediaExtents` (`[start_sec_f64le, dur_sec_f64le]`), optional `CodecName`, and `ChannelVecBA` (`"0".."N-1"` each referencing `<BtAudioInfo DbId>` in UTF-16BE `MediaRef`, `TrackIdx` for stream `>= 1`, and `ChannelIdx` for channel `>= 1`). `BtClip` field `18` selects Resolve's container demuxer (`16384` MOV/MP4, `16396` MXF, `16398` MPEG-TS, `32768` WAV, `32776` MP3, `32778` FLAC, `8230` PNG still). All of these must stay in sync with `<BtAudioInfo>` or Resolve silences audio and truncates available channels.
- **Project Settings Frame Rates (`project.xml` `SM_Config` `SetupBA`)**: `f2` / `f3` (`sint32` zigzag) = timeline width / height, `f15` (`sint32` zigzag) = Timeline frame rate, and `f248` (`fixed32` / `f32le`) = **Playback frame rate** (omitted when 24.0 fps default).
- **Audio Channel Mapping (`VirtualAudioTracksBA`)**: outer version-1 keyed-dict `"0".."N"` mapping each virtual track to an inner keyed-dict `{ AudioType, ChannelsBA, IsEnabled? }`:
  - `AudioType`: `0` = Stereo, `1` = Mono, `3` = Adaptive, **`4` = 5.1 Surround**.
  - `ChannelsBA`: `[2u32be, count: u32be, ch0: u32be, ...]` where each channel word packs `(stream_1based << 14) | chan_in_stream_1based` (e.g. `0x18001..0x18006` = Stream 6 ch 1..6 for a 5.1 track in a multi-stream MKV).
  - `IsEnabled` (kind `1`, bool): omitted when enabled, `0` (`false`) when a channel track is muted in Clip Attributes.
- **Linked Proxy Media & Custom Display Names (`Sm2MpVideoClip/FieldsBlob`)**:
  - `f1.f1.f1.f2` (UTF-8): custom Media Pool display clip name (e.g. MAM/Mimir clip title overriding the raw filename).
  - `f2` (version-1 keyed-dict): key `"VIDEO_INFO"` → inner keyed-dict → key `"Clip"` (9-byte wrapper protobuf `{ f1: dir, f2: filename }`) stores the **linked proxy file path**.
- **Alpha Mode (`Straight` / `Premultiplied` / `None`) & Data Level (`Auto` / `Video` / `Full`)**: stored directly inside `<BtVideoInfo><Radiometry>` (1-byte flag prefix `0x80` raw / `0x81` zstd + protobuf), verified live on DaVinci Resolve Studio 21.2.0.6:
  - Field `6` (`varint`): `Alpha mode` — `1` = `Premultiplied`, `3` = `Straight`, omitted (or `0`) = `None`.
  - Field `13` (`varint`): `Data Level` — `1` = `Video`, `2` = `Full`, omitted (or `0`) = `Auto`.
  - Implemented bidirectionally in `crates/nle-resolve/src/reader.rs` (`decode_bt_radiometry`) and `crates/nle-resolve/src/writer.rs` (`patch_bt_radiometry`).
- **Standard & Third-Party Clip Metadata (`BtMetadataLockableBlob` & `Sm2MpItemLockableBlob`)**: stored in `project.xml` `<LocableBlobSet>` with `<BlobOwner>` set to the clip's `<BtVideoInfo>` / `<BtAudioInfo>` `DbId` (`BtMetadataLockableBlob`, metadata at `f2`) or Media Pool item `DbId` (`Sm2MpItemLockableBlob`, metadata at `f3` and clip color at `f5`). The `FieldsBlob` wraps a `10001`-version `0x80`/`0x81` protobuf whose metadata payload begins with an 8-byte header `[1_000_001: u32be][inner_len: u32be]` followed by an inner protobuf:
  - Repeated field `2`: standard metadata entries (`f1` = varint enum ID, `f2` = UTF-8 value) — verified IDs include `24` (`Date Recorded`), `64` (`Description`), `65` (`Comments`), `66` (`Scene`), `67` (`Shot`), `68` (`Take`), `69` (`Angle`), `74` (`Keywords`), **`77` (`Good Take`, `"1"` = true / `"2"` = false)**, `78` (`Shoot Day`), `80` (`Camera #`), `81` (`Roll/Card`), `82` (`Reel Number`), `83` (`Clip Number`), `85` (`Episode #`), `86` (`Episode Name`), `88` (`Location`), `89` (`Unit Name`), **`93` (`Rating`, `"1"`–`"5"` stars)**, `96` (`Camera Manufacturer`), `97` (`Camera Type`), `98` (`Camera Serial #`), `100` (`Camera Notes`), `104` (`Camera FPS`), `105` (`Shutter Type`), `107` (`ISO`), `108` (`White Balance Kelvin`), `109` (`White Balance Tint`), `110` (`Camera Model`), `112` (`Camera Firmware`), `113` (`Color Space`), `115` (`LUT Used`), `116` (`Lens Type`), `117` (`Lens Number`), `118` (`Lens Notes`), `134` (`Shutter Angle`), `135` (`Shutter`), `144` (`PAR Notes`), `146` (`Aspect Ratio`), `147` (`Gamma Notes`), `148` (`Color Space Notes`), `157` (`Colorist Notes`), `211` (`Audio Notes`), `304` (`Production Name`), and `336` (`Director`).
  - Repeated field `4`: arbitrary third-party / MAM plugin metadata entries (`f1` = UTF-8 key, `f2` = UTF-8 value, e.g. `Mimir.Item.Id`, `Mimir.Artifact`; `Column.Intrinsic.TapeName`, `Column.Intrinsic.LogNote`, and `Column.PropertyBool.Hide` map bidirectionally to Premiere `<ClipLoggingInfo>` / `Column.PropertyBool.Hide`). Media Pool bin colors live in `<Sm2MpFolder><ColorTag>` (`FOLDER_COLOR_*`). Implemented in `crates/nle-resolve/src/state.rs`.

## 6. Fairlight FlexBus Mixer, 5.1 Surround & Multi-Bus/Send Routing (`FLStudioModelBA`)

Stored inside `<Sm2Sequence><FieldsBlob>` under key `"FLStudioModelBA"` as Qt `qCompress` (`[u32be uncompressed_len][zlib]`). Its final `66 88 66 77` (`LastClient`) chunk contains columnar tables framed as `[u32le section_id]` followed by `(version=1, field_id, count, values)` records terminated by `0`:
- **Format Enum (`Sec0 0xBA` & `Sec7 0x1B4`)**: `1` = Mono, `2` = Stereo, **`13` = 5.1 Surround** (6 channels, matching `<Sm2TiTrack><SubType>` `0` = Stereo, `1` = Mono, **`4` = 5.1 Surround**, `256 + N` = Adaptive `N`-ch, and `VirtualAudioTrackBA` `AudioType` `4`).
- **Section `0` (Track channels)**:
  - `0x0AA` (`1` for surround, `0` mono/stereo), `0x0B4` (`0` mono, `1` multi-ch), `0x0B8` (`[1, …, -(width-1)]`), `0x0B9` (`[1..=width]`), `0x0BA` (format enum: `1`/`2`/`13`), `0x0BC` track names, `0x458` timeline audio track index (`0xFFFF_FFFF` on secondary channels of a multi-channel strip).
  - **Direct Bus Outputs**: `0x400` = direct output count (`1..=10`), `0x40B` = primary bus index, `0x40C..0x414` = additional direct output bus indices (`0xFFFF_FFFF` unused).
  - **FlexBus Sends**: `0x3FF` = send count (`0..=10`), `0x401..0x40A` = send target bus indices (`0xFFFF_FFFF` unused).
- **Section `7` (FlexBus buses)**: `0x0AA` main bus flag, `0x0BC` bus names, `0x1B4` bus format enum (`1` mono, `2` stereo, **`13` 5.1 Surround**; surround buses also set `0x4B5 = 0`, `0x10 = 1`, `0x0E = 0`), `0x10A`/`0x145`/`0x1A5` main vs. submix bus flags, `0x400`/`0x40B` parent bus routing index (`0xFFFF_FFFF` for main output bus), and `0x458` strip ID (`track_count + 1 + bus_idx`).
- **Post-bus tail**: Section `9` strip ID `0x458 = track_count`, `0x324 = track_count + bus_count`, `0x32F = track_count`. Implemented bidirectionally in `crates/nle-resolve/src/audio.rs`.

---

## 7. Color Page Primaries (`Corrector 1`) & Inspector Stabilization (`pLmVerTable` / DRX `Body`)

Resolve stores both Color Page serial node grades (`f1`) and Inspector Stabilization (`f3`) inside the clip's `<pLmVerTable><ListMgt::LmVersion><Body>` (`0x80` raw / `0x81` zstd DRX protobuf):

### Primaries – Color Wheels (`f1.f7[*].f9.f1`, Corrector `1`)

Each serial node `f7` carries Primary Corrector (`f1 = 1`) parameters under `f6.f2.f3` (`f1` = varint param ID, `f2.f1` = `f32le` value):

| Parameter ID (hex) | Decimal | Resolve UI Control | Wire Encoding (DRX ↔ UI) |
|---|---:|---|---|
| `0x0600_0004` | `100663300` | Hue | `(ui - 50.0) / 50.0` (neutral `0.0`) |
| `0x0600_0005` | `100663301` | Saturation | `ui / 50.0` (neutral `1.0`) |
| `0x0600_0018..1B` | `100663320..323` | Lift `R, G, B, Y` | `ui * 2.0` (neutral `0.0`) |
| `0x0600_001D..20` | `100663325..328` | Gain `R, G, B, Y` | `ui * 1.0` (neutral `1.0`) |
| `0x0600_0022..25` | `100663330..333` | Gamma `R, G, B, Y` | `ui * 4.0` (neutral `0.0`) |
| `0x0600_007D..7F` | `100663421..423` | Offset `R, G, B` | `(ui - 25.0) / 25.0` (neutral `0.0`) |
| `0x8600_000B` | `2248146955` | Lum Mix | `ui / 100.0` (neutral `1.0`) |
| `0x8600_00C1` | `2248147137` | Contrast | `ui * 1.0` (neutral `1.0`) |
| `0x8600_0110` | `2248147216` | Highlights | `ui * 1.0` (neutral `0.0`) |
| `0x8600_0111` | `2248147217` | Shadows | `ui * 1.0` (neutral `0.0`) |
| `0x8600_0112` | `2248147218` | Color Boost | `ui * 1.0` (neutral `0.0`) |
| `0x8600_0113` | `2248147219` | Mid/Detail | `ui * 1.0` (neutral `0.0`) |
| `0x8600_0115` | `2248147221` | Temp | `ui * 1.0` (neutral `0.0`) |
| `0x8600_0116` | `2248147222` | Tint | `ui * 1.0` (neutral `0.0`) |
| `0x8600_0052..54` | `2248147026..028` | Blur / Sharpen Radius `R, G, B` | `f1: f32` delta from neutral `0.50` (negative = Sharpen, e.g. `-0.02` at UI `0.48`); enable `0x8600_0136` (`f2 = 2`) |
| `0x8600_0506..09` | `2248148230..233` | Custom Curves `R, G, B, Luma` | `f8` message with repeated `f1` `{ f1: f32 x, f2: f32 y }` in `0..1023` (leading `(-1024, -1024)` sentinel); enables `0x8600_00BB/BD/BE/BF` (`f2 = 4`) |
| `0x8600_0301..03` | `2248147713..715` | HDR Wheels Contrast / Pivot / Sat | `f1: f32` globals; zones in `0x8600_0305` (`f16` repeated `f1` `{ f1: name, f2: exp, f5: temp, f6: tint, f7: sat }`); enable `0x8600_0309` (`f2 = 4`); node tool `0xC000_00DB` (`f4 = 1`) |
| `0x8600_0600..07` | `2248148480..487` | ColorSlice | `0x8600_0600..05` (`f1: f32` 6 globals), `0x8600_0606` (`f24` repeated `f1` `{ f1: 1, f2: density, f3: sat, f4: hue }` for 7 slices), `0x8600_0607` (`f12.f1` tail bytes); node tool `0xC000_00DC` (`f4 = 1`) |

### Inspector Stabilization (`f3`, Corrector `10`)

Stored under top-level node **`f3`** (`f8 = 84`, corrector `f9.f1.f1 = 10`):
- **Static settings (`f9.f1.f6.f2.f3`)**: `0x1030_0016` (`271581206`, mode/enabled varint `f2 = 8` for Perspective) and `0x1030_001D` (`271581213`, options varint `f4 = 0`).
- **Analyzed per-frame track (`f9.f1.f6.f2.f4`)**: repeated `f1` entries per frame (`f1 = frame * 2`) with 80-byte tracker sample data (`0x1030_0015`) and two 3×3 `f32` homography matrices (`0x1030_0017`, `0x1030_001A`).
- Implemented bidirectionally in `crates/nle-resolve/src/grade.rs` (`build_grade_and_stabilization_body`, `parse_resolve_grade_nodes`, `has_resolve_stabilization`).

---

## 8. Color Page Power Windows, Tracking, Magic Mask & OpenFX Nodes (`f1.f7`)

Verified against live **DaVinci Resolve Studio 21.2** exports (`MaskAndTrack_Sample_v1..v4.drp`):

### Coordinate Space
All Power Window positions (`Pan`, `Tilt`), Linear quad corner offsets (`0x0870_0014`), Circle radii (`0x8850_000d`), and Cloud Tracker 3×3 homographies (`0x8600_004f`) operate in **timeline pixels centered at `(0, 0)` with `+X` right and `+Y` up** (e.g. `X ∈ [-960, +960]`, `Y ∈ [-540, +540]` on `1920×1080`). Resolve's UI displays `Pan/Tilt = 50 + px / 81.92`.

### Linear Power Window (`Corrector 3`, `0x0870_xxxx` / `0x8870_xxxx`)
- `0x0870_0009..000C`: `Soft 1..4` (`wire = ui * 16.0`)
- `0x0870_0014`: 4 quad vertices (`f9` repeated `{ f1: f32 x, f2: f32 y }`) relative to `(Pan, Tilt)`
- `0x0870_0015` / `0x0870_0016`: `Pan` / `Tilt` center in timeline pixels
- `0x0870_0017` / `0x0870_0018`: `Size` / `Aspect` multipliers (`1.0` = UI `50.00`)
- `0x0870_001C` / `0x0870_001D`: centroid `(cx, cy)` of the 4 quad vertices
- `0x8870_000F`: **Enabled** (`2` = ON, `0` = OFF)
- `0x8870_0010`: **Invert** (`2` = ON, `0` = OFF)
- `0x8870_0012`: `Rotate` (`-deg / 180.0`)
- `0x8870_0013`: **Mask / Subtract** (`2` = ON, `0` = OFF) — punches this window out of other windows on the same node
- `0x8870_001E`: 3×3 perspective/tracker homography matrix (`f10`)

### Circle Power Window (`Corrector 4`, `0x0850_xxxx` / `0x8850_xxxx`)
- `0x0850_0001`: `Rotate` (`-deg / 180.0`)
- `0x0850_0004` / `0x0850_0006`: `1.0 - Aspect` and `Aspect` (`Aspect = rx / ry = ui / 50.0`, `1.0` for a circle)
- `0x0850_0005`: `Soft 1` (`wire = ui * 16.0`)
- `0x0850_000B` / `0x0850_000C`: `Pan` / `Tilt` center in timeline pixels
- `0x8850_0008`: **Enabled** (`2` = ON, `0` = OFF)
- `0x8850_0009`: **Invert** (`2` = ON, `0` = OFF)
- `0x8850_000A`: **Mask / Subtract** (`2` = ON, `0` = OFF)
- `0x8850_000D`: vertical radius `ry` in timeline pixels (`rx = ry * Aspect`)
- `0x8850_0010`: 3×3 perspective/tracker homography matrix (`f10`)

### Tracking Storage (Manual Keyframes vs. Auto Cloud Tracker)
- **Manual keyframes**: Repeated `f6` messages inside `Corrector 3` / `Corrector 4` where `f6.f1 = source_frame * 2` and `f6.f2` (`f1 = 2, f2 = 1`) carries updated `f3` parameter snapshots.
- **Auto Cloud Tracker**: Static base geometry at the reference frame in `f6[0]`, plus per-frame `f6[0].f2.f4` entries (`f1 = source_frame * 2`) storing parameter **`0x8600_004F`** (`f2.f10`) = **row-major 3×3 projective homography** $H$ mapping reference-frame centered pixel coordinates $(x, y, 1)^T \to (x'/w', y'/w')$.
- **Boolean combination rule**: All enabled non-Mask windows (`Mask = 0`) union together; all enabled Mask windows (`Mask = 2`) subtract from that union (each individually inverted first if `Invert = 2`).

### Magic Mask (`Corrector 2`, `0x8830_xxxx`)
- Stores user sample prompt coordinates `(x, y)` in `0x8830_0036` (`f4` keyed at `source_frame * 2`, `f23.f1.f2[].f3.{f1, f2}` normalized centered coords) and stroke metadata in `f10` (`0xC000_00B3`). Cached neural matte frames are not stored in the `.drp`.

### OpenFX Node Plugins (`f1.f7.f10`)
Color-node OpenFX plugins (built-in Resolve FX and third-party OFX) attach under `f1.f7.f10`:
- `0xC000_0001`: `f2 = 2` (enabled)
- `0xC000_0049`: `f5 = "<plugin_id>"` (e.g. `com.blackmagicdesign.resolvefx.gaussianblur`, `com.blackmagicdesign.resolvefx.mosaicblur`, `me.aagedal.ofx.multilayeranonymizer`)
- `0xC000_005E`: `f5 = "<context>_<uuid>_<node_id>"` (`OfxImageEffectContextFilter` for built-in Resolve FX, `OfxImageEffectContextGeneral` for third-party OFX)
- `0xC000_0063` / `0xC000_00D2`: `f4 = 1`
- `0xC000_0087`: `f21` parameter table `{ f1: 0x4F4659 ("OFY"), f2: plugin_id, f3: context, f4: 1, f5: repeated { f1: param_name, f2: { f1: int | f2: f64le | f3: bool | f5: str } } }` (e.g. `HStrength` for Gaussian Blur, `blurRadius`/`distortAmount`/`frostedGlass` for Redact Anonymizer).

---

## 9. Titles (`Rich` / Fusion `Text+`), Subtitles (`SubtitleTrackVec`) & Adjustment Clips

Verified directly against live **DaVinci Resolve Studio 21.2** exports (`Titles, Subtitles and Adjustment Layers.drp`):

- **Adjustment Clips (`<Sm2TiVideoClip PrettyType="Adjustment Clip">`)**:
  - Stored on normal `VideoTrackVec` tracks with empty `<MediaFilePath/>`, no `<MediaRef>`, `<In>` set to sequence start TC, and `<FieldsBlob>` containing `f1.f4 = 1` + `f2 = 0000000000000006ffffffffffffffff`.
  - Carries full `<pLmVerTable>` Color Page grades AND `<EffectFiltersBA>` (Transform, Opacity/Blend, Video Fade Handles, and Edit-page OpenFX under Filter `50`, Param `109`, e.g. `com.blackmagicdesign.resolvefx.blankingfill`).
- **Basic Title (`<Sm2TiGenerator PrettyType="Rich">`)**:
  - Stored in `EffectFiltersBA` **Filter `48` (`0x30`), Param `15` (`0x0F`)** (`f3` current / `f4` default, `c.f1.k.f8` binary struct): `u32le total_len`, 29-byte header (`0b b1 00 00 ... "ba\`"`), `text_block` containing UTF-16LE text (`u32le(byte_len + 4)` prefix), and `style_block` containing UTF-16LE font family, `f32le` font size, UTF-16LE font style, and UTF-16LE `#rrggbb` color.
- **Fusion `Text+` Title (`<Sm2TiVideoClip PrettyType="Fusion Title">`)**:
  - `<FieldsBlob>` sets `f1.f1.f4 = "Text+"`, `f1.f1.f9 = "Text+"`, `f1.f4 = 1`.
  - `<CompositionTable><Sm2TiCompositionTable><CompositionBA>` is Qt `qCompress` (`[u32be][zlib]`) wrapping a version-1 keyed-dict (`count`, `0_name`, `0_mediaIdList`, `0_data`) whose `0_data` contains a Lua `Composition { ..., Compressed = true, }\0` header followed by `[u32le uncompressed_len][zlib]` containing the inner `TextPlus` Lua tool (`StyledText`, `Font`, `Style`, `Size` normalized to 1080p, `Red1`/`Green1`/`Blue1`, `Center` with `+Y` up, `HorizontalJustificationNew`, `Enabled2`/`Offset2` drop shadow, `Enabled4` background).
- **Subtitles (`<SubtitleTrackVec><Element><Sm2TiTrack>` with `<Type>2</Type>`)**:
  - Individual cues are `<Sm2TiGenerator PrettyType="Subtitle">` with `<Name>` = cue text, `<Start>`/`<Duration>` in sequence frames, and `<FieldsBlob>` protobuf `f1` holding word tokens (`f14`), word start/end ticks (`f15`/`f16` in `frame * 2`), and cue start frame (`f21`).
  - **Styled Subtitle Tracks** store a track-level Fusion `Text+` template clip inside `<Sm2TiTrack><FusionCompHolderItems>` (e.g. `Templates/Edit/Titles/Subtitles/Yellow with Solid Shadow`).
  - Implemented bidirectionally in `crates/nle-resolve/src/titles.rs`.

---

## 10. Attached Proxy Media (`Sm2MpVideoClip/FieldsBlob.f2`)

Verified directly against live **DaVinci Resolve Studio 21.2** exports (`ResolveProxy_Sample.drp`, covering both MAM-attached proxies and Resolve-generated ProRes Proxy `.mov` files):

- Clips without proxies have only `f1` in their root `<Sm2MpVideoClip><FieldsBlob>`.
- Clips with an attached or generated proxy store a version-1 keyed-dict at root protobuf field **`f2`** containing:
  - `VIDEO_INFO` (`qtype = 12`, QByteArray → version-1 keyed-dict):
    - `DbType` (`qtype = 10`, UTF-16BE): `"BtVideoInfo"`
    - `UniqueId` (`qtype = 10`, UTF-16BE): UUID
    - `VideoMetadata` (`qtype = 12`): `BtVideoMetadata` keyed-dict
    - `Time` (`qtype = 12`): `BtVideoTime` keyed-dict (`StartFrame = 0`, `NumFrames`, `FrameRate` 16B `[f64le fps, 0u64]`, and optional `Timecode` QString when non-zero SMPTE TC)
    - `Radiometry` (`qtype = 12`): radiometry protobuf
    - `Proxy` (`qtype = 12`): `BtVideoProxy` keyed-dict (`DataManagerID = 50`)
    - `Geometry` (`qtype = 12`): `BtGeometry` keyed-dict (`Resolution` 16B `[u64be w, u64be h]`, `FrameSize`, optional `PixelAspectRatio` `qtype = 135` when non-square)
    - `Clip` (`qtype = 12`): `0x80`/`0x81`-wrapped `BtClip` protobuf (`f1` = proxy directory UTF-8, `f2` = proxy filename UTF-8, `f3` = mtime ctime string, `f5` = video codec FourCC e.g. `avc1`/`apco`/`HDMV`, `f6` = proxy filename, `f7` = UUID, `f13` = file mtime µs, `f15 = 2`, `f16 = 100`, `f18` = container demuxer ID: `16384` MOV/MP4, `16396` MXF, `16398` MPEG-TS — **required**, omitting `f18` shows `Online Status: Proxy` but renders "Media Offline")
  - `AUDIO_TRACKS_EXTENTS` (`qtype = 9`, Qt `QVariantList` of `qtype = 12` 16-byte `[start_sec: f64le, dur_sec: f64le]` items, one per physical audio track in `TracksBA`)
  - `AUDIO_INFO_VEC` (`qtype = 9`, Qt `QVariantList` of `qtype = 12` `BtAudioInfo` keyed-dicts with `UniqueId`, `TracksBA`, `DbType = "BtAudioInfo"`, and proxy `Clip` carrying `f1`/`f2`/`f3`/`f5` audio codec e.g. `AAC`/`Linear PCM`, `f13`, `f15 = 2`, `f16 = 100`, `f18` demuxer ID, `f19 = 16`)
- Note: `decode_keyed_fields` in `crates/nle-resolve/src/binary.rs` must support Qt `QVariantList` (`kind = 9`) and `QVariantMap` (`kind = 8`) in order to parse `FieldsBlob.f2` on real Resolve 21.2 projects.

---

## 11. Source Clip Markers, Marker Keywords & Source In/Out (`Sm2MpItemLockableBlob`)

Verified directly against live **DaVinci Resolve Studio 21.2** exports (`Metadata_SourceClipMarkers.drp`):

- **Source Clip Markers & Clip Colors (`Sm2MpItemLockableBlob` in `project.xml`)**:
  - Attached via `<BlobOwner>` = `<Sm2MpVideoClip DbId="...">` / `<Sm2MpAudioClip DbId="...">`.
  - Uses the same wrapper protobuf as timeline/clip lockable blobs:
    - **`f2`**: Source clip markers map (repeated `f2` entries with `f1.f1 = offset * 2`, `f2 = [ver=2:u32be][len:u32be]` + inner `f1`: `f1` = color bitmask, **`f2` (repeated UTF-8 bytes) = marker keywords**, `f3[0]` = comment/note, `f3[1]` = duration as decimal ASCII string, `f3[2]` = marker name).
    - **`f3`**: Optional Media Pool item metadata (`BtMetadataLockableBlob` inner format).
    - **`f5`**: Clip color enum (`enum * 2`).
- **Source Clip Mark In / Mark Out**:
  - Stored directly on `<Sm2MpVideoClip>` / `<Sm2MpAudioClip>` as 0-based `<MarkInVideo>`, `<MarkOutVideo>` (inclusive last frame/field), `<MarkInAudio>`, and `<MarkOutAudio>`.
- **Interlaced Field-Rate Coordinate Quirk (`ScanType > 0`)**:
  - For interlaced media (`BtVideoInfo/Geometry` `ScanType > 0`, e.g. 1080i50 `ScanType = 2`, `FrameRate = 25.0`), Resolve stores source clip marker offsets, marker durations, `<MarkInVideo>`, `<MarkOutVideo>`, and `<CurPlayheadPosition>` at **field rate (`2 × FrameRate`)** rather than frame rate — divide by 2 to normalize to `FrameRate` frames.

---

## 12. Regenerating the Reference Corpus

With DaVinci Resolve Studio running (or installed at `/Applications/DaVinci Resolve`):

```bash
python3 scripts/resolve/build_resolve_corpus.py --media-dir /path/to/TestVideo --output-dir /tmp/resolve-corpus
python3 scripts/resolve/build_resolve_respeed_attrs.py --media-dir /path/to/TestVideo --output-dir /tmp/resolve-corpus
```

> **API tip:** Call `projectManager.SaveProject()` before `projectManager.ExportProject(...)` when exporting a single-timeline project without switching timelines so Resolve flushes the active `SeqContainer/*.xml` into the `.drp`.

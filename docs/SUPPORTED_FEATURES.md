# Supported Features & Compatibility Matrix

Detailed tracking of format read/write coverage, feature fidelity across NLEs, live-app verification status, and known limitations for **Aagedal NLE Project Converter**.

For technical wire-format details, see [PREMIERE_2026_SCHEMA.md](PREMIERE_2026_SCHEMA.md) and [RESOLVE_21_SCHEMA.md](RESOLVE_21_SCHEMA.md). For upcoming work and open verification items, see [TODO.md](../TODO.md).

---

## Format Read / Write Matrix

| Format | Extensions | Read | Write | Live-Verified Version & Notes |
|---|---|:---:|:---:|---|
| **Adobe Premiere Pro** | `.prproj` | Yes | Yes | Verified live against **Premiere Pro 2026 (`26.5.3`, `Version="45"`)**. Earlier Premiere Pro versions may reject native `.prproj` output (use FCP7 XML `.xml` as fallback). |
| **DaVinci Resolve** | `.drp`, `.drt` | Yes | Yes (`.drp`) | Verified live against **DaVinci Resolve Studio 21.2 (`DbPrjVer="17"`)**. Earlier Resolve versions may reject native `.drp` output (use `.fcpxml` or `.otio` as fallback). |
| **Final Cut Pro** | `.fcpbundle`, `.fcpxml`, `.fcpxmld` | Yes | Yes (`.fcpxml` 1.11) | Pure-Rust `.fcpbundle` CoreData SQLite / `NSKeyedArchiver` plist reader, FCPXML 1.8–1.15 reader, and `.fcpxml` 1.11 writer live-verified against **Final Cut Pro 11** (including native `FFAdjustmentEffect` adjustment clips, titles, captions, and magnetic-timeline attached multi-channel audio components). |
| **Avid Media Composer** | Project folder, `.avp`, `.avb` | Yes | Via `.aaf` | Pure-Rust `DomainDJBO` / `AObjDoc` reader verified against **Media Composer 26.8** (`Interlaced50i`: bins, interlaced/progressive `CDCI` & `PCMA` media resolution, multi-track video & individually trimmed mono audio `A1..A8`, `PVOL` clip gain/pan + `CTRL` volume keyframes, `Avid Titler+` titles, tracked `BZFX` Paint/Blur masks, `EFF2_RGB_COLOR_CORRECTION` primary grades, and video/audio transitions). |
| **Kdenlive** | `.kdenlive` | Yes | Yes | Pure-Rust MLT 7 / Kdenlive 23–26+ reader & writer verified against **Kdenlive 26.08.3** (multi-sequence, multi-mono audio streams, `timewarp`, `timeremap` variable speed ramps, `qtblend` transforms/opacity/blend modes, fade handles, transitions, `kdenlivetitle` titles, `.ass`/`.srt` subtitle sidecars, linked clip groups, guides & bins). |
| **OpenTimelineIO** | `.otio`, `.otiod`, `.otioz` | Yes | Yes (`.otio`) | Reads `Timeline.1`, `SerializableCollection.1`, nested `Stack.1`, `.otiod`/`.otioz` bundles, and `media_references`. Writes `Timeline.1` (single) or `SerializableCollection.1` (multi-sequence), auto-flattening nested/multicam clips. |
| **FCP7 XML (XMEML)** | `.xml` | Yes | Yes | XMEML v4/v5. Reader auto-detects `<fcpxml>` inside `.xml` files. Writer auto-flattens nested/multicam clips. |
| **CMX 3600 EDL** | `.edl` | Yes | Yes | Cuts, dissolves/wipes, `BL` gaps, `M2` retiming/reverse/freeze, `* FROM CLIP NAME:` / `* SOURCE FILE:`, Avid `* LOC:` & Resolve pipe markers, and `A1`–`A4` audio. |
| **AAF** | `.aaf` | Yes | Experimental | Pure-Rust OLE2/CFB Structured Storage (v3/v4) AAF v1.1 reader & writer. `.aaf` output is pending live Avid Media Composer / Pro Tools / Resolve import verification. |

---

## Feature Matrix by Category

Legend: **R/W** = Read & Write · **R** = Read only · **W** = Write only · **Partial** = Subset supported (see notes) · **Flat** = Flattened on export · **—** = Not supported by format or not yet implemented

### 1. Project Structure, Bins & Media

| Feature | Premiere Pro (`.prproj`) | DaVinci Resolve (`.drp`) | Final Cut Pro (`.fcpbundle` / `.fcpxml`) | FCP7 XML (`.xml`) | OTIO (`.otio`) | EDL (`.edl`) | AAF (`.aaf`) |
|---|:---:|:---:|:---:|:---:|:---:|:---:|:---:|
| Multi-sequence projects | R/W | R/W | R/W | R/W | R/W | Single seq | R/W |
| Selective sequence export | Yes | Yes | Yes | Yes | Yes | Yes | Yes |
| Bin / Media Pool folder hierarchy | R/W | R/W | R (Events) | R/W | — | — | — |
| Unplaced / unused bin media (`include_unused_media`) | R/W *(skips proxy dupes)* | R/W | R | R/W | — | — | — |
| Exact rational frame rates & start TC (`MZ.ZeroPoint`, `tcStart`) | R/W | R/W | R/W | R/W | R/W | R/W (NDF/DF) | R/W |
| Native codec metadata (ProRes, HEVC, AVC, MXF, RAW, WAV/MP3/FLAC) | R/W | R/W *(scaffold + codec patch)* | R | — | — | — | Partial (CDCI/PCM) |
| Prefix-based media path relinking & missing media inspection | All formats | All formats | All formats | All formats | All formats | All formats | All formats |

### 2. Metadata & Clip Attributes

| Feature | Premiere Pro (`.prproj`) | DaVinci Resolve (`.drp`) | Final Cut Pro (`.fcpbundle` / `.fcpxml`) | FCP7 XML (`.xml`) | OTIO (`.otio`) | EDL (`.edl`) | AAF (`.aaf`) |
|---|:---:|:---:|:---:|:---:|:---:|:---:|:---:|
| Standard clip metadata (Description, Comments, Scene, Shot, Take, Good Take, Keywords, Tape Name, etc.) | R/W | R/W | R (`.fcpbundle`) | R/W (`logginginfo`) | — | R/W (`Tape Name` / reel) | Partial |
| Linked proxy media & custom clip display names | R/W (`<IsProxy>`) | R/W (`FieldsBlob` proxy + label) | — | — | — | — | — |
| Custom / third-party MAM metadata | R/W (`Project.Metadata.Schema`) | R/W (`ThirdPartyMetadata`) | Intentionally omitted | Intentionally omitted | Intentionally omitted | Intentionally omitted | Intentionally omitted |
| Interpret Footage: FPS override & Start TC override | R/W | R/W | R | R/W | R/W | R/W (TC) | R/W (TC) |
| Pixel Aspect Ratio (PAR) override | R/W | R/W | R | — | — | — | — |
| Alpha Mode (`None`, `Straight`, `Premultiplied`) | R/W | R/W (`Radiometry f6`) | R | — | — | — | — |
| Data Levels (`Auto`, `Video`, `Full`) | R/W | R/W (`Radiometry f13`) | R | — | — | — | — |

### 3. Timeline Editing, Containers & Annotations

| Feature | Premiere Pro (`.prproj`) | DaVinci Resolve (`.drp`) | Final Cut Pro (`.fcpbundle` / `.fcpxml`) | FCP7 XML (`.xml`) | OTIO (`.otio`) | EDL (`.edl`) | AAF (`.aaf`) |
|---|:---:|:---:|:---:|:---:|:---:|:---:|:---:|
| Multi-track video & audio, gaps/blanks, disabled clips | R/W | R/W | R/W *(connected lanes)* | R/W | R/W | R/W | R/W |
| Linked video + audio clip groups | R/W (`<Link>`) | R/W (`FieldsBlob`) | R/W *(deduplicated)* | R/W (`<link>`) | — | — | — |
| Nested sequences | R/W | R/W (`Sm2MpTimelineClip`) | R/W (`<ref-clip>`) | R / Flat on W | R (`Stack.1`) / Flat on W | Flat | R/W |
| Compound clips | R/W *(nested seq)* | R/W (`Sm2MpCompoundClip`) | R/W (`<ref-clip>`) | Flat on W | R (`Stack.1`) / Flat on W | Flat | R/W |
| Multicam clips & active camera angle cuts | R/W (`IsMulticam`) | R/W (`Sm2MpMulticamClip`) | R/W (`<mc-clip>`) | Flat on W | Flat on W | Flat | Flat |
| Optional flatten pass (`--flatten-nested` / GUI toggle) | Yes | Yes | Yes | Auto-flat | Auto-flat | Auto-flat | Optional |
| Video & audio transitions (Cross Dissolve, Dip, Constant Power/Gain, Exponential Fade) | R/W | R/W | R/W | R/W | R/W | R/W | R/W |
| Video & audio clip fade handles (`fade_in_frames` / `fade_out_frames`) | R/W *(transition synthesis)* | R/W (Filters `72` / `124`) | R/W (`fadeIn`/`fadeOut`) | R/W | Partial | — | — |
| Sequence, track & clip markers (name, comment, duration, color) | R/W (`DVAMarker`) | R/W (`LockableBlob`) | R/W | R/W | R/W | R/W (`* LOC:` / Resolve pipe) | R/W (`EventMobSlot`) |
| Clip label colors | R/W | R/W | — | R/W | — | R/W (`* RESOLVE COLOR:`) | — |

### 4. Transform, Compositing & Keyframe Curves

| Feature | Premiere Pro (`.prproj`) | DaVinci Resolve (`.drp`) | Final Cut Pro (`.fcpbundle` / `.fcpxml`) | FCP7 XML (`.xml`) | OTIO (`.otio`) | EDL / AAF |
|---|:---:|:---:|:---:|:---:|:---:|:---:|
| Position, Uniform Scale, Non-Uniform Scale (X/Y), Rotation, Anchor Point | R/W | R/W (`EffectFiltersBA` Filter `4`) | R/W (`<adjust-transform>`) | R/W (`Basic Motion`) | Partial (metadata) | — |
| Transform keyframe curves (Position, Scale X/Y, Rotation, Anchor) | R/W | R/W (`f10` `0x000C` / `0x0034`) | R/W | R/W | Partial | — |
| Crop Left / Right / Top / Bottom (static & keyframed) | R/W | R/W (Filter `6` + Softness) | R/W (`<adjust-crop>`) | R/W | — | — |
| Horizontal & Vertical Flip (`Flip H` / `Flip V`) | R/W (`AE.ADBE Horizontal/Vertical Flip`) | R/W (Filter `4` Params `50`/`51`) | R/W *(negative scale)* | — | — | — |
| Opacity (static & keyframed) | R/W (`AE.ADBE Opacity`) | R/W (Filter `2` Param `1`) | R/W (`<adjust-blend>`) | R/W | Partial | — |
| Blend / Composite Modes (26 modes) | R/W | R/W (Filter `2` Param `0`) | R/W | R/W | — | — |

### 5. Retiming & Variable Speed Ramps

| Feature | Premiere Pro (`.prproj`) | DaVinci Resolve (`.drp`) | Final Cut Pro (`.fcpbundle` / `.fcpxml`) | FCP7 XML (`.xml`) | OTIO (`.otio`) | EDL (`.edl`) | AAF (`.aaf`) |
|---|:---:|:---:|:---:|:---:|:---:|:---:|:---:|
| Constant speed (`50%`, `200%`, etc.) | R/W | R/W (`MediaTimemapBA`) | R/W (`<timeMap>`) | R/W | R/W (`LinearTimeWarp`) | R/W (`M2`) | R/W (`VideoSpeedControl`) |
| Reverse playback (`-100%`) | R/W (`PlayBackwards`) | R/W | R/W | R/W | R/W | R/W (`M2`) | R/W |
| Freeze frames (`0%`) | R/W | R/W | R/W | R/W | R/W (`FreezeFrame`) | R/W (`M2`) | R/W |
| Multi-point variable speed ramps (`SpeedKeyframe`) | R/W *(video; sharp & eased)* | R/W (`Mode=2` Bezier handles) | R/W (OZML + `<timeMap>`) | R/W (`graphdict`) | — | — | — |
| Smooth ease-in / ease-out speed transitions | R/W (`type=7/8` pairs) | R/W (48-byte `f3` handles) | R/W | — | — | — | — |
| Frame interpolation (`Frame Sampling`, `Frame Blending`, `Optical Flow`) | R/W (`TimeInterpolationType`) | R/W (Filter `44` `RetimeProcess`) | R/W | R/W (`FrameBlending`) | — | — | — |
| Audio pitch preservation (`MaintainAudioPitch`) | R/W | R/W | R/W | — | — | — | — |

### 6. Color Grading

| Feature | Premiere Pro (`.prproj`) | DaVinci Resolve (`.drp`) | Other Formats |
|---|:---:|:---:|:---:|
| Primary Basic Correction (Exposure, Contrast, Highlights, Shadows, Whites, Blacks, Temp, Tint, Saturation) | R/W (`AE.ADBE Lumetri`) | R/W (DRX Serial Node `Corrector 1`) | Review marker |
| Creative Vibrance / Sharpen ↔ Color Boost / Mid/Detail | R/W | R/W | Review marker |
| Color Wheels (Shadows / Midtones / Highlights ↔ Lift / Gamma / Gain + Offset) | R/W (`ParameterID=47`) | R/W (DRX Primary Wheels) | Review marker |
| Advanced DRX grading (Primary Hue, Custom Curves, HDR Wheels, ColorSlice, Color-page Blur/Sharpen) | Partial *(HDR Global + Sharpen approximated; Curves/ColorSlice flagged)* | R/W (native DRX nodes) | Review marker |
| LUTs & HSL Secondary | Detected & flagged for review | Detected & flagged for review | Review marker |

### 7. Audio Mixing & Routing

| Feature | Premiere Pro (`.prproj`) | DaVinci Resolve (`.drp`) | Final Cut Pro (`.fcpbundle` / `.fcpxml`) | FCP7 XML (`.xml`) | OTIO / EDL / AAF |
|---|:---:|:---:|:---:|:---:|:---:|
| Mono, Stereo, 5.1 Surround & expanded per-channel layouts | R/W (`ChannelType`, `LAYOUT_51`) | R/W (`SubType`, `VirtualAudioTracksBA`, `FLStudioModelBA`) | R/W (`audioComponentsLayoutMap` + `<audio-channel-source>`, J/L-cuts, per-ch active/vol/fades) | R/W | Partial |
| Multi-bus / Submix audio routing (direct outs & sends) | R/W (`AudioTrackGroup` / `SubMixTracks`) | R/W (Fairlight FlexBus Section `7` + sends/multi-outs) | — | — | — |
| Clip volume (dB, static & keyframed) | R/W (`Internal Volume Stereo/Mono`) | R/W (Filter `124` Param `95`) | R/W (`<adjust-volume>`) | R/W (`Audio Levels`) | Partial |
| Audio pan / balance (static & keyframed) | R/W (`AE.ADBE Panner`) | R/W (Filter `144` Param `96`) | R/W (`<adjust-panner>`) | — | — |
| Audio pitch shift (semitones) | R/W (`AE.ADBE PitchShifter`) | R/W (Filter `134` Param `140`) | — | — | — |

### 8. Effects, Tracked Masks & Third-Party Plugins

| Feature | Premiere Pro (`.prproj`) | DaVinci Resolve (`.drp`) | Final Cut Pro (`.fcpbundle` / `.fcpxml`) |
|---|:---:|:---:|:---:|
| Native censoring Blur & Mosaic / Pixellate | R/W (`Impact_Blur_FX`, `Impact_Mosaic_FX`; reads legacy Gaussian Blur / Mosaic) | R/W (Color Page OFX `gaussianblur` / `mosaicblur`) | R/W (Gaussian Blur / Pixellate) |
| Vector shape masks (Ellipse, 4-corner Quad, cubic Bezier) | R/W (`AE.ADBE AEMask2`) | R/W (Power Windows `Corrector 3` & `4`) | R/W (`<filter-video-mask>` / `<mask-shape>`) |
| Negative / occlusion masks (`Add`, `Subtract`, `Intersect` + `Invert` normalization) | R/W | R/W (`Mask` + `Invert`, De Morgan normalized) | R/W |
| Tracked masks (manual keyframes & per-frame 3×3 projective homography) | R/W (`Tracker` 104-byte col-major matrices) | R/W (manual `f6` + Cloud Tracker `0x8600_004F`) | R/W (`<keyframeAnimation>` / OZML curves) |
| AI segmentation mask detection & review markers (prompts extracted where available) | R (`Object Mask`, `Type=4`) | R (`Magic Mask`, `Corrector 2`) | R (`Magnetic Mask` / `Auto Mask` in `.fcpbundle`) |
| Stabilization activation (attached ready to analyze in target NLE) | R/W (`Warp Stabilizer`) | R/W (`Inspector Stabilization`, `f3`) | Catalog mapping + review marker |
| Built-in cross-NLE effect equivalency catalog (30 rules: Ultra Key, DeNoise, EQ, Dynamics, Morph/Smooth Cut, etc.) | Interactive mapping + review markers | Interactive mapping + review markers | Interactive mapping + review markers |
| Local third-party plugin scanner (Premiere MediaCore, Resolve OFX, FCP FxPlug / Motion Templates, AU, VST3) | Auto-detect + direct attachment | Auto-detect + direct OFX node attachment (incl. parameter mapping) | Auto-detect + direct attachment |
| Reusable JSON effect mapping presets | CLI & GUI | CLI & GUI | CLI & GUI |

### 9. Titles, Subtitles / Captions & Adjustment Layers

| Feature | Premiere Pro (`.prproj`) | DaVinci Resolve (`.drp`) | Final Cut Pro (`.fcpbundle` / `.fcpxml`) |
|---|:---:|:---:|:---:|
| Basic Titles, Fusion `Text+` & Essential Graphics Titles (text, font, size, color, alignment, position, vertical text, shadow, background) | R/W (`GRFV` + `AE.ADBE Text` `Source Text` FlatBuffer) | R/W (Basic Title `Rich` Filter `48` Param `15` & Fusion `Text+` `CompositionBA`) | R/W (`<title>` + `<text>` / `<text-style-def>`) |
| Subtitles / Captions & styled subtitle tracks (multi-line text, track style, language code) | R/W (`DataTrackGroup` → `CaptionDataClipTrack`, `CaptionDataTemplateStyle`, `FormattedTextData`) | R/W (`SubtitleTrackVec`, `PrettyType="Subtitle"`, `<FusionCompHolderItems>` styled `Text+` template) | R/W (`<caption>` iTT role + `<text>` / `<text-style-def>`) |
| Adjustment Layers / Adjustment Clips (preserving grades, transforms, opacity, blend modes & effects) | R/W (Synthetic `BLKK` `<AdjustmentLayer>true</AdjustmentLayer>` + `AE.ADBE Geometry2`) | R/W (`PrettyType="Adjustment Clip"`, Color Page grades, `EffectFiltersBA`, Edit-page ResolveFX OFX) | R/W (`Adjustment Layer` `<title>`) |

---

## Desktop GUI & CLI Features

- **Native GPUI Desktop App (`aagedal-nle-converter`)**:
  - Drag-and-drop project loading, sequence checklist with per-sequence stats (tracks, clips, transitions, retimes, speed ramps, nested/multicam counts, audio buses).
  - Interactive effect mapping table with built-in catalog equivalents, detected cross-NLE local plugins, marker-only/skip overrides, and reusable JSON presets.
  - Multi-rule prefix media path relinker with one-click common prefix auto-detection, live rule match counters, and expandable missing media viewer.
  - Persistent user settings (`settings.json`), conversion report summary, and Reveal-in-Finder integration.
- **CLI (`nle-convert`)**:
  - `inspect`: project summary, effect plan, `--missing-media`, `--save-preset`, `--json`.
  - `convert`: direct conversion with `--preset`, `--effect-policy`, repeatable `--relink FROM=TO`, repeatable `--sequence`, `--flatten-nested`, `--no-bins`, `--no-unused-media`, `--no-markers`, `--no-clip-colors`, `--no-grades`, `--no-fx-markers`, and `--json`.
  - `plugins`: scans and lists locally installed cross-NLE third-party plugins (`--all`, `--json`).
  - `demo`: generates a synthetic `.prproj` sample project for testing.

---

## Known Limitations & Live-Verification Status

1. **Inherent NLE-exclusive data**: Proprietary analysis caches cannot be copied verbatim across NLEs and must be re-analyzed in the target app:
   - **Stabilization**: Warp Stabilizer / Resolve Stabilization are attached unanalyzed (ready to click Analyze/Stabilize) with a review marker carrying source settings.
   - **AI Masks**: Magic Mask, Object Mask, Magnetic Mask, and Auto Mask neural mattes are cache-backed; their presence (and prompt points where available) is detected and annotated with review markers.
   - **Advanced Color**: Lumetri Curves, HSL Secondary, and LUTs (and multi-node Resolve PowerGrades / Fusion comps) are flagged with review markers rather than approximated silently.
2. **Premiere Pro audio variable speed ramps**: Premiere Pro does not support keyframed Time Remapping on audio clips; audio clips with variable speed ramps fall back to their average constant speed with a conversion warning.
3. **Variable Frame Rate (VFR) media in generated `.prproj`**: VFR `.mp4` assets whose average frame ticks differ from rounded CFR values may appear offline on initial Premiere Pro open until relinked manually.
4. **Live-import verification status**:
   - **Live-verified**: Final Cut Pro 11 (`.fcpxml` 1.11 from `.fcpbundle`, `.drp`, and `.prproj`), DaVinci Resolve Studio 21.2 (`.drp` incl. MXF demuxer/codec sniff, anamorphic PAR, multi-mono audio, titles, subtitles, and adjustment clips), and Adobe Premiere Pro 2026 (`.prproj` incl. bottom-up `FormattedText` FlatBuffers + `BinaryHash` for Essential Graphics Titles & Captions, 4-channel multi-mono MXF audio, native `OriginalPAR` anamorphic handling, and Adjustment Layer `AE.ADBE Geometry2` with verified `ParameterID` mapping — `Uniform Scale=11`, `Scale Height=3`, `Scale Width=4`, `Rotation=7`, `Opacity=8`).
   - **Pending**: Generated `.prproj` clips with keyframed `Time Remapping` and `Pitch Shifter` (unit & round-trip tested; additional live Premiere Pro 2026 GUI import checks recommended), and generated `.aaf` files imported into Avid Media Composer, Pro Tools, and DaVinci Resolve.

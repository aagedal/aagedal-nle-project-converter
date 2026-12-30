# Supported Features & Compatibility Matrix

Detailed tracking of format read/write coverage, feature fidelity across NLEs, live-app verification status, and known limitations for **Aagedal NLE Project Converter**.

For technical wire-format details, see [PREMIERE_2026_SCHEMA.md](PREMIERE_2026_SCHEMA.md) and [RESOLVE_21_SCHEMA.md](RESOLVE_21_SCHEMA.md). For upcoming work and open verification items, see [TODO.md](../TODO.md).

---

## Format Read / Write Matrix

| Format | Extensions | Read | Write | Live-Verified Version & Notes |
|---|---|:---:|:---:|---|
| **Adobe Premiere Pro** | `.prproj`, `.prodset` (Productions) | Yes | Yes | Verified live against **Premiere Pro 2026 (`26.5.3`, `Version="45"`)**, with built-in lossless **Project & Production Downgrader** (`CS4` `v22` – `2026` `v45` / `2027` `v46`, including 2026 sparse-to-dense reconstruction) and `--premiere-version` / GUI version targeting for older Premiere Pro releases. |
| **DaVinci Resolve** | `.drp`, `.drt` | Yes | Yes (`.drp`) | Verified live against **DaVinci Resolve Studio 21.2 (`DbPrjVer="17"`)**. Earlier Resolve versions may reject native `.drp` output (use `.fcpxml` or `.otio` as fallback). |
| **Final Cut Pro** | `.fcpbundle`, `.fcpxml`, `.fcpxmld` | Yes | Yes (`.fcpxml` 1.11) | Pure-Rust `.fcpbundle` CoreData SQLite / `NSKeyedArchiver` plist reader, FCPXML 1.8–1.15 reader, and `.fcpxml` 1.11 writer live-verified against **Final Cut Pro 11** (including native `FFAdjustmentEffect` adjustment clips, titles, captions, and magnetic-timeline attached multi-channel audio components). |
| **Avid Media Composer** | Project folder, `.avp`, `.avb` | Yes | Via `.aaf` | Pure-Rust `DomainDJBO` / `AObjDoc` reader verified against **Media Composer 26.8** (`Interlaced50i`: bins, interlaced/progressive `CDCI` & `PCMA` media resolution, multi-track video & individually trimmed mono audio `A1..A8`, `PVOL` clip gain/pan + `CTRL` volume keyframes, `Avid Titler+` titles, tracked `BZFX` Paint/Blur masks, `EFF2_RGB_COLOR_CORRECTION` primary grades, and video/audio transitions). |
| **Kdenlive** | `.kdenlive` | Yes | Yes | Pure-Rust MLT 7 / Kdenlive 23–26+ reader & writer (`docproperties.version=1.1`, `patchversion=1`, verified against **Kdenlive 26.08.3**: multi-sequence & native nested sequences, dual-playlist same-track mixes, multi-mono audio streams, `timewarp`, `timeremap` speed ramps, `qtblend` transforms/`rotate_anchor`/opacity/blend modes, `qtcrop` keyframed crop, `rbpitch` audio pitch, structured color grading `lift_gamma_gain`/`avfilter.eq`/`exposure`/`colortemperature`/`curves`, `rotoscoping`/`alphaspot` `mask_start`+`mask_apply` vector masks, native disabled clips, linked proxies, clip tags/metadata, ranged guides & clip markers, `kdenlivetitle` titles, multi-track & multi-layer `.ass`/`.srt` subtitles, linked clip groups & bins). |
| **OpenShot** | `.osp` | Yes | Yes | Pure-Rust OpenShot 2.x–4.x JSON `.osp` reader & writer derived from `OpenShot/openshot-qt` & `OpenShot/libopenshot` (unified layers ↔ linked video/audio tracks, `@assets`/relative path resolution, `proxy_reader`, clip tags, keyframed Transform/Anchor/Opacity/Blend/Flip/Perspective, `Crop` effect & legacy 2.5.x crop, `time` speed ramps/reverse/freeze, `ColorGrade` + `Brightness`/`Saturation`/`Hue` incl. wheels & RGB curves, `Blur`/`Pixelate` region masks, `PitchShift` & audio effects, `QtTextReader`/`direct_text` & SVG titles, `Caption` WebVTT subtitles, `Mask` transitions, and markers; auto-flattens nested/multicam on write; legacy 1.x pickle files rejected cleanly). |
| **Shotcut** | `.mlt` | Yes | Yes | Pure-Rust Shotcut MLT XML reader & writer sharing the Kdenlive MLT producer/filter parsers (`shotcut:video`/`shotcut:audio` playlists with names & locks, video-track clip audio ↔ linked companion audio tracks, `lumaMix` transition tractors ↔ centered dissolves/wipes with audio crossfades, `timewarp` speed/reverse & Freeze Frame, Fade In/Out Video & Audio, Gain/Volume, Balance, Opacity, Size/Position/Rotate (`affine`), Crop, Flip, `dynamictext`/`qtext` titles, color clips, and `shotcut:markers`; color grades, subtitles, clip markers and speed ramps are not written; auto-flattens nested/multicam on write). |
| **CapCut / JianyingPro** | Project folder, `draft_info.json`, `draft_content.json` | Yes | — | Pure-Rust desktop draft reader with automatic local project discovery and Open CapCut Project GUI overlay (multi-track video/audio, compound clips, titles, subtitles, transitions, markers, speed ramps, keyframes, Lumetri adjustments, audio fades/pan/pitch; unencrypted local drafts). |
| **OpenTimelineIO** | `.otio`, `.otiod`, `.otioz` | Yes | Yes (`.otio`) | Reads `Timeline.1`, `SerializableCollection.1`, nested `Stack.1`, `.otiod`/`.otioz` bundles (with embedded media indexing & `--extract-bundle-media`), `media_references`, and `Resolve_OTIO` effects/titles/adjustment clips. Writes `Timeline.1` (single) or `SerializableCollection.1` (multi-sequence), auto-flattening nested/multicam clips. |
| **FCP7 XML (XMEML)** | `.xml` | Yes | Yes | XMEML v4/v5. Reader auto-detects `<fcpxml>` inside `.xml`, parses `<generatoritem>` Basic Titles, Resolve `Slug` Adjustment/Fusion clips, `centerOffset` anchor points, `audiopan`, and multi-mono tracks. Writer auto-flattens nested/multicam clips. |
| **CMX 3600 EDL** | `.edl` | Yes | Yes | Cuts, dissolves/wipes, `BL` gaps, `M2` retiming/reverse/freeze, `* FROM CLIP NAME:` / `* SOURCE FILE:`, Avid `* LOC:` & Resolve pipe markers, and `A1`–`A4` audio. |
| **AAF** | `.aaf` | Yes | Experimental | Pure-Rust OLE2/CFB Structured Storage (v3/v4) AMWA AAF v1.1 reader & writer (`StrongObjectReferenceSet`, `NestedScope` multi-track video, fades, `OPDEF_AUDIO_GAIN`, `AspectRatio` PAR, multi-mono tracks). `.aaf` output is pending live Avid Media Composer / Pro Tools / Resolve import verification. |
| **Universal NLE Project** | `.nleproject`, `.nleprojz` | Yes | Yes | Lossless versioned JSON (`.nleproject`) and ZIP bundle (`.nleprojz`) wrapping the canonical IR with portable relative-path auto-relinking and namespaced `extensions` (e.g. `aagedal.draft`). |

---

## Feature Matrix by Category

Legend: **R/W** = Read & Write · **R** = Read only · **W** = Write only · **Partial** = Subset supported (see notes) · **Flat** = Flattened on export · **—** = Not supported by format or not yet implemented

### 1. Project Structure, Bins & Media

| Feature | Premiere Pro (`.prproj`) | DaVinci Resolve (`.drp`) | Final Cut Pro (`.fcpbundle` / `.fcpxml`) | Avid Media Composer (`.avp` / `.avb`) | Kdenlive (`.kdenlive`) | FCP7 XML (`.xml`) | OTIO (`.otio` / `.otioz`) | EDL (`.edl`) | AAF (`.aaf`) |
|---|:---:|:---:|:---:|:---:|:---:|:---:|:---:|:---:|:---:|
| Multi-sequence projects | R/W | R/W | R/W | R | R/W | R/W | R/W | R (1/file) / W (sibling files) | R/W |
| Selective sequence export | Yes | Yes | Yes | Yes | Yes | Yes | Yes | Yes | Yes |
| Bin / Media Pool folder hierarchy | R/W | R/W | R (Events) | R (nested `.avb`) | R/W (`kdenlive:folder.*`) | R/W | — | — | — |
| Unplaced / unused bin media (`include_unused_media`) | R/W *(skips proxy dupes)* | R/W | R | R | R/W | R/W | — | — | — |
| Exact rational frame rates & start TC (`MZ.ZeroPoint`, `tcStart`) | R/W | R/W | R/W | R | R/W | R/W | R/W | R/W (NDF/DF) | R/W |
| Native codec metadata (ProRes, HEVC, AVC, MXF, RAW, WAV/MP3/FLAC) | R/W | R/W *(scaffold + codec patch)* | R | R (`CDCI`/`PCMA`) | — | — | — | — | Partial (`CDCI`/`PCM`) |
| Prefix-based media path relinking, missing media inspection & `.otioz` media extraction | All formats | All formats | All formats | All formats | All formats | All formats | All formats *(+ `--extract-bundle-media`)* | All formats | All formats |

### 2. Metadata & Clip Attributes

| Feature | Premiere Pro (`.prproj`) | DaVinci Resolve (`.drp`) | Final Cut Pro (`.fcpbundle` / `.fcpxml`) | Avid Media Composer (`.avp` / `.avb`) | Kdenlive (`.kdenlive`) | FCP7 XML (`.xml`) | OTIO (`.otio`) | EDL (`.edl`) | AAF (`.aaf`) |
|---|:---:|:---:|:---:|:---:|:---:|:---:|:---:|:---:|:---:|
| Standard clip metadata (Description, Comments, Log Note, Scene, Shot, Take, Good Take, Hide, Rating, Keywords, Tape Name, Camera/Lens/Colorist notes, etc.) | R/W (`ClipLoggingInfo` + `Column.PropertyBool.*`) | R/W (`BtMetadataLockableBlob` + bin/clip colors) | R/W (`.fcpbundle` & `.fcpxml` `<note>`/`<keyword>`/`<rating>`/`<metadata>`, configurable `FcpNoteMapping`) | Partial | Partial (`kdenlive:description`, `meta.attr.*`) | R/W (`logginginfo`) | — | R/W (`Tape Name` / reel) | Partial |
| Linked proxy media & custom clip display names | R/W (`<IsProxy>`) | R/W (`FieldsBlob` proxy + label) | R/W (`<media-rep kind="proxy-media">`) | — | R/W (`kdenlive:proxy` / `originalurl`) | — | — | — | — |
| Custom / third-party MAM & user project metadata (typed `text`/`integer`/`real`/`boolean`, clips & bins) | R/W (`Project.Metadata.Schema` + `_<ascii>_` tag escaping) | R/W (`ThirdPartyMetadata` + type inference) | Intentionally omitted | Intentionally omitted | Intentionally omitted | Intentionally omitted | Intentionally omitted | Intentionally omitted | Intentionally omitted |
| Interpret Footage: FPS override & Start TC override | R/W | R/W | R | R (TC) | R/W | R/W | R/W | R/W (TC) | R/W (TC) |
| Pixel Aspect Ratio (PAR) override | R/W (`OriginalPAR`) | R/W | R | R (`CDCI`) | — | — | — | — | R (`AspectRatio`) |
| Alpha Mode (`None`, `Straight`, `Premultiplied`) | R/W | R/W (`Radiometry f6`) | R | — | — | — | — | — | — |
| Data Levels (`Auto`, `Video`, `Full`) | R/W | R/W (`Radiometry f13`) | R | — | — | — | — | — | — |

### 3. Timeline Editing, Containers & Annotations

| Feature | Premiere Pro (`.prproj`) | DaVinci Resolve (`.drp`) | Final Cut Pro (`.fcpbundle` / `.fcpxml`) | Avid Media Composer (`.avp` / `.avb`) | Kdenlive (`.kdenlive`) | FCP7 XML (`.xml`) | OTIO (`.otio`) | EDL (`.edl`) | AAF (`.aaf`) |
|---|:---:|:---:|:---:|:---:|:---:|:---:|:---:|:---:|:---:|
| Multi-track video & audio, gaps/blanks, disabled clips | R/W | R/W | R/W *(connected lanes)* | R *(individually trimmed mono A1..AN)* | R/W | R/W | R/W *(incl. Locked/Solo)* | R/W | R/W *(incl. `NestedScope`)* |
| Linked video + audio clip groups | R/W (`<Link>`) | R/W (`FieldsBlob`) | R/W *(deduplicated)* | — | R/W (`groups`) | R/W (`<link>`) | R (`Link Group ID`) | — | — |
| Nested sequences | R/W | R/W (`Sm2MpTimelineClip`) | R/W (`<ref-clip>`) | — | R/W | R / Flat on W | R (`Stack.1`) / Flat on W | Flat | R/W |
| Compound clips | R/W *(nested seq)* | R/W (`Sm2MpCompoundClip`) | R/W (`<ref-clip>`) | — | Flat on W | Flat on W | R (`Stack.1`) / Flat on W | Flat | R/W |
| Multicam clips & active camera angle cuts | R/W (`IsMulticam`) | R/W (`Sm2MpMulticamClip`) | R/W (`<mc-clip>`) | — | Flat on W | Flat on W | Flat on W | Flat | Flat |
| Optional flatten pass (`--flatten-nested` / GUI toggle) | Yes | Yes | Yes | Yes | Auto-flat | Auto-flat | Auto-flat | Auto-flat | Optional |
| Video & audio transitions (Cross Dissolve, Dip/Fade To Color, Wipe, Slide, Push, Constant Power/Gain, Exponential Fade, Audio Crossfade) | R/W | R/W | R/W | R (`EFF2_BLEND_DISSOLVE` / `BLEND_AUDIO_DISSOLVE`) | R/W *(track & same-track mix)* | R/W | R/W | R/W | R/W |
| Video & audio clip fade handles (`fade_in_frames` / `fade_out_frames`) | R/W *(transition synthesis)* | R/W (Filters `72` / `124`) | R/W (`fadeIn`/`fadeOut`) | — | R/W (`fadein`/`fadeout`/`fade_*_black`) | R/W | R (`Resolve_OTIO` faders) | — | R (`Filler`↔`Transition`) |
| Sequence, track & timeline clip markers (name, comment, duration, color, types, keywords) | R/W (`DVAMarker`, ABGR colors, Chapter/WebLink/CuePoint) | R/W (`LockableBlob` + marker keywords) | R/W (`FFAnchoredTimeMarker`, `<marker>`/`<chapter-marker>`) | — | R/W *(guides & clip markers)* | R/W | R/W | R/W (`* LOC:` / Resolve pipe) | R/W (`EventMobSlot`) |
| Source clip markers & Source Mark In / Mark Out | R/W (`MasterClip` `<MarkerOwner>` + `<InPoint>`/`<OutPoint>`) | R/W (`Sm2MpItemLockableBlob f2` + `MarkInVideo`/`MarkOutVideo`, 50i/60i field scaling) | R/W (`.fcpbundle` `FFAnchoredTimeMarker` / `FFAnchoredSelectionMarker` / `FFAnchoredFavoriteMarker` / `FFAnchoredKeywordMarker`; `.fcpxml` event `<asset-clip>` `<marker>`/`<chapter-marker>`/`<keyword>`) | — | — | — | — | — | — |
| Clip label colors | R/W | R/W | — | — | R/W (`kdenlive:tags`) | R/W | — | R/W (`* RESOLVE COLOR:`) | — |

### 4. Transform, Compositing & Keyframe Curves

| Feature | Premiere Pro (`.prproj`) | DaVinci Resolve (`.drp`) | Final Cut Pro (`.fcpbundle` / `.fcpxml`) | Kdenlive (`.kdenlive`) | FCP7 XML (`.xml`) | OTIO (`.otio`) | EDL / AAF / Avid |
|---|:---:|:---:|:---:|:---:|:---:|:---:|:---:|
| Position, Uniform Scale, Non-Uniform Scale (X/Y), Rotation, Anchor Point | R/W | R/W (`EffectFiltersBA` Filter `4`, static `AnchorPoint` Param `48`, `Scaling` Fill) | R/W (`<adjust-transform>`) | R/W (`qtblend`) | R/W (`Basic Motion`, `centerOffset`) | R (`Resolve_OTIO` `Transform`) | — |
| Transform keyframe curves (Position, Scale X/Y, Rotation, Anchor, AI Smart Reframe / Dynamic Zoom) | R/W | R/W (`f10` linear `0x000C`/`0x0034` & eased Bezier `0x000D`/`0x0035`) | R/W | R/W | R/W | Partial | — |
| Crop Left / Right / Top / Bottom (static & keyframed) | R/W | R/W (Filter `6` + Softness) | R/W (`<adjust-crop>`) | R/W | R/W | R (`Resolve_OTIO` `Cropping`) | — |
| Horizontal & Vertical Flip (`Flip H` / `Flip V`) | R/W (`AE.ADBE Horizontal/Vertical Flip`) | R/W (Filter `4` Params `50`/`51`) | R/W *(negative scale)* | R/W | — | — | — |
| Opacity (static & keyframed) | R/W (`AE.ADBE Opacity`) | R/W (Filter `2` Param `1`) | R/W (`<adjust-blend>`) | R/W (`qtblend`) | R/W | R (`Resolve_OTIO` `Composite`) | — |
| Blend / Composite Modes (26 modes) | R/W | R/W (Filter `2` Param `0`) | R/W | R/W (`qtblend`) | R/W | R (`Resolve_OTIO` `Composite`) | — |

### 5. Retiming & Variable Speed Ramps

| Feature | Premiere Pro (`.prproj`) | DaVinci Resolve (`.drp`) | Final Cut Pro (`.fcpbundle` / `.fcpxml`) | Kdenlive (`.kdenlive`) | FCP7 XML (`.xml`) | OTIO (`.otio`) | EDL (`.edl`) | AAF (`.aaf`) |
|---|:---:|:---:|:---:|:---:|:---:|:---:|:---:|:---:|
| Constant speed (`50%`, `200%`, etc.) | R/W | R/W (`MediaTimemapBA`) | R/W (`<timeMap>`) | R/W (`timewarp`) | R/W | R/W (`LinearTimeWarp`) | R/W (`M2`) | R/W (`VideoSpeedControl`) |
| Reverse playback (`-100%`) | R/W (`PlayBackwards`) | R/W | R/W | R/W (`timewarp`) | R/W | R/W | R/W (`M2`) | R/W |
| Freeze frames (`0%`) | R/W | R/W | R/W | R/W (`timeremap`) | R/W | R/W (`FreezeFrame`) | R/W (`M2`) | R/W |
| Multi-point variable speed ramps (`SpeedKeyframe`) | R/W *(video; sharp & eased)* | R/W (`Mode=2` Bezier handles) | R/W (OZML + `<timeMap>`) | R/W (`<link>` `timeremap`) | R/W (`graphdict`) | — | — | — |
| Smooth ease-in / ease-out speed transitions | R/W (`type=7/8` pairs) | R/W (48-byte `f3` handles) | R/W | — | — | — | — | — |
| Frame interpolation (`Frame Sampling`, `Frame Blending`, `Optical Flow`) | R/W (`TimeInterpolationType`) | R/W (Filter `44` `RetimeProcess`) | R/W | — | R/W (`FrameBlending`) | — | — | — |
| Audio pitch preservation (`MaintainAudioPitch`) | R/W | R/W | R/W | — | — | — | — | — |

### 6. Color Grading

| Feature | Premiere Pro (`.prproj`) | DaVinci Resolve (`.drp`) | Final Cut Pro (`.fcpbundle` / `.fcpxml`) | Avid Media Composer (`.avp` / `.avb`) | Kdenlive & Other Formats |
|---|:---:|:---:|:---:|:---:|:---:|
| Primary Basic Correction (Exposure, Contrast, Highlights, Shadows, Whites, Blacks, Temp, Tint, Saturation) | R/W (`AE.ADBE Lumetri`) | R/W (DRX Serial Node `Corrector 1`) | R/W (`Color Adjustments` FxPlug, incl. Adjustment Clips & `Match Color` read) | R (`EFF2_RGB_COLOR_CORRECTION`) | Kdenlive R/W (`avfilter.exposure`/`eq`/`colortemperature`/`huesaturation`/`frei0r.saturat0r`) · Others: review marker |
| Creative Vibrance / Sharpen ↔ Color Boost / Mid/Detail | R/W | R/W | — | — | Kdenlive R/W (`avfilter.vibrance`/`unsharp`) · Others: review marker |
| Color Wheels (Shadows / Midtones / Highlights ↔ Lift / Gamma / Gain + Offset) | R/W (`ParameterID=47`) | R/W (DRX Primary Wheels) | R (`Color Wheels` `PAEColorWheelChannelData` & `Color Correction` Board; mapped to `Color Adjustments` Warmth/Tint on write) | R (Primary wheels) | Kdenlive R/W (`lift_gamma_gain`, `avfilter.colorbalance`) · Others: review marker |
| Custom RGB / Luma Curves | R/W (`ParameterID=39`, 4×520-byte `Luma/R/G/B`) | R/W (DRX Custom Curves `0x8600_0506..0509`) | R/W (`Color Curves` `PAEColorCurveChannelData` OZML `bplist00`) | — | Kdenlive R/W (`avfilter.curves`, `frei0r.bezier_curves` read) · Others: review marker |
| Hue / Saturation / Luma Curves (`Hue vs Sat/Hue/Luma`, `Luma/Sat vs Sat`) | R/W (`ParameterID=42/106/108/110/112`) | R/W (DRX `0x8600_0400..0404` cubic Bezier + cyclic wrap) | R/W (`Hue/Saturation Curves` `PAEHueCurveChannelData` / `PAEOffsetColorCurveChannelData`) | — | Review marker |
| Color Grade Masks / Power Windows (Ellipse / Quad / Polygon / Bezier, Subtract/Invert, manual keyframes & 3×3 tracker) | R/W (`AE.ADBE Lumetri` `AE.ADBE AEMask2`) | R/W (DRX grade-node Power Windows `Corrector 3` & `4` + Cloud Tracker; `Corrector 5`/`6` Polygon & Curve read) | R/W (`<filter-video-mask>` + `<mask-shape>` with Inside/Outside pairs, `Transforms key="200"` keyframes, & static masks on Adjustment Clips) | — | Kdenlive R/W (`mask_start-rotoscoping` / `alphaspot` + `mask_apply`) · Others: review marker |
| Advanced DRX grading (Primary Hue, HDR Wheels, ColorSlice, Color-page Blur/Sharpen) | Partial *(HDR Global + Sharpen approximated; Hue/ColorSlice flagged)* | R/W (native DRX nodes) | — | — | Review marker |
| LUTs & HSL Secondary | Detected & flagged for review | Detected & flagged for review | Detected (`<mask-isolation>` / `<mask-semantic>` Auto Mask) | — | Review marker |

### 7. Audio Mixing & Routing

| Feature | Premiere Pro (`.prproj`) | DaVinci Resolve (`.drp`) | Final Cut Pro (`.fcpbundle` / `.fcpxml`) | Avid Media Composer (`.avp` / `.avb`) | Kdenlive (`.kdenlive`) | FCP7 XML (`.xml`) | OTIO / EDL / AAF |
|---|:---:|:---:|:---:|:---:|:---:|:---:|:---:|
| Mono, Stereo, 5.1 Surround & expanded per-channel layouts | R/W (`ChannelType`, `LAYOUT_51`, multi-mono MXF) | R/W (`SubType`, `VirtualAudioTracksBA`, `FLStudioModelBA`) | R/W (`audioComponentsLayoutMap` + `<audio-channel-source>`, J/L-cuts, role-grouped mono/stereo tracks, composite clip+component vol/fades) | R (`PCMA` mono `A1..AN`) | R/W (`astream`/`audio_index` multi-mono) | R/W *(incl. multi-mono)* | Partial *(OTIO `Audio Type: Mono`, AAF multi-mono)* |
| Multi-bus / Submix audio routing (direct outs & sends) | R/W (`AudioTrackGroup` / `SubMixTracks`) | R/W (Fairlight FlexBus Section `7` + sends/multi-outs) | R/W *(FCP Audio Roles `Dialogue`/`Music`/`Effects`/custom ↔ Submix Buses)* | — | — | — | — |
| Clip volume (dB, static & keyframed) | R/W (`Internal Volume Stereo/Mono/5.1`) | R/W (Filter `124` Param `95` incl. `0x020C` tension curves) | R/W (`<adjust-volume>`) | R (`PVOL` + `CTRL` keyframes) | R/W *(keyframed)* | R/W (`Audio Levels`) | R *(OTIO Fairlight volume, AAF `OPDEF_AUDIO_GAIN`)* |
| Audio pan / balance (static & keyframed) | R/W (`AE.ADBE Panner`) | R/W (Filter `144` Param `96`) | R/W (`<adjust-panner>`) | R (`PVOL` pan) | R/W *(keyframed)* | R (`audiopan`) | — |
| Audio pitch shift (semitones) | R/W (`AE.ADBE PitchShifter`) | R/W (Filter `134` Param `140`) | — | — | R/W (`rbpitch` / `rboctaveshift`) | — | — |

### 8. Effects, Tracked Masks & Third-Party Plugins

| Feature | Premiere Pro (`.prproj`) | DaVinci Resolve (`.drp`) | Final Cut Pro (`.fcpbundle` / `.fcpxml`) | Avid Media Composer (`.avp` / `.avb`) | Kdenlive (`.kdenlive`) |
|---|:---:|:---:|:---:|:---:|:---:|
| Native censoring Blur & Mosaic / Pixellate | R/W (`Impact_Blur_FX`, `Impact_Mosaic_FX`; reads legacy Gaussian Blur / Mosaic) | R/W (Color Page OFX `gaussianblur` / `mosaicblur`) | R/W (Gaussian Blur / Pixellate) | R (`EFF_PAINT_BLUR`) | R/W (`avfilter.gblur`, `frei0r.pixeliz0r`) |
| Vector shape masks (Ellipse, 4-corner Quad, cubic Bezier) | R/W (`AE.ADBE AEMask2`) | R/W (Power Windows `Corrector 3` & `4`) | R/W (`<filter-video-mask>` / `<mask-shape>`) | R (`BZFX` Paint/Blur shapes) | R/W (`rotoscoping` / `frei0r.alphaspot` + `mask_start`/`mask_apply`) |
| Negative / occlusion masks (`Add`, `Subtract`, `Intersect` + `Invert` normalization) | R/W | R/W (`Mask` + `Invert`, De Morgan normalized) | R/W | R | R/W (`alpha_operation` `add`/`sub`/`min` + `invert`) |
| Tracked masks (manual keyframes & per-frame 2D/3×3 projective homography) | R/W (`Tracker` 104-byte col-major matrices) | R/W (manual `f6` + Cloud Tracker `0x8600_004F`) | R/W (`<keyframeAnimation>` / OZML curves) | R (`TKMN`/`TKPA`/`TKDA`/`PRCL` 2D tracker) | R/W (frame-keyed `rotoscoping` splines + homography projection) |
| AI segmentation mask detection & review markers (prompts extracted where available) | R (`Object Mask`, `Type=4`) | R (`Magic Mask`, `Corrector 2`) | R (`Magnetic Mask` / `Auto Mask` in `.fcpbundle`) | — | — |
| Stabilization activation (attached ready to analyze in target NLE) | R/W (`Warp Stabilizer`) | R/W (`Inspector Stabilization`, `f3`, incl. `.drp → .drp` round-trip) | Catalog mapping + review marker | — | Catalog mapping (`vidstab`) + review marker |
| Built-in cross-NLE effect equivalency catalog (Ultra Key, DeNoise, EQ, Dynamics, Morph/Smooth Cut, etc.) | Interactive mapping + review markers | Interactive mapping + review markers | Interactive mapping + review markers | Interactive mapping + review markers | Interactive mapping + review markers |
| Local third-party plugin scanner (Premiere MediaCore, Resolve OFX, FCP FxPlug / Motion Templates, AU, VST3) | Auto-detect + direct attachment | Auto-detect + direct OFX node attachment (incl. parameter mapping) | Auto-detect + direct attachment | — | — |
| Reusable JSON effect mapping presets | CLI & GUI | CLI & GUI | CLI & GUI | CLI & GUI | CLI & GUI |

### 9. Titles, Subtitles / Captions & Adjustment Layers

| Feature | Premiere Pro (`.prproj`) | DaVinci Resolve (`.drp`) | Final Cut Pro (`.fcpbundle` / `.fcpxml`) | Avid Media Composer (`.avp` / `.avb`) | Kdenlive (`.kdenlive`) | OTIO / FCP7 XML |
|---|:---:|:---:|:---:|:---:|:---:|:---:|
| Basic Titles, Fusion `Text+`, `Titler+` & Essential Graphics Titles (text, font, size, color, alignment, position, vertical text, shadow, background) | R/W (`GRFV` + `AE.ADBE Text` `Source Text` FlatBuffer) | R/W (Basic Title `Rich` Filter `48` Param `15` & Fusion `Text+` `CompositionBA`) | R/W (`<title>` + `<text>` / `<text-style-def>`) | R (`Avid Titler+` `AVUP` / `_TTEXT`) | R/W (`kdenlivetitle`) | R *(OTIO `GeneratorReference.1` / `Text+`, FCP7 `<generatoritem>` / `Slug`)* |
| Subtitles / Captions & styled subtitle tracks (multi-line text, track style, language code) | R/W (`DataTrackGroup` → `CaptionDataClipTrack`, `CaptionDataTemplateStyle`, `FormattedTextData`) | R/W (`SubtitleTrackVec`, `PrettyType="Subtitle"`, `<FusionCompHolderItems>` styled `Text+` template) | R/W (`<caption>` iTT role + `<text>` / `<text-style-def>`) | — | R/W *(companion `.ass`/`.srt` sidecars)* | — |
| Adjustment Layers / Adjustment Clips (preserving grades, transforms, opacity, blend modes & effects) | R/W (Synthetic `BLKK` `<AdjustmentLayer>true</AdjustmentLayer>` + `AE.ADBE Geometry2`) | R/W (`PrettyType="Adjustment Clip"`, Color Page grades, `EffectFiltersBA`, Edit-page ResolveFX OFX) | R/W (`Adjustment Layer` `<title>`) | — | — | R *(OTIO `MissingReference` / FCP7 `Slug` Adjustment Clip)* |

---

## Desktop GUI & CLI Features

- **Native GPUI Desktop App (`aagedal-nle-converter`)** *(signed & notarized macOS Apple Silicon & Intel `.dmg`/`.zip` releases)*:
  - Drag-and-drop project loading, sequence checklist with per-sequence stats (tracks, clips, transitions, retimes, speed ramps, nested/multicam counts, audio buses, titles, subtitles).
  - Interactive effect mapping table with built-in catalog equivalents, detected cross-NLE local plugins, marker-only/skip overrides, and reusable JSON presets.
  - Multi-rule prefix media path relinker with one-click common prefix auto-detection, live rule match counters, and expandable missing media viewer.
  - Persistent user settings (`settings.json`), conversion report summary, and Reveal-in-Finder integration.
- **CLI (`nle-convert`) & MCP Server (`nle-mcp`)** *(macOS, Linux & Windows release binaries)*:
  - `inspect`: project summary, `--timeline` clip-by-clip inspection, effect plan, `--target`, repeatable `--sequence`, `--missing-media`, `--save-preset`, `--json`.
  - `convert`: direct conversion with `--preset`, `--effect-policy`, repeatable `--relink FROM=TO`, `--project-name`, repeatable `--sequence`, `--flatten-nested`, `--extract-bundle-media`, `--no-bins`, `--no-unused-media`, `--no-markers`, `--no-clip-colors`, `--no-grades`, `--no-fx-markers`, and `--json`.
  - `scan`: parallel `ffprobe` media folder scanner (with seek-based pure-Rust MP4/MOV/WAV/PNG/JPEG fallback), `.srt` / Whisper `.json` transcript auto-pairing, `rotation_deg` probing, and overlapping timecode sync group detection (`--json`, `-o`, `--no-recursive`, `--extensions`, `--threads`).
  - `init-draft`: generates a starter stringout/selects `DraftSpec` from a media folder, auto-wiring overlapping timecode sync groups into multicam clips.
  - `assemble`: compiles declarative `DraftSpec` v1 JSON (file or stdin `-`) with full multicam, multi-track video/audio, J/L cuts, keyframed auto-ducking, titles, and deterministic transcript subtitle remapping into any writable NLE format or `.nleproject`/`.nleprojz` (`--manifest`, `--clamp`, `--strict`, `--validate-only`, `--flatten-nested`, `--dump-ir`, `--json`).
  - `patch`: non-destructively applies a `PatchSpec` (markers, B-roll, subtitles, selects) to an existing `.nleproject`, `.drp`, or `.prproj` project.
  - `draft-schema`: emits Draft 2020-12 JSON Schema for `draft`, `manifest`, `nleproject`, or `patch`.
  - `plugins`: scans and lists locally installed cross-NLE third-party plugins (`--all`, `--json`).
  - `demo`: generates a synthetic `.prproj` sample project for testing.
  - `nle-mcp`: thin stdio Model Context Protocol server exposing scan, init-draft, validate, assemble, inspect, convert, patch, and schema tools with optional `--allowed-root` sandbox restrictions.

---

## Known Limitations & Live-Verification Status

1. **Inherent NLE-exclusive data**: Proprietary analysis caches cannot be copied verbatim across NLEs and must be re-analyzed in the target app:
   - **Stabilization**: Warp Stabilizer / Resolve Stabilization are attached unanalyzed (ready to click Analyze/Stabilize) with a review marker carrying source settings.
   - **AI Masks**: Magic Mask, Object Mask, Magnetic Mask, and Auto Mask neural mattes are cache-backed; their presence (and prompt points where available) is detected and annotated with review markers.
   - **Advanced Color**: Resolve DRX Primary Hue, Custom Curves, HDR Wheels, ColorSlice, and Color-page Blur/Sharpen round-trip natively in `.drp` (with HDR Global + Sharpen approximated to Premiere Lumetri); Lumetri Curves, HSL Secondary, LUTs, Resolve-only Curves/Hue/ColorSlice nodes, and multi-node PowerGrades / Fusion comps are flagged with review markers when converting across engines.
2. **Premiere Pro audio variable speed ramps**: Premiere Pro does not support keyframed Time Remapping on audio clips; audio clips with variable speed ramps fall back to their average constant speed with a conversion warning.
3. **Variable Frame Rate (VFR) media in generated `.prproj`**: VFR `.mp4` assets whose average frame ticks differ from rounded CFR values may appear offline on initial Premiere Pro open until relinked manually.
4. **Live-import verification status**:
   - **Live-verified**:
     - **Adobe Premiere Pro 2026** (`.prproj` incl. bottom-up `FormattedText` FlatBuffers + `BinaryHash` for Essential Graphics Titles & Captions, 4-channel multi-mono MXF audio, 5.1 surround `LAYOUT_51`, native `OriginalPAR` anamorphic handling, linked proxies, and Adjustment Layer `AE.ADBE Geometry2` with verified `ParameterID` mapping — `Uniform Scale=11`, `Scale Height=3`, `Scale Width=4`, `Rotation=7`, `Opacity=8`).
     - **DaVinci Resolve Studio 21.2** (`.drp`/`.drt` incl. MXF demuxer/codec sniff, anamorphic PAR, 5.1 surround & multi-bus Fairlight FlexBus, `VirtualAudioTracksBA` channel mapping, linked proxies, `Good Take`, AI Smart Reframe Bezier keyframes, titles, subtitles, adjustment clips, DRX grading, and all 8 Resolve export interchange formats).
     - **Final Cut Pro 11** (`.fcpbundle` / `.fcpxmld` reading and `.fcpxml` 1.11 writing from `.fcpbundle`, `.drp`, and `.prproj`).
     - **Avid Media Composer 26.8** (`Interlaced50i` project/bin reading).
     - **Kdenlive 26.08.3** (`.kdenlive` reading & writing).
   - **Pending**: Generated `.prproj` clips with keyframed `Time Remapping` and `Pitch Shifter` (unit & round-trip tested; additional live Premiere Pro 2026 GUI import checks recommended), and generated `.aaf` files imported into Avid Media Composer, Pro Tools, and DaVinci Resolve.

# Changelog

All notable changes to **Aagedal NLE Project Converter** are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.7.0-beta.1] - 2026-12-05

### Added
- **Kdenlive Spec-Upgraded Reader & Writer (`docproperties.version=1.1`)** ([#45](https://github.com/aagedal/aagedal-nle-project-converter/pull/45)):
  - Upgraded pure-Rust MLT 7 / Kdenlive reader and writer with native nested sequences, dual-playlist same-track video/audio mixes, structured color grading (`lift_gamma_gain`, `avfilter.eq`, `exposure`, `colortemperature`, `huesaturation`, `vibrance`, `unsharp`, `curves`, `frei0r.bezier_curves`), `rotoscoping` / `frei0r.alphaspot` vector masks inside `mask_start`–`mask_apply` blocks, `qtblend` `rotate_anchor`, `qtcrop` keyframed crop, `rbpitch` audio pitch, native disabled clips, linked proxies, clip label tags, ranged guides, multi-track `.ass`/`.srt` subtitles, and track mixer volume/pan.
- **Final Cut Pro Audio Lanes & Roles, Cross-NLE Transitions, Active Sequence & Custom Mapping Defaults** ([#42](https://github.com/aagedal/aagedal-nle-project-converter/pull/42)):
  - Full FCPXML / `.fcpbundle` role-grouped audio lane & bus routing (`FcpAudioTrackPool`) with bidirectional audio role preservation and cross-NLE transition mapping (Wipe, Push, Slide, Blur Dissolve, Zoom Blur, Flow, Dip/Fade to Color, audio crossfades).
  - Active & open sequence transfer across Premiere Pro, DaVinci Resolve (`CurrentTimelineIndex`), and Kdenlive (`activetimeline` / `opensequences`).
  - Persistent user **Custom Default Mappings** in Desktop GUI Settings (with searchable known-effects/transitions catalog and one-click **Save Default**) plus an in-app **NLE Terminology Glossary** window.
- **Extended Canonical IR & Deep Format Audit Upgrades** ([#44](https://github.com/aagedal/aagedal-nle-project-converter/pull/44)):
  - Added track mixer `volume_db` & `pan`, clip `fade_in_curve` / `fade_out_curve`, `SolidColorData` generators, `MotionTransform` `crop_softness`, `pitch`, `yaw`, and `corner_pin` (FCPXML `<adjust-corners>`), `HueSatCurves.sat_vs_luma`, and `Transition.parameters` across the canonical IR and `.nleproject` schema (including `"cap_cut"` format enum).
  - Added DaVinci Resolve Dynamic Zoom (`Filter 118`) baking, Fairlight Clip EQ (`Filter 126`), `RGB Mixer` & Lumetri Vignette / HSL Secondary unmapped-control reporting, Premiere `ESP.SoundEffectsSection` & `AE.ADBE AECrop` parsing, `.fcpbundle` OZML Color Adjustments / Wheels / Board grading, `Resolve_OTIO` solid/effect parity, and expanded effect catalog rules.

### Fixed
- **Desktop GUI Persistence, Settings Sync & Keyboard Handling**:
  - Fixed **Save Default** mutating a local clone instead of `AppSettingsGlobal` (which previously caused saved rules to disappear or overwrite each other).
  - Fixed `add_review_marker: false` custom rules desyncing from `SelectState` dropdowns, ensured all Settings exit paths (topbar, `Cmd+,`, `Escape`) reanalyze loaded projects, allowed custom rules to override built-in/Skip defaults (and cleanly revert on deletion), resolved canonical `target_effect_id`s from Settings quick-picks, and captured `DismissOverlay` so `Escape` closes autocomplete popovers instead of exiting Settings.
- **Core, Effects & Transition Mapping**:
  - Prevented transition catalog rules (`pr_lens_blur_transition`, `pr_zoom_blur_transition`) from hijacking clip video effects (`Camera Lens Blur`, Resolve `Lens Blur` / `Zoom Blur`).
  - Narrowed `is_standard_native_transition` so third-party/Fusion transitions aren't swallowed, allowed custom overrides on standard transitions, translated synthetic catalog transition IDs into native writer IDs (stripping UI `'→'` breadcrumbs), tightened `CustomMappingRule` token-boundary matching, allowlisted Premiere 2026 built-in prefixes (`AE.ADBE_`, `AE.Impact_`, `AE.AE_Impact_`), synced `EffectMappingPlan` counters, and propagated new track/motion/fade-curve fields in `flatten_nested_and_multicam_clips`.
- **Premiere Pro & DaVinci Resolve Fidelity**:
  - Fixed Premiere track writer emitting `StereoToStereoPanProcessor` on Mono/5.1/Adaptive tracks, fixed `<IsInverted>` left/right track pan sign inversion and signed `[-1, 1]` / `%` pan decoding in `parse_audio_track_mixer_state`, and aligned `AE.ADBE AECrop` `Edge Feather` sign with canonical inward `crop_softness`.
  - Fixed Resolve Dynamic Zoom baking order relative to Filter 4 Transform finalization (and constant-zoom pan scale), preserved `RGB Mixer`-only node warnings, validated Push/Slide transition direction enums & `0%` motion blur, fixed `resolve_transition_position` on short clips and 1-frame gaps, fixed Gradient Power Window corner clamping skew, and fixed Resolve color config & pitch varint/cents round-tripping.
- **Final Cut Pro, Kdenlive & OTIO Fidelity**:
  - Escaped FCPXML `<audio-channel-source role="...">` attributes, preserved custom FCP audio roles starting with `'a'` (`Ambience`, `Atmos`, `ADR`), fixed OZML `<keypoint>` & nested `X`/`Y` sub-parameter parsing, guarded `<conform-rate>` with constant-speed `<timeMap>` / freeze frames, preserved secondary storyline `last_video_slot` across connected video clips, honored `<adjust-corners enabled="0">`, threaded `role_map` and OZML Solid Color parsing in `.fcpbundle`, and fixed OTIO per-vector `0..255` vs `0..1` solid color detection.
  - Fixed Kdenlive `avfilter.colortemperature` sign & removed invalid `av.saturation`, fixed `avfilter.huesaturation` (`av.saturation` & default `av.colors`), preserved masked color grades co-located with other effects, fixed double-reversed alternating video same-track mixes & inclusive `out` framing, fixed mix left-extension keyframe origin / retimed exclusion / A/V link group matching, excluded `frei0r.bezier_curves` alpha channel `0.3`, fixed standalone `rotoscoping` / `frei0r.alphaspot` export, rotoscoping key padding/pre-in ordering, isotropic mask rotation, label colors, and `activetimeline` consistency.

### Security & Hardening
- Guarded Kdenlive `parse_mlt_color_resource` hex slicing with `is_ascii()` to prevent UTF-8 panics on untrusted XML.
- Bounded `.fcpbundle` `audioChannelCount` / `audioSourceCount` allocations (clamped to 64 channels) and re-enforced the 256-track cap in `FcpAudioTrackPool` against OOM / `O(N²)` DoS.
- Added non-finite (`NaN`/`±Inf`) and saturating integer arithmetic guards across `nle-core` (`is_zero_f64`), Resolve video effects, FCPXML solid/corner-pin, OTIO solid color, and Kdenlive mask/color writers.

## [0.6.0-beta.1] - 2026-12-05

### Added
- **Adobe Premiere Pro Project & Production Downgrader (`CS4` `v22` – `2026` `v45`)** ([#38](https://github.com/aagedal/aagedal-nle-project-converter/pull/38)):
  - Lossless XML-preserving downgrading for `.prproj`, `.prodset`, and full Premiere Pro Production folders (`nle-convert downgrade`, MCP `downgrade_premiere_project`, and desktop GUI), including Premiere Pro 2026 sparse-to-dense `<VideoComponentParam>` bound reconstruction when crossing `v45 -> v43` and UTF-16LE `.prodset` conversion.
  - Pre-downgrade compatibility preview (`--dry-run` / GUI preview panel) detailing features that will be lost, degraded, or automatically reconstructed for the chosen target version.
  - `--premiere-version` CLI/MCP/GUI output targeting when converting any NLE project directly into an older Premiere Pro version.
- **CapCut / JianyingPro Project Reader & Local Auto-Discovery** ([#40](https://github.com/aagedal/aagedal-nle-project-converter/pull/40)):
  - Pure-Rust CapCut desktop project reader (`draft_info.json` / `draft_content.json` + `draft_meta_info.json` / `draft_virtual_store.json`) supporting multi-track video/audio, nested compound clips, titles, subtitles, transitions, markers, speed ramps, freeze frames, transforms/keyframes, crop/flip, Lumetri color adjustments, audio fades/pan/pitch, and CapCut effect catalog rules.
  - Automatic local CapCut draft discovery across standard macOS/Windows/Linux locations with an **Open CapCut Project** GUI overlay and encrypted-draft detection.
- **Separate HiRes / Proxy Media Relinking & Final Cut Pro Proxy Support** ([#39](https://github.com/aagedal/aagedal-nle-project-converter/pull/39)):
  - Scoped `RelinkTarget` (`All`, `HiRes`, `Proxy`) across `nle-core`, `nle-mcp`, and the desktop GUI's tabbed HiRes / Proxies Media Link overlay with folder search, per-tab rule verification, timeline filtering, and clip mapping inspection.
  - Native proxy media reading & writing for Final Cut Pro `.fcpbundle` and `.fcpxml` (`<media-rep kind="proxy-media">`).

### Fixed
- **DaVinci Resolve Audio, Proxy & Playback Fidelity** ([#39](https://github.com/aagedal/aagedal-nle-project-converter/pull/39), [#40](https://github.com/aagedal/aagedal-nle-project-converter/pull/40)):
  - Fixed Resolve 21.2 proxy playback demuxers (MP4/MOV/MPEG-TS `BtClip.f18`), WAV/MP3/FLAC demuxers, 4-channel multi-mono audio routing, mono-on-stereo track playback centering, `TracksBA` `ChannelLayout`/`CodecName` upserts, Fairlight track/bus channel-width alignment, multicam inner physical audio stream detection, `Sm2MpAudioClip` duration/start-TC decoding, and stale template `FieldsBlob`/`LinkedItemSync` sibling UUID leakage on unlinked clips.
- **Adobe Premiere Pro Schema & Downgrade Edge Cases** ([#40](https://github.com/aagedal/aagedal-nle-project-converter/pull/40)):
  - Fixed `OverriddenPAR` and `ScaleToFramePolicy` handling, normalized `media_by_path` audio lookups, guarded non-finite floats and tick arithmetic overflows, and fixed Premiere downgrader XML comment/CDATA/quoted-`>` scanning, nested `.prodset` copy-through, `target_version == 0` validation, and Lumetri Hue/Sat/Luma curve preview counts.
- **CapCut, Interchange & Desktop GUI Fixes**:
  - Fixed CapCut non-30fps `MediaAsset.frame_rate`/`duration_frames` corruption when `draft_meta_info.json` is present, compound clip inner dims/FPS propagation and deterministic ordering, freeze-frame linked audio suppression, and `KFTypePositionX`/`Y` linear keyframe interpolation.
  - Fixed FCPXML Y-only `scale_y_keyframes` export, empty trimmed component clips, and non-finite float guards across FCPXML and `.fcpbundle`.
  - Fixed GUI UTF-8 byte-slice panic in OS open-URL handling, tab-scoped HiRes/Proxy rule stats, non-destructive `Both` rule clearing, silent overwrite guards after auto-appending `.prodset`/`.json`, UI-thread I/O offloading in CapCut/Production overlays, project-close/Production-load state resets, modal shortcut gating, and macOS `Info.plist` `LSTypeIsPackage` bundle declarations.
  - Fixed CLI `downgrade --in-place` / `--overwrite` flag handling and MCP numeric `premiere_version` / `target_version`, case-insensitive `relink.target`, and `patch_project` in-place overwrite protection (`in_place: false` by default).

### Security & Hardening
- Hardened CapCut discovery and placeholder path resolution against path traversal (`..` / external `draft_cover` / external `draft_fold_path`), symlink loops, and non-ASCII 6-byte hex color panics.
- Enforced MCP `--allowed-root` containment on symlinks inside CapCut/bundle directories and Premiere Production symlink mirroring, prevented `downgrade_production_dir` from mutating `src_dir` when `dst_dir` is nested inside it, and bounded `PremiereWriter` `audio_channels` and integer/frame arithmetic across readers and writers.

## [0.5.0-beta.1] - 2026-12-03

### Added
- **Declarative Timeline Assembly (`DraftSpec` v1) & Universal `.nleproject` / `.nleprojz` Format** ([#30](https://github.com/aagedal/aagedal-nle-project-converter/pull/30), [#31](https://github.com/aagedal/aagedal-nle-project-converter/pull/31)):
  - New `nle-draft` crate with parallel media folder scanning (`nle-convert scan`), automatic `.srt` and Whisper `.json` transcript pairing, overlapping timecode sync-group detection, and a seek-based pure-Rust native media prober fallback (MP4/MOV, WAV, PNG, JPEG) when `ffprobe` is unavailable.
  - `nle-convert init-draft` starter stringout/selects generator that auto-wires timecode sync groups into multicam clips.
  - `nle-convert assemble` compiler converting declarative `DraftSpec` v1 JSON (including multicam angles, multi-track video/audio, J/L cuts, keyframed auto-ducking, titles, and deterministic transcript subtitle remapping) into any writable NLE format or lossless `.nleproject` / `.nleprojz`.
  - `nle-convert patch` non-destructive patching engine for adding markers, B-roll, subtitles, and selects to existing `.nleproject`, `.drp`, or `.prproj` projects.
  - `nle-convert inspect --timeline` clip-by-clip inspection (tracks, multicam angles, transitions, subtitles, markers) and `nle-convert draft-schema` emitting Draft 2020-12 JSON Schemas for `draft`, `manifest`, `nleproject`, and `patch`.
  - Lossless versioned `.nleproject` JSON and `.nleprojz` ZIP bundle formats with portable relative-path auto-relinking and namespaced `extensions` (including macOS document type registration).
- **Model Context Protocol (MCP) Server (`nle-mcp`)** ([#31](https://github.com/aagedal/aagedal-nle-project-converter/pull/31), [#32](https://github.com/aagedal/aagedal-nle-project-converter/pull/32), [#35](https://github.com/aagedal/aagedal-nle-project-converter/pull/35), [#36](https://github.com/aagedal/aagedal-nle-project-converter/pull/36)):
  - Thin stdio MCP server (`nle-mcp`) exposing scan, init-draft, validate, assemble, inspect, convert, patch, and JSON schema tools for Claude Desktop and other MCP clients, packaged in macOS `.app` bundles and Linux/Windows release archives.
  - Configurable `--allowed-root` sandbox enforcement with canonical path checks and startup notice when running unrestricted.
- **Bidirectional Power Windows, Effect Masks, Color Curves & Media Orientation** ([#29](https://github.com/aagedal/aagedal-nle-project-converter/pull/29)):
  - Full bidirectional transfer of Custom RGB/Luma Curves and Hue/Saturation/Luma Curves (`Hue vs Sat/Hue/Luma`, `Luma/Sat vs Sat`) across DaVinci Resolve DRX, Premiere Pro Lumetri, and Final Cut Pro `.fcpbundle` / `.fcpxml`.
  - Bidirectional color-grade Power Windows / Lumetri masks / FCP `<filter-video-mask>` (including Inside/Outside pairs, Subtract/Invert normalization, keyframed transforms, and 3×3 projective tracker homographies) plus media rotation/orientation metadata (`rotation_deg`).
- **Multi-Timeline EDL Export & GUI UX Improvements** ([#28](https://github.com/aagedal/aagedal-nle-project-converter/pull/28)):
  - Exporting multi-sequence projects to CMX 3600 EDL now automatically writes sibling `<stem>_<timeline_name>.edl` files for each selected timeline.
  - Responsive GPUI desktop improvements, expanded Settings and About views, improved conversion progress/reporting, and backend performance optimizations.
- **Shared `nle-pipeline` Crate** ([#36](https://github.com/aagedal/aagedal-nle-project-converter/pull/36)):
  - Extracted shared project loading, writing, format dispatch, sequence selection, `.otioz` bundle media extraction, effect policy/preset handling, and conversion pipeline logic into `crates/nle-pipeline`, deduplicating ~650 lines across `nle-cli`, `nle-mcp`, and `nle-gui`.

### Changed
- **Documentation Refresh** ([#26](https://github.com/aagedal/aagedal-nle-project-converter/pull/26)):
  - Updated `README.md` and `docs/SUPPORTED_FEATURES.md` with full format matrices, `DraftSpec` v1 docs (`docs/DRAFT_SPEC.md`), and live-verification status.
- **GUI Concurrency & Non-Blocking Dialogs** ([#34](https://github.com/aagedal/aagedal-nle-project-converter/pull/34), [#35](https://github.com/aagedal/aagedal-nle-project-converter/pull/35), [#36](https://github.com/aagedal/aagedal-nle-project-converter/pull/36)):
  - Offloaded filesystem directory stats and overwrite checks off the GPUI UI thread to prevent stalls on slow or disconnected network mounts, added synchronous settings flush on quit, and surfaced status/error banners in Settings.
- **CI & Release Workflow Hardening** ([#35](https://github.com/aagedal/aagedal-nle-project-converter/pull/35), [#36](https://github.com/aagedal/aagedal-nle-project-converter/pull/36)):
  - Pinned all GitHub Actions in `ci.yml` and `release.yml` to verified commit SHAs and scoped workflow permissions to least privilege.

### Fixed
- **Premiere Pro 2026 & Final Cut Pro 11 Multicam, Nested & Compound Conversion** ([#27](https://github.com/aagedal/aagedal-nle-project-converter/pull/27)):
  - Fixed real FCP 11 `.fcpbundle` `isMultiAngle` multicam parsing, `FFAnchoredAngle` per-angle effects/retiming, retimed audio duration double-division, two-pass cross-event discovery, and `FFNoiseReduction` support.
  - Inherited nested/multicam `FrameRect`, `FrameRate`, and duration in the Premiere reader; read `AudioFader` mute state and mono track channel layouts; consolidated Premiere discrete-mono multicam audio into Resolve Adaptive angle tracks; improved flattening for adaptive audio and composed Motion transforms; and added Premiere target support for Warp Stabilizer round-trips.
- **Cross-NLE Conversion Fidelity** ([#33](https://github.com/aagedal/aagedal-nle-project-converter/pull/33), [#34](https://github.com/aagedal/aagedal-nle-project-converter/pull/34), [#35](https://github.com/aagedal/aagedal-nle-project-converter/pull/35), [#36](https://github.com/aagedal/aagedal-nle-project-converter/pull/36)):
  - **DaVinci Resolve**: Fixed `SequenceSetup` 16-byte offset, DRX keyframe timebase, zstd `SetupBA` patching, multi-stream audio mapping, `ZoomY`-only non-uniform scale preservation, full 64 KB MXF header reads, and non-finite float guards.
  - **Adobe Premiere Pro**: Fixed `AlphaMode::Default`, Opacity masks on write, untrimmed keyframe domain, stereo channel `> 1` handling, and Windows path normalization.
  - **Core & Effects**: Fixed aspect-aware mask/homography decomposition, recursive flattening DAG/curve/freeze/marker handling, clip marker timeline TC offsets, third-party `.moef`/reverse-DNS OFX detection, AU/VST3 plugin scanning on macOS/Linux/Windows, and cross-NLE Premiere fallback catalog rules.
  - **Interchange & Draft**: Fixed FCPXML, FCP7 XML, EDL, Kdenlive, Avid, AAF, `.nleprojz`, `DraftSpec`, and `PatchSpec` edge cases (multicam offset shifting, freeze frames, HFR QuickTime `tmcd` rescaling, SRT/Whisper transcript parsing, and 0-based patch track indexing).

### Security & Hardening
- **Parser, Archive & MCP Security Hardening** ([#32](https://github.com/aagedal/aagedal-nle-project-converter/pull/32), [#35](https://github.com/aagedal/aagedal-nle-project-converter/pull/35), [#36](https://github.com/aagedal/aagedal-nle-project-converter/pull/36)):
  - Added bounded decompression and bounded file/SQLite/WAL/XML/resource reads across `.prproj`, `.drp`, `.fcpbundle`, `.otioz`, `.nleprojz`, `.aaf`, `.avb`, and plugin scanners to guard against decompression bombs and malformed binary inputs.
  - Added component-wise symlink and path-traversal validation for `.otioz` bundle media extraction and strict JSON-RPC / header validation and `--allowed-root` enforcement in `nle-mcp`.
  - Added overflow-safe frame arithmetic, panic/unwind guards around parallel media prober workers, and bin cycle-breaking/control-character sanitization.

## [0.4.0-beta.1] - 2026-11-30

### Added
- **Cross-NLE Titles, Subtitles / Captions & Adjustment Layers** ([#19](https://github.com/aagedal/aagedal-nle-project-converter/pull/19), [#20](https://github.com/aagedal/aagedal-nle-project-converter/pull/20)):
  - Bidirectional titles (Premiere Essential Graphics FlatBuffer `FormattedText`, Resolve Basic Title & Fusion `Text+`, FCP `.fcpbundle`/`.fcpxml` `<title>`), styled subtitles/captions, Adjustment Layers/Clips (with verified `AE.ADBE Geometry2` `ParameterID` layout), multi-mono MXF audio, and anamorphic Pixel Aspect Ratio (PAR).
- **Kdenlive (`.kdenlive`) Native Reader & Writer** ([#21](https://github.com/aagedal/aagedal-nle-project-converter/pull/21)):
  - Pure-Rust MLT 7 / Kdenlive 23–26+ support covering multi-sequence timelines, multi-mono audio streams, `timewarp`, `timeremap` speed ramps, `qtblend` transforms/opacity/blend modes, fades, transitions, `kdenlivetitle` titles, `.ass`/`.srt` subtitle sidecars, linked clip groups, guides, and bins.
- **Avid Media Composer (`.avp` / `.avb`) Pure-Rust Reader** ([#22](https://github.com/aagedal/aagedal-nle-project-converter/pull/22)):
  - Reads Media Composer project folders, `.avp`, `Settings.xml`, and nested `.avb` bins (`DomainDJBO` / `AObjDoc`), including interlaced/progressive media resolution, multi-track video & individually trimmed mono audio, `PVOL` gain/pan + `CTRL` volume keyframes, `Avid Titler+`, tracked `BZFX` Paint/Blur masks, `EFF2_RGB_COLOR_CORRECTION` primary grades, and transitions.
- **5.1 Surround, AI Smart Reframe, Proxies, `Good Take` & Advanced DRX Grading** ([#24](https://github.com/aagedal/aagedal-nle-project-converter/pull/24)):
  - Bidirectional 5.1 surround track/bus layouts (`LAYOUT_51` ↔ Fairlight FlexBus sends/multi-outs), `VirtualAudioTracksBA` Clip Attributes mapping, eased Bezier `f10` keyframe curves (AI Smart Reframe / Dynamic Zoom), linked proxy paths, `Good Take` metadata, and native DRX Primary Hue, Custom Curves, HDR Wheels, ColorSlice, and Color-page Blur/Sharpen support.

### Fixed
- **DaVinci Resolve Interchange Export Fidelity** ([#23](https://github.com/aagedal/aagedal-nle-project-converter/pull/23)):
  - Improved parsing fidelity across Resolve-exported AAF (`StrongObjectReferenceSet`, `NestedScope`, fades, `OPDEF_AUDIO_GAIN`), OTIO/OTIOZ (`Resolve_OTIO` metadata and `--extract-bundle-media`), FCP7 XML (`<generatoritem>` titles, `Slug` adjustment/Fusion clips, `centerOffset`, `audiopan`), and `.drt` timelines.
- **Beta Release Packaging** ([#25](https://github.com/aagedal/aagedal-nle-project-converter/pull/25)):
  - Registered `.avp`, `.avb`, and `.kdenlive` document types in the macOS `.app` bundle and updated documentation for beta release.

## [0.3.0-alpha.1] - 2026-11-29

### Added
- **Tracked Masks, Negative Occlusion Masks & Direct Resolve OFX** ([#16](https://github.com/aagedal/aagedal-nle-project-converter/pull/16)):
  - Canonical mask IR with Ellipse, Quad, Bezier, and AI segmentation detection, Add/Subtract/Intersect + Invert normalization, manual keyframes, 3×3 projective homography tracking, native censoring Blur/Mosaic, and direct Resolve OFX node attachment.
- **Native Speed Ramps & Ease Curves** ([#17](https://github.com/aagedal/aagedal-nle-project-converter/pull/17)):
  - Bidirectional multi-point `SpeedKeyframe` variable speed ramps with smooth ease-in/out handles and `MaintainAudioPitch` across Premiere Pro 2026, DaVinci Resolve 21.2, and Final Cut Pro 11.
- **Supported Features Matrix & Codebase Cleanup** ([#18](https://github.com/aagedal/aagedal-nle-project-converter/pull/18)):
  - Added `docs/SUPPORTED_FEATURES.md` compatibility matrix and cleaned up lints and end-to-end test coverage.

## [0.2.0-alpha.1] - 2026-11-29

### Added
- **OpenTimelineIO, FCP7 XML, CMX 3600 EDL & AAF Support** ([#12](https://github.com/aagedal/aagedal-nle-project-converter/pull/12), [#13](https://github.com/aagedal/aagedal-nle-project-converter/pull/13)):
  - Added pure-Rust readers for `.otio`/`.otiod`/`.otioz` and FCP7 XMEML `.xml`, plus pure-Rust readers & writers for CMX 3600 `.edl` and OLE2/CFB AMWA `.aaf` v1.1.
  - Added multi-timeline OTIO/FCP7 exports, FCPXML 1.11 DTD fixes, and Resolve `DataLevels` / `AlphaMode` round-tripping.
- **Keyframe Curves, Audio Volume, Fade Handles & Media Relinking** ([#14](https://github.com/aagedal/aagedal-nle-project-converter/pull/14)):
  - Full keyframe curve support (Position, Scale, Rotation, Anchor, Opacity, Volume), video/audio fade handles, multi-rule media path relinking, and missing-media inspection.
- **Flip H/V, Audio Pan/Pitch & macOS Notarization** ([#15](https://github.com/aagedal/aagedal-nle-project-converter/pull/15)):
  - Bidirectional Horizontal/Vertical Flip, Audio Pan, Audio Pitch shift, Time Remapping accuracy improvements, and Developer ID codesigning + Apple notarization support in `scripts/package_macos.sh`.

## [0.1.0-alpha.1] - 2026-11-27

### Added
- **Initial Alpha Release** ([#1](https://github.com/aagedal/aagedal-nle-project-converter/pull/1) – [#11](https://github.com/aagedal/aagedal-nle-project-converter/pull/11)):
  - Pure-Rust workspace with canonical rational-time IR (`nle-core`), native GPUI desktop GUI (`nle-gui`, migrated from Tauri + Leptos), `nle-convert` CLI (`nle-cli`), and cross-NLE effect catalog + local plugin scanner (`nle-effects`).
  - Direct Adobe Premiere Pro 2026 (`.prproj`) and DaVinci Resolve 21.2 (`.drp`/`.drt`, incl. `0x81` zstd blobs) native readers & writers supporting bins, unused media, nested sequences, compound clips, multicam cuts, `--flatten-nested`, linked groups, transforms, blend modes, transitions, markers, Lumetri ↔ Resolve primary color grading, and codec metadata.
  - Pure-Rust Final Cut Pro `.fcpbundle` & FCPXML reader and FCPXML 1.11 writer.
  - App icon, keyboard shortcuts, About window, Settings page, macOS `.app`/`.dmg`/`.zip` packaging, and GitHub Actions CI & release workflows.

[Unreleased]: https://github.com/aagedal/aagedal-nle-project-converter/compare/v0.6.0-beta.1...HEAD
[0.6.0-beta.1]: https://github.com/aagedal/aagedal-nle-project-converter/compare/v0.5.0-beta.1...v0.6.0-beta.1
[0.5.0-beta.1]: https://github.com/aagedal/aagedal-nle-project-converter/compare/v0.4.0-beta.1...v0.5.0-beta.1
[0.4.0-beta.1]: https://github.com/aagedal/aagedal-nle-project-converter/compare/v0.3.0-alpha.1...v0.4.0-beta.1
[0.3.0-alpha.1]: https://github.com/aagedal/aagedal-nle-project-converter/compare/v0.2.0-alpha.1...v0.3.0-alpha.1
[0.2.0-alpha.1]: https://github.com/aagedal/aagedal-nle-project-converter/compare/v0.1.0-alpha.1...v0.2.0-alpha.1
[0.1.0-alpha.1]: https://github.com/aagedal/aagedal-nle-project-converter/releases/tag/v0.1.0-alpha.1

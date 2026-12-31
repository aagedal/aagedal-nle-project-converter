<img src="assets/icon.svg" width="64" height="64" alt="">

# Aagedal NLE Project Converter

> **Latest Release: [`v0.10.1`](https://github.com/aagedal/aagedal-nle-project-converter/releases/tag/v0.10.1)** — Signed & notarized **macOS** desktop app (Apple Silicon & Intel `.dmg`/`.zip`) + **Linux** and **Windows** desktop GUI, `nle-convert` CLI & `nle-mcp` server builds. ([All Releases](https://github.com/aagedal/aagedal-nle-project-converter/releases) · [Changelog](CHANGELOG.md))

> **Important** — Core Adobe Premiere Pro ↔ DaVinci Resolve, Final Cut Pro, Kdenlive, FilmCraft, and Avid Media Composer conversions are actively tested against live NLE builds, though edge cases remain. **Always convert copies of production projects** and keep original project backups.

A free, open-source (**GPL-3.0-or-later**) desktop GUI and CLI built in **100% Rust** (**Rust + GPUI**) that converts NLE project files directly — 100% locally, with zero cloud dependencies.

> **Realistic Expectation:** No converter can deliver a 1:1 transfer between completely different NLE engines. The goal is to carry over **far more of your real edit** than traditional XML intermediates can, drastically cutting down manual conform work.

---

## Why Convert Project Files Directly Instead of XML?

Traditional FCP7 XML and FCPXML round-trips drop critical editorial, color, audio, and organizational data. Converting native project files directly preserves:

1. **Full Project Structure, Unused Media, Linked Proxies & Custom Metadata** — Recreates nested bin / Media Pool hierarchies, keeps unplaced bin clips and linked proxy paths, and transfers standard (`Good Take`, Scene, Shot, Take, Reel, etc.) & custom/MAM clip metadata between Premiere Pro and DaVinci Resolve.
2. **Live Nested Timelines, Compound Clips & Multicam Cuts** — Preserves native multicam angle cuts, compound clips, and nested sequences (Resolve's own FCPXML exporter turns nested timelines into gaps, and FCP7 XML detaches multicam and drops sequence markers). Optional `--flatten-nested` fallback is included when you want a flat conform timeline.
3. **Titles, Subtitles / Captions & Adjustment Layers** — Converts Essential Graphics Titles, Resolve Basic & Fusion `Text+` titles, styled subtitle/caption tracks, Avid `Titler+`, Kdenlive `kdenlivetitle` + `.ass`/`.srt` sidecars, and Adjustment Layers/Clips (preserving grades, transforms, opacity, blend modes, and effects).
4. **Color Grades & Tracked Censoring Masks** — Translates Lumetri Basic Correction, Creative Vibrance/Sharpen, and Color Wheels directly into DaVinci Resolve primary grade nodes (and back), round-trips Resolve DRX Primary Hue, Custom Curves, HDR Wheels, ColorSlice, and Color-page Blur/Sharpen, reads Avid primary grades, and carries tracked vector & negative/occlusion masks (with 3×3 homography tracking) plus native Gaussian Blur / Mosaic censoring effects.
5. **Eased Speed Ramps, Keyframe Curves & Clip Attributes** — Carries multi-point variable speed ramps (with smooth ease-in/out handles), true freeze frames, Transform/Crop/Opacity/Volume/Pan & AI Smart Reframe Bezier keyframe curves, fade handles, 26 blend modes, Flip H/V, and Interpret Footage / Clip Attributes (FPS override, Start TC, PAR, Alpha Mode, Data Levels).
6. **Mono, Stereo, 5.1 Surround & Multi-Bus Audio Routing** — Preserves mono, multi-mono MXF, stereo, and 5.1 surround track/bus layouts (`LAYOUT_51` ↔ Fairlight `SubType` / `VirtualAudioTracksBA` channel mapping) plus Premiere Submix ↔ Resolve Fairlight FlexBus direct outs & sends alongside clip volume curves, pan, and pitch shift.
7. **Direct `.fcpbundle` & Avid `.avp`/`.avb` Input + Smart Plugin/Effect Mapping** — Reads Final Cut Pro `.fcpbundle` libraries and Avid Media Composer projects/bins directly without either NLE installed, detects locally installed cross-NLE plugins (Premiere MediaCore, Resolve OFX, FCP FxPlug/Motion, AU, VST3) for direct attachment, and places color-coded timeline review markers with original parameters for anything that needs manual attention.
8. **Fast, Offline Native Rust App** — Single-language Rust workspace with a GPU-accelerated GPUI desktop app and scriptable `nle-convert` CLI — zero Electron, WebView, or Node runtime.

---

## Supported Formats

| Format | Read | Write | Status / Target Version |
|---|:---:|:---:|---|
| **Adobe Premiere Pro** (`.prproj`, Productions `.prodset`) | Yes | Yes | Live-verified on **Premiere Pro 2026** (`Version="45"`), plus built-in lossless **Project & Production Downgrader** (`CS4` `v22` through `2026` `v45` / `2027` `v46`, including 2026 sparse-to-dense reconstruction) and `--premiere-version` output targeting. |
| **DaVinci Resolve** (`.drp` / `.drt`) | Yes | Yes (`.drp`) | Live-verified on **DaVinci Resolve Studio 21.2** (`DbPrjVer="17"`). Use `.fcpxml`/`.otio` for older Resolve versions. |
| **Final Cut Pro** (`.fcpbundle`, `.fcpxml`, `.fcpxmld`) | Yes | Yes (`.fcpxml`) | Pure-Rust reader & `.fcpxml` 1.11 writer live-verified on **Final Cut Pro 11**. |
| **Avid Media Composer** (project folder, `.avp`, `.avb`) | Yes | Via `.aaf` | Pure-Rust `DomainDJBO` / `AObjDoc` reader verified on **Media Composer 26.8** (bins, multi-track video & individually trimmed mono audio, `PVOL` gain/pan & `CTRL` volume keyframes, `Avid Titler+`, tracked `BZFX` Paint/Blur masks, `EFF2_RGB_COLOR_CORRECTION` grades, and video/audio dissolves). |
| **Kdenlive** (`.kdenlive`) | Yes | Yes | Pure-Rust MLT 7 / Kdenlive 23–26+ reader & writer verified on **Kdenlive 26.08.3** (multi-sequence & native nested sequences, dual-playlist same-track mixes, multi-mono audio, `timewarp`/`timeremap` speed ramps, `qtblend` transform/anchor/opacity/blend, `qtcrop`, `rbpitch`, structured color grading & `rotoscoping`/`alphaspot` masks, disabled clips, linked proxies, clip tags, titles, `.ass`/`.srt` subtitles, groups, guides & bins). |
| **FilmCraft** (`.fcproj`) | Yes | Yes | Pure-Rust `.fcproj` reader (schema v1–v19+) & schema v19 writer (exact 254,016,000,000 ticks/s time math, bins, linked proxies & relative/saved paths, subclips, nested sequences, multicam, graphics titles, caption tracks, adjustment layers, solid mattes, keyframed Motion/Opacity/Blend/Crop/Flip/Volume/Pan/Pitch, `time_remap` speed ramps, freeze/reverse, full Lumetri Color Grading incl. RGB/Hue-Sat curves & 3-way wheels, Bezier effect masks, transitions, audio submixes/sends, and markers). |
| **OpenShot** (`.osp`) | Yes | Yes | Pure-Rust OpenShot 2.x–4.x JSON `.osp` reader & writer (unified layers ↔ linked video/audio tracks, `@assets`/relative path resolution, linked `proxy_reader`, clip tags, keyframed Transform/Anchor/Opacity/Blend/Flip/Perspective, `Crop` effect & 2.5.x legacy crop migration, `time` speed ramps/reverse/freeze, `ColorGrade` + `Brightness`/`Saturation`/`Hue` incl. wheels & RGB curves, `Blur`/`Pixelate` region masks, `PitchShift` & audio effects, `QtTextReader`/`direct_text` & SVG titles, `Caption` WebVTT subtitles, `Mask` transitions, and markers; auto-flattens nested/multicam on write). |
| **Shotcut** (`.mlt`) | Yes | Yes | Pure-Rust Shotcut MLT XML reader & writer (`shotcut:video`/`shotcut:audio` playlists with names & locks, video-track clip audio ↔ linked companion audio tracks, `lumaMix` transition tractors ↔ centered dissolves/wipes with audio crossfades, `timewarp` speed/reverse & Freeze Frame, Fade In/Out Video & Audio, Gain/Volume, Balance, Opacity, Size/Position/Rotate (`affine`), Crop, Flip, `dynamictext` titles, color clips, and `shotcut:markers`; auto-flattens nested/multicam and keeps one timeline on write; `.mlt`/`.xml` files are sniffed to route Shotcut vs. Kdenlive). |
| **CapCut / JianyingPro** (project folder, `draft_info.json`, `draft_content.json`) | Yes | — | Pure-Rust desktop draft reader with automatic local project discovery and Open CapCut Project GUI overlay (multi-track video/audio, compound clips, titles, subtitles, transitions, markers, speed ramps, keyframes, Lumetri adjustments, and audio fades/pan/pitch; unencrypted local drafts). |
| **OpenTimelineIO** (`.otio`, `.otiod`, `.otioz`) | Yes | Yes (`.otio`) | Single & multi-timeline collections, `Resolve_OTIO` effects/titles/adjustment clips, and `.otioz` embedded bundle media extraction (`--extract-bundle-media`); auto-flattens nested/multicam clips on write. |
| **FCP7 XML** (`.xml`) | Yes | Yes | XMEML v4/v5 (reader auto-detects `<fcpxml>` in `.xml`, parses `<generatoritem>` titles & Resolve `Slug` adjustment/Fusion clips); auto-flattens nested/multicam clips on write. |
| **CMX 3600 EDL** (`.edl`) | Yes | Yes | Cuts, dissolves/wipes, `M2` retimes, source paths, markers, and `A1`–`A4` audio. |
| **AAF** (`.aaf`) | Yes | Experimental | Pure-Rust OLE2/CFB AAF v1.1 reader & writer (`NestedScope` multi-track video, fades, `OPDEF_AUDIO_GAIN`, PAR; output pending live Avid/Pro Tools verification). |
| **Universal NLE Project** (`.nleproject`, `.nleprojz`) | Yes | Yes | Lossless versioned JSON (or ZIP bundle) wrapping the canonical IR with portable relative-path auto-relinking and namespaced `extensions`. |

> **Full Feature Breakdown:** See **[docs/SUPPORTED_FEATURES.md](docs/SUPPORTED_FEATURES.md)** for the complete feature-by-feature compatibility matrix and known limitations.

---

## Building & Running

Pre-built signed & notarized macOS apps and Linux/Windows desktop GUI, CLI & MCP archives are available on the **[Releases page](https://github.com/aagedal/aagedal-nle-project-converter/releases/tag/v0.10.1)**.

To build from source, you need the Rust toolchain (`cargo` / `rustc`, Rust edition 2024):

```bash
# Run all workspace unit & round-trip tests
cargo test --workspace

# Launch the native GPUI desktop GUI
cargo run -p nle-gui

# Build release binaries (GUI + CLI + MCP)
cargo build --release -p nle-gui -p nle-cli -p nle-mcp

# Package a macOS .app bundle, .dmg, and .zip into dist/
# (set CODESIGN_IDENTITY and --notarize-profile for Developer ID signing & Apple notarization)
./scripts/package_macos.sh
```

## CLI Usage (`nle-convert`)

```bash
# Generate a sample Premiere Pro project with bins, Lumetri, Motion, and effects
cargo run -p nle-cli -- demo /tmp/demo.prproj

# Inspect any supported project & save an editable effect-mapping preset
cargo run -p nle-cli -- inspect /tmp/demo.prproj --target drp --save-preset /tmp/preset.json

# Convert directly between formats (with optional preset, relinking, sequence filter, flattening, Premiere target version, or .otioz extraction)
cargo run -p nle-cli -- convert /tmp/demo.prproj -o /tmp/demo.drp \
  --preset /tmp/preset.json \
  --relink "D:\Media=/Volumes/RAID/Media"

# Losslessly downgrade a Premiere Pro project (.prproj) or entire Production folder to an older Premiere Pro version (CS4–2026)
cargo run -p nle-cli -- downgrade /tmp/demo.prproj --to 2025 --dry-run
cargo run -p nle-cli -- downgrade /tmp/demo.prproj --to 2025
cargo run -p nle-cli -- downgrade /Volumes/Show/MyProduction --to 2024
cargo run -p nle-cli -- downgrade --list-versions

# Convert any NLE project directly into an older Premiere Pro version
cargo run -p nle-cli -- convert /tmp/edit.drp -o /tmp/edit_2024.prproj --premiere-version 2024

# List locally installed cross-NLE third-party plugins (add --all for single-NLE plugins)
cargo run -p nle-cli -- plugins

# Scan a folder of media + .srt / Whisper .json transcripts (parallel ffprobe with pure-Rust native fallback)
cargo run -p nle-cli -- scan /Volumes/Shoot/Ep04 --json -o /tmp/manifest.json

# Generate a starter stringout/selects DraftSpec (auto-wires TC sync groups into multicams)
cargo run -p nle-cli -- init-draft /Volumes/Shoot/Ep04 -o /tmp/draft.json

# Assemble a declarative DraftSpec JSON into any native NLE or lossless .nleproject/.nleprojz
cargo run -p nle-cli -- assemble /tmp/draft.json --manifest /tmp/manifest.json -o /tmp/rough_cut.drp

# Inspect any project clip-by-clip (tracks, multicam angles, transitions, subtitles, markers)
cargo run -p nle-cli -- inspect /tmp/rough_cut.drp --timeline --json

# Non-destructively patch an existing .nleproject / .drp / .prproj (markers, B-roll, subtitles, selects)
cargo run -p nle-cli -- patch /tmp/edit.nleproject /tmp/edits.patch.json -o /tmp/edit_v2.nleproject

# Print Draft 2020-12 JSON Schema for DraftSpec, MediaManifest, .nleproject, or PatchSpec
cargo run -p nle-cli -- draft-schema --kind draft

# Run the thin stdio MCP server for Claude Desktop and other MCP clients
cargo run -p nle-mcp
```

---

## Documentation & Workspace Layout

- **[CHANGELOG.md](CHANGELOG.md)** — Version history and release notes
- **[docs/SUPPORTED_FEATURES.md](docs/SUPPORTED_FEATURES.md)** — Complete feature compatibility matrix and known limitations
- **[docs/DRAFT_SPEC.md](docs/DRAFT_SPEC.md)** — Declarative `DraftSpec` v1 rough-cut assembly & `.nleproject` universal format guide
- **[TODO.md](TODO.md)** — Roadmap, open live-NLE verification items, and completed milestones
- **[docs/PREMIERE_2026_SCHEMA.md](docs/PREMIERE_2026_SCHEMA.md)** — Reverse-engineered Premiere Pro 2026 `.prproj` schema notes
- **[docs/RESOLVE_21_SCHEMA.md](docs/RESOLVE_21_SCHEMA.md)** — Reverse-engineered DaVinci Resolve 21.2 `.drp` / `.drt` schema notes

| Crate | Purpose |
|---|---|
| `crates/nle-core` | Canonical IR (`Project`, `Sequence`, `Track`, `Clip`, `TitleData`, `SubtitleTrack`, `MaskLayer`, `EffectInstance`, exact `Rational` time), flatten pass, & traits |
| `crates/nle-draft` | Parallel media folder scanner (`ffprobe` + seek-based pure-Rust MP4/MOV/WAV/PNG/JPEG fallback), `.srt`/Whisper JSON transcript parser, `init-draft` generator, `DraftSpec` v1 compiler, and non-destructive `PatchSpec` engine |
| `crates/nle-effects` | Cross-NLE effect equivalency catalog, local plugin scanner, interactive `EffectMappingPlan`, & JSON presets |
| `crates/nle-premiere` | Direct Adobe Premiere Pro `.prproj` reader, native `.prproj` writer, lossless `.prproj`/Production downgrader, & demo fixture generator |
| `crates/nle-resolve` | Direct DaVinci Resolve `.drp` / `.drt` native reader & writer |
| `crates/nle-interchange` | Pure-Rust `.fcpbundle`, FCPXML 1.8–1.15, Avid Media Composer (`.avp`/`.avb`), CapCut (`draft_info.json`), Kdenlive (`.kdenlive`), FilmCraft (`.fcproj`), OpenShot (`.osp`), Shotcut (`.mlt`), OTIO, FCP7 XMEML, CMX 3600 EDL, AAF, and `.nleproject`/`.nleprojz` readers & writers |
| `crates/nle-pipeline` | Shared project load/write dispatch, sequence filtering, `.otioz` media extraction, effect policy/preset resolution, & end-to-end conversion pipeline |
| `crates/nle-cli` | `nle-convert` CLI (`inspect` + `--timeline`, `convert`, `downgrade`, `scan`, `init-draft`, `assemble`, `patch`, `draft-schema`, `plugins`, `demo`) |
| `crates/nle-mcp` | Thin stdio Model Context Protocol (MCP) server (`nle-mcp`) exposing scan, init, validate, assemble, inspect, convert, downgrade, patch, and schema tools |
| `crates/nle-gui` | Native GPUI desktop app (`aagedal-nle-converter`) |

## License

Licensed under the **GNU General Public License v3.0 or later (GPL-3.0-or-later)** — see [LICENSE](LICENSE).  
See [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) for MIT-licensed open-source format research and template attributions.

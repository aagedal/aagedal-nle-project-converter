# DraftSpec v1 & Agent Timeline Assembly CLI

`nle-convert` supports scanning raw media folders (plus `.srt` and Whisper `.json` transcripts) and assembling declarative **`DraftSpec` v1** JSON timelines directly into native NLE project files (`.drp`, `.prproj`, `.fcpxml`, `.kdenlive`, `.otio`, `.xml`, `.edl`, `.aaf`).

---

## CLI Workflow

### 1. Scan a media folder (or quick-start a `DraftSpec`)

```bash
# Inspect media inventory, paired transcripts, and overlapping timecode sync groups
nle-convert scan /Volumes/Shoot/Ep04

# Save machine-readable MediaManifest JSON for an agent or script
nle-convert scan /Volumes/Shoot/Ep04 --json -o /tmp/manifest.json

# Pure-Rust native container probing fallback (MP4/MOV/M4V/M4A, WAV/BWF, PNG, JPEG)
# --prober auto (default) uses ffprobe when installed and falls back transparently to native
nle-convert scan /Volumes/Shoot/Ep04 --prober native --json

# Generate a starter stringout/selects DraftSpec (auto-wires TC sync groups into multicams)
nle-convert init-draft /Volumes/Shoot/Ep04 -o starter_draft.json
```

`scan` probes media files in parallel (using `ffprobe` when available, with automatic pure-Rust container probing fallback via `--prober auto|ffprobe|native`), extracts rational FPS, dimensions, display rotation, embedded SMPTE timecodes (including QuickTime `tmcd` and BWF WAV `time_reference`), audio channels/sample rates, and VFR flags, auto-pairs `.srt` and Whisper `.json` transcripts, and detects overlapping timecode sync groups (multicam candidates).

### 2. Inspect schemas or existing timelines

```bash
nle-convert draft-schema                     # DraftSpec v1 JSON Schema (Draft 2020-12)
nle-convert draft-schema --kind manifest     # MediaManifest v1 JSON Schema
nle-convert draft-schema --kind nleproject   # Universal .nleproject v1 JSON Schema
nle-convert draft-schema --kind patch        # PatchSpec v1 JSON Schema

# Inspect any .drp/.prproj/.fcpxml/.nleproject clip-by-clip (tracks, angles, transitions, subtitles, markers)
nle-convert inspect edit.drp --timeline --json
nle-convert inspect edit.nleproject --sequence Main_Cut --timeline
```

### 3. Validate and assemble a `DraftSpec`

```bash
# Validate only (structured JSON diagnostics with exact JSON paths on error)
nle-convert assemble draft.json --manifest /tmp/manifest.json --validate-only --json

# Assemble directly into DaVinci Resolve, Premiere Pro, Final Cut Pro, Kdenlive, etc.
nle-convert assemble draft.json --manifest /tmp/manifest.json -o rough_cut.drp
nle-convert assemble draft.json --manifest /tmp/manifest.json -o rough_cut.prproj
nle-convert assemble draft.json --manifest /tmp/manifest.json -o rough_cut.fcpxml

# Pipe DraftSpec JSON directly via stdin (`-`) and probe media_root on the fly
cat draft.json | nle-convert assemble - --media-root /Volumes/Shoot/Ep04 -o rough_cut.drp --json
```

Useful flags:
- `--clamp`: clamp out-of-bounds source `in`/`out` or short J/L-cut handles with warnings instead of hard errors.
- `--strict`: fail validation if any warning is emitted.
- `--flatten-nested`: flatten multicam and compound clips into direct source clips before writing.
- `--dump-ir <project.json>`: write the compiled canonical `nle-core::Project` IR JSON for debugging.

---

## Minimal Example

```json
{
  "schema_version": 1,
  "project_name": "Rough Cut",
  "media_root": "/Volumes/Shoot/Ep04",
  "sequences": [
    {
      "name": "01_Rough_Cut",
      "spine": [
        { "id": "hook", "media": "CamA/A001.mov", "in": 12.5, "out": 28.0, "color": "blue" },
        { "id": "body", "media": "CamA/A001.mov", "in": 45.0, "out": 72.5, "audio_in_offset": -0.35 }
      ],
      "subtitles": { "auto_from_transcripts": true, "language": "en-us" },
      "markers": [
        { "at": "@hook", "name": "Hook", "color": "green" }
      ]
    }
  ]
}
```

---

## Full Capabilities

- **Time values (`TimeValue`)**: seconds (`12.5`), HMS (`"00:01:12.500"`), SMPTE timecode (`"01:00:12:05"` / drop-frame `"01;00;12;05"` — subtracts embedded asset start TC automatically for source `in`/`out`), or explicit `{ "sec": ... }` / `{ "frames": ... }` / `{ "tc": ... }`.
- **Symbolic anchors (`Anchor`)**: place B-roll, titles, music, subtitles, and markers relative to any named clip/gap via `{"ref": "hook", "edge": "start"|"end", "offset": 1.5}` or shorthand `"@hook+1.5"`, `"@hook.end-0.5"`.
- **Full multicam (`multicams`)**: sync angles by `"timecode"`, `"start"`, or explicit `"offset"`, support multi-clip spanned camera angles (`clips: [...]`), lock audio to a master angle (`default_audio_angle: "Master_WAV"`) or `"follow_video"`, and use the `cuts: [{ "at": 18.2, "angle": "Cam B" }]` shorthand on spine clips to switch angles without splitting continuous master audio.
- **Full multi-track (`video_tracks` & `audio_tracks`)**: unlimited explicit video tracks (`media`, `multicam`, `compound`, `title`, `adjustment`) and audio tracks (`channels: 1|2|6`, `audio_channel` mono extraction from poly-WAV/MXF, `bus` routing to `audio_buses`, volume/pan/pitch/fades, and automatic keyframed ducking via `duck_under_tracks` / `duck_under_spine_db`).
- **Deterministic subtitle remapping**: pairs `.srt` and Whisper `.json` (OpenAI Whisper, `faster-whisper`, and `whisper.cpp`) transcripts and deterministically slices, line-wraps, and re-times them onto the assembled timeline.
- **Bins & unused media**: mirrors folder hierarchy (`"mirror_folders"`), flattens (`"flat"`), or creates custom nested bins, preserving all unused folder footage in the Media Pool / Project Panel by default.

---

## Universal Project Format (`.nleproject` / `.nleprojz`)

While `DraftSpec` is the high-level declarative authoring format for humans and AI agents, **`.nleproject`** (plain pretty JSON) and **`.nleprojz`** (ZIP bundle with `project.json` + optional sidecars) provide a **lossless universal project format** backed by the versioned canonical `nle-core::Project` IR:

```bash
# Assemble a DraftSpec into a portable universal project (embeds draft provenance in extensions["aagedal.draft"])
nle-convert assemble draft.json -o edit.nleproject
nle-convert assemble draft.json -o edit.nleprojz

# Convert losslessly between any NLE and .nleproject
nle-convert convert project.prproj -o archive.nleproject
nle-convert convert archive.nleproject -o project.drp
```

Key properties of `.nleproject` v1:
- **Lossless IR:** Preserves exact `Rational` frame rates, multicams, compounds, color grades, RGB/Hue-Sat curves, Power Windows / tracked effect masks, display rotation (`rotation_deg`), Bezier keyframes, speed ramps, Fairlight/Premiere audio buses, titles, subtitles, markers, bins, and custom metadata.
- **Portable media auto-relinking:** Records `media_index[asset_id]` with `relative_path` (from the `.nleproject` file) and `file_size_bytes`. If a project + media folder is moved to another path or machine, opening it automatically resolves relative paths before falling back to `--relink`.
- **Namespaced `extensions`:** Free-form `BTreeMap<String, Value>` for tool/agent provenance (`"aagedal.draft"`, `"aagedal.patches"`) and third-party metadata without breaking core compatibility.

---

## Iterative Non-Destructive Patching (`nle-convert patch`)

Apply declarative edits (markers with `@<clip_id>` anchors, B-roll / title / adjustment video tracks, audio tracks routed to existing buses, new or re-timed subtitle tracks, and appended Selects sequences) onto an existing `.nleproject`, `.drp`, `.prproj`, or `.fcpxml` without disturbing existing color grades, curves, Power Windows / tracked masks, effects, or audio buses:

```bash
nle-convert patch graded.nleproject edits.patch.json -o updated.nleproject --json
nle-convert patch graded.drp edits.patch.json -o updated.drp
```

---

## Stdio MCP Server (`nle-mcp`)

Build and run the thin stdio Model Context Protocol server (`crates/nle-mcp`) for Claude Desktop and other MCP clients:

```bash
cargo run --release -p nle-mcp
```

Exposed MCP tools: `scan_media_folder`, `init_draft`, `validate_draft`, `assemble_draft`, `inspect_project` (with `timeline: true`), `convert_project`, `patch_project`, and `get_schema`.



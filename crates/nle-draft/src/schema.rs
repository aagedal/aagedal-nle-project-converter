use serde_json::{Value, json};

/// Returns the JSON Schema (Draft 2020-12) describing `DraftSpec` v1.
pub fn draft_spec_json_schema() -> Value {
    serde_json::from_str(DRAFT_SPEC_SCHEMA_JSON).expect("valid DraftSpec JSON Schema")
}

const DRAFT_SPEC_SCHEMA_JSON: &str = r##"{
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "$id": "https://aagedal.github.io/nle-convert/schemas/draft-spec.v1.json",
        "title": "DraftSpec",
        "description": "Declarative rough-cut / multi-track / multicam timeline specification compiled by `nle-convert assemble` into native NLE projects (.drp, .prproj, .fcpxml, .kdenlive, .fcproj, .osp, .mlt, .otio, .xml, .edl, .aaf).",
        "type": "object",
        "properties": {
            "schema_version": { "type": "integer", "const": 1, "default": 1 },
            "project_name": { "type": "string", "description": "Output project name (defaults to media_root folder name)." },
            "media_root": { "type": "string", "description": "Base directory for resolving relative media and transcript paths." },
            "bins": {
                "description": "Bin layout: 'mirror_folders' (default), 'flat', 'none', or explicit nested bin list.",
                "oneOf": [
                    { "type": "string", "enum": ["mirror_folders", "flat", "none"] },
                    { "type": "array", "items": { "$ref": "#/$defs/BinSpec" } }
                ]
            },
            "include_unused_media": { "type": "boolean", "default": true, "description": "Keep unplaced scanned folder media in project bins." },
            "media_annotations": { "type": "array", "items": { "$ref": "#/$defs/MediaAnnotation" } },
            "multicams": { "type": "array", "items": { "$ref": "#/$defs/MulticamSpec" } },
            "compounds": { "type": "array", "items": { "$ref": "#/$defs/SequenceSpec" } },
            "sequences": { "type": "array", "items": { "$ref": "#/$defs/SequenceSpec" } }
        },
        "$defs": {
            "TimeValue": {
                "description": "Elapsed seconds (12.5), HMS string ('00:01:12.500'), SMPTE timecode ('01:00:12:05' or drop-frame '01;00;12;05'), or explicit {sec|frames|tc} object.",
                "oneOf": [
                    { "type": "number" },
                    { "type": "string" },
                    { "type": "object", "required": ["sec"], "properties": { "sec": { "type": "number" } }, "additionalProperties": false },
                    { "type": "object", "required": ["frames"], "properties": { "frames": { "type": "integer" } }, "additionalProperties": false },
                    { "type": "object", "required": ["tc"], "properties": { "tc": { "type": "string" } }, "additionalProperties": false }
                ]
            },
            "Anchor": {
                "description": "Timeline placement: TimeValue, shorthand '@id' / '@id.end+1.5', or { ref, edge?, offset? }.",
                "oneOf": [
                    { "$ref": "#/$defs/TimeValue" },
                    {
                        "type": "object",
                        "required": ["ref"],
                        "properties": {
                            "ref": { "type": "string" },
                            "edge": { "type": "string", "enum": ["start", "end"], "default": "start" },
                            "offset": { "$ref": "#/$defs/TimeValue" }
                        }
                    }
                ]
            },
            "FpsSpec": {
                "oneOf": [
                    { "type": "number", "exclusiveMinimum": 0 },
                    { "type": "string", "description": "'auto', numeric string, or rational e.g. '24000/1001'" },
                    { "type": "object", "required": ["num", "den"], "properties": { "num": { "type": "integer", "minimum": 1 }, "den": { "type": "integer", "minimum": 1 } } }
                ]
            },
            "ResolutionSpec": {
                "oneOf": [
                    { "type": "string", "description": "'auto', '720p', '1080p', '4k', 'vertical_1080p', 'square_1080', or 'WxH'" },
                    { "type": "object", "required": ["width", "height"], "properties": { "width": { "type": "integer", "minimum": 1 }, "height": { "type": "integer", "minimum": 1 } } }
                ]
            },
            "ColorName": {
                "type": "string",
                "enum": ["blue", "green", "yellow", "red", "purple", "orange", "pink", "cyan", "white", "sky", "lime", "magenta", "brown"]
            },
            "BinSpec": {
                "type": "object",
                "required": ["name"],
                "properties": {
                    "name": { "type": "string" },
                    "media": { "type": "array", "items": { "type": "string" } },
                    "sequences": { "type": "array", "items": { "type": "string" } },
                    "children": { "type": "array", "items": { "$ref": "#/$defs/BinSpec" } }
                }
            },
            "MediaAnnotation": {
                "type": "object",
                "required": ["media"],
                "properties": {
                    "media": { "type": "string" },
                    "name": { "type": "string" },
                    "transcript": { "type": "string", "description": "Relative/absolute path to .srt or Whisper .json transcript." },
                    "proxy": { "type": "string" },
                    "fps_override": { "$ref": "#/$defs/FpsSpec" },
                    "start_tc_override": { "type": "string" },
                    "par_override": { "type": "number" },
                    "good_take": { "type": "boolean" },
                    "scene": { "type": "string" },
                    "shot": { "type": "string" },
                    "take": { "type": "string" },
                    "angle": { "type": "string" },
                    "camera": { "type": "string" },
                    "description": { "type": "string" },
                    "comments": { "type": "string" },
                    "keywords": { "type": "array", "items": { "type": "string" } },
                    "metadata": { "type": "object", "additionalProperties": { "type": "string" } }
                }
            },
            "MulticamSpec": {
                "type": "object",
                "required": ["id", "name", "angles"],
                "properties": {
                    "id": { "type": "string" },
                    "name": { "type": "string" },
                    "fps": { "$ref": "#/$defs/FpsSpec" },
                    "resolution": { "$ref": "#/$defs/ResolutionSpec" },
                    "sync": { "type": "string", "enum": ["timecode", "start", "offset"], "default": "timecode" },
                    "default_audio_angle": { "type": "string", "description": "Audio angle name to hold across video angle switches, or 'follow_video'." },
                    "transcript": { "type": "string", "description": "Transcript (.srt or Whisper .json) synchronized to the multicam timeline." },
                    "angles": {
                        "type": "array",
                        "minItems": 1,
                        "items": {
                            "type": "object",
                            "required": ["name"],
                            "properties": {
                                "name": { "type": "string" },
                                "media": { "type": "string" },
                                "clips": {
                                    "type": "array",
                                    "items": {
                                        "type": "object",
                                        "required": ["media"],
                                        "properties": {
                                            "media": { "type": "string" },
                                            "offset": { "$ref": "#/$defs/TimeValue" },
                                            "in": { "$ref": "#/$defs/TimeValue" },
                                            "out": { "$ref": "#/$defs/TimeValue" }
                                        }
                                    }
                                },
                                "offset": { "$ref": "#/$defs/TimeValue" },
                                "video": { "type": "boolean" },
                                "audio": { "type": "boolean" },
                                "audio_channels": { "type": "integer", "minimum": 1 }
                            }
                        }
                    }
                }
            },
            "TransitionSpec": {
                "type": "object",
                "required": ["kind", "duration"],
                "properties": {
                    "kind": { "type": "string", "enum": ["cross_dissolve", "dip_to_black", "dip_to_white", "constant_power", "constant_gain", "exponential_fade"] },
                    "duration": { "$ref": "#/$defs/TimeValue" },
                    "alignment": { "type": "string", "enum": ["center", "start", "end"], "default": "center" }
                }
            },
            "TransformSpec": {
                "type": "object",
                "properties": {
                    "scale": { "type": "number", "description": "Uniform/X scale percent (100.0 = native)." },
                    "scale_y": { "type": "number" },
                    "position_x": { "type": "number" },
                    "position_y": { "type": "number" },
                    "rotation": { "type": "number" },
                    "crop_left": { "type": "number" },
                    "crop_right": { "type": "number" },
                    "crop_top": { "type": "number" },
                    "crop_bottom": { "type": "number" },
                    "flip_h": { "type": "boolean" },
                    "flip_v": { "type": "boolean" }
                }
            },
            "TitleSpec": {
                "type": "object",
                "required": ["text"],
                "properties": {
                    "text": { "type": "string" },
                    "kind": { "type": "string", "enum": ["basic", "fusion_text_plus", "essential_graphic"], "default": "basic" },
                    "preset": { "type": "string", "enum": ["center", "lower_third", "upper_third", "chapter_card"] },
                    "style": { "type": "object" }
                }
            },
            "MarkerSpec": {
                "type": "object",
                "required": ["at", "name"],
                "properties": {
                    "at": { "$ref": "#/$defs/Anchor" },
                    "duration": { "$ref": "#/$defs/TimeValue" },
                    "name": { "type": "string" },
                    "comment": { "type": "string" },
                    "color": { "$ref": "#/$defs/ColorName" }
                }
            },
            "SpineItem": {
                "oneOf": [
                    {
                        "type": "object",
                        "required": ["gap"],
                        "properties": {
                            "id": { "type": "string" },
                            "gap": { "$ref": "#/$defs/TimeValue" }
                        }
                    },
                    {
                        "type": "object",
                        "not": { "required": ["gap"] },
                        "properties": {
                            "id": { "type": "string" },
                            "name": { "type": "string" },
                            "media": { "type": "string" },
                            "multicam": { "type": "string" },
                            "compound": { "type": "string" },
                            "angle": { "type": "string" },
                            "audio_angle": { "type": "string" },
                            "cuts": {
                                "type": "array",
                                "items": {
                                    "type": "object",
                                    "required": ["at", "angle"],
                                    "properties": {
                                        "at": { "$ref": "#/$defs/TimeValue" },
                                        "angle": { "type": "string" },
                                        "audio_angle": { "type": "string" },
                                        "id": { "type": "string" },
                                        "note": { "type": "string" },
                                        "color": { "$ref": "#/$defs/ColorName" }
                                    }
                                }
                            },
                            "in": { "$ref": "#/$defs/TimeValue" },
                            "out": { "$ref": "#/$defs/TimeValue" },
                            "duration": { "$ref": "#/$defs/TimeValue" },
                            "video": { "type": "boolean" },
                            "audio": { "type": "boolean" },
                            "audio_in_offset": { "$ref": "#/$defs/TimeValue" },
                            "audio_out_offset": { "$ref": "#/$defs/TimeValue" },
                            "transition_in": { "$ref": "#/$defs/TransitionSpec" },
                            "audio_transition_in": { "$ref": "#/$defs/TransitionSpec" },
                            "speed": { "type": "number" },
                            "transform": { "$ref": "#/$defs/TransformSpec" },
                            "opacity": { "type": "number", "minimum": 0, "maximum": 100 },
                            "blend_mode": { "type": "string" },
                            "volume_db": { "type": "number" },
                            "pan": { "type": "number", "minimum": -100, "maximum": 100 },
                            "fade_in": { "$ref": "#/$defs/TimeValue" },
                            "fade_out": { "$ref": "#/$defs/TimeValue" },
                            "enabled": { "type": "boolean", "default": true },
                            "color": { "$ref": "#/$defs/ColorName" },
                            "note": { "type": "string" },
                            "markers": { "type": "array", "items": { "$ref": "#/$defs/MarkerSpec" } }
                        }
                    }
                ]
            },
            "VideoTrackSpec": {
                "type": "object",
                "properties": {
                    "index": { "type": "integer", "minimum": 1 },
                    "name": { "type": "string" },
                    "enabled": { "type": "boolean", "default": true },
                    "locked": { "type": "boolean", "default": false },
                    "clips": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "id": { "type": "string" },
                                "name": { "type": "string" },
                                "media": { "type": "string" },
                                "multicam": { "type": "string" },
                                "compound": { "type": "string" },
                                "title": { "$ref": "#/$defs/TitleSpec" },
                                "adjustment": { "type": "boolean" },
                                "angle": { "type": "string" },
                                "at": { "$ref": "#/$defs/Anchor" },
                                "end": { "$ref": "#/$defs/Anchor" },
                                "duration": { "$ref": "#/$defs/TimeValue" },
                                "in": { "$ref": "#/$defs/TimeValue" },
                                "out": { "$ref": "#/$defs/TimeValue" },
                                "audio": { "type": "boolean", "default": false },
                                "audio_track": { "type": "integer", "minimum": 1 },
                                "link_group": { "type": "string" },
                                "speed": { "type": "number" },
                                "transform": { "$ref": "#/$defs/TransformSpec" },
                                "opacity": { "type": "number" },
                                "blend_mode": { "type": "string" },
                                "fade_in": { "$ref": "#/$defs/TimeValue" },
                                "fade_out": { "$ref": "#/$defs/TimeValue" },
                                "transition_in": { "$ref": "#/$defs/TransitionSpec" },
                                "enabled": { "type": "boolean", "default": true },
                                "color": { "$ref": "#/$defs/ColorName" },
                                "note": { "type": "string" },
                                "markers": { "type": "array", "items": { "$ref": "#/$defs/MarkerSpec" } }
                            }
                        }
                    },
                    "markers": { "type": "array", "items": { "$ref": "#/$defs/MarkerSpec" } }
                }
            },
            "AudioTrackSpec": {
                "type": "object",
                "properties": {
                    "index": { "type": "integer", "minimum": 1 },
                    "name": { "type": "string" },
                    "channels": { "type": "integer", "minimum": 1, "default": 2 },
                    "bus": { "type": "string" },
                    "enabled": { "type": "boolean", "default": true },
                    "locked": { "type": "boolean", "default": false },
                    "muted": { "type": "boolean", "default": false },
                    "solo": { "type": "boolean", "default": false },
                    "clips": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "id": { "type": "string" },
                                "name": { "type": "string" },
                                "media": { "type": "string" },
                                "multicam": { "type": "string" },
                                "compound": { "type": "string" },
                                "audio_angle": { "type": "string" },
                                "audio_channel": { "type": "integer", "minimum": 1 },
                                "at": { "$ref": "#/$defs/Anchor" },
                                "end": { "$ref": "#/$defs/Anchor" },
                                "duration": { "$ref": "#/$defs/TimeValue" },
                                "in": { "$ref": "#/$defs/TimeValue" },
                                "out": { "$ref": "#/$defs/TimeValue" },
                                "link_group": { "type": "string" },
                                "speed": { "type": "number" },
                                "volume_db": { "type": "number" },
                                "pan": { "type": "number" },
                                "pitch_semitones": { "type": "number" },
                                "fade_in": { "$ref": "#/$defs/TimeValue" },
                                "fade_out": { "$ref": "#/$defs/TimeValue" },
                                "transition_in": { "$ref": "#/$defs/TransitionSpec" },
                                "duck_under_tracks": { "type": "array", "items": { "type": "string" } },
                                "duck_under_spine_db": { "type": "number" },
                                "duck_db": { "type": "number" },
                                "duck_ramp": { "type": "number", "default": 0.35 },
                                "enabled": { "type": "boolean", "default": true },
                                "color": { "$ref": "#/$defs/ColorName" },
                                "note": { "type": "string" },
                                "markers": { "type": "array", "items": { "$ref": "#/$defs/MarkerSpec" } }
                            }
                        }
                    },
                    "markers": { "type": "array", "items": { "$ref": "#/$defs/MarkerSpec" } }
                }
            },
            "SubtitleTrackSpec": {
                "type": "object",
                "properties": {
                    "name": { "type": "string" },
                    "language": { "type": "string" },
                    "enabled": { "type": "boolean", "default": true },
                    "auto_from_transcripts": { "type": "boolean", "default": false },
                    "max_chars_per_line": { "type": "integer", "default": 42 },
                    "max_lines": { "type": "integer", "default": 2 },
                    "style": { "type": "object" },
                    "cues": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "required": ["at", "text"],
                            "properties": {
                                "at": { "$ref": "#/$defs/Anchor" },
                                "end": { "$ref": "#/$defs/Anchor" },
                                "duration": { "$ref": "#/$defs/TimeValue" },
                                "text": { "type": "string" },
                                "enabled": { "type": "boolean", "default": true }
                            }
                        }
                    }
                }
            },
            "SequenceSpec": {
                "type": "object",
                "required": ["name"],
                "properties": {
                    "id": { "type": "string" },
                    "name": { "type": "string" },
                    "fps": { "$ref": "#/$defs/FpsSpec" },
                    "resolution": { "$ref": "#/$defs/ResolutionSpec" },
                    "start_tc": { "type": "string", "default": "01:00:00:00" },
                    "default_still_duration": { "type": "number", "default": 5.0 },
                    "audio_buses": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "required": ["id", "name"],
                            "properties": {
                                "id": { "type": "string" },
                                "name": { "type": "string" },
                                "channels": { "type": "integer", "default": 2 },
                                "is_main": { "type": "boolean", "default": false },
                                "parent": { "type": "string" }
                            }
                        }
                    },
                    "spine": { "type": "array", "items": { "$ref": "#/$defs/SpineItem" } },
                    "video_tracks": { "type": "array", "items": { "$ref": "#/$defs/VideoTrackSpec" } },
                    "audio_tracks": { "type": "array", "items": { "$ref": "#/$defs/AudioTrackSpec" } },
                    "subtitles": {
                        "oneOf": [
                            { "$ref": "#/$defs/SubtitleTrackSpec" },
                            { "type": "array", "items": { "$ref": "#/$defs/SubtitleTrackSpec" } }
                        ]
                    },
                    "markers": { "type": "array", "items": { "$ref": "#/$defs/MarkerSpec" } }
                }
            }
        }
}"##;

/// Returns the JSON Schema (Draft 2020-12) describing `MediaManifest` v1 (`nle-convert scan --json`).
pub fn media_manifest_json_schema() -> Value {
    json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "$id": "https://aagedal.github.io/nle-convert/schemas/media-manifest.v1.json",
        "title": "MediaManifest",
        "description": "Media folder inventory produced by `nle-convert scan --json`.",
        "type": "object",
        "required": ["schema_version", "media_root", "assets"],
        "properties": {
            "schema_version": { "type": "integer", "const": 1 },
            "media_root": { "type": "string" },
            "assets": {
                "type": "array",
                "items": {
                    "type": "object",
                    "required": ["path", "kind", "duration_sec"],
                    "properties": {
                        "path": { "type": "string" },
                        "absolute_path": { "type": "string" },
                        "kind": { "type": "string", "enum": ["video", "audio", "image", "unknown"] },
                        "duration_sec": { "type": "number" },
                        "duration_frames": { "type": "integer" },
                        "fps": { "type": "string" },
                        "width": { "type": "integer" },
                        "height": { "type": "integer" },
                        "pixel_aspect_ratio": { "type": "number" },
                        "rotation_deg": { "type": "integer", "enum": [0, 90, 180, 270] },
                        "start_tc": { "type": "string" },
                        "start_tc_frame": { "type": "integer" },
                        "has_embedded_tc": { "type": "boolean" },
                        "audio_channels": { "type": "integer" },
                        "audio_sample_rate": { "type": "integer" },
                        "video_codec": { "type": "string" },
                        "audio_codec": { "type": "string" },
                        "color_space": { "type": "string" },
                        "is_vfr": { "type": "boolean" },
                        "transcript": { "type": "string" },
                        "metadata": { "type": "object", "additionalProperties": { "type": "string" } }
                    }
                }
            },
            "unpaired_transcripts": { "type": "array", "items": { "type": "string" } },
            "timecode_sync_groups": {
                "type": "array",
                "items": {
                    "type": "object",
                    "required": ["group_id", "start_tc", "end_tc", "assets"],
                    "properties": {
                        "group_id": { "type": "string" },
                        "start_tc": { "type": "string" },
                        "end_tc": { "type": "string" },
                        "assets": { "type": "array", "items": { "type": "string" } }
                    }
                }
            },
            "warnings": { "type": "array", "items": { "type": "string" } }
        }
    })
}

/// Returns the JSON Schema (Draft 2020-12) describing `PatchSpec` v1 (`nle-convert patch`).
pub fn patch_spec_json_schema() -> Value {
    serde_json::from_str(PATCH_SPEC_SCHEMA_JSON).expect("valid PatchSpec JSON Schema")
}

const PATCH_SPEC_SCHEMA_JSON: &str = r##"{
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "$id": "https://aagedal.github.io/nle-convert/schemas/patch-spec.v1.json",
        "title": "PatchSpec",
        "description": "Non-destructive declarative edit patch applied onto an existing .nleproject / .drp / .prproj / .fcpxml via `nle-convert patch`, preserving existing color grades, curves, Power Windows / masks, effects, and audio buses.",
        "type": "object",
        "properties": {
            "schema_version": { "type": "integer", "const": 1, "default": 1 },
            "media_root": { "type": "string", "description": "Optional base folder for resolving newly added media or transcript paths." },
            "project_name": { "type": "string", "description": "Optional project name override." },
            "add_multicams": { "type": "array", "items": { "type": "object" }, "description": "New MulticamSpec entries to register into the project." },
            "add_compounds": { "type": "array", "items": { "type": "object" }, "description": "New Compound SequenceSpec entries to register." },
            "sequence_patches": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {
                        "sequence": { "type": "string", "description": "Target sequence ID or exact name (optional if project has only one timeline sequence)." },
                        "rename": { "type": "string" },
                        "add_markers": { "type": "array", "items": { "type": "object" }, "description": "Sequence markers to append (supports @<existing_clip_id> anchors)." },
                        "add_video_tracks": { "type": "array", "items": { "type": "object" }, "description": "New B-roll/title/adjustment video tracks or non-overlapping clips to merge." },
                        "add_audio_tracks": { "type": "array", "items": { "type": "object" }, "description": "New audio tracks (music/SFX/VO), optionally routed to existing audio buses." },
                        "add_subtitles": {
                            "type": "array",
                            "items": {
                                "type": "object",
                                "properties": {
                                    "name": { "type": "string" },
                                    "language": { "type": "string" },
                                    "enabled": { "type": "boolean" },
                                    "style": { "type": "object" },
                                    "from_transcript": { "type": "string", "description": "Optional .srt or Whisper .json path to import cues from." },
                                    "offset": { "description": "Optional timeline offset anchor applied to imported cues." },
                                    "cues": { "type": "array", "items": { "type": "object" } }
                                }
                            }
                        },
                        "retime_subtitles": {
                            "type": "array",
                            "items": {
                                "type": "object",
                                "properties": {
                                    "track": { "type": "string", "description": "Target subtitle track name or 1-based index (omit for all tracks)." },
                                    "offset": { "description": "Signed shift (seconds, frames, or time string) applied to matching cues." },
                                    "scale": { "type": "number", "exclusiveMinimum": 0, "description": "Optional speed scale factor applied before offset." },
                                    "from": { "description": "Optional window start anchor." },
                                    "to": { "description": "Optional window end anchor." },
                                    "update_cues": {
                                        "type": "array",
                                        "items": {
                                            "type": "object",
                                            "properties": {
                                                "id": { "type": "string" },
                                                "index": { "type": "integer", "minimum": 0 },
                                                "text": { "type": "string" },
                                                "at": {},
                                                "end": {},
                                                "duration": {},
                                                "enabled": { "type": "boolean" },
                                                "delete": { "type": "boolean", "default": false }
                                            }
                                        }
                                    },
                                    "add_cues": { "type": "array", "items": { "type": "object" } }
                                }
                            }
                        }
                    }
                }
            },
            "append_sequences": { "type": "array", "items": { "type": "object" }, "description": "Brand-new SequenceSpec timelines (e.g. Selects / Social Cutdown) to append." }
        }
    }"##;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schemas_are_valid_json_objects() {
        let draft = draft_spec_json_schema();
        assert_eq!(draft["title"], "DraftSpec");
        assert!(draft["$defs"]["MulticamSpec"].is_object());
        assert!(draft["$defs"]["SequenceSpec"].is_object());

        let manifest = media_manifest_json_schema();
        assert_eq!(manifest["title"], "MediaManifest");
        assert!(manifest["properties"]["assets"].is_object());

        let patch = patch_spec_json_schema();
        assert_eq!(patch["title"], "PatchSpec");
        assert!(patch["properties"]["sequence_patches"].is_object());

        // SpineItem oneOf clip branch excludes `gap` so gap objects don't match both branches
        let spine_one_of = draft["$defs"]["SpineItem"]["oneOf"]
            .as_array()
            .expect("SpineItem.oneOf");
        assert_eq!(spine_one_of.len(), 2);
        assert_eq!(spine_one_of[1]["not"]["required"], serde_json::json!(["gap"]));

        // AudioTrackSpec.channels permits any positive channel count (e.g. 4, 8, 12)
        assert_eq!(draft["$defs"]["AudioTrackSpec"]["properties"]["channels"]["minimum"], 1);
    }
}

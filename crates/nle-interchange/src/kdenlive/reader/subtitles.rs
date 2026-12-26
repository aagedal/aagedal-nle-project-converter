use super::profile::{collect_props, get_prop, parse_f64_locale};
use nle_core::{Rational, SubtitleCue, SubtitleTrack, TextAlignment, TextStyle};
use roxmltree::Node;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

pub(super) fn load_sequence_subtitles(
    seq_node: Node<'_, '_>,
    seq_fps: Rational,
    mlt_root_dir: Option<&Path>,
    project_file_path: Option<&Path>,
) -> Vec<SubtitleTrack> {
    let mut tracks: Vec<SubtitleTrack> = Vec::new();
    let project_dir = project_file_path.and_then(Path::parent);
    let hidden = get_prop(seq_node, "kdenlive:sequenceproperties.hidesubtitle").as_deref() == Some("1");

    // Gather subtitle filter filenames on the sequence tractor (e.g. `avfilter.subtitles` -> `av.filename`)
    let mut filter_filenames: Vec<String> = Vec::new();
    for fnode in seq_node
        .children()
        .filter(|n| n.is_element() && n.has_tag_name("filter"))
    {
        let fprops = collect_props(fnode);
        if fprops
            .get("mlt_service")
            .is_some_and(|s| s.eq_ignore_ascii_case("avfilter.subtitles"))
            && let Some(fname) = fprops.get("av.filename").filter(|s| !s.trim().is_empty())
        {
            filter_filenames.push(fname.clone());
        }
    }

    // Parse `kdenlive:sequenceproperties.subtitlesList` JSON
    let mut declared_tracks: Vec<(String, String)> = Vec::new(); // (name, file)
    if let Some(sub_list_raw) = get_prop(seq_node, "kdenlive:sequenceproperties.subtitlesList")
        && let Ok(Value::Array(arr)) = serde_json::from_str::<Value>(&sub_list_raw)
    {
        for (i, item) in arr.iter().enumerate() {
            let name = item
                .get("name")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .unwrap_or("Subtitles")
                .to_string();
            let file = item
                .get("file")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            // Prefer the live filter filename if present for this index
            let preferred_file = filter_filenames
                .get(i)
                .cloned()
                .filter(|s| !s.is_empty())
                .unwrap_or(file);
            declared_tracks.push((name, preferred_file));
        }
    }

    // Fallback: if no subtitlesList JSON, use filter_filenames directly
    if declared_tracks.is_empty() {
        for (i, fname) in filter_filenames.iter().enumerate() {
            declared_tracks.push((
                if i == 0 {
                    "Subtitles".to_string()
                } else {
                    format!("Subtitles {}", i + 1)
                },
                fname.clone(),
            ));
        }
    }

    let mut loaded_paths: HashSet<PathBuf> = HashSet::new();
    for (name, raw_file) in declared_tracks {
        let resolved = resolve_subtitle_sidecar(&raw_file, project_file_path, project_dir, mlt_root_dir);
        let Some(sub_path) = resolved else {
            continue;
        };
        if !loaded_paths.insert(sub_path.clone()) {
            continue;
        }
        const MAX_SUBTITLE_SIDECAR_BYTES: usize = 16 * 1024 * 1024;
        let Ok(mut sub_file) = fs::File::open(&sub_path) else {
            continue;
        };
        let Ok(content) = nle_core::read_to_string_bounded(
            &mut sub_file,
            MAX_SUBTITLE_SIDECAR_BYTES,
            "Kdenlive subtitle sidecar",
        ) else {
            continue;
        };
        let ext = sub_path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if ext == "srt" {
            if let Some((style, cues)) = parse_srt_subtitles(&content, seq_fps)
                && !cues.is_empty()
            {
                tracks.push(SubtitleTrack {
                    index: tracks.len() + 1,
                    name,
                    language: None,
                    enabled: !hidden,
                    locked: false,
                    style,
                    cues,
                });
            }
        } else {
            let layers = parse_ass_subtitle_layers(&content, seq_fps);
            let multi_layer = layers.len() > 1;
            for (layer_num, style, cues) in layers {
                if cues.is_empty() {
                    continue;
                }
                let track_name = if multi_layer && layer_num > 0 {
                    format!("{name} (Layer {})", layer_num + 1)
                } else {
                    name.clone()
                };
                tracks.push(SubtitleTrack {
                    index: tracks.len() + 1,
                    name: track_name,
                    language: None,
                    enabled: !hidden,
                    locked: false,
                    style,
                    cues,
                });
            }
        }
    }

    tracks
}

pub(super) fn resolve_subtitle_sidecar(
    raw_file: &str,
    project_file_path: Option<&Path>,
    project_dir: Option<&Path>,
    mlt_root_dir: Option<&Path>,
) -> Option<PathBuf> {
    let canon_project_dir = project_dir
        .map(|d| if d.as_os_str().is_empty() { Path::new(".") } else { d })
        .and_then(|d| fs::canonicalize(d).ok())?;
    let mut candidates: Vec<PathBuf> = Vec::new();
    let trimmed = raw_file.trim();
    if !trimmed.is_empty() {
        let p = PathBuf::from(trimmed);
        if p.is_absolute() {
            // Only look up absolute sidecar references by filename within project_dir
            // (or directly if already inside project_dir) to prevent arbitrary local file reads.
            if let Ok(canon) = fs::canonicalize(&p)
                && canon.starts_with(&canon_project_dir)
            {
                candidates.push(canon);
            }
            if let Some(fname) = p.file_name() {
                candidates.push(canon_project_dir.join(fname));
            }
        } else if !p
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            candidates.push(canon_project_dir.join(&p));
            if let Some(root) = mlt_root_dir
                && let Ok(canon_root) = fs::canonicalize(root)
                && canon_root.starts_with(&canon_project_dir)
            {
                candidates.push(canon_root.join(&p));
            }
        }
    }
    // Companion `<project>.kdenlive.ass` / `.srt` fallback only when no explicit subtitle path was configured.
    if trimmed.is_empty()
        && let Some(proj_path) = project_file_path
    {
        let base = proj_path.to_string_lossy();
        candidates.push(PathBuf::from(format!("{base}.ass")));
        candidates.push(PathBuf::from(format!("{base}.srt")));
    }

    for c in candidates {
        let Ok(meta) = fs::metadata(&c) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let Ok(canon) = fs::canonicalize(&c) else {
            continue;
        };
        if !canon.starts_with(&canon_project_dir) {
            continue;
        }
        let ext = canon
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if matches!(ext.as_str(), "ass" | "ssa" | "srt") {
            return Some(canon);
        }
    }
    None
}

/// Parse an ASS/SSA v4+ subtitle file into a default `TextStyle` and timed `SubtitleCue`s.
#[cfg(test)]
pub(crate) fn parse_ass_subtitles(
    content: &str,
    fps: Rational,
) -> Option<(TextStyle, Vec<SubtitleCue>)> {
    let layers = parse_ass_subtitle_layers(content, fps);
    if layers.is_empty() {
        return None;
    }
    let default_style = layers[0].1.clone();
    let mut cues: Vec<SubtitleCue> = layers.into_iter().flat_map(|(_, _, c)| c).collect();
    cues.sort_by_key(|c| (c.start_frame, c.end_frame));
    Some((default_style, cues))
}

/// Parse an ASS/SSA v4+ subtitle file preserving Kdenlive 24.08+ multi-layer `Dialogue` tracks
/// (`Layer` column -> distinct `(layer_index, default_style, cues)` entries).
pub(crate) fn parse_ass_subtitle_layers(
    content: &str,
    fps: Rational,
) -> Vec<(i64, TextStyle, Vec<SubtitleCue>)> {
    let fps_f = fps.as_f64().max(1.0);
    let mut play_res_y = 1080.0_f64;
    let mut section = String::new();
    let mut style_fields: Vec<String> = Vec::new();
    let mut event_fields: Vec<String> = Vec::new();
    let mut styles: HashMap<String, TextStyle> = HashMap::new();
    let mut default_style = TextStyle::default();
    let mut cues_by_layer: BTreeMap<i64, Vec<SubtitleCue>> = BTreeMap::new();

    for raw_line in content.trim_start_matches('\u{feff}').lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            section = line[1..line.len() - 1].trim().to_ascii_lowercase();
            continue;
        }

        match section.as_str() {
            "script info" => {
                if let Some((k, v)) = line.split_once(':')
                    && k.trim().eq_ignore_ascii_case("PlayResY")
                    && let Some(y) = parse_f64_locale(v)
                    && y > 0.0
                {
                    play_res_y = y;
                }
            }
            "v4+ styles" | "v4 styles" => {
                if let Some(rest) = line.strip_prefix("Format:") {
                    style_fields = rest
                        .split(',')
                        .map(|s| s.trim().to_ascii_lowercase())
                        .collect();
                } else if let Some(rest) = line.strip_prefix("Style:") {
                    let vals: Vec<&str> = rest.split(',').map(str::trim).collect();
                    let get_f = |fname: &str| -> Option<&str> {
                        style_fields
                            .iter()
                            .position(|f| f == fname)
                            .and_then(|i| vals.get(i).copied())
                    };
                    let sname = get_f("name").unwrap_or("Default").to_string();
                    let mut ts = TextStyle::default();
                    if let Some(fnm) = get_f("fontname").filter(|s| !s.is_empty()) {
                        ts.font_family = Some(fnm.to_string());
                    }
                    if let Some(fsz) = get_f("fontsize").and_then(parse_f64_locale) {
                        ts.font_size = Some(fsz * (1080.0 / play_res_y));
                    }
                    if let Some(pc) = get_f("primarycolour").and_then(parse_ass_color) {
                        ts.color_rgb = Some(pc);
                    }
                    let bold = get_f("bold").is_some_and(|v| v != "0");
                    let italic = get_f("italic").is_some_and(|v| v != "0");
                    ts.font_style = match (bold, italic) {
                        (true, true) => Some("Bold Italic".to_string()),
                        (true, false) => Some("Bold".to_string()),
                        (false, true) => Some("Italic".to_string()),
                        (false, false) => None,
                    };
                    if let Some(al) = get_f("alignment").and_then(|s| s.parse::<u8>().ok()) {
                        // Numpad alignment 1..9: 1,4,7=Left; 2,5,8=Center; 3,6,9=Right
                        ts.alignment = match al {
                            1 | 4 | 7 => TextAlignment::Left,
                            3 | 6 | 9 => TextAlignment::Right,
                            _ => TextAlignment::Center,
                        };
                        ts.position_y = Some(match al {
                            7..=9 => 0.12,
                            4..=6 => 0.50,
                            _ => 0.89,
                        });
                    }
                    if let Some(sh) = get_f("shadow").and_then(parse_f64_locale) {
                        ts.shadow_enabled = sh > 0.0;
                    }
                    if let Some(bs) = get_f("borderstyle").and_then(|s| s.parse::<u8>().ok())
                        && bs == 3
                    {
                        ts.background_enabled = true;
                        ts.background_rgb = get_f("backcolour").and_then(parse_ass_color);
                    }
                    if sname.eq_ignore_ascii_case("Default") || default_style.is_empty() {
                        default_style = ts.clone();
                    }
                    styles.insert(sname, ts);
                }
            }
            "events" => {
                if let Some(rest) = line.strip_prefix("Format:") {
                    event_fields = rest
                        .split(',')
                        .map(|s| s.trim().to_ascii_lowercase())
                        .collect();
                } else if let Some(rest) = line.strip_prefix("Dialogue:") {
                    let field_count = if event_fields.is_empty() {
                        10
                    } else {
                        event_fields.len()
                    };
                    let vals: Vec<&str> = rest.splitn(field_count, ',').collect();
                    let layer_idx = event_fields
                        .iter()
                        .position(|f| f == "layer")
                        .unwrap_or(0);
                    let start_idx = event_fields
                        .iter()
                        .position(|f| f == "start")
                        .unwrap_or(1);
                    let end_idx = event_fields.iter().position(|f| f == "end").unwrap_or(2);
                    let style_idx = event_fields
                        .iter()
                        .position(|f| f == "style")
                        .unwrap_or(3);
                    let text_idx = event_fields
                        .iter()
                        .position(|f| f == "text")
                        .unwrap_or(field_count.saturating_sub(1));

                    let (Some(st_str), Some(en_str), Some(raw_text)) = (
                        vals.get(start_idx),
                        vals.get(end_idx),
                        vals.get(text_idx),
                    ) else {
                        continue;
                    };
                    let (Some(start_sec), Some(end_sec)) = (
                        parse_ass_timestamp(st_str),
                        parse_ass_timestamp(en_str),
                    ) else {
                        continue;
                    };
                    let start_frame = (start_sec * fps_f).round() as i64;
                    let end_frame = (end_sec * fps_f).round() as i64;
                    if end_frame <= start_frame {
                        continue;
                    }
                    let layer_num = vals
                        .get(layer_idx)
                        .and_then(|s| s.trim().parse::<i64>().ok())
                        .unwrap_or(0)
                        .max(0);
                    let clean_text = clean_ass_text(raw_text);
                    let style_override = vals
                        .get(style_idx)
                        .map(|s| s.trim())
                        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("Default"))
                        .and_then(|s| styles.get(s).cloned());

                    let layer_cues = cues_by_layer.entry(layer_num).or_default();
                    layer_cues.push(SubtitleCue {
                        id: format!("sub-{}", layer_cues.len() + 1),
                        start_frame,
                        end_frame,
                        text: clean_text,
                        enabled: true,
                        style_override,
                    });
                }
            }
            _ => {}
        }
    }

    cues_by_layer
        .into_iter()
        .map(|(layer, cues)| (layer, default_style.clone(), cues))
        .collect()
}

pub(super) fn parse_ass_timestamp(raw: &str) -> Option<f64> {
    let s = raw.trim();
    let mut parts = s.split(':');
    let h = parts.next()?.trim().parse::<f64>().ok().filter(|v| v.is_finite() && *v >= 0.0)?;
    let m = parts.next()?.trim().parse::<f64>().ok().filter(|v| v.is_finite() && *v >= 0.0)?;
    let sec = parse_f64_locale(parts.next()?).filter(|v| *v >= 0.0)?;
    let total = h * 3600.0 + m * 60.0 + sec;
    total.is_finite().then_some(total)
}

pub(super) fn parse_ass_color(raw: &str) -> Option<[u8; 3]> {
    // ASS color format: `&HAABBGGRR` or `&HBBGGRR`
    let hex = raw
        .trim()
        .trim_start_matches("&H")
        .trim_start_matches("&h")
        .trim_end_matches('&');
    let v = u32::from_str_radix(hex, 16).ok()?;
    let r = (v & 0xFF) as u8;
    let g = ((v >> 8) & 0xFF) as u8;
    let b = ((v >> 16) & 0xFF) as u8;
    Some([r, g, b])
}

pub(super) fn clean_ass_text(raw: &str) -> String {
    // Strip ASS override blocks `{...}` and convert `\N` / `\n` to newline, `\h` to space.
    let mut stripped = String::with_capacity(raw.len());
    let mut in_braces = false;
    for ch in raw.chars() {
        match ch {
            '{' => in_braces = true,
            '}' => in_braces = false,
            _ if !in_braces => stripped.push(ch),
            _ => {}
        }
    }
    stripped
        .replace("\\N", "\n")
        .replace("\\n", "\n")
        .replace("\\h", " ")
        .trim()
        .to_string()
}

pub(crate) fn parse_srt_subtitles(
    content: &str,
    fps: Rational,
) -> Option<(TextStyle, Vec<SubtitleCue>)> {
    let fps_f = fps.as_f64().max(1.0);
    let mut cues = Vec::new();
    let norm = content.replace("\r\n", "\n");
    let mut blocks: Vec<Vec<&str>> = Vec::new();
    let mut cur_block: Vec<&str> = Vec::new();
    for line in norm.lines() {
        let t = line.trim();
        if t.is_empty() {
            if !cur_block.is_empty() {
                blocks.push(std::mem::take(&mut cur_block));
            }
        } else {
            cur_block.push(t);
        }
    }
    if !cur_block.is_empty() {
        blocks.push(cur_block);
    }
    for lines in blocks {
        if lines.len() < 2 {
            continue;
        }
        let Some(arrow_idx) = lines.iter().position(|l| l.contains("-->")) else {
            continue;
        };
        let Some((st, en)) = lines[arrow_idx].split_once("-->") else {
            continue;
        };
        let (Some(start_sec), Some(end_sec)) = (
            parse_ass_timestamp(st.trim()),
            parse_ass_timestamp(en.split_whitespace().next().unwrap_or("").trim()),
        ) else {
            continue;
        };
        let start_frame = (start_sec * fps_f).round() as i64;
        let end_frame = (end_sec * fps_f).round() as i64;
        if end_frame <= start_frame {
            continue;
        }
        let text = lines[arrow_idx + 1..].join("\n");
        cues.push(SubtitleCue {
            id: format!("sub-{}", cues.len() + 1),
            start_frame,
            end_frame,
            text,
            enabled: true,
            style_override: None,
        });
    }
    Some((TextStyle::default(), cues))
}


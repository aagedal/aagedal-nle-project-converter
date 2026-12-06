use nle_core::{
    Clip, ConversionMessage, ConversionOptions, ConversionReport, MediaAsset,
    NleError, NleFormat, NleResult, Project, ProjectWriter, Rational, Sequence, SequenceKind,
    Severity, Transition, flatten_nested_and_multicam_clips, frames_to_timecode,
};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

pub struct EdlWriter;

impl ProjectWriter for EdlWriter {
    fn format(&self) -> NleFormat {
        NleFormat::Edl
    }

    fn write_file(
        &self,
        project: &Project,
        output_path: &Path,
        options: &ConversionOptions,
    ) -> NleResult<ConversionReport> {
        write_edl_file(project, output_path, options)
    }
}

/// Write CMX 3600 `.edl` file(s) from the canonical `Project` IR.
/// Automatically flattens nested/compound/multicam clips into source media clips and exports the
/// primary video track (`V1`) plus audio tracks (`A1`–`A4`), dissolves, `M2` retiming, and markers.
///
/// When multiple timelines are selected, each timeline is automatically written to its own
/// sibling `.edl` file (`<stem>_<timeline_name>.edl`) because CMX 3600 EDL stores one timeline
/// per file.
pub fn write_edl_file(
    project: &Project,
    output_path: &Path,
    options: &ConversionOptions,
) -> NleResult<ConversionReport> {
    let has_nested = project.sequences.iter().any(|s| {
        s.video_tracks.iter().chain(s.audio_tracks.iter()).any(|t| {
            t.clips
                .iter()
                .any(|c| c.source_kind.is_nested_container())
        })
    });
    let mut messages: Vec<ConversionMessage> = Vec::new();
    let project_cow: Cow<'_, Project> = if options.flatten_nested_and_multicam || has_nested {
        let mut cloned = project.clone();
        let flat = flatten_nested_and_multicam_clips(&mut cloned);
        messages.extend(flat.messages);
        Cow::Owned(cloned)
    } else {
        Cow::Borrowed(project)
    };
    let project = project_cow.as_ref();

    let selected: Vec<&Sequence> = if options.selected_sequence_ids.is_empty() {
        project.sequences.iter().collect()
    } else {
        project
            .sequences
            .iter()
            .filter(|s| options.selected_sequence_ids.contains(&s.id))
            .collect()
    };
    if selected.is_empty() {
        return Err(NleError::InvalidFormat(
            "No sequences selected for EDL export".into(),
        ));
    }

    // Prefer regular timelines when any are selected so flattened helper compound/multicam
    // sequences don't produce unwanted extra EDL files; fall back to all selected if none are timelines.
    let timelines: Vec<&Sequence> = selected
        .iter()
        .copied()
        .filter(|s| s.kind == SequenceKind::Timeline)
        .collect();
    let targets: Vec<&Sequence> = if timelines.is_empty() {
        selected
    } else {
        timelines
    };

    let assets_by_id: HashMap<&str, &MediaAsset> = project
        .media_assets
        .iter()
        .map(|a| (a.id.as_str(), a))
        .collect();
    let assets_by_path: HashMap<&str, &MediaAsset> = project
        .media_assets
        .iter()
        .filter(|a| !a.path.is_empty())
        .map(|a| (a.path.as_str(), a))
        .collect();

    if let Some(parent) = output_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }

    let output_paths: Vec<PathBuf> = if targets.len() == 1 {
        vec![output_path.to_path_buf()]
    } else {
        build_multi_edl_paths(output_path, &targets)
    };

    let mut total_v = 0usize;
    let mut total_a = 0usize;
    let mut total_markers = 0usize;

    for (seq, dest_path) in targets.iter().zip(output_paths.iter()) {
        let (edl_text, v_count, a_count, m_count) =
            render_single_edl_sequence(seq, &assets_by_id, &assets_by_path, options, &mut messages);
        nle_core::atomic_write_bytes(dest_path, edl_text.as_bytes())?;
        total_v += v_count;
        total_a += a_count;
        total_markers += m_count;
    }

    if output_paths.len() > 1 {
        let names: Vec<String> = output_paths
            .iter()
            .map(|p| {
                p.file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or_default()
                    .to_string()
            })
            .collect();
        messages.push(ConversionMessage {
            severity: Severity::Info,
            code: "EDL_MULTI_FILE_EXPORT".into(),
            message: format!(
                "CMX 3600 EDL (.edl) stores one timeline per file: automatically exported {} selected timelines as separate files ({}).",
                output_paths.len(),
                names.join(", ")
            ),
            sequence: None,
            clip: None,
        });
    }

    let primary_output = output_paths
        .first()
        .cloned()
        .unwrap_or_else(|| output_path.to_path_buf());

    Ok(ConversionReport {
        output_path: primary_output.to_string_lossy().into_owned(),
        source_format: project.source_format,
        target_format: NleFormat::Edl,
        sequences_converted: targets.len(),
        video_clips_converted: total_v,
        audio_clips_converted: total_a,
        media_assets_linked: project.media_assets.len(),
        bins_created: 0,
        markers_written: total_markers,
        grades_attached: 0,
        effect_markers_injected: 0,
        messages,
    })
}

fn sanitize_edl_filename_part(raw: &str, fallback_idx: usize) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_control() || "\\/:*?\"<>|".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.');
    if trimmed.is_empty() {
        format!("Timeline_{}", fallback_idx + 1)
    } else {
        trimmed.to_string()
    }
}

fn build_multi_edl_paths(output_path: &Path, targets: &[&Sequence]) -> Vec<PathBuf> {
    let parent = output_path.parent().unwrap_or_else(|| Path::new(""));
    let base_stem = output_path
        .file_stem()
        .and_then(|s| s.to_str())
        .map(str::trim)
        .unwrap_or("");
    let ext = output_path
        .extension()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("edl");

    let mut used_lower: HashSet<String> = HashSet::with_capacity(targets.len());
    let mut paths = Vec::with_capacity(targets.len());

    for (idx, seq) in targets.iter().enumerate() {
        let seq_part = sanitize_edl_filename_part(&seq.name, idx);
        let candidate_stem = if base_stem.is_empty() {
            seq_part
        } else {
            format!("{base_stem}_{seq_part}")
        };

        let mut unique_stem = candidate_stem.clone();
        let mut suffix = 2usize;
        while !used_lower.insert(unique_stem.to_ascii_lowercase()) {
            unique_stem = format!("{candidate_stem}_{suffix}");
            suffix += 1;
        }
        paths.push(parent.join(format!("{unique_stem}.{ext}")));
    }
    paths
}

fn render_single_edl_sequence(
    seq: &Sequence,
    assets_by_id: &HashMap<&str, &MediaAsset>,
    assets_by_path: &HashMap<&str, &MediaAsset>,
    options: &ConversionOptions,
    messages: &mut Vec<ConversionMessage>,
) -> (String, usize, usize, usize) {
    let extra_video_tracks = seq
        .video_tracks
        .iter()
        .skip(1)
        .filter(|t| !t.clips.is_empty())
        .count();
    if extra_video_tracks > 0 {
        messages.push(ConversionMessage {
            severity: Severity::Warning,
            code: "EDL_SINGLE_VIDEO_TRACK".into(),
            message: format!(
                "CMX 3600 EDL supports a single primary video track (V1): exported V1; {} upper video overlay track(s) (V2+) were omitted.",
                extra_video_tracks
            ),
            sequence: Some(seq.name.clone()),
            clip: None,
        });
    }

    let fps = seq.frame_rate;
    let is_df = fps.is_ntsc() && matches!(fps.timebase(), 30 | 60);
    let rec_offset = seq.start_tc_frame.max(0);

    let mut out = String::new();
    out.push_str(&format!("TITLE: {}\n", sanitize_edl_line(&seq.name)));
    out.push_str(&format!(
        "FCM: {}\n",
        if is_df {
            "DROP FRAME"
        } else {
            "NON-DROP FRAME"
        }
    ));
    out.push_str(&format!("* FPS: {}\n\n", fps.label()));

    let mut event_num = 1usize;
    let mut total_v = 0usize;
    let mut total_a = 0usize;
    let mut total_markers = 0usize;
    let mut emitted_markers = vec![false; seq.markers.len()];

    // Emit V1 clips + dissolves
    if let Some(v1) = seq.video_tracks.first() {
        let mut clips: Vec<&Clip> = v1.clips.iter().filter(|c| c.enabled).collect();
        clips.sort_by_key(|c| c.start_frame);

        let mut transitions: Vec<&Transition> = v1.transitions.iter().collect();
        transitions.sort_by_key(|t| t.start_frame);

        let mut cursor = 0i64;
        for (ci, clip) in clips.iter().enumerate() {
            let asset = assets_by_id
                .get(clip.media_id.as_str())
                .or_else(|| assets_by_path.get(clip.media_path.as_str()))
                .copied();

            // Check if a dissolve bridges the previous clip and this clip at clip.start_frame
            let incoming_tr = if ci > 0 {
                transitions.iter().copied().find(|tr| {
                    tr.start_frame <= clip.start_frame
                        && tr.end_frame >= clip.start_frame
                        && tr.end_frame > tr.start_frame
                })
            } else {
                None
            };

            // Check if a dissolve bridges this clip and an ABUTTING NEXT clip at clip.end_frame
            let outgoing_tr = if let Some(next_clip) = clips.get(ci + 1)
                && (next_clip.start_frame - clip.end_frame).abs() <= 1
            {
                transitions.iter().copied().find(|tr| {
                    tr.start_frame <= clip.end_frame
                        && tr.end_frame >= clip.end_frame
                        && tr.end_frame > tr.start_frame
                })
            } else {
                None
            };

            // Emit BL gap if there is an empty space before this clip
            // (only skip when an incoming transition directly abuts cursor)
            if clip.start_frame > cursor
                && (incoming_tr.is_none() || (clip.start_frame - cursor).abs() > 1)
            {
                let gap_dur = clip.start_frame - cursor;
                out.push_str(&format!(
                    "{:03}  BL       V     C        {} {} {} {}\n\n",
                    event_num,
                    frames_to_timecode(0, fps),
                    frames_to_timecode(gap_dur, fps),
                    frames_to_timecode(rec_offset + cursor, fps),
                    frames_to_timecode(rec_offset + clip.start_frame, fps),
                ));
                event_num += 1;
            }

            let reel = derive_reel_name(clip, asset);
            let src_fps = if clip.source_fps.num > 0 && clip.source_fps.den > 0 {
                clip.source_fps
            } else {
                fps
            };
            let fps_ratio = src_fps.as_f64() / fps.as_f64().max(1.0);
            let asset_tc = asset
                .map(|a| {
                    let tc = a.source_tc_frame.max(0);
                    if a.frame_rate != src_fps && a.frame_rate.num > 0 && a.frame_rate.den > 0 {
                        ((tc as f64) * (src_fps.as_f64() / a.frame_rate.as_f64())).round() as i64
                    } else {
                        tc
                    }
                })
                .unwrap_or(0);
            let mut rec_in = clip.start_frame;
            let mut rec_out = clip.end_frame;
            let mut src_in = asset_tc + clip.source_in_frame.max(0);
            let mut src_out = asset_tc + clip.source_out_frame.max(clip.source_in_frame);

            let speed_scale = if !clip.speed_percent.is_finite() || clip.speed_percent.abs() < 0.01
            {
                0.0
            } else {
                clip.speed_percent.abs() / 100.0
            };
            if let Some(tr) = incoming_tr {
                // CMX 3600 dissolve incoming event starts at tr.start_frame (half transition earlier)
                let shift = (rec_in - tr.start_frame).max(0);
                rec_in = tr.start_frame;
                let src_shift = ((shift as f64) * fps_ratio * speed_scale).round() as i64;
                src_in = (src_in - src_shift).max(0);
            }
            if let Some(tr) = outgoing_tr {
                // Outgoing clip stops at tr.start_frame; dissolve carries through tr.end_frame
                let trim = (rec_out - tr.start_frame).max(0);
                rec_out = tr.start_frame.max(rec_in);
                let src_trim = ((trim as f64) * fps_ratio * speed_scale).round() as i64;
                src_out = (src_out - src_trim).max(src_in);
            }

            let edit_col = if let Some(tr) = incoming_tr {
                let dur = (tr.end_frame - tr.start_frame).clamp(1, 999);
                format!("D    {dur:03}")
            } else {
                "C       ".to_string()
            };

            out.push_str(&format!(
                "{:03}  {:<8} V     {} {} {} {} {}\n",
                event_num,
                reel,
                edit_col,
                frames_to_timecode(src_in, src_fps),
                frames_to_timecode(src_out, src_fps),
                frames_to_timecode(rec_offset + rec_in, fps),
                frames_to_timecode(rec_offset + rec_out, fps),
            ));

            emit_m2_and_comments(
                &mut out,
                clip,
                &reel,
                src_fps,
                src_in,
                options.include_clip_colors,
            );

            // Attach sequence markers falling inside this clip's record span using * LOC: with exact TC
            if options.include_markers {
                for (mi, m) in seq.markers.iter().enumerate() {
                    if !emitted_markers[mi]
                        && m.frame >= clip.start_frame
                        && m.frame < clip.end_frame
                    {
                        emit_edl_marker_line(&mut out, m, rec_offset, fps);
                        emitted_markers[mi] = true;
                        total_markers += 1;
                    }
                }
            }

            out.push('\n');
            event_num += 1;
            total_v += 1;
            cursor = clip.end_frame.max(cursor);
        }
    }

    // Emit audio tracks (CMX 3600 channels 1..=4: stereo on ch 1 uses `AA` occupying 1 & 2)
    let mut next_ch = 1usize;
    for atrack in &seq.audio_tracks {
        if next_ch > 4 {
            break;
        }
        let mut clips: Vec<&Clip> = atrack.clips.iter().filter(|c| c.enabled).collect();
        clips.sort_by_key(|c| c.start_frame);
        let track_code = if next_ch == 1 && atrack.audio_channels >= 2 {
            next_ch += 2;
            "AA".to_string()
        } else {
            let code = format!("A{next_ch}");
            next_ch += 1;
            code
        };
        for clip in clips {
            let asset = assets_by_id
                .get(clip.media_id.as_str())
                .or_else(|| assets_by_path.get(clip.media_path.as_str()))
                .copied();
            let reel = derive_reel_name(clip, asset);
            let src_fps = if clip.source_fps.num > 0 && clip.source_fps.den > 0 {
                clip.source_fps
            } else {
                fps
            };
            let asset_tc = asset
                .map(|a| {
                    let tc = a.source_tc_frame.max(0);
                    if a.frame_rate != src_fps && a.frame_rate.num > 0 && a.frame_rate.den > 0 {
                        ((tc as f64) * (src_fps.as_f64() / a.frame_rate.as_f64())).round() as i64
                    } else {
                        tc
                    }
                })
                .unwrap_or(0);
            let src_in = asset_tc + clip.source_in_frame.max(0);
            let src_out = asset_tc + clip.source_out_frame.max(clip.source_in_frame);
            out.push_str(&format!(
                "{:03}  {:<8} {:<5} C        {} {} {} {}\n",
                event_num,
                reel,
                track_code,
                frames_to_timecode(src_in, src_fps),
                frames_to_timecode(src_out, src_fps),
                frames_to_timecode(rec_offset + clip.start_frame, fps),
                frames_to_timecode(rec_offset + clip.end_frame, fps),
            ));
            emit_m2_and_comments(
                &mut out,
                clip,
                &reel,
                src_fps,
                src_in,
                options.include_clip_colors,
            );
            out.push('\n');
            event_num += 1;
            total_a += 1;
        }
    }

    // Emit any sequence markers that didn't fall inside a V1 clip (using Avid * LOC: syntax)
    if options.include_markers {
        for (mi, m) in seq.markers.iter().enumerate() {
            if !emitted_markers[mi] {
                emit_edl_marker_line(&mut out, m, rec_offset, fps);
                emitted_markers[mi] = true;
                total_markers += 1;
            }
        }
    }

    if event_num > 1000 {
        messages.push(ConversionMessage {
            severity: Severity::Warning,
            code: "EDL_EVENT_LIMIT".into(),
            message: format!(
                "EDL contains {} events, exceeding the classic CMX 3600 999-event limit; some legacy tools may require splitting.",
                event_num - 1
            ),
            sequence: Some(seq.name.clone()),
            clip: None,
        });
    }

    (out, total_v, total_a, total_markers)
}

fn emit_m2_and_comments(
    out: &mut String,
    clip: &Clip,
    reel: &str,
    fps: Rational,
    src_in: i64,
    include_clip_colors: bool,
) {
    let is_reversed = clip.reversed || clip.speed_percent < 0.0;
    let abs_speed = clip.speed_percent.abs();
    if is_reversed || (abs_speed - 100.0).abs() > 0.05 {
        let mut eff_fps = fps.as_f64() * (abs_speed / 100.0);
        if is_reversed {
            eff_fps = -eff_fps;
        }
        let rate_str = if (eff_fps * 10.0 - (eff_fps * 10.0).round()).abs() < 1e-3 {
            format!("{:>05.1}", eff_fps)
        } else {
            format!("{:>06.3}", eff_fps)
        };
        out.push_str(&format!(
            "M2   {:<8} {:<15} {}\n",
            reel,
            rate_str,
            frames_to_timecode(src_in, fps)
        ));
    }
    out.push_str(&format!("* FROM CLIP NAME: {}\n", sanitize_edl_line(&clip.name)));
    if !clip.media_path.is_empty() && clip.media_path != clip.name {
        out.push_str(&format!(
            "* SOURCE FILE: {}\n",
            sanitize_edl_line(&clip.media_path)
        ));
    }
    if include_clip_colors && let Some(lbl) = clip.label_name.as_deref().filter(|s| !s.is_empty()) {
        out.push_str(&format!("* RESOLVE COLOR: {}\n", sanitize_edl_line(lbl)));
    }
}

fn sanitize_edl_line(s: &str) -> String {
    s.chars()
        .map(|c| if matches!(c, '\r' | '\n') { ' ' } else { c })
        .collect()
}

fn sanitize_edl_pipe_field(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '\r' | '\n' => ' ',
            '|' => '/',
            other => other,
        })
        .collect()
}

fn derive_reel_name(clip: &Clip, asset: Option<&MediaAsset>) -> String {
    if let Some(tape) = asset
        .and_then(|a| a.metadata.get("Tape Name"))
        .map(String::as_str)
        .filter(|s| !s.trim().is_empty())
    {
        let clean: String = tape
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
            .take(8)
            .collect();
        if !clean.is_empty() {
            return clean;
        }
    }
    let stem = Path::new(&clip.name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(&clip.name);
    let clean: String = stem
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
        .take(8)
        .collect();
    if clean.is_empty() {
        "AX".to_string()
    } else {
        clean
    }
}

fn emit_edl_marker_line(out: &mut String, m: &nle_core::Marker, rec_offset: i64, fps: Rational) {
    let color_token: String = m
        .color
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '|')
        .collect();
    let effective_color = if color_token.is_empty() {
        "Blue"
    } else {
        color_token.as_str()
    };
    let color_up = effective_color.to_ascii_uppercase();
    let cap_color = capitalize_color(effective_color);
    let comment = sanitize_edl_pipe_field(if m.comment.is_empty() {
        m.name.as_str()
    } else {
        m.comment.as_str()
    });
    let m_name = sanitize_edl_pipe_field(&m.name);
    out.push_str(&format!(
        "* LOC: {} {:<7} {} |C:ResolveColor{} |M:{} |D:{}\n",
        frames_to_timecode(rec_offset.saturating_add(m.frame.max(0)), fps),
        color_up,
        comment,
        cap_color,
        m_name,
        m.duration_frames.max(1)
    ));
}

fn capitalize_color(raw: &str) -> String {
    let t = raw.trim();
    let mut chars = t.chars();
    match chars.next() {
        Some(first) => format!(
            "{}{}",
            first.to_ascii_uppercase(),
            chars.as_str().to_ascii_lowercase()
        ),
        None => "Blue".to_string(),
    }
}

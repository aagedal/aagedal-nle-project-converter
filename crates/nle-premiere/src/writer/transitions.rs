use super::{LAYOUT_STEREO, PrprojBuilder};
use nle_core::{Rational, Track, TrackKind, Transition, xml_escape};
use std::collections::{BTreeMap, HashMap};

impl<'a> PrprojBuilder<'a> {
    pub(super) fn emit_track_transitions(
        &mut self,
        track: &Track,
        kind: TrackKind,
        fps: Rational,
    ) -> (Vec<u64>, HashMap<usize, u64>, HashMap<usize, u64>) {
        let mut trans_ids = Vec::new();
        let mut head_by_clip: HashMap<usize, u64> = HashMap::new();
        let mut tail_by_clip: HashMap<usize, u64> = HashMap::new();

        // Combine explicit track transitions with synthesized head/tail fade transitions
        // from clip-level fade handles (`fade_in_frames` / `fade_out_frames`).
        let mut all_transitions = track.transitions.clone();
        for clip in &track.clips {
            let clip_dur = clip.duration_frames();
            if clip_dur <= 1 {
                continue;
            }
            if clip.fade_in_frames > 0 {
                let has_head = all_transitions.iter().any(|t| {
                    t.start_frame <= clip.start_frame.saturating_add(1)
                        && t.end_frame > clip.start_frame
                });
                if !has_head {
                    let dur = clip.fade_in_frames.min(clip_dur);
                    let (name, eff_id) = if kind == TrackKind::Audio {
                        ("Constant Power", "Constant Power")
                    } else {
                        ("Cross Dissolve", "AE.ADBE Cross Dissolve")
                    };
                    all_transitions.push(Transition {
                        name: name.into(),
                        effect_id: eff_id.into(),
                        start_frame: clip.start_frame,
                        end_frame: clip.start_frame.saturating_add(dur),
                        alignment: "start".into(),
                        ..Default::default()
                    });
                }
            }
            if clip.fade_out_frames > 0 {
                let has_tail = all_transitions.iter().any(|t| {
                    t.end_frame >= clip.end_frame.saturating_sub(1) && t.start_frame < clip.end_frame
                });
                if !has_tail {
                    let dur = clip.fade_out_frames.min(clip_dur);
                    let (name, eff_id) = if kind == TrackKind::Audio {
                        ("Constant Power", "Constant Power")
                    } else {
                        ("Cross Dissolve", "AE.ADBE Cross Dissolve")
                    };
                    all_transitions.push(Transition {
                        name: name.into(),
                        effect_id: eff_id.into(),
                        start_frame: clip.end_frame.saturating_sub(dur),
                        end_frame: clip.end_frame,
                        alignment: "end".into(),
                        ..Default::default()
                    });
                }
            }
        }

        for tr in &all_transitions {
            if tr.end_frame <= tr.start_frame || tr.end_frame <= 0 {
                continue;
            }
            let start_f = tr.start_frame.max(0);
            let end_f = tr.end_frame.max(start_f.saturating_add(1));
            let start_ticks = fps.frames_to_adobe_ticks(start_f);
            let end_ticks = fps.frames_to_adobe_ticks(end_f);
            let dur_ticks = end_ticks.saturating_sub(start_ticks).max(1);

            // Find outgoing / incoming clips touching this transition's cut point.
            let cut_frame = match tr.alignment.as_str() {
                "start" => tr.start_frame,
                "end" => tr.end_frame,
                _ => tr.start_frame.midpoint(tr.end_frame),
            };
            let mut out_idx: Option<usize> = None;
            let mut in_idx: Option<usize> = None;
            for (ci, clip) in track.clips.iter().enumerate() {
                if clip.end_frame.abs_diff(cut_frame) <= 1
                    || (tr.alignment == "center"
                        && clip.end_frame >= tr.start_frame
                        && clip.end_frame <= tr.end_frame
                        && out_idx.is_none())
                {
                    out_idx = Some(ci);
                }
                if clip.start_frame.abs_diff(cut_frame) <= 1
                    || (tr.alignment == "center"
                        && clip.start_frame >= tr.start_frame
                        && clip.start_frame <= tr.end_frame
                        && in_idx.is_none())
                {
                    in_idx = Some(ci);
                }
            }

            let (has_out, has_in, alignment_ticks) = match (out_idx.is_some(), in_idx.is_some()) {
                (false, true) => (false, true, 0),
                (true, false) => (true, false, dur_ticks),
                (true, true) => {
                    let align = match tr.alignment.as_str() {
                        "start" => 0,
                        "end" => dur_ticks,
                        _ => dur_ticks / 2,
                    };
                    (true, true, align)
                }
                (false, false) => {
                    let ho = matches!(tr.alignment.as_str(), "center" | "end");
                    let hi = matches!(tr.alignment.as_str(), "center" | "start");
                    let align = match tr.alignment.as_str() {
                        "start" => 0,
                        "end" => dur_ticks,
                        _ => dur_ticks / 2,
                    };
                    (ho, hi, align)
                }
            };

            let ti_id = match kind {
                TrackKind::Video => self.emit_video_transition(
                    tr,
                    start_ticks,
                    end_ticks,
                    alignment_ticks,
                    has_out,
                    has_in,
                ),
                TrackKind::Audio => self.emit_audio_transition(
                    tr,
                    start_ticks,
                    end_ticks,
                    alignment_ticks,
                    has_out,
                    has_in,
                ),
            };

            if let Some(ci) = out_idx {
                tail_by_clip.entry(ci).or_insert(ti_id);
            }
            if let Some(ci) = in_idx {
                head_by_clip.entry(ci).or_insert(ti_id);
            }
            trans_ids.push(ti_id);
        }

        (trans_ids, head_by_clip, tail_by_clip)
    }

    pub(super) fn emit_video_transition(
        &mut self,
        tr: &Transition,
        start_ticks: i64,
        end_ticks: i64,
        alignment_ticks: i64,
        has_out: bool,
        has_in: bool,
    ) -> u64 {
        let (display_name, match_name) =
            map_video_transition(&tr.name, &tr.effect_id, &tr.parameters);
        let ti_id = self.alloc_id();
        let start_el = if start_ticks > 0 {
            format!("\t\t\t\t<Start>{start_ticks}</Start>\n")
        } else {
            String::new()
        };
        self.push(format!(
            "\t<VideoTransitionTrackItem ObjectID=\"{ti_id}\" ClassID=\"3eeaed31-f78e-4144-b8e8-077656517181\" Version=\"6\">\n\
             \t\t<TransitionTrackItem Version=\"3\">\n\
             \t\t\t<TrackItem Version=\"4\">\n\
             {start_el}\
             \t\t\t\t<End>{end_ticks}</End>\n\
             \t\t\t</TrackItem>\n\
             \t\t\t<HasOutgoingClip>{has_out}</HasOutgoingClip>\n\
             \t\t\t<HasIncomingClip>{has_in}</HasIncomingClip>\n\
             \t\t\t<DisplayName>{}</DisplayName>\n\
             \t\t\t<MatchName>{}</MatchName>\n\
             \t\t\t<Alignment>{alignment_ticks}</Alignment>\n\
             \t\t</TransitionTrackItem>\n\
             \t</VideoTransitionTrackItem>",
            xml_escape(display_name),
            xml_escape(match_name)
        ));
        ti_id
    }

    pub(super) fn emit_audio_transition(
        &mut self,
        tr: &Transition,
        start_ticks: i64,
        end_ticks: i64,
        alignment_ticks: i64,
        has_out: bool,
        has_in: bool,
    ) -> u64 {
        let (display_name, match_name) = map_audio_transition(&tr.name, &tr.effect_id);
        let ti_id = self.alloc_id();
        let start_el = if start_ticks > 0 {
            format!("\t\t\t\t<Start>{start_ticks}</Start>\n")
        } else {
            String::new()
        };
        self.push(format!(
            "\t<AudioTransitionTrackItem ObjectID=\"{ti_id}\" ClassID=\"23f687b6-9c5a-42f4-bea1-e7b3e28e7082\" Version=\"4\">\n\
             \t\t<TransitionTrackItem Version=\"3\">\n\
             \t\t\t<TrackItem Version=\"4\">\n\
             {start_el}\
             \t\t\t\t<End>{end_ticks}</End>\n\
             \t\t\t</TrackItem>\n\
             \t\t\t<HasOutgoingClip>{has_out}</HasOutgoingClip>\n\
             \t\t\t<HasIncomingClip>{has_in}</HasIncomingClip>\n\
             \t\t\t<DisplayName>{}</DisplayName>\n\
             \t\t\t<MatchName>{}</MatchName>\n\
             \t\t\t<Alignment>{alignment_ticks}</Alignment>\n\
             \t\t</TransitionTrackItem>\n\
             \t\t<AudioChannelLayout>{LAYOUT_STEREO}</AudioChannelLayout>\n\
             \t</AudioTransitionTrackItem>",
            xml_escape(display_name),
            xml_escape(match_name)
        ));
        ti_id
    }
}

pub(super) fn resolve_multicam_angle_index(active_angle: Option<&str>, track_names: &[String]) -> u32 {
    nle_core::resolve_multicam_angle_index(active_angle, track_names, false) as u32
}

pub(super) fn map_video_transition<'a>(
    name: &'a str,
    effect_id: &'a str,
    parameters: &BTreeMap<String, String>,
) -> (&'a str, &'a str) {
    let lower = format!("{name} {effect_id}").to_ascii_lowercase();
    let dip_is_white = parameters
        .get("dip_color")
        .map(|c| {
            let lc = c.trim().to_ascii_lowercase();
            lc == "#ffffff" || lc == "#fff" || lc == "white"
        })
        .unwrap_or(false);
    if lower.contains("dip to white") || lower.contains("impact_dip_to_white") {
        ("Dip to White", "AE.ADBE Dip to White")
    } else if lower.contains("dip to black")
        || lower.contains("impact_dip_to_black")
        || lower.contains("dip to color")
        || lower.contains("fade to color")
        || lower.contains("impact_blur_to_color")
    {
        if dip_is_white {
            ("Dip to White", "AE.ADBE Dip to White")
        } else {
            ("Dip to Black", "AE.ADBE Dip to Black")
        }
    } else if lower.contains("non-additive") || lower.contains("non additive") {
        ("Non-Additive Dissolve", "AE.ADBE Non-Additive Dissolve")
    } else if lower.contains("additive") {
        ("Additive Dissolve", "AE.ADBE Additive Dissolve")
    } else if lower.contains("morph cut")
        || lower.contains("morphcut")
        || lower.contains("smooth cut")
        || lower.contains("flow")
    {
        ("Morph Cut", "AE.ADBE MorphCut")
    } else if lower.contains("film dissolve") {
        ("Film Dissolve", "AE.ADBE Film Dissolve")
    } else if lower.contains("zoom blur") || lower.contains("impact_zoom_blur") {
        ("Zoom Blur", "AE.AE_Impact_Zoom_Blur")
    } else if lower.contains("lens blur") || lower.contains("impact_lens_blur") {
        ("Lens Blur", "AE.AE_Impact_Lens_Blur")
    } else if lower.contains("wipe") {
        ("Wipe", "AE.ADBE Wipe")
    } else if lower.contains("push") {
        ("Push", "AE.ADBE Push")
    } else if lower.contains("slide") {
        ("Slide", "AE.ADBE Slide")
    } else if effect_id.starts_with("AE.") {
        let display = if name.trim().is_empty() {
            effect_id
        } else {
            name
        };
        (display, effect_id)
    } else {
        ("Cross Dissolve", "AE.ADBE Cross Dissolve")
    }
}

pub(super) fn map_audio_transition<'a>(name: &'a str, effect_id: &'a str) -> (&'a str, &'a str) {
    let lower = format!("{name} {effect_id}").to_ascii_lowercase();
    if lower.contains("0db")
        || lower.contains("0 db")
        || lower.contains("constant gain")
        || lower.contains("custom fade")
    {
        ("Constant Gain", "Constant Gain")
    } else if lower.contains("-3db") || lower.contains("-3 db") || lower.contains("exponential") {
        ("Exponential Fade", "Exponential Fade")
    } else {
        ("Constant Power", "Constant Power")
    }
}

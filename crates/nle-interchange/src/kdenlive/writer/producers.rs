use super::subtitles::format_mlt_clock;
use crate::fcpxml::time::xml_escape;
use nle_core::{MediaAsset, MediaKind, Rational, TextAlignment, TitleData, TrackKind};

#[allow(clippy::too_many_arguments)]
pub(super) fn emit_media_chain(
    xml: &mut String,
    chain_id: &str,
    kdenlive_id: usize,
    control_uuid: &str,
    path: &str,
    dur_frames: i64,
    fps: Rational,
    track_kind: TrackKind,
    clip_enabled: bool,
    audio_channel: u32,
    asset_audio_channels: u32,
    asset_kind: MediaKind,
    matched_asset: Option<&MediaAsset>,
    timeremap: Option<(&str, &str, &str, &str)>,
) {
    let out_clock = format_mlt_clock((dur_frames - 1).max(0), fps);
    let svc = if timeremap.is_some() {
        "avformat"
    } else {
        "avformat-novalidate"
    };
    xml.push_str(&format!(" <chain id=\"{chain_id}\" out=\"{out_clock}\">\n"));
    xml.push_str(&format!("  <property name=\"length\">{dur_frames}</property>\n"));
    xml.push_str("  <property name=\"eof\">pause</property>\n");
    xml.push_str(&format!(
        "  <property name=\"resource\">{}</property>\n",
        xml_escape(path)
    ));
    xml.push_str(&format!("  <property name=\"mlt_service\">{svc}</property>\n"));
    xml.push_str("  <property name=\"seekable\">1</property>\n");
    xml.push_str(&format!(
        "  <property name=\"kdenlive:id\">{kdenlive_id}</property>\n"
    ));
    xml.push_str(&format!(
        "  <property name=\"kdenlive:control_uuid\">{control_uuid}</property>\n"
    ));

    if track_kind == TrackKind::Audio {
        let astream = resolve_audio_stream_idx(audio_channel, matched_asset);
        let audio_index = if asset_kind == MediaKind::Audio {
            astream
        } else {
            astream + 1
        };
        if clip_enabled {
            xml.push_str(&format!(
                "  <property name=\"audio_index\">{audio_index}</property>\n"
            ));
            xml.push_str(&format!(
                "  <property name=\"astream\">{astream}</property>\n"
            ));
            xml.push_str("  <property name=\"set.test_audio\">0</property>\n");
            xml.push_str("  <property name=\"set.test_image\">1</property>\n");
        } else {
            // Kdenlive native disabled audio clip (`meltBuilder.cpp:755-763`, `clipmodel.cpp:992-995`)
            xml.push_str("  <property name=\"audio_index\">-1</property>\n");
            xml.push_str(&format!(
                "  <property name=\"kdenlive:audio_index\">{audio_index}</property>\n"
            ));
            xml.push_str(&format!(
                "  <property name=\"astream\">{astream}</property>\n"
            ));
            xml.push_str("  <property name=\"set.test_audio\">1</property>\n");
            xml.push_str("  <property name=\"set.test_image\">1</property>\n");
        }
    } else if clip_enabled {
        xml.push_str("  <property name=\"video_index\">0</property>\n");
        xml.push_str("  <property name=\"vstream\">0</property>\n");
        xml.push_str("  <property name=\"set.test_audio\">1</property>\n");
        xml.push_str("  <property name=\"set.test_image\">0</property>\n");
    } else {
        // Kdenlive native disabled video clip (`meltBuilder.cpp:755-763`)
        xml.push_str("  <property name=\"video_index\">-1</property>\n");
        xml.push_str("  <property name=\"vstream\">0</property>\n");
        xml.push_str("  <property name=\"set.test_audio\">1</property>\n");
        xml.push_str("  <property name=\"set.test_image\">1</property>\n");
    }

    if let Some(a) = matched_asset {
        if a.width > 0 && a.height > 0 {
            xml.push_str(&format!(
                "  <property name=\"meta.media.width\">{}</property>\n",
                a.width
            ));
            xml.push_str(&format!(
                "  <property name=\"meta.media.height\">{}</property>\n",
                a.height
            ));
        }
        xml.push_str(&format!(
            "  <property name=\"meta.media.frame_rate_num\">{}</property>\n",
            a.frame_rate.num
        ));
        xml.push_str(&format!(
            "  <property name=\"meta.media.frame_rate_den\">{}</property>\n",
            a.frame_rate.den
        ));
        emit_stream_meta_props(
            xml,
            a.media_kind,
            a.width,
            a.height,
            asset_audio_channels.max(a.audio_channels),
            if a.audio_sample_rate > 0 {
                a.audio_sample_rate
            } else {
                48_000
            },
            &a.audio_stream_channels,
        );
    }

    if let Some((link_id, time_map, img_mode, pitch_flag)) = timeremap {
        xml.push_str(&format!(
            "  <link id=\"{link_id}\">\n\
             \x20  <property name=\"mlt_service\">timeremap</property>\n\
             \x20  <property name=\"pitch\">{pitch_flag}</property>\n\
             \x20  <property name=\"image_mode\">{img_mode}</property>\n\
             \x20  <property name=\"time_map\">{}</property>\n\
             \x20 </link>\n",
            xml_escape(time_map)
        ));
    }
    xml.push_str(" </chain>\n");
}

#[allow(clippy::too_many_arguments)]
pub(super) fn emit_timewarp_producer(
    xml: &mut String,
    prod_id: &str,
    kdenlive_id: usize,
    control_uuid: &str,
    path: &str,
    speed: f64,
    maintain_pitch: bool,
    warped_len: i64,
    fps: Rational,
    track_kind: TrackKind,
    clip_enabled: bool,
    audio_channel: u32,
    asset_kind: MediaKind,
    matched_asset: Option<&MediaAsset>,
) {
    let out_clock = format_mlt_clock((warped_len - 1).max(0), fps);
    let res = format!("{speed:.6}:{path}");
    xml.push_str(&format!(
        " <producer id=\"{prod_id}\" in=\"00:00:00.000\" out=\"{out_clock}\">\n"
    ));
    xml.push_str(&format!("  <property name=\"length\">{warped_len}</property>\n"));
    xml.push_str("  <property name=\"eof\">pause</property>\n");
    xml.push_str(&format!(
        "  <property name=\"resource\">{}</property>\n",
        xml_escape(&res)
    ));
    xml.push_str(&format!(
        "  <property name=\"warp_speed\">{speed:.6}</property>\n"
    ));
    xml.push_str(&format!(
        "  <property name=\"warp_resource\">{}</property>\n",
        xml_escape(path)
    ));
    xml.push_str("  <property name=\"mlt_service\">timewarp</property>\n");
    xml.push_str(&format!(
        "  <property name=\"warp_pitch\">{}</property>\n",
        if maintain_pitch { 1 } else { 0 }
    ));
    xml.push_str("  <property name=\"seekable\">1</property>\n");
    xml.push_str(&format!(
        "  <property name=\"kdenlive:id\">{kdenlive_id}</property>\n"
    ));
    xml.push_str(&format!(
        "  <property name=\"kdenlive:control_uuid\">{control_uuid}</property>\n"
    ));
    if track_kind == TrackKind::Audio {
        let astream = resolve_audio_stream_idx(audio_channel, matched_asset);
        let audio_index = if asset_kind == MediaKind::Audio {
            astream
        } else {
            astream + 1
        };
        if clip_enabled {
            xml.push_str(&format!(
                "  <property name=\"audio_index\">{audio_index}</property>\n"
            ));
            xml.push_str(&format!(
                "  <property name=\"astream\">{astream}</property>\n"
            ));
            xml.push_str("  <property name=\"set.test_audio\">0</property>\n");
            xml.push_str("  <property name=\"set.test_image\">1</property>\n");
        } else {
            xml.push_str("  <property name=\"audio_index\">-1</property>\n");
            xml.push_str(&format!(
                "  <property name=\"kdenlive:audio_index\">{audio_index}</property>\n"
            ));
            xml.push_str(&format!(
                "  <property name=\"astream\">{astream}</property>\n"
            ));
            xml.push_str("  <property name=\"set.test_audio\">1</property>\n");
            xml.push_str("  <property name=\"set.test_image\">1</property>\n");
        }
    } else if clip_enabled {
        xml.push_str("  <property name=\"video_index\">0</property>\n");
        xml.push_str("  <property name=\"vstream\">0</property>\n");
        xml.push_str("  <property name=\"set.test_audio\">1</property>\n");
        xml.push_str("  <property name=\"set.test_image\">0</property>\n");
    } else {
        xml.push_str("  <property name=\"video_index\">-1</property>\n");
        xml.push_str("  <property name=\"vstream\">0</property>\n");
        xml.push_str("  <property name=\"set.test_audio\">1</property>\n");
        xml.push_str("  <property name=\"set.test_image\">1</property>\n");
    }
    if let Some(a) = matched_asset {
        if a.width > 0 && a.height > 0 {
            xml.push_str(&format!(
                "  <property name=\"meta.media.width\">{}</property>\n",
                a.width
            ));
            xml.push_str(&format!(
                "  <property name=\"meta.media.height\">{}</property>\n",
                a.height
            ));
        }
        xml.push_str(&format!(
            "  <property name=\"meta.media.frame_rate_num\">{}</property>\n",
            a.frame_rate.num
        ));
        xml.push_str(&format!(
            "  <property name=\"meta.media.frame_rate_den\">{}</property>\n",
            a.frame_rate.den
        ));
        emit_stream_meta_props(
            xml,
            a.media_kind,
            a.width,
            a.height,
            a.audio_channels.max(audio_channel),
            if a.audio_sample_rate > 0 {
                a.audio_sample_rate
            } else {
                48_000
            },
            &a.audio_stream_channels,
        );
    }
    xml.push_str(" </producer>\n");
}

pub(super) fn emit_color_producer(
    xml: &mut String,
    prod_id: &str,
    kdenlive_id: usize,
    clip_name: &str,
    color_hex: &str,
    dur_frames: i64,
    fps: Rational,
) {
    let out_clock = format_mlt_clock((dur_frames - 1).max(0), fps);
    let len_clock = format_mlt_clock(dur_frames, fps);
    xml.push_str(&format!(
        " <producer id=\"{prod_id}\" in=\"00:00:00.000\" out=\"{out_clock}\">\n\
         \x20 <property name=\"length\">{len_clock}</property>\n\
         \x20 <property name=\"eof\">pause</property>\n\
         \x20 <property name=\"resource\">{color_hex}</property>\n\
         \x20 <property name=\"mlt_service\">color</property>\n\
         \x20 <property name=\"kdenlive:clipname\">{}</property>\n\
         \x20 <property name=\"kdenlive:id\">{kdenlive_id}</property>\n\
         \x20 <property name=\"kdenlive:clip_type\">2</property>\n\
         \x20 <property name=\"kdenlive:folderid\">-1</property>\n\
         \x20</producer>\n",
        xml_escape(clip_name)
    ));
}

#[allow(clippy::too_many_arguments)]
pub(super) fn emit_title_producer(
    xml: &mut String,
    prod_id: &str,
    kdenlive_id: usize,
    clip_name: &str,
    td: &TitleData,
    dur_frames: i64,
    seq_w: u32,
    seq_h: u32,
    fps: Rational,
) {
    let out_clock = format_mlt_clock((dur_frames - 1).max(0), fps);
    let w = seq_w.max(1);
    let h = seq_h.max(1);
    let font = td.style.font_family.as_deref().unwrap_or("Arial");
    let px = (td.style.font_size.unwrap_or(64.0) * (h as f64 / 1080.0))
        .round()
        .max(8.0) as u32;
    let [r, g, b] = td.style.color_rgb.unwrap_or([255, 255, 255]);
    let style_lower = td
        .style
        .font_style
        .as_deref()
        .unwrap_or("")
        .to_ascii_lowercase();
    let weight = if style_lower.contains("bold") {
        700
    } else {
        400
    };
    let italic = if style_lower.contains("italic") { 1 } else { 0 };
    let align_qt = match td.style.alignment {
        TextAlignment::Left => 1,
        TextAlignment::Right => 2,
        TextAlignment::Center => 4,
    };
    let shadow_flag = if td.style.shadow_enabled { 1 } else { 0 };
    let bg_color = if td.style.background_enabled {
        let [br, bg, bb] = td.style.background_rgb.unwrap_or([0, 0, 0]);
        format!("{br},{bg},{bb},255")
    } else {
        "0,0,0,0".to_string()
    };

    let line_count = td.text.lines().count().max(1) as f64;
    let max_chars = td
        .text
        .lines()
        .map(|l| l.chars().count())
        .max()
        .unwrap_or(10)
        .max(1) as f64;
    let box_w = (max_chars * (px as f64) * 0.6).min(w as f64 * 0.9);
    let box_h = (line_count * (px as f64) * 1.25).min(h as f64 * 0.9);
    let cx = td.style.position_x.unwrap_or(0.5) * (w as f64);
    let cy = td.style.position_y.unwrap_or(0.5) * (h as f64);
    let pos_x = (cx - box_w * 0.5).round() as i64;
    let pos_y = (cy - box_h * 0.5).round() as i64;

    let inner_xml = format!(
        "<kdenlivetitle LC_NUMERIC=\"C\" duration=\"{dur_frames}\" height=\"{h}\" out=\"{}\" width=\"{w}\">\n\
         \x20 <item type=\"QGraphicsTextItem\" z-index=\"0\">\n\
         \x20  <position x=\"{pos_x}\" y=\"{pos_y}\">\n\
         \x20   <transform>1,0,0,0,1,0,0,0,1</transform>\n\
         \x20  </position>\n\
         \x20  <content alignment=\"{align_qt}\" box-height=\"{box_h:.1}\" box-width=\"{box_w:.1}\" font=\"{}\" font-color=\"{r},{g},{b},255\" font-italic=\"{italic}\" font-outline=\"0\" font-outline-color=\"0,0,0,255\" font-pixel-size=\"{px}\" font-underline=\"0\" font-weight=\"{weight}\" letter-spacing=\"0\" shadow=\"{shadow_flag};#64000000;3;3;3\" tab-width=\"80\">{}</content>\n\
         \x20 </item>\n\
         \x20<startviewport rect=\"0,0,{w},{h}\"/>\n\
         \x20<endviewport rect=\"0,0,{w},{h}\"/>\n\
         \x20<background color=\"{bg_color}\"/>\n\
         </kdenlivetitle>",
        (dur_frames - 1).max(0),
        xml_escape(font),
        xml_escape(&td.text),
    );

    xml.push_str(&format!(
        " <producer id=\"{prod_id}\" in=\"00:00:00.000\" out=\"{out_clock}\">\n\
         \x20 <property name=\"length\">{dur_frames}</property>\n\
         \x20 <property name=\"eof\">pause</property>\n\
         \x20 <property name=\"resource\"/>\n\
         \x20 <property name=\"mlt_service\">kdenlivetitle</property>\n\
         \x20 <property name=\"kdenlive:clipname\">{}</property>\n\
         \x20 <property name=\"kdenlive:id\">{kdenlive_id}</property>\n\
         \x20 <property name=\"kdenlive:clip_type\">2</property>\n\
         \x20 <property name=\"kdenlive:folderid\">-1</property>\n\
         \x20 <property name=\"meta.media.width\">{w}</property>\n\
         \x20 <property name=\"meta.media.height\">{h}</property>\n\
         \x20 <property name=\"xmldata\">{}</property>\n\
         \x20</producer>\n",
        xml_escape(clip_name),
        xml_escape(&inner_xml),
    ));
}

/// Map a 1-based canonical `audio_channel` to a 0-based FFmpeg/MLT audio stream index (`astream`)
/// using `matched_asset.audio_stream_channels` when known so channels within a single stereo/multi-channel
/// stream don't point past the available FFmpeg streams.
pub(super) fn resolve_audio_stream_idx(audio_channel: u32, matched_asset: Option<&MediaAsset>) -> u32 {
    let ch1 = audio_channel.max(1);
    if let Some(asset) = matched_asset {
        if !asset.audio_stream_channels.is_empty() {
            let mut offset = 0u32;
            for (s_idx, &ch_count) in asset.audio_stream_channels.iter().enumerate() {
                let width = ch_count.max(1);
                if ch1 <= offset.saturating_add(width) {
                    return s_idx as u32;
                }
                offset = offset.saturating_add(width);
            }
            return asset.audio_stream_channels.len().saturating_sub(1) as u32;
        }
        // Single stream asset (no explicit multi-stream breakdown): channel lies within stream 0
        if asset.audio_channels >= ch1 {
            return 0;
        }
    }
    audio_channel.saturating_sub(1)
}

pub(super) fn emit_stream_meta_props(
    xml: &mut String,
    media_kind: MediaKind,
    width: u32,
    height: u32,
    audio_channels: u32,
    sample_rate: u32,
    audio_stream_channels: &[u32],
) {
    let has_v = matches!(media_kind, MediaKind::Video | MediaKind::Image)
        || (width > 0 && height > 0 && media_kind != MediaKind::Audio);
    let mut stream_idx = 0usize;
    let audio_streams: Vec<u32> = if !audio_stream_channels.is_empty() {
        audio_stream_channels.iter().map(|&c| c.max(1)).collect()
    } else if audio_channels > 0 {
        vec![audio_channels]
    } else {
        Vec::new()
    };
    let total_streams = (if has_v { 1 } else { 0 }) + audio_streams.len();
    if total_streams == 0 {
        return;
    }
    xml.push_str(&format!(
        "  <property name=\"meta.media.nb_streams\">{total_streams}</property>\n"
    ));
    if has_v {
        xml.push_str(&format!(
            "  <property name=\"meta.media.{stream_idx}.stream.type\">video</property>\n"
        ));
        if width > 0 && height > 0 {
            xml.push_str(&format!(
                "  <property name=\"meta.media.{stream_idx}.codec.width\">{width}</property>\n"
            ));
            xml.push_str(&format!(
                "  <property name=\"meta.media.{stream_idx}.codec.height\">{height}</property>\n"
            ));
        }
        stream_idx += 1;
    }
    for ch in audio_streams {
        xml.push_str(&format!(
            "  <property name=\"meta.media.{stream_idx}.stream.type\">audio</property>\n"
        ));
        xml.push_str(&format!(
            "  <property name=\"meta.media.{stream_idx}.codec.channels\">{ch}</property>\n"
        ));
        xml.push_str(&format!(
            "  <property name=\"meta.media.{stream_idx}.codec.sample_rate\">{sample_rate}</property>\n"
        ));
        stream_idx += 1;
    }
}


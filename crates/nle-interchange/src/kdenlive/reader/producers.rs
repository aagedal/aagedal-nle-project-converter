use super::filters::{parse_filters_on_node, parse_mlt_color_resource};
use super::keyframes::{hex_to_marker_color_name, parse_kdenlive_title_xml};
use super::profile::{
    collect_props, map_mlt_colorspace, parse_f64_locale, parse_mlt_time_to_frames,
};
use nle_core::{
    AlphaMode, DataLevels, MediaAsset, MediaKind, Rational, RetimeInterpolation, SolidColorData,
    TextStyle, TitleData, TitleKind, frames_to_timecode, timecode_to_frames,
};
use roxmltree::Node;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

#[derive(Debug, Clone)]
pub(super) struct TimeremapLink {
    pub(super) time_map_raw: String,
    pub(super) pitch: Option<bool>,
    pub(super) image_mode: RetimeInterpolation,
}

#[derive(Debug, Clone)]
pub(super) struct ProducerInfo {
    pub(super) id: String,
    pub(super) mlt_service: String,
    pub(super) resolved_path: String,
    /// Optional linked proxy media path (`kdenlive:proxy` when not `"-"`).
    pub(super) proxy_path: Option<String>,
    pub(super) kdenlive_id: Option<String>,
    pub(super) clip_name: Option<String>,
    pub(super) folder_id: Option<String>,
    pub(super) is_black_track: bool,
    /// Native Kdenlive disabled-clip flags (`meltBuilder.cpp:755-763`).
    pub(super) set_test_image: bool,
    pub(super) set_test_audio: bool,
    pub(super) video_index: Option<i32>,
    pub(super) audio_index: Option<i32>,
    pub(super) length_frames: i64,
    pub(super) out_frames: Option<i64>,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) frame_rate: Rational,
    pub(super) pixel_aspect_ratio: Option<f64>,
    pub(super) rotation_deg: Option<u16>,
    pub(super) source_tc_frame: i64,
    pub(super) source_tc_string: String,
    pub(super) has_video_stream: bool,
    pub(super) has_audio_stream: bool,
    pub(super) total_audio_channels: u32,
    pub(super) audio_stream_channels: Vec<u32>,
    pub(super) audio_sample_rate: u32,
    pub(super) video_codec: Option<String>,
    pub(super) audio_codec: Option<String>,
    pub(super) color_space: Option<String>,
    pub(super) data_levels: DataLevels,
    /// Selected 1-based audio channel (derived from `astream` / `audio_index` / `kdenlive:audio_index`).
    pub(super) selected_audio_channel: u32,
    /// Channel count of the specifically selected audio stream (e.g. 1 for mono stream, 2 for stereo).
    pub(super) selected_stream_channels: u32,
    /// `timewarp` speed multiplier (e.g. 1.27768, -1.0, 0.5).
    pub(super) warp_speed: Option<f64>,
    pub(super) warp_pitch: Option<bool>,
    /// `<link>` `timeremap` speed ramp data if attached to this `<chain>`.
    pub(super) timeremap: Option<TimeremapLink>,
    /// Parsed `kdenlivetitle` payload when `mlt_service == "kdenlivetitle"`.
    pub(super) title_data: Option<TitleData>,
    /// Parsed color payload when `mlt_service == "color"` (and not `black_track`).
    pub(super) solid_color: Option<SolidColorData>,
    /// Raw JSON string of bin-level clip markers (`kdenlive:markers`), parsed with project guide colors.
    pub(super) bin_markers_raw: String,
    /// Optional clip label color name mapped from `kdenlive:tags`.
    pub(super) tag_color: Option<String>,
    /// Standard clip metadata (`kdenlive:description`, `meta.attr.*`).
    pub(super) metadata: BTreeMap<String, String>,
    /// Clip-level non-internal filters attached directly to the producer/chain.
    pub(super) filters: Vec<RawMltFilter>,
}

impl ProducerInfo {
    pub(super) fn is_title(&self) -> bool {
        self.mlt_service.eq_ignore_ascii_case("kdenlivetitle")
            || self.mlt_service.eq_ignore_ascii_case("qtext")
    }

    pub(super) fn is_color_clip(&self) -> bool {
        self.mlt_service.eq_ignore_ascii_case("color")
            || self.mlt_service.eq_ignore_ascii_case("colour")
    }

    pub(super) fn is_real_media(&self) -> bool {
        if self.is_black_track || self.is_title() || self.is_color_clip() {
            return false;
        }
        if self.resolved_path.is_empty() {
            return false;
        }
        // Skip internal placeholder strings like "black", "0x000000ff", "<tractor>"
        if self.resolved_path.eq_ignore_ascii_case("black")
            || self.resolved_path.starts_with("0x")
            || self.resolved_path.starts_with('#')
        {
            return false;
        }
        true
    }

    pub(super) fn media_kind(&self) -> MediaKind {
        let lower_svc = self.mlt_service.to_ascii_lowercase();
        if lower_svc == "qimage" || lower_svc == "pixbuf" || lower_svc == "kdenlive:image" {
            return MediaKind::Image;
        }
        if self.has_video_stream {
            return MediaKind::Video;
        }
        if self.has_audio_stream {
            return MediaKind::Audio;
        }
        infer_media_kind_from_path(&self.resolved_path)
    }

    pub(super) fn display_name(&self) -> String {
        if let Some(name) = &self.clip_name
            && !name.is_empty()
        {
            return name.clone();
        }
        if self.is_title() {
            if let Some(td) = &self.title_data
                && let Some(line) = td.text.lines().next().map(str::trim).filter(|s| !s.is_empty())
            {
                return line.to_string();
            }
            return "Title Clip".to_string();
        }
        if self.is_color_clip() {
            return "Color Clip".to_string();
        }
        if !self.resolved_path.is_empty()
            && let Some(fname) = Path::new(&self.resolved_path)
                .file_name()
                .and_then(|s| s.to_str())
            && !fname.is_empty()
        {
            return fname.to_string();
        }
        self.id.clone()
    }
}

#[derive(Debug, Clone)]
pub(super) struct RawMltFilter {
    pub(super) id: String,
    pub(super) mlt_service: String,
    pub(super) kdenlive_id: String,
    pub(super) in_raw: Option<String>,
    pub(super) out_raw: Option<String>,
    pub(super) disabled: bool,
    pub(super) internal_added: bool,
    pub(super) props: BTreeMap<String, String>,
}

pub(super) fn parse_producer_node(
    node: Node<'_, '_>,
    profile_fps: Rational,
    mlt_root_dir: Option<&Path>,
    project_dir: Option<&Path>,
) -> ProducerInfo {
    let id = node.attribute("id").unwrap_or("").to_string();
    let props = collect_props(node);

    let mlt_service = props.get("mlt_service").cloned().unwrap_or_default();
    let resource_raw = props.get("resource").cloned().unwrap_or_default();
    let is_black_track = props
        .get("kdenlive:playlistid")
        .is_some_and(|v| v == "black_track")
        || (mlt_service == "color" && resource_raw == "black");

    // Timewarp speed & underlying resource
    let mut warp_speed: Option<f64> = None;
    let mut warp_pitch: Option<bool> = None;
    let effective_resource = if mlt_service.eq_ignore_ascii_case("timewarp") {
        // Prefer full-precision prefix from `resource` ("1.27767695099819:/path/...") over rounded `warp_speed`
        let mut from_res_path: Option<String> = None;
        if let Some((spd_str, path_part)) = split_timewarp_resource(&resource_raw) {
            if let Some(s) = parse_f64_locale(spd_str) {
                warp_speed = Some(s);
            }
            from_res_path = Some(path_part.to_string());
        }
        if warp_speed.is_none()
            && let Some(ws) = props.get("warp_speed").and_then(|s| parse_f64_locale(s))
        {
            warp_speed = Some(ws);
        }
        if let Some(wp) = props.get("warp_pitch") {
            warp_pitch = Some(wp.trim() != "0" && !wp.trim().eq_ignore_ascii_case("false"));
        }
        props
            .get("warp_resource")
            .cloned()
            .filter(|s| !s.is_empty())
            .or(from_res_path)
            .unwrap_or_default()
    } else {
        resource_raw.clone()
    };

    let is_synthetic_service = is_black_track
        || mlt_service.eq_ignore_ascii_case("kdenlivetitle")
        || mlt_service.eq_ignore_ascii_case("qtext")
        || mlt_service.eq_ignore_ascii_case("color")
        || mlt_service.eq_ignore_ascii_case("colour");

    // Proxy handling (`projectclip.cpp:176-178`):
    // When a proxy is active, `kdenlive:originalurl` holds the real source media path and
    // `kdenlive:proxy` (or `resource`) holds the proxy path (`"-"` means no proxy).
    let raw_proxy = props
        .get("kdenlive:proxy")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty() && *s != "-");
    let raw_original = props
        .get("kdenlive:originalurl")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty());

    let (resolved_path, proxy_path) = if is_synthetic_service {
        (String::new(), None)
    } else if let Some(orig) = raw_original {
        let orig_resolved = resolve_resource_path(orig, mlt_root_dir, project_dir);
        let pxy_resolved = raw_proxy
            .map(|p| resolve_resource_path(p, mlt_root_dir, project_dir))
            .filter(|p| !p.is_empty() && p != &orig_resolved);
        (orig_resolved, pxy_resolved)
    } else {
        let main_resolved = resolve_resource_path(&effective_resource, mlt_root_dir, project_dir);
        let pxy_resolved = raw_proxy
            .map(|p| resolve_resource_path(p, mlt_root_dir, project_dir))
            .filter(|p| !p.is_empty() && p != &main_resolved);
        (main_resolved, pxy_resolved)
    };

    // Native Kdenlive disabled-clip flags (`meltBuilder.cpp:755-763`)
    let set_test_image = props
        .get("set.test_image")
        .and_then(|s| s.trim().parse::<i32>().ok())
        .is_some_and(|v| v != 0);
    let set_test_audio = props
        .get("set.test_audio")
        .and_then(|s| s.trim().parse::<i32>().ok())
        .is_some_and(|v| v != 0);
    let video_index = props
        .get("video_index")
        .and_then(|s| s.trim().parse::<i32>().ok());
    let audio_index = props
        .get("audio_index")
        .and_then(|s| s.trim().parse::<i32>().ok());

    // Display rotation (`rotate` / `meta.media.0.stream.rotate`)
    let rotation_deg = props
        .get("rotate")
        .or_else(|| props.get("meta.media.0.stream.rotate"))
        .and_then(|s| s.trim().parse::<i32>().ok())
        .map(|deg| deg.rem_euclid(360))
        .filter(|&deg| matches!(deg, 90 | 180 | 270))
        .map(|deg| deg as u16);

    // Frame rate
    let mut frame_rate = profile_fps;
    if let (Some(fn_str), Some(fd_str)) = (
        props.get("meta.media.frame_rate_num"),
        props.get("meta.media.frame_rate_den"),
    ) && let (Ok(n), Ok(d)) = (fn_str.parse::<i64>(), fd_str.parse::<i64>())
        && n > 0
        && d > 0
    {
        frame_rate = Rational::new(n, d);
    } else if let Some(fr) = props
        .get("meta.media.0.stream.frame_rate")
        .and_then(|s| parse_f64_locale(s))
        && fr > 0.0
    {
        frame_rate = Rational::from_fps_approx(fr);
    }

    // Dimensions
    let width = props
        .get("meta.media.width")
        .or_else(|| props.get("meta.media.0.codec.width"))
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(0);
    let height = props
        .get("meta.media.height")
        .or_else(|| props.get("meta.media.0.codec.height"))
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(0);

    // Pixel Aspect Ratio
    let mut pixel_aspect_ratio = None;
    if let (Some(sn), Some(sd)) = (
        props
            .get("meta.media.sample_aspect_num")
            .and_then(|s| parse_f64_locale(s)),
        props
            .get("meta.media.sample_aspect_den")
            .and_then(|s| parse_f64_locale(s)),
    ) && sn > 0.0
        && sd > 0.0
    {
        let par = sn / sd;
        if (par - 1.0).abs() > 1e-4 {
            pixel_aspect_ratio = Some(par);
        }
    } else if let Some(ar) = props
        .get("meta.media.aspect_ratio")
        .or_else(|| props.get("aspect_ratio"))
        .and_then(|s| parse_f64_locale(s))
        && ar > 0.0
        && (ar - 1.0).abs() > 1e-4
    {
        pixel_aspect_ratio = Some(ar);
    }

    // Length & out
    let out_frames = node
        .attribute("out")
        .and_then(|s| parse_mlt_time_to_frames(s, profile_fps));
    let length_frames = props
        .get("length")
        .and_then(|s| parse_mlt_time_to_frames(s, profile_fps))
        .filter(|&l| l > 0 && l < 1_000_000_000)
        .or_else(|| out_frames.map(|o| o.saturating_add(1).max(0)))
        .unwrap_or(0);

    // Stream inspection (video/audio codecs, total audio channels, sample rate).
    // Cap `nb_streams` to prevent a crafted `<property name="meta.media.nb_streams">u64::MAX` CPU hang.
    let nb_streams = props
        .get("meta.media.nb_streams")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(0)
        .min(props.len())
        .min(256);

    let mut has_video_stream = false;
    let mut has_audio_stream = false;
    let mut total_audio_channels = 0u32;
    let mut audio_sample_rate = 0u32;
    let mut video_codec: Option<String> = None;
    let mut audio_codec: Option<String> = None;
    let mut audio_stream_indices: Vec<(usize, u32)> = Vec::new();

    for i in 0..nb_streams {
        let stype = props
            .get(&format!("meta.media.{i}.stream.type"))
            .map(String::as_str)
            .unwrap_or("");
        if stype == "video" {
            has_video_stream = true;
            if video_codec.is_none()
                && let Some(cname) = props.get(&format!("meta.media.{i}.codec.name"))
            {
                video_codec = Some(normalize_video_codec(cname));
            }
        } else if stype == "audio" {
            has_audio_stream = true;
            let ch = props
                .get(&format!("meta.media.{i}.codec.channels"))
                .and_then(|s| s.parse::<u32>().ok())
                .unwrap_or(1)
                .clamp(1, 64);
            total_audio_channels = total_audio_channels.saturating_add(ch);
            audio_stream_indices.push((i, ch));
            if audio_sample_rate == 0
                && let Some(sr) = props
                    .get(&format!("meta.media.{i}.codec.sample_rate"))
                    .and_then(|s| s.parse::<u32>().ok())
            {
                audio_sample_rate = sr;
            }
            if audio_codec.is_none()
                && let Some(cname) = props.get(&format!("meta.media.{i}.codec.name"))
            {
                audio_codec = Some(normalize_audio_codec(cname));
            }
        }
    }

    // Selected audio channel (1-based) from `astream`, `audio_index`, or `kdenlive:audio_index` (when disabled)
    let mut selected_audio_channel = 1u32;
    let mut selected_stream_channels = 0u32;
    if let Some(astr) = props.get("astream").and_then(|s| s.parse::<usize>().ok()) {
        // Compute 1-based channel offset across preceding audio streams
        if astr < audio_stream_indices.len() {
            let offset: u32 = audio_stream_indices[..astr]
                .iter()
                .fold(0u32, |acc, (_, c)| acc.saturating_add(*c));
            selected_audio_channel = offset.saturating_add(1);
            selected_stream_channels = audio_stream_indices[astr].1;
        } else {
            selected_audio_channel = u32::try_from(astr).unwrap_or(u32::MAX - 1).saturating_add(1);
        }
    } else if let Some(aidx) = props
        .get("audio_index")
        .and_then(|s| s.parse::<isize>().ok())
        .filter(|&v| v >= 0)
        .or_else(|| {
            props
                .get("kdenlive:audio_index")
                .and_then(|s| s.parse::<isize>().ok())
                .filter(|&v| v >= 0)
        })
    {
        let aidx_u = aidx as usize;
        let mut offset = 0u32;
        for &(sidx, ch) in &audio_stream_indices {
            if sidx == aidx_u {
                selected_audio_channel = offset.saturating_add(1);
                selected_stream_channels = ch;
                break;
            }
            offset = offset.saturating_add(ch);
        }
    }
    if selected_stream_channels == 0 && !audio_stream_indices.is_empty() {
        selected_stream_channels = audio_stream_indices[0].1;
    }
    let audio_stream_channels: Vec<u32> = audio_stream_indices.iter().map(|(_, ch)| *ch).collect();

    // Source Timecode
    let tc_raw = props
        .get("meta.attr.timecode.markup")
        .or_else(|| props.get("meta.attr.0.stream.timecode.markup"))
        .cloned()
        .unwrap_or_default();
    let (source_tc_frame, source_tc_string) = if !tc_raw.is_empty()
        && let Some(f) = timecode_to_frames(&tc_raw, frame_rate)
    {
        (f, tc_raw)
    } else {
        (0, frames_to_timecode(0, frame_rate))
    };

    // Color space & Data levels
    let color_space = props
        .get("meta.media.colorspace")
        .or_else(|| props.get("meta.media.0.codec.colorspace"))
        .and_then(|s| map_mlt_colorspace(s));

    let data_levels = match props
        .get("meta.media.color_range")
        .map(|s| s.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("mpeg" | "tv" | "limited") => DataLevels::Video,
        Some("jpeg" | "pc" | "full") => DataLevels::Full,
        _ => DataLevels::Auto,
    };

    // <link> children (timeremap)
    let mut timeremap: Option<TimeremapLink> = None;
    for link in node
        .children()
        .filter(|n| n.is_element() && n.has_tag_name("link"))
    {
        let lprops = collect_props(link);
        if lprops
            .get("mlt_service")
            .is_some_and(|s| s.eq_ignore_ascii_case("timeremap"))
            && let Some(tm) = lprops.get("time_map").filter(|s| !s.trim().is_empty())
        {
            let pitch = lprops
                .get("pitch")
                .map(|v| v.trim() != "0" && !v.trim().eq_ignore_ascii_case("false"));
            let image_mode = match lprops
                .get("image_mode")
                .map(|s| s.trim().to_ascii_lowercase())
                .as_deref()
            {
                Some("nearest") => RetimeInterpolation::FrameSampling,
                Some("blend") => RetimeInterpolation::FrameBlending,
                _ => RetimeInterpolation::Default,
            };
            timeremap = Some(TimeremapLink {
                time_map_raw: tm.clone(),
                pitch,
                image_mode,
            });
        }
    }

    // Title data (`kdenlivetitle` / `qtext`)
    let title_data = if mlt_service.eq_ignore_ascii_case("kdenlivetitle") {
        props
            .get("xmldata")
            .and_then(|xml_str| parse_kdenlive_title_xml(xml_str))
            .or_else(|| {
                Some(TitleData {
                    text: props
                        .get("kdenlive:clipname")
                        .cloned()
                        .unwrap_or_else(|| "Title Clip".to_string()),
                    kind: TitleKind::Basic,
                    style: TextStyle::default(),
                })
            })
    } else if mlt_service.eq_ignore_ascii_case("qtext") {
        Some(TitleData {
            text: props.get("text").cloned().unwrap_or_default(),
            kind: TitleKind::Basic,
            style: TextStyle::default(),
        })
    } else {
        None
    };

    let solid_color = if !is_black_track
        && (mlt_service.eq_ignore_ascii_case("color") || mlt_service.eq_ignore_ascii_case("colour"))
    {
        Some(parse_mlt_color_resource(&resource_raw))
    } else {
        None
    };

    // Bin-level markers (`kdenlive:markers`), parsed later using project guideCategories colors
    let bin_markers_raw = props.get("kdenlive:markers").cloned().unwrap_or_default();

    // Clip color tag (`kdenlive:tags`, e.g. "#e74c3c;#2ecc71")
    let tag_color = props.get("kdenlive:tags").and_then(|raw| {
        raw.split(';')
            .map(str::trim)
            .find(|s| s.starts_with('#') && s.len() >= 7)
            .map(hex_to_marker_color_name)
    });

    // Standard clip metadata (`kdenlive:description`, `meta.attr.*.markup`)
    let mut metadata = BTreeMap::new();
    if let Some(desc) = props
        .get("kdenlive:description")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        metadata.insert("Description".to_string(), desc.to_string());
    }
    if let Some(comment) = props
        .get("meta.attr.comment.markup")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        metadata.insert("Comments".to_string(), comment.to_string());
    }
    if let Some(artist) = props
        .get("meta.attr.artist.markup")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        metadata.insert("Director".to_string(), artist.to_string());
    }
    if let Some(reel) = props
        .get("meta.attr.reel_name.markup")
        .or_else(|| props.get("meta.attr.com.apple.proapps.reel.markup"))
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        metadata.insert("Tape Name".to_string(), reel.to_string());
    }

    let filters = parse_filters_on_node(node);

    ProducerInfo {
        id,
        mlt_service,
        resolved_path,
        proxy_path,
        kdenlive_id: props.get("kdenlive:id").cloned(),
        clip_name: props.get("kdenlive:clipname").cloned(),
        folder_id: props.get("kdenlive:folderid").cloned(),
        is_black_track,
        set_test_image,
        set_test_audio,
        video_index,
        audio_index,
        length_frames,
        out_frames,
        width,
        height,
        frame_rate,
        pixel_aspect_ratio,
        rotation_deg,
        source_tc_frame,
        source_tc_string,
        has_video_stream,
        has_audio_stream,
        total_audio_channels,
        audio_stream_channels,
        audio_sample_rate,
        video_codec,
        audio_codec,
        color_space,
        data_levels,
        selected_audio_channel,
        selected_stream_channels,
        warp_speed,
        warp_pitch,
        timeremap,
        title_data,
        solid_color,
        bin_markers_raw,
        tag_color,
        metadata,
        filters,
    }
}

pub(super) fn split_timewarp_resource(res: &str) -> Option<(&str, &str)> {
    // MLT timewarp resource syntax: "<speed>:<path>" (e.g. "1.27768:/Users/..." or "-1:C:\Media\a.mov")
    let colon = res.find(':')?;
    let speed_part = res[..colon].trim();
    let path_part = &res[colon + 1..];
    // Validate speed_part looks numeric (so Windows drive letters like "C:\..." are not mis-split)
    if parse_f64_locale(speed_part).is_some() && !path_part.is_empty() {
        Some((speed_part, path_part))
    } else {
        None
    }
}

pub(super) fn resolve_resource_path(
    raw: &str,
    mlt_root: Option<&Path>,
    project_dir: Option<&Path>,
) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let p = Path::new(trimmed);
    // Keep absolute POSIX paths and Windows drive/UNC paths verbatim
    let is_windows_abs = trimmed.len() >= 3
        && trimmed.as_bytes()[0].is_ascii_alphabetic()
        && trimmed.as_bytes()[1] == b':'
        && (trimmed.as_bytes()[2] == b'\\' || trimmed.as_bytes()[2] == b'/');
    if p.is_absolute()
        || is_windows_abs
        || trimmed.starts_with('/')
        || trimmed.starts_with("\\\\")
    {
        return trimmed.to_string();
    }
    if let Some(base) = project_dir {
        let cand = base.join(trimmed);
        if nle_core::local_media_probe_allowed(&cand) && cand.exists() {
            return cand.to_string_lossy().into_owned();
        }
    }
    if let Some(root) = mlt_root {
        let cand = root.join(trimmed);
        return cand.to_string_lossy().into_owned();
    }
    if let Some(base) = project_dir {
        return base.join(trimmed).to_string_lossy().into_owned();
    }
    trimmed.to_string()
}

pub(super) fn normalize_video_codec(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "h264" | "avc" => "avc1".to_string(),
        "hevc" | "h265" => "hvc1".to_string(),
        "prores" => "apcn".to_string(),
        other => other.to_string(),
    }
}

pub(super) fn normalize_audio_codec(raw: &str) -> String {
    let lower = raw.trim().to_ascii_lowercase();
    if lower.starts_with("pcm_") || lower == "pcm" {
        "Linear PCM".to_string()
    } else if lower == "aac" {
        "AAC".to_string()
    } else if lower == "mp3" {
        "MP3".to_string()
    } else if lower == "flac" {
        "FLAC".to_string()
    } else {
        raw.trim().to_string()
    }
}

pub(super) fn infer_media_kind_from_path(path: &str) -> MediaKind {
    let ext = Path::new(path)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "wav" | "aif" | "aiff" | "mp3" | "flac" | "ogg" | "opus" | "m4a" | "aac" | "wma" => {
            MediaKind::Audio
        }
        "png" | "jpg" | "jpeg" | "tif" | "tiff" | "bmp" | "webp" | "gif" | "svg" | "psd"
        | "exr" | "dpx" => MediaKind::Image,
        "" => MediaKind::Unknown,
        _ => MediaKind::Video,
    }
}

pub(super) fn register_media_asset(
    pinfo: &ProducerInfo,
    profile_fps: Rational,
    media_assets: &mut Vec<MediaAsset>,
    asset_id_by_kdenlive_id: &mut HashMap<String, String>,
    asset_id_by_path: &mut HashMap<String, String>,
) -> String {
    if let Some(kid) = &pinfo.kdenlive_id
        && let Some(existing_id) = asset_id_by_kdenlive_id.get(kid)
    {
        return existing_id.clone();
    }
    let path_key = pinfo.resolved_path.to_ascii_lowercase();
    if !path_key.is_empty()
        && let Some(existing_id) = asset_id_by_path.get(&path_key)
    {
        if let Some(kid) = &pinfo.kdenlive_id {
            asset_id_by_kdenlive_id.insert(kid.clone(), existing_id.clone());
        }
        return existing_id.clone();
    }

    let id = pinfo
        .kdenlive_id
        .as_ref()
        .map(|k| format!("kdenlive-asset-{k}"))
        .unwrap_or_else(|| format!("kdenlive-asset-{}", media_assets.len() + 1));

    let raw_native_dur = if pinfo.length_frames > 0 {
        let base = nle_core::convert_frames(pinfo.length_frames, profile_fps, pinfo.frame_rate);
        if let Some(spd) = pinfo.warp_speed
            && spd.is_finite()
            && spd.abs() > 1e-6
        {
            ((base as f64) * spd.abs()).round().max(1.0) as i64
        } else {
            base
        }
    } else {
        0
    };

    let asset = MediaAsset {
        id: id.clone(),
        name: pinfo.display_name(),
        path: pinfo.resolved_path.clone(),
        proxy_path: pinfo.proxy_path.clone(),
        audio_stream_channels: pinfo.audio_stream_channels.clone(),
        audio_track_mappings: Vec::new(),
        media_kind: pinfo.media_kind(),
        width: pinfo.width,
        height: pinfo.height,
        frame_rate: pinfo.frame_rate,
        duration_frames: raw_native_dur,
        source_tc_frame: pinfo.source_tc_frame,
        source_tc_string: pinfo.source_tc_string.clone(),
        audio_channels: pinfo.total_audio_channels,
        audio_sample_rate: if pinfo.audio_sample_rate > 0 {
            pinfo.audio_sample_rate
        } else if pinfo.has_audio_stream {
            48_000
        } else {
            0
        },
        color_space: pinfo.color_space.clone(),
        video_codec: pinfo.video_codec.clone(),
        audio_codec: pinfo.audio_codec.clone(),
        alpha_mode: AlphaMode::Default,
        data_levels: pinfo.data_levels,
        pixel_aspect_ratio: pinfo.pixel_aspect_ratio,
        rotation_deg: pinfo.rotation_deg,
        label_name: None,
        label_preset_index: None,
        mark_in: None,
        mark_out: None,
        markers: Vec::new(),
        metadata: pinfo.metadata.clone(),
        custom_metadata: BTreeMap::new(),
    };
    media_assets.push(asset);
    if let Some(kid) = &pinfo.kdenlive_id {
        asset_id_by_kdenlive_id.insert(kid.clone(), id.clone());
    }
    if !path_key.is_empty() {
        asset_id_by_path.insert(path_key, id.clone());
    }
    id
}


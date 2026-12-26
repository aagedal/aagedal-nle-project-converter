use super::context::{AssetInfo, EffectInfo, FormatInfo, MediaDef, ParseContext};
use super::tracks::TrackBuilder;
use crate::fcpxml::time::{FcpTime, parse_frame_duration_to_fps};
use nle_core::{
    Marker, MarkerScope, MarkerType, MediaKind, ProjectBin, Rational, Sequence, SequenceKind,
    Track, TrackKind, file_url_to_path,
};
use roxmltree::Node;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use uuid::Uuid;

impl ParseContext {
    pub(super) fn parse_resources(&mut self, res_node: Node<'_, '_>) {
        // Pass 1: formats, assets, effects (so <media> compound/multicam can reference them)
        for child in res_node.children().filter(|n| n.is_element()) {
            match child.tag_name().name() {
                "format" => self.parse_format(child),
                "asset" => self.parse_asset(child),
                "effect" => self.parse_effect(child),
                _ => {}
            }
        }

        // Pass 2: <media> compound clips & multicam clips
        for child in res_node
            .children()
            .filter(|n| n.is_element() && n.has_tag_name("media"))
        {
            self.parse_media_resource(child);
        }
    }

    pub(super) fn parse_format(&mut self, node: Node<'_, '_>) {
        let Some(id) = node.attribute("id") else {
            return;
        };
        let width = node
            .attribute("width")
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(1920);
        let height = node
            .attribute("height")
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(1080);
        let fps = node
            .attribute("frameDuration")
            .and_then(parse_frame_duration_to_fps)
            .unwrap_or(Rational::FPS_25);
        let color_space = node
            .attribute("colorSpace")
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.to_string());
        let interlaced = node
            .attribute("fieldOrder")
            .is_some_and(|fo| {
                let l = fo.trim().to_ascii_lowercase();
                l.contains("upper") || l.contains("lower")
            })
            || node
                .attribute("name")
                .and_then(|n| n.strip_prefix("FFVideoFormat"))
                .is_some_and(|b| {
                    let core = b.split('_').next().unwrap_or(b);
                    (core.contains('i') && !core.contains('p'))
                        || core.eq_ignore_ascii_case("PAL")
                        || core.eq_ignore_ascii_case("NTSC")
                });

        self.format_order.push(id.to_string());
        self.formats.insert(
            id.to_string(),
            FormatInfo {
                width,
                height,
                fps,
                interlaced,
                color_space,
            },
        );
    }

    pub(super) fn parse_asset(&mut self, node: Node<'_, '_>) {
        let Some(res_id) = node.attribute("id") else {
            return;
        };
        let uid = node
            .attribute("uid")
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("fcp-asset-{res_id}"));

        // Locate original and proxy media URLs:
        // - original: prefer <media-rep kind="original-media" src="..."/>, then any non-proxy <media-rep src="..."/>,
        //   then legacy asset@src, then proxy-media as last resort if the export is proxy-only.
        // - proxy: <media-rep kind="proxy-media" src="..."/>
        let proxy_url = node
            .children()
            .find(|n| {
                n.is_element()
                    && n.has_tag_name("media-rep")
                    && n.attribute("kind") == Some("proxy-media")
                    && n.attribute("src").is_some()
            })
            .and_then(|n| n.attribute("src"));

        let src_url = node
            .children()
            .find(|n| {
                n.is_element()
                    && n.has_tag_name("media-rep")
                    && n.attribute("kind") == Some("original-media")
                    && n.attribute("src").is_some()
            })
            .and_then(|n| n.attribute("src"))
            .or_else(|| {
                node.children()
                    .find(|n| {
                        n.is_element()
                            && n.has_tag_name("media-rep")
                            && n.attribute("kind") != Some("proxy-media")
                            && n.attribute("src").is_some()
                    })
                    .and_then(|n| n.attribute("src"))
            })
            .or_else(|| node.attribute("src"))
            .or(proxy_url)
            .unwrap_or("");

        let path = file_url_to_path(src_url);
        let proxy_path = proxy_url
            .map(file_url_to_path)
            .filter(|p| !p.trim().is_empty());
        let name = node
            .attribute("name")
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.to_string())
            .or_else(|| {
                Path::new(&path)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .map(|s| s.to_string())
            })
            .unwrap_or_else(|| res_id.to_string());

        let has_video = node
            .attribute("hasVideo")
            .map(|s| s == "1")
            .unwrap_or(false);
        let has_audio = node
            .attribute("hasAudio")
            .map(|s| s == "1")
            .unwrap_or(false);
        let start = node
            .attribute("start")
            .and_then(FcpTime::parse)
            .unwrap_or(FcpTime::ZERO);
        let duration = node
            .attribute("duration")
            .and_then(FcpTime::parse)
            .unwrap_or(FcpTime::ZERO);

        let is_image_ext = Path::new(&path)
            .extension()
            .and_then(|s| s.to_str())
            .map(|ext| {
                matches!(
                    ext.to_ascii_lowercase().as_str(),
                    "png"
                        | "jpg"
                        | "jpeg"
                        | "tif"
                        | "tiff"
                        | "psd"
                        | "bmp"
                        | "webp"
                        | "heic"
                        | "exr"
                        | "dpx"
                )
            })
            .unwrap_or(false);

        let media_kind = if (has_video && duration == FcpTime::ZERO && !has_audio) || is_image_ext {
            MediaKind::Image
        } else if has_video {
            MediaKind::Video
        } else if has_audio {
            MediaKind::Audio
        } else {
            MediaKind::Unknown
        };

        let audio_sources = node
            .attribute("audioSources")
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(1)
            .max(1);
        let per_source_channels = node
            .attribute("audioChannels")
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(if has_audio { 2 } else { 0 });
        let audio_channels = if has_audio {
            per_source_channels
                .max(1)
                .saturating_mul(audio_sources)
                .min(32)
        } else {
            0
        };
        let audio_stream_channels = if has_audio {
            vec![per_source_channels.max(1); audio_sources.min(32) as usize]
        } else {
            Vec::new()
        };
        let audio_sample_rate = node
            .attribute("audioRate")
            .and_then(parse_audio_rate)
            .unwrap_or(if has_audio { 48_000 } else { 0 });

        let metadata = parse_fcp_metadata(node);

        let info = AssetInfo {
            id: uid,
            name,
            path,
            proxy_path,
            media_kind,
            has_video: has_video || media_kind == MediaKind::Image,
            has_audio,
            format_id: node.attribute("format").map(|s| s.to_string()),
            start,
            duration,
            audio_channels,
            audio_stream_channels,
            audio_sample_rate,
            markers: Vec::new(),
            metadata,
        };
        self.asset_order.push(res_id.to_string());
        self.assets.insert(res_id.to_string(), info);
    }

    pub(super) fn parse_effect(&mut self, node: Node<'_, '_>) {
        let Some(id) = node.attribute("id") else {
            return;
        };
        let name = node.attribute("name").unwrap_or("Effect").to_string();
        let uid = node.attribute("uid").unwrap_or("").to_string();
        self.effects
            .insert(id.to_string(), EffectInfo { name, uid });
    }

    pub(super) fn parse_media_resource(&mut self, node: Node<'_, '_>) {
        let Some(res_id) = node.attribute("id") else {
            return;
        };
        let name = node
            .attribute("name")
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("Compound Clip")
            .to_string();
        let seq_id = node
            .attribute("uid")
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| Uuid::new_v4().to_string());

        if let Some(seq_node) = node
            .children()
            .find(|n| n.is_element() && n.has_tag_name("sequence"))
        {
            let seq =
                self.parse_sequence_node(seq_node, &seq_id, &name, SequenceKind::CompoundClip);
            self.media_defs
                .insert(res_id.to_string(), MediaDef::Compound(seq));
        } else if let Some(mc_node) = node
            .children()
            .find(|n| n.is_element() && n.has_tag_name("multicam"))
        {
            let (seq, angle_names) = self.parse_multicam_node(mc_node, &seq_id, &name);
            self.media_defs
                .insert(res_id.to_string(), MediaDef::Multicam { seq, angle_names });
        }
    }

    pub(super) fn parse_multicam_node(
        &mut self,
        mc_node: Node<'_, '_>,
        seq_id: &str,
        name: &str,
    ) -> (Sequence, HashMap<String, String>) {
        let fmt = mc_node
            .attribute("format")
            .and_then(|fid| self.formats.get(fid))
            .cloned()
            .unwrap_or_default();
        let tc_start = mc_node
            .attribute("tcStart")
            .and_then(FcpTime::parse)
            .unwrap_or(FcpTime::ZERO);
        let start_tc_frame = tc_start.to_frames(fmt.fps).max(0);

        let mut video_tracks = Vec::new();
        let mut audio_tracks = Vec::new();
        let mut angle_names = HashMap::new();
        let mut markers = Vec::new();

        for (idx, angle_node) in mc_node
            .children()
            .filter(|n| n.is_element() && n.has_tag_name("mc-angle"))
            .enumerate()
        {
            let angle_name = angle_node
                .attribute("name")
                .filter(|s| !s.trim().is_empty())
                .map(|s| s.to_string())
                .unwrap_or_else(|| format!("Camera {}", idx + 1));
            if let Some(aid) = angle_node.attribute("angleID") {
                angle_names.insert(aid.to_string(), angle_name.clone());
            }

            let mut tb = TrackBuilder::new(fmt.width, fmt.height, fmt.fps, tc_start);
            self.walk_spine_children(angle_node, tc_start, 0, &mut tb, &mut markers);
            let (mut v_tracks, mut a_tracks, _, _) = tb.finish();

            let v_clips = if !v_tracks.is_empty() {
                v_tracks.remove(0).clips
            } else {
                Vec::new()
            };
            video_tracks.push(Track {
                index: idx + 1,
                kind: TrackKind::Video,
                name: angle_name.clone(),
                enabled: true,
                locked: false,
                muted: false,
                solo: false,
                audio_channels: 0,
                output_bus_id: None,
                extra_output_bus_ids: Vec::new(),
                send_bus_ids: Vec::new(),
                volume_db: 0.0,
                pan: 0.0,
                clips: v_clips,
                transitions: Vec::new(),
                markers: Vec::new(),
            });

            if !a_tracks.is_empty() {
                let mut at = a_tracks.remove(0);
                at.index = audio_tracks.len() + 1;
                at.name = format!("A{}", at.index);
                audio_tracks.push(at);
            }
        }

        let mut seq = Sequence {
            id: seq_id.to_string(),
            name: name.to_string(),
            kind: SequenceKind::MulticamClip,
            width: fmt.width,
            height: fmt.height,
            frame_rate: fmt.fps,
            duration_frames: 0,
            start_tc_frame,
            mark_in: None,
            mark_out: None,
            video_tracks,
            audio_tracks,
            subtitle_tracks: Vec::new(),
            audio_buses: Vec::new(),
            markers,
            metadata: BTreeMap::new(),
        };
        seq.duration_frames = seq.computed_duration_frames();
        (seq, angle_names)
    }

    pub(super) fn parse_event(
        &mut self,
        event_node: Node<'_, '_>,
        bins: &mut Vec<ProjectBin>,
        sequences: &mut Vec<Sequence>,
    ) {
        let bin_name = event_node
            .attribute("name")
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("Event")
            .to_string();
        let bin_id = event_node
            .attribute("uid")
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| self.alloc_id("event"));

        let mut media_paths: Vec<String> = Vec::new();
        let mut seen_paths: HashSet<String> = HashSet::new();
        let mut sequence_ids: Vec<String> = Vec::new();

        for child in event_node.children().filter(|n| n.is_element()) {
            match child.tag_name().name() {
                "project" => {
                    if let Some(seq) = self.parse_project_node(child) {
                        sequence_ids.push(seq.id.clone());
                        sequences.push(seq);
                    }
                }
                "asset-clip" | "clip" | "sync-clip" => {
                    // Browser clip inside the event: attach notes, ratings, keywords, metadata & display name onto asset and record in bin
                    let ref_id = child.attribute("ref").or_else(|| {
                        child
                            .children()
                            .find(|n| {
                                n.is_element()
                                    && (n.has_tag_name("video") || n.has_tag_name("audio"))
                            })
                            .and_then(|n| n.attribute("ref"))
                    });
                    if let Some(rid) = ref_id {
                        let clip_name = child
                            .attribute("name")
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string);
                        let clip_note = child
                            .children()
                            .find(|n| n.is_element() && n.has_tag_name("note"))
                            .and_then(|n| n.text())
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string);
                        let clip_meta = parse_fcp_metadata(child);
                        let mut is_favorite = false;
                        let mut is_rejected = false;
                        for r in child
                            .children()
                            .filter(|n| n.is_element() && n.has_tag_name("rating"))
                        {
                            match r.attribute("value").map(|s| s.trim().to_ascii_lowercase()) {
                                Some(ref v) if v == "favorite" => is_favorite = true,
                                Some(ref v) if v == "rejected" => is_rejected = true,
                                _ => {}
                            }
                        }
                        let keywords: Vec<String> = child
                            .children()
                            .filter(|n| n.is_element() && n.has_tag_name("keyword"))
                            .filter_map(|n| n.attribute("value"))
                            .map(|s| s.to_string())
                            .collect();
                        let clip_start_attr = child.attribute("start").and_then(FcpTime::parse);
                        let raw_markers: Vec<(bool, Option<FcpTime>, FcpTime, String, String, String)> = child
                            .children()
                            .filter(|n| {
                                n.is_element()
                                    && matches!(n.tag_name().name(), "marker" | "chapter-marker")
                            })
                            .map(|m| {
                                let is_ch = m.has_tag_name("chapter-marker");
                                let ms = m.attribute("start").and_then(FcpTime::parse);
                                let md = m
                                    .attribute("duration")
                                    .and_then(FcpTime::parse)
                                    .unwrap_or(FcpTime::ZERO);
                                let mname = m
                                    .attribute("value")
                                    .filter(|s| !s.trim().is_empty())
                                    .unwrap_or(if is_ch { "Chapter" } else { "Marker" })
                                    .to_string();
                                let mnote = m.attribute("note").unwrap_or("").to_string();
                                let mcolor = if is_ch {
                                    "Orange"
                                } else {
                                    match m.attribute("completed") {
                                        Some("0") => "Red",
                                        Some("1") => "Green",
                                        _ => "Blue",
                                    }
                                }
                                .to_string();
                                (is_ch, ms, md, mname, mnote, mcolor)
                            })
                            .collect();
                        if let Some(asset) = self.assets.get_mut(rid) {
                            if let Some(cn) = clip_name {
                                let norm_path = asset.path.replace('\\', "/");
                                let file_name = std::path::Path::new(&norm_path)
                                    .file_name()
                                    .and_then(|s| s.to_str())
                                    .unwrap_or("");
                                if asset.name.is_empty()
                                    || (asset.name == file_name && cn != file_name)
                                {
                                    asset.name = cn;
                                }
                            }
                            if let Some(note) = clip_note {
                                asset.metadata.insert("Description".to_string(), note);
                            }
                            for (k, v) in clip_meta {
                                asset.metadata.entry(k).or_insert(v);
                            }
                            if is_favorite {
                                asset
                                    .metadata
                                    .entry("Good Take".to_string())
                                    .or_insert_with(|| "true".to_string());
                            }
                            if is_rejected {
                                asset
                                    .metadata
                                    .entry("Hide".to_string())
                                    .or_insert_with(|| "true".to_string());
                            }
                            if !keywords.is_empty() {
                                let existing =
                                    asset.metadata.entry("Keywords".to_string()).or_default();
                                for kw in keywords {
                                    if !existing.split(',').any(|k| k.trim() == kw) {
                                        if !existing.is_empty() {
                                            existing.push_str(", ");
                                        }
                                        existing.push_str(&kw);
                                    }
                                }
                            }
                            if !raw_markers.is_empty() {
                                let asset_fps = asset.effective_format(&self.formats).fps;
                                let origin = clip_start_attr.unwrap_or(asset.start);
                                for (is_ch, ms, md, mname, mnote, mcolor) in raw_markers {
                                    let frame = ms
                                        .map(|s| (s - origin).to_frames(asset_fps).max(0))
                                        .unwrap_or(0);
                                    let duration_frames = md.to_frames(asset_fps).max(1);
                                    let dup = asset.markers.iter().any(|e| {
                                        e.frame == frame && e.name == mname && e.comment == mnote
                                    });
                                    if !dup {
                                        asset.markers.push(Marker {
                                            frame,
                                            duration_frames,
                                            name: mname,
                                            comment: mnote,
                                            color: mcolor,
                                            scope: MarkerScope::Clip,
                                            marker_type: if is_ch {
                                                MarkerType::Chapter
                                            } else {
                                                MarkerType::Comment
                                            },
                                            ..Default::default()
                                        });
                                    }
                                }
                                asset.markers.sort_by_key(|m| m.frame);
                            }
                            if !asset.path.is_empty() && seen_paths.insert(asset.path.clone()) {
                                media_paths.push(asset.path.clone());
                            }
                        }
                    }
                }
                "ref-clip" | "mc-clip" => {
                    if let Some(rid) = child.attribute("ref")
                        && let Some(mdef) = self.media_defs.get(rid)
                    {
                        let sid = match mdef {
                            MediaDef::Compound(s) => s.id.clone(),
                            MediaDef::Multicam { seq, .. } => seq.id.clone(),
                        };
                        if !sequence_ids.contains(&sid) {
                            sequence_ids.push(sid);
                        }
                    }
                }
                _ => {}
            }
        }

        bins.push(ProjectBin {
            id: bin_id,
            name: bin_name,
            parent_id: None,
            media_paths,
            sequence_ids,
            label_name: None,
            label_preset_index: None,
            metadata: BTreeMap::new(),
            custom_metadata: BTreeMap::new(),
        });
    }
}

pub(super) fn parse_audio_rate(raw: &str) -> Option<u32> {
    let s = raw.trim().to_ascii_lowercase();
    if let Some(k) = s.strip_suffix('k') {
        let v = k.parse::<f64>().ok()?;
        Some((v * 1000.0).round() as u32)
    } else {
        s.parse::<u32>().ok()
    }
}


pub(super) fn parse_fcp_metadata(node: Node<'_, '_>) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let Some(md_container) = node
        .children()
        .find(|n| n.is_element() && n.has_tag_name("metadata"))
    else {
        return out;
    };
    for md in md_container
        .children()
        .filter(|n| n.is_element() && n.has_tag_name("md"))
    {
        let Some(key) = md.attribute("key") else {
            continue;
        };
        let Some(val) = md.attribute("value").filter(|v| !v.trim().is_empty()) else {
            continue;
        };
        let canonical = match key {
            "com.apple.proapps.studio.reel" => Some("Tape Name"),
            "com.apple.proapps.studio.scene" => Some("Scene"),
            "com.apple.proapps.studio.shot" => Some("Shot"),
            "com.apple.proapps.studio.take" => Some("Take"),
            "com.apple.proapps.mio.cameraName" | "com.apple.proapps.cameraName" => Some("Camera #"),
            "com.apple.proapps.mio.cameraAngle" => Some("Angle"),
            "com.apple.proapps.spotlight.kMDItemFinderComment" => Some("Comments"),
            "com.apple.proapps.share.description" | "com.apple.proapps.studio.notes" => {
                Some("Description")
            }
            _ => None,
        };
        if let Some(c) = canonical {
            out.insert(c.to_string(), val.to_string());
        }
    }
    out
}


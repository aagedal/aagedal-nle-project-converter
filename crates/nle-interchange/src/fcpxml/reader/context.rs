use crate::fcpxml::time::FcpTime;
use nle_core::{
    AlphaMode, DataLevels, Marker, MediaAsset, MediaKind, Rational, Sequence, frames_to_timecode,
};
use std::collections::{BTreeMap, HashMap};

#[derive(Debug, Clone)]
pub(super) struct FormatInfo {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) fps: Rational,
    pub(super) interlaced: bool,
    pub(super) color_space: Option<String>,
}

impl Default for FormatInfo {
    fn default() -> Self {
        Self {
            width: 1920,
            height: 1080,
            fps: Rational::FPS_25,
            interlaced: false,
            color_space: None,
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct AssetInfo {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) path: String,
    pub(super) proxy_path: Option<String>,
    pub(super) media_kind: MediaKind,
    pub(super) has_video: bool,
    pub(super) has_audio: bool,
    pub(super) format_id: Option<String>,
    pub(super) start: FcpTime,
    pub(super) duration: FcpTime,
    pub(super) audio_channels: u32,
    pub(super) audio_stream_channels: Vec<u32>,
    pub(super) audio_sample_rate: u32,
    pub(super) markers: Vec<Marker>,
    pub(super) metadata: BTreeMap<String, String>,
}

impl AssetInfo {
    pub(super) fn effective_format(&self, formats: &HashMap<String, FormatInfo>) -> FormatInfo {
        self.format_id
            .as_deref()
            .and_then(|fid| formats.get(fid))
            .cloned()
            .unwrap_or_default()
    }

    pub(super) fn to_media_asset(&self, formats: &HashMap<String, FormatInfo>) -> MediaAsset {
        let fmt = self.effective_format(formats);
        let fps = fmt.fps;
        let source_tc_frame = self.start.to_frames(fps).max(0);
        let duration_frames = if self.media_kind == MediaKind::Image {
            0
        } else {
            self.duration.to_frames(fps).max(0)
        };
        MediaAsset {
            id: self.id.clone(),
            name: self.name.clone(),
            path: self.path.clone(),
            proxy_path: self.proxy_path.clone(),
            audio_stream_channels: self.audio_stream_channels.clone(),
            audio_track_mappings: Vec::new(),
            media_kind: self.media_kind,
            width: if self.has_video { fmt.width } else { 0 },
            height: if self.has_video { fmt.height } else { 0 },
            frame_rate: fps,
            duration_frames,
            source_tc_frame,
            source_tc_string: frames_to_timecode(source_tc_frame, fps),
            audio_channels: self.audio_channels,
            audio_sample_rate: self.audio_sample_rate,
            color_space: fmt.color_space,
            video_codec: None,
            audio_codec: None,
            alpha_mode: AlphaMode::Default,
            data_levels: DataLevels::Auto,
            pixel_aspect_ratio: None,
            rotation_deg: if self.has_video {
                nle_core::probe_mov_mp4_rotation(&self.path)
            } else {
                None
            },
            label_name: None,
            label_preset_index: None,
            mark_in: None,
            mark_out: None,
            markers: self.markers.clone(),
            metadata: self.metadata.clone(),
            custom_metadata: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct EffectInfo {
    pub(super) name: String,
    pub(super) uid: String,
}

#[derive(Debug, Clone)]
pub(super) enum MediaDef {
    Compound(Sequence),
    Multicam {
        seq: Sequence,
        /// `angleID -> angle name` (e.g. `"angle-1" -> "Camera A"`)
        angle_names: HashMap<String, String>,
    },
}

pub(super) struct ParseContext {
    pub(super) formats: HashMap<String, FormatInfo>,
    pub(super) format_order: Vec<String>,
    pub(super) primary_color_space: Option<String>,
    pub(super) assets: HashMap<String, AssetInfo>,
    pub(super) asset_order: Vec<String>,
    pub(super) effects: HashMap<String, EffectInfo>,
    pub(super) media_defs: HashMap<String, MediaDef>,
    pub(super) next_id: usize,
}

impl ParseContext {
    pub(super) fn new() -> Self {
        Self {
            formats: HashMap::new(),
            format_order: Vec::new(),
            primary_color_space: None,
            assets: HashMap::new(),
            asset_order: Vec::new(),
            effects: HashMap::new(),
            media_defs: HashMap::new(),
            next_id: 1,
        }
    }

    pub(super) fn alloc_id(&mut self, prefix: &str) -> String {
        let id = format!("{prefix}-{}", self.next_id);
        self.next_id += 1;
        id
    }

}

pub(super) const MAX_FCPXML_DEPTH: usize = 64;

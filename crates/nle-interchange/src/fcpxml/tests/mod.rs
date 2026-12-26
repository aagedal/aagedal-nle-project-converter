mod color_and_media;
mod retiming_and_metadata;
mod roundtrip;

use nle_core::*;

#[allow(clippy::too_many_arguments)]
pub(super) fn make_clip(
    id: &str,
    name: &str,
    media_id: &str,
    path: &str,
    start: i64,
    end: i64,
    src_in: i64,
    src_out: i64,
) -> Clip {
    Clip {
        id: id.into(),
        name: name.into(),
        media_id: media_id.into(),
        media_path: path.into(),
        media_kind: MediaKind::Video,
        source_kind: ClipSourceKind::Media,
        active_angle: None,
        start_frame: start,
        end_frame: end,
        source_in_frame: src_in,
        source_out_frame: src_out,
        start_ticks: None,
        end_ticks: None,
        source_in_ticks: None,
        source_out_ticks: None,
        source_fps: Rational::FPS_25,
        source_width: 1920,
        source_height: 1080,
        speed_percent: 100.0,
        reversed: false,
        speed_keyframes: vec![],
        retime_interpolation: RetimeInterpolation::Default,
        enabled: true,
        audio_channel: 0,
        audio_source_channels: Vec::new(),
        link_group_id: None,
        label_name: None,
        label_preset_index: None,
        motion: MotionTransform::default(),
        opacity: 100.0,
        blend_mode: BlendMode::Normal,
        lumetri_effects: vec![],
        effects: vec![],
        markers: vec![],
        ..Default::default()
    }
}


use super::bplist::PlistValue;
use super::effects::extract_bundle_effects;
use super::graph::{EventGraph, parse_fcp_range, parse_fcp_scope_range, parse_ozml_time_seconds};
use crate::fcpxml::time::FcpTime;
use nle_core::{
    BlendMode, EffectInstance, MotionTransform, Rational, ScalarKeyframe, linear_to_db,
};
use roxmltree::Document;

/// Parse OZML `audioLevelChannelData` (`<parameter name="Volume">`) into
/// `(volume_db, volume_keyframes, fade_in_frames, fade_out_frames)`.
/// Values in OZML `Volume` curves are linear amplitude (`1.0 = 0 dB`, `0.0 = silence`),
/// and keypoint `<time>` values are in source media seconds.
pub(super) fn parse_ozml_audio_level_channel(
    xml_bytes: &[u8],
    component_start_sec: f64,
    seq_fps: Rational,
) -> Option<(f64, Vec<ScalarKeyframe>, i64, i64)> {
    let xml = String::from_utf8_lossy(xml_bytes);
    let cleaned = nle_core::strip_safe_xml_doctype(&xml).ok()?;
    let doc = Document::parse_with_options(&cleaned, crate::SAFE_XML_OPTIONS).ok()?;
    let fps_f = seq_fps.as_f64().max(1.0);

    for param in doc
        .descendants()
        .filter(|n| n.is_element() && n.has_tag_name("parameter"))
    {
        let pname = param.attribute("name").unwrap_or("").to_ascii_lowercase();
        if pname != "volume" && pname != "gain" && pname != "level" {
            continue;
        }
        let fade_in_frames = param
            .children()
            .find(|n| n.is_element() && n.has_tag_name("fadeInOffset"))
            .and_then(|n| n.text())
            .and_then(parse_ozml_time_seconds)
            .map(|sec| (sec * fps_f).round().max(0.0) as i64)
            .unwrap_or(0);
        let fade_out_frames = param
            .children()
            .find(|n| n.is_element() && n.has_tag_name("fadeOutOffset"))
            .and_then(|n| n.text())
            .and_then(parse_ozml_time_seconds)
            .map(|sec| (sec * fps_f).round().max(0.0) as i64)
            .unwrap_or(0);

        let curve = param
            .children()
            .find(|n| n.is_element() && n.has_tag_name("curve"));
        let curve_db = curve
            .and_then(|c| c.attribute("value"))
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|v| v.is_finite())
            .map(linear_to_db)
            .unwrap_or(0.0);

        let mut kfs: Vec<ScalarKeyframe> = Vec::new();
        if let Some(c) = curve {
            for kp in c
                .children()
                .filter(|n| n.is_element() && n.has_tag_name("keypoint"))
            {
                let Some(src_sec) = kp
                    .children()
                    .find(|n| n.is_element() && n.has_tag_name("time"))
                    .and_then(|n| n.text())
                    .and_then(parse_ozml_time_seconds)
                else {
                    continue;
                };
                let Some(amp) = kp
                    .children()
                    .find(|n| n.is_element() && n.has_tag_name("value"))
                    .and_then(|n| n.text())
                    .and_then(|s| s.trim().parse::<f64>().ok())
                    .filter(|v| v.is_finite())
                else {
                    continue;
                };
                kfs.push(ScalarKeyframe {
                    time_sec: src_sec - component_start_sec,
                    value: linear_to_db(amp),
                    interpolation: Default::default(),
                });
            }
        }
        kfs.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));

        let (volume_db, volume_keyframes) = if kfs.len() >= 2 {
            (kfs[0].value, kfs)
        } else if kfs.len() == 1 {
            (kfs[0].value, Vec::new())
        } else {
            (curve_db, Vec::new())
        };
        return Some((volume_db, volume_keyframes, fade_in_frames, fade_out_frames));
    }
    None
}

pub(super) struct BundleAudioComponent {
    pub(super) first_channel: u32,
    pub(super) channel_indices: Vec<u32>,
    pub(super) channel_width: u32,
    pub(super) enabled: bool,
    pub(super) role_uid: Option<String>,
    pub(super) start: FcpTime,
    pub(super) end: FcpTime,
    pub(super) volume_db: f64,
    pub(super) volume_keyframes: Vec<ScalarKeyframe>,
    pub(super) fade_in_frames: i64,
    pub(super) fade_out_frames: i64,
    pub(super) effects: Vec<EffectInstance>,
}

pub(super) fn extract_ozml_curve_value(xml_bytes: &[u8], param_name: &str) -> Option<f64> {
    let xml = String::from_utf8_lossy(xml_bytes);
    let cleaned = nle_core::strip_safe_xml_doctype(&xml).ok()?;
    let doc = Document::parse_with_options(&cleaned, crate::SAFE_XML_OPTIONS).ok()?;
    for p in doc
        .descendants()
        .filter(|n| n.is_element() && n.has_tag_name("parameter"))
    {
        if p.attribute("name")
            .is_some_and(|n| n.eq_ignore_ascii_case(param_name))
            && let Some(val) = p
                .children()
                .find(|c| c.is_element() && c.has_tag_name("curve"))
                .and_then(|c| c.attribute("value"))
                .and_then(|s| s.parse::<f64>().ok())
                .filter(|v| v.is_finite())
        {
            return Some(val);
        }
    }
    None
}

pub(super) type BundleTransitionEffect = (String, String);

/// Extract `(video_fx, audio_fx)` as `Option<(display_name, effect_id)>` from an
/// `FFAnchoredTransition`'s `videoEffects` and `audioEffects` effect stacks.
pub(super) fn extract_bundle_transition_effects(
    graph: &EventGraph,
    tr_pk: i64,
) -> (Option<BundleTransitionEffect>, Option<BundleTransitionEffect>) {
    let find_custom = |rel_name: &str| -> Option<(String, String)> {
        for stack_pk in graph.named_child_items(tr_pk, rel_name) {
            for fx_pk in graph.named_child_items(stack_pk, "customEffect") {
                if let Some(pl) = graph.nodes.get(&fx_pk).and_then(|n| n.plist.as_ref()) {
                    let dn = pl
                        .get("displayName")
                        .and_then(PlistValue::as_str)
                        .unwrap_or("")
                        .to_string();
                    let eid = pl
                        .get("effectID")
                        .and_then(PlistValue::as_str)
                        .unwrap_or("")
                        .to_string();
                    if !dn.is_empty() || !eid.is_empty() {
                        return Some((dn, eid));
                    }
                }
            }
        }
        None
    };
    (find_custom("videoEffects"), find_custom("audioEffects"))
}

pub(super) fn extract_bundle_clip_audio_level(
    graph: &EventGraph,
    clip_pk: i64,
    audio_start_sec: f64,
    seq_fps: Rational,
    fallback_vol_db: f64,
    fallback_fade_in: i64,
    fallback_fade_out: i64,
) -> (f64, Vec<ScalarKeyframe>, i64, i64) {
    for stack_pk in graph.named_child_items(clip_pk, "audioEffects") {
        if let Some(bytes) = graph
            .nodes
            .get(&stack_pk)
            .and_then(|n| n.plist.as_ref())
            .and_then(|p| p.get("audioChannelsData"))
            .and_then(|acd| acd.get("audioLevelChannelData"))
            .and_then(PlistValue::as_bytes)
            && let Some((vdb, kfs, fi, fo)) =
                parse_ozml_audio_level_channel(bytes, audio_start_sec, seq_fps)
        {
            return (
                vdb,
                kfs,
                if fi > 0 { fi } else { fallback_fade_in },
                if fo > 0 { fo } else { fallback_fade_out },
            );
        }
    }
    (
        fallback_vol_db,
        Vec::new(),
        fallback_fade_in,
        fallback_fade_out,
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn extract_bundle_audio_components(
    graph: &EventGraph,
    clip_pk: i64,
    clip_pl: &PlistValue,
    clipped_start: FcpTime,
    clipped_dur: FcpTime,
    seq_fps: Rational,
    seq_width: u32,
    seq_height: u32,
    next_id: &mut usize,
) -> Vec<BundleAudioComponent> {
    let (env_start, env_dur) = clip_pl
        .get("clippedRangeAudio")
        .and_then(PlistValue::as_str)
        .and_then(parse_fcp_range)
        .unwrap_or((clipped_start, clipped_dur));
    let env_end = env_start + env_dur;

    let mut components = Vec::new();
    for map_pk in graph.named_child_items(clip_pk, "audioComponentsLayoutMap") {
        let map_enabled = graph
            .nodes
            .get(&map_pk)
            .and_then(|n| n.plist.as_ref())
            .and_then(|p| p.get("enabled"))
            .and_then(PlistValue::as_bool)
            .unwrap_or(true);
        for layout_pk in graph.named_child_items(map_pk, "primaryLayout") {
            for item_pk in graph.named_child_items(layout_pk, "layoutItems") {
                let Some(item_pl) = graph.nodes.get(&item_pk).and_then(|n| n.plist.as_ref()) else {
                    continue;
                };
                let ch_indices: Vec<u32> = item_pl
                    .get("channelMap")
                    .and_then(PlistValue::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(PlistValue::as_i64)
                            .filter(|&c| (0..=255).contains(&c))
                            .map(|c| (c as u32) + 1)
                            .collect()
                    })
                    .unwrap_or_default();
                let first_channel = ch_indices.first().copied().unwrap_or(1);
                let channel_width = (ch_indices.len() as u32).max(1);
                let item_enabled = map_enabled
                    && item_pl
                        .get("enabled")
                        .and_then(PlistValue::as_bool)
                        .unwrap_or(true);
                let role_uid = item_pl
                    .get("roleUID")
                    .and_then(PlistValue::as_str)
                    .filter(|s| !s.is_empty())
                    .map(|s| s.to_string());

                let (scope_start, scope_end) = item_pl
                    .get("scopeStartEndTimes")
                    .and_then(PlistValue::as_str)
                    .and_then(parse_fcp_scope_range)
                    .unwrap_or((None, None));
                let mut comp_start = scope_start.unwrap_or(env_start);
                let mut comp_end = scope_end.unwrap_or(env_end);
                if comp_end.as_seconds() <= comp_start.as_seconds() + 1e-6 {
                    comp_start = env_start;
                    comp_end = env_end;
                }

                let mut vol_db = 0.0;
                let mut vol_kfs = Vec::new();
                let mut fi = 0i64;
                let mut fo = 0i64;
                let stack_pks = graph.named_child_items(item_pk, "effectStack");
                for &stack_pk in &stack_pks {
                    if let Some(bytes) = graph
                        .nodes
                        .get(&stack_pk)
                        .and_then(|n| n.plist.as_ref())
                        .and_then(|p| p.get("audioChannelsData"))
                        .and_then(|acd| acd.get("audioLevelChannelData"))
                        .and_then(PlistValue::as_bytes)
                        && let Some((vdb, kfs, cfi, cfo)) =
                            parse_ozml_audio_level_channel(bytes, comp_start.as_seconds(), seq_fps)
                    {
                        vol_db = vdb;
                        vol_kfs = kfs;
                        fi = cfi;
                        fo = cfo;
                        break;
                    }
                }
                let (_, _, _, _, comp_effects, _) = if stack_pks.is_empty() {
                    (
                        MotionTransform::default(),
                        100.0,
                        BlendMode::Normal,
                        0.0,
                        Vec::new(),
                        Vec::new(),
                    )
                } else {
                    extract_bundle_effects(
                        graph,
                        &stack_pks,
                        seq_width,
                        seq_height,
                        comp_start.as_seconds(),
                        next_id,
                    )
                };

                components.push(BundleAudioComponent {
                    first_channel,
                    channel_indices: ch_indices,
                    channel_width,
                    enabled: item_enabled,
                    role_uid,
                    start: comp_start,
                    end: comp_end,
                    volume_db: vol_db,
                    volume_keyframes: vol_kfs,
                    fade_in_frames: fi,
                    fade_out_frames: fo,
                    effects: comp_effects,
                });
            }
        }
    }
    components.sort_by_key(|c| c.first_channel);
    components
}


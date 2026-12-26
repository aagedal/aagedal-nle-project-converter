mod effects;
mod media_blobs;
mod media_pool;
mod sequence;
mod tracks;
mod transitions;
mod video_clips;
mod xml_patch;

#[cfg(test)]
mod tests;

use crate::state::{
    append_lockable_blobs, configure_project_color_blob, patch_project_setup_defaults,
    resolve_setup_fps_code,
};
use media_pool::{AudioPoolTemplates, ensure_media_pool_asset};
use nle_core::{
    ClipSourceKind, ConversionMessage, ConversionOptions, ConversionReport, MediaKind, NleError,
    NleFormat, NleResult, Project, ProjectWriter, Rational, Sequence, SequenceKind,
    collect_target_sequences, flatten_nested_and_multicam_clips, xml_escape,
};
use sequence::build_sequence_entry;
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{BufWriter, Cursor, Read, Write};
use std::path::Path;
use std::sync::OnceLock;
use tracks::{build_media_pool_folders, infer_multicam_default_audio_angle};
use uuid::Uuid;
use xml_patch::{
    extract_attr, extract_elements_by_tag, extract_tag_inner, path_key, replace_attr_first,
    set_child_text, set_tag_inner,
};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

const RESOLVE_TEMPLATE_BYTES: &[u8] =
    include_bytes!("../../resources/resolve21_native_template.drp");

pub struct ResolveWriter;

impl ProjectWriter for ResolveWriter {
    fn format(&self) -> NleFormat {
        NleFormat::DaVinciResolve
    }

    fn write_file(
        &self,
        project: &Project,
        output_path: &Path,
        options: &ConversionOptions,
    ) -> NleResult<ConversionReport> {
        write_drp_file(project, output_path, options)
    }
}

struct TemplateScaffolds {
    orig_pool_xml: String,
    orig_seq_xml: String,
    mp_timeline_template: String,
    orig_mp_tl_clip_id: String,
    mp_video_tpl: String,
    mp_still_tpl: String,
    mp_audio_wav_tpl: String,
    mp_audio_mp3_tpl: String,
    mp_audio_flac_tpl: String,
    ti_video_tpl: String,
    ti_still_tpl: String,
    ti_audio_tpl: String,
    ti_audio_wav_tpl: String,
    vtrack_tpl: String,
    atrack_tpl: String,
    orig_container_id: String,
    orig_sequence_ref: String,
    template_master_folder_id: String,
}

impl TemplateScaffolds {
    fn audio_pool_templates(&self) -> AudioPoolTemplates<'_> {
        AudioPoolTemplates {
            wav: &self.mp_audio_wav_tpl,
            mp3: &self.mp_audio_mp3_tpl,
            flac: &self.mp_audio_flac_tpl,
        }
    }
}

struct SeqResolveIds {
    container_id: String,
    seq_db_id: String,
    timeline_id: String,
    mp_clip_id: String,
    unique_seq_id: String,
    unique_mp_id: String,
    duration_frames: i64,
    fps: f64,
    width: u32,
    height: u32,
    is_multicam: bool,
    default_audio_angle: Option<String>,
}

struct ProjectDefaults {
    width: u32,
    height: u32,
    fps: Rational,
    fps_code: u32,
    drop_frame: Option<bool>,
    interlaced: bool,
}

struct MediaIndex<'a> {
    asset_by_id: HashMap<&'a str, &'a nle_core::MediaAsset>,
    asset_by_path: HashMap<String, &'a nle_core::MediaAsset>,
    video_clip_paths: HashSet<String>,
    seq_resolve_ids: HashMap<&'a str, SeqResolveIds>,
}

struct WriterState {
    media_pool_ids: HashMap<String, String>,
    media_pool_entries: Vec<(String, String)>,
    timeline_clip_blocks: Vec<(String, String)>,
    timeline_handles: Vec<String>,
    timeline_handle_seq_ids: Vec<String>,
    lockable_blobs: Vec<String>,
    messages: Vec<ConversionMessage>,
    total_video_clips: usize,
    total_audio_clips: usize,
    total_markers: usize,
    total_grades: usize,
}

/// Write a native DaVinci Resolve `.drp` ZIP project archive directly from our canonical `Project` IR.
pub fn write_drp_file(
    project: &Project,
    output_path: &Path,
    options: &ConversionOptions,
) -> NleResult<ConversionReport> {
    let mut pre_messages: Vec<ConversionMessage> = Vec::new();
    let project_cow: Cow<'_, Project> = if options.flatten_nested_and_multicam {
        let mut cloned = project.clone();
        let flat = flatten_nested_and_multicam_clips(&mut cloned);
        pre_messages.extend(flat.messages);
        Cow::Owned(cloned)
    } else {
        Cow::Borrowed(project)
    };
    let project = project_cow.as_ref();

    let selected_sequences = collect_target_sequences(project, &options.selected_sequence_ids);
    let has_media_pool_only = selected_sequences.is_empty()
        && options.include_unused_media
        && !project.media_assets.is_empty();
    if selected_sequences.is_empty() && !has_media_pool_only {
        return Err(NleError::InvalidFormat(
            "No sequences selected to convert into DaVinci Resolve .drp".into(),
        ));
    }

    let mut members = load_template_members()?;
    let pool_key = "MediaPool/Master/MpFolder.xml".to_string();
    let scaffolds = extract_template_scaffolds(&mut members, &pool_key)?;
    let media_index = build_media_index(project, &selected_sequences);
    let open_seq_ids = project.open_sequence_ids();
    let defaults = select_project_defaults(project, &selected_sequences, &open_seq_ids);

    let mut state = WriterState {
        media_pool_ids: HashMap::new(),
        media_pool_entries: Vec::new(),
        timeline_clip_blocks: Vec::new(),
        timeline_handles: Vec::new(),
        timeline_handle_seq_ids: Vec::new(),
        lockable_blobs: Vec::new(),
        messages: pre_messages,
        total_video_clips: 0,
        total_audio_clips: 0,
        total_markers: 0,
        total_grades: 0,
    };

    for seq in &selected_sequences {
        build_sequence_entry(
            project,
            seq,
            options,
            &scaffolds,
            &media_index,
            &defaults,
            &mut members,
            &mut state,
        )?;
    }

    // Optionally include unplaced project bin media items (preserving their file & custom metadata)
    if options.include_unused_media {
        let mp_audio_tpls = scaffolds.audio_pool_templates();
        for asset in &project.media_assets {
            if asset.path.is_empty() && asset.name.is_empty() {
                continue;
            }
            let pkey = path_key(&asset.path, &asset.name);
            if state.media_pool_ids.contains_key(&pkey) {
                continue;
            }
            let is_video = asset.media_kind != MediaKind::Audio;
            ensure_media_pool_asset(
                &pkey,
                asset,
                is_video,
                options.include_markers,
                options.include_clip_colors,
                project.source_format == NleFormat::PremierePro,
                &scaffolds.mp_video_tpl,
                &scaffolds.mp_still_tpl,
                &mp_audio_tpls,
                &mut state.media_pool_ids,
                &mut state.media_pool_entries,
                &mut state.lockable_blobs,
            )?;
        }
    }

    let bins_created = build_media_pool_folders(
        project,
        options,
        &scaffolds.orig_pool_xml,
        pool_key,
        &state.media_pool_entries,
        &state.timeline_clip_blocks,
        &mut members,
    );

    configure_project_xml(
        project,
        options,
        &defaults,
        &open_seq_ids,
        &state,
        &mut members,
    )?;

    write_drp_zip(output_path, &members)?;

    Ok(ConversionReport {
        output_path: output_path.to_string_lossy().into_owned(),
        source_format: project.source_format,
        target_format: NleFormat::DaVinciResolve,
        sequences_converted: selected_sequences.len(),
        video_clips_converted: state.total_video_clips,
        audio_clips_converted: state.total_audio_clips,
        media_assets_linked: state.media_pool_entries.len(),
        bins_created,
        markers_written: state.total_markers,
        grades_attached: state.total_grades,
        effect_markers_injected: 0,
        messages: state.messages,
    })
}

fn extract_template_scaffolds(
    members: &mut BTreeMap<String, Vec<u8>>,
    pool_key: &str,
) -> NleResult<TemplateScaffolds> {
    let orig_seq_key = members
        .keys()
        .find(|k| k.starts_with("SeqContainer/") && k.ends_with(".xml"))
        .cloned()
        .ok_or_else(|| NleError::InvalidFormat("Template DRP missing SeqContainer XML".into()))?;

    let orig_pool_xml = String::from_utf8(
        members
            .get(pool_key)
            .cloned()
            .ok_or_else(|| NleError::InvalidFormat("Template DRP missing MpFolder.xml".into()))?,
    )
    .map_err(|e| NleError::InvalidFormat(e.to_string()))?;

    let orig_seq_bytes = members
        .remove(&orig_seq_key)
        .ok_or_else(|| NleError::InvalidFormat("Template DRP missing SeqContainer XML".into()))?;
    let orig_seq_xml =
        String::from_utf8(orig_seq_bytes).map_err(|e| NleError::InvalidFormat(e.to_string()))?;

    // Extract reusable node templates from the Resolve 21 scaffold
    let mp_video_templates = extract_elements_by_tag(&orig_pool_xml, "Sm2MpVideoClip");
    let mp_audio_templates = extract_elements_by_tag(&orig_pool_xml, "Sm2MpAudioClip");
    let mp_timeline_template = extract_elements_by_tag(&orig_pool_xml, "Sm2MpTimelineClip")
        .into_iter()
        .next()
        .ok_or_else(|| NleError::InvalidFormat("Template missing Sm2MpTimelineClip".into()))?;
    let orig_mp_tl_clip_id =
        extract_attr(&mp_timeline_template, "Sm2MpTimelineClip", "DbId").unwrap_or_default();

    let mp_video_tpl = mp_video_templates
        .iter()
        .find(|s| s.contains("neutral-source.mp4"))
        .or_else(|| mp_video_templates.first())
        .ok_or_else(|| NleError::InvalidFormat("Template missing video media pool node".into()))?
        .clone();
    let mp_still_tpl = mp_video_templates
        .iter()
        .find(|s| s.contains("neutral-still.png"))
        .unwrap_or(&mp_video_tpl)
        .clone();
    let mp_audio_wav_tpl = mp_audio_templates
        .iter()
        .find(|s| s.contains("neutral-audio.wav"))
        .or_else(|| mp_audio_templates.first())
        .ok_or_else(|| NleError::InvalidFormat("Template missing audio media pool node".into()))?
        .clone();
    let mp_audio_mp3_tpl = mp_audio_templates
        .iter()
        .find(|s| s.contains("neutral-audio.mp3"))
        .unwrap_or(&mp_audio_wav_tpl)
        .clone();
    let mp_audio_flac_tpl = mp_audio_templates
        .iter()
        .find(|s| s.contains("neutral-audio.flac"))
        .unwrap_or(&mp_audio_wav_tpl)
        .clone();

    let ti_video_templates = extract_elements_by_tag(&orig_seq_xml, "Sm2TiVideoClip");
    let ti_audio_templates = extract_elements_by_tag(&orig_seq_xml, "Sm2TiAudioClip");
    let ti_video_tpl = ti_video_templates
        .iter()
        .find(|s| s.contains("neutral-source.mp4"))
        .or_else(|| ti_video_templates.first())
        .ok_or_else(|| NleError::InvalidFormat("Template missing Sm2TiVideoClip".into()))?
        .clone();
    let ti_still_tpl = ti_video_templates
        .iter()
        .find(|s| s.contains("neutral-still.png"))
        .unwrap_or(&ti_video_tpl)
        .clone();
    let ti_audio_tpl = ti_audio_templates
        .first()
        .ok_or_else(|| NleError::InvalidFormat("Template missing Sm2TiAudioClip".into()))?
        .clone();
    let ti_audio_wav_tpl = ti_audio_templates
        .iter()
        .find(|s| s.contains("neutral-audio.wav"))
        .unwrap_or(&ti_audio_tpl)
        .clone();

    let vtrack_vec_inner = extract_tag_inner(&orig_seq_xml, "VideoTrackVec")
        .ok_or_else(|| NleError::InvalidFormat("Template missing VideoTrackVec".into()))?;
    let atrack_vec_inner = extract_tag_inner(&orig_seq_xml, "AudioTrackVec")
        .ok_or_else(|| NleError::InvalidFormat("Template missing AudioTrackVec".into()))?;
    let vtrack_tpl = extract_elements_by_tag(&vtrack_vec_inner, "Sm2TiTrack")
        .into_iter()
        .next()
        .ok_or_else(|| NleError::InvalidFormat("Template missing video Sm2TiTrack".into()))?;
    let atrack_tpl = extract_elements_by_tag(&atrack_vec_inner, "Sm2TiTrack")
        .into_iter()
        .next()
        .ok_or_else(|| NleError::InvalidFormat("Template missing audio Sm2TiTrack".into()))?;

    let orig_container_id = extract_attr(&orig_seq_xml, "Sm2SequenceContainer", "DbId")
        .ok_or_else(|| {
            NleError::InvalidFormat("Template missing Sm2SequenceContainer DbId".into())
        })?;
    let orig_sequence_ref = extract_tag_inner(&orig_seq_xml, "Sequence")
        .ok_or_else(|| NleError::InvalidFormat("Template missing <Sequence> ref".into()))?;
    let template_master_folder_id = extract_attr(&orig_pool_xml, "Sm2MpFolder", "DbId")
        .unwrap_or_else(|| Uuid::new_v4().to_string());

    Ok(TemplateScaffolds {
        orig_pool_xml,
        orig_seq_xml,
        mp_timeline_template,
        orig_mp_tl_clip_id,
        mp_video_tpl,
        mp_still_tpl,
        mp_audio_wav_tpl,
        mp_audio_mp3_tpl,
        mp_audio_flac_tpl,
        ti_video_tpl,
        ti_still_tpl,
        ti_audio_tpl,
        ti_audio_wav_tpl,
        vtrack_tpl,
        atrack_tpl,
        orig_container_id,
        orig_sequence_ref,
        template_master_folder_id,
    })
}

fn build_media_index<'a>(
    project: &'a Project,
    selected_sequences: &[&'a Sequence],
) -> MediaIndex<'a> {
    let asset_by_id: HashMap<&'a str, &'a nle_core::MediaAsset> = project
        .media_assets
        .iter()
        .map(|a| (a.id.as_str(), a))
        .collect();
    let asset_by_path: HashMap<String, &'a nle_core::MediaAsset> = project
        .media_assets
        .iter()
        .filter(|a| !a.path.is_empty())
        .map(|a| (path_key(&a.path, &a.name), a))
        .collect();

    // Pre-scan which media paths appear on video tracks (skip sequence-backed nested/multicam clips)
    let mut video_clip_paths: HashSet<String> = HashSet::new();
    for seq in selected_sequences {
        for track in &seq.video_tracks {
            for clip in &track.clips {
                if clip.source_kind == ClipSourceKind::Media {
                    let eff_path = if !clip.media_path.is_empty() {
                        clip.media_path.as_str()
                    } else {
                        asset_by_id
                            .get(clip.media_id.as_str())
                            .map(|a| a.path.as_str())
                            .unwrap_or("")
                    };
                    video_clip_paths.insert(path_key(eff_path, &clip.name));
                }
            }
        }
    }

    // Pre-allocate Resolve DbIds for every sequence so nested/compound/multicam clips
    // can reference the target Sm2MpTimelineClip / Sm2MpCompoundClip / Sm2MpMulticamClip DbId.
    let mut seq_resolve_ids: HashMap<&'a str, SeqResolveIds> = HashMap::new();
    for seq in selected_sequences {
        let default_audio_angle = if seq.kind == SequenceKind::MulticamClip {
            Some(infer_multicam_default_audio_angle(seq))
        } else {
            None
        };
        seq_resolve_ids.insert(
            seq.id.as_str(),
            SeqResolveIds {
                container_id: Uuid::new_v4().to_string(),
                seq_db_id: Uuid::new_v4().to_string(),
                timeline_id: Uuid::new_v4().to_string(),
                mp_clip_id: Uuid::new_v4().to_string(),
                unique_seq_id: Uuid::new_v4().to_string(),
                unique_mp_id: Uuid::new_v4().to_string(),
                duration_frames: seq.computed_duration_frames().max(2),
                fps: seq.frame_rate.as_f64(),
                width: seq.width,
                height: seq.height,
                is_multicam: seq.kind == SequenceKind::MulticamClip,
                default_audio_angle,
            },
        );
    }

    MediaIndex {
        asset_by_id,
        asset_by_path,
        video_clip_paths,
        seq_resolve_ids,
    }
}

fn select_project_defaults(
    project: &Project,
    selected_sequences: &[&Sequence],
    open_seq_ids: &[String],
) -> ProjectDefaults {
    // Choose project default resolution/fps preferring the active/open sequence from the source NLE
    let primary_seq = project
        .active_sequence_id()
        .and_then(|aid| {
            selected_sequences
                .iter()
                .copied()
                .find(|s| s.id == aid && s.kind == SequenceKind::Timeline)
        })
        .or_else(|| {
            open_seq_ids.iter().find_map(|oid| {
                selected_sequences
                    .iter()
                    .copied()
                    .find(|s| &s.id == oid && s.kind == SequenceKind::Timeline)
            })
        })
        .or_else(|| {
            selected_sequences
                .iter()
                .copied()
                .find(|s| s.kind == SequenceKind::Timeline && s.total_clip_count() > 0)
        })
        .or_else(|| {
            selected_sequences
                .iter()
                .copied()
                .find(|s| s.total_clip_count() > 0)
        })
        .or_else(|| selected_sequences.first().copied());

    let (width, height, fps) = if let Some(pseq) = primary_seq {
        (pseq.width, pseq.height, pseq.frame_rate)
    } else if let Some(v_asset) = project
        .media_assets
        .iter()
        .find(|a| a.media_kind == MediaKind::Video && a.width > 0 && a.height > 0)
    {
        let fps = if v_asset.frame_rate.num > 0 && v_asset.frame_rate.den > 0 {
            v_asset.frame_rate
        } else {
            Rational::FPS_25
        };
        (v_asset.width, v_asset.height, fps)
    } else {
        (1920, 1080, Rational::FPS_25)
    };

    ProjectDefaults {
        width,
        height,
        fps,
        fps_code: resolve_setup_fps_code(fps),
        drop_frame: primary_seq.and_then(|s| s.drop_frame()),
        interlaced: primary_seq.is_some_and(|s| s.is_interlaced()),
    }
}

fn configure_project_xml(
    project: &Project,
    options: &ConversionOptions,
    defaults: &ProjectDefaults,
    open_seq_ids: &[String],
    state: &WriterState,
    members: &mut BTreeMap<String, Vec<u8>>,
) -> NleResult<()> {
    configure_project_color_blob(members, &project.color_config)?;
    let project_xml_bytes = members
        .get("project.xml")
        .cloned()
        .ok_or_else(|| NleError::InvalidFormat("Template DRP missing project.xml".into()))?;
    let mut project_xml =
        String::from_utf8(project_xml_bytes).map_err(|e| NleError::InvalidFormat(e.to_string()))?;

    let handles_inner: String = state
        .timeline_handles
        .iter()
        .map(|h| format!("<Element>{h}</Element>"))
        .collect();
    project_xml = set_tag_inner(&project_xml, "TimelineHandleVec", &handles_inner);

    // Select active timeline on open (matching Premiere's active/open sequence when available)
    let active_timeline_idx: i64 = if state.timeline_handles.is_empty() {
        -1
    } else {
        project
            .active_sequence_id()
            .and_then(|aid| state.timeline_handle_seq_ids.iter().position(|id| id == aid))
            .or_else(|| {
                open_seq_ids
                    .iter()
                    .find_map(|oid| state.timeline_handle_seq_ids.iter().position(|id| id == oid))
            })
            .unwrap_or(0) as i64
    };
    project_xml = set_child_text(
        &project_xml,
        "CurrentTimelineIndex",
        &active_timeline_idx.to_string(),
    );
    project_xml = replace_attr_first(
        &project_xml,
        "SM_Project",
        "DbId",
        &Uuid::new_v4().to_string(),
    );

    project_xml = append_lockable_blobs(&project_xml, &state.lockable_blobs)?;

    project_xml = patch_project_setup_defaults(
        &project_xml,
        defaults.width,
        defaults.height,
        defaults.fps_code,
        defaults.fps.as_f64(),
        &project.color_config,
    )?;

    let out_name = options
        .project_name
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&project.name);
    let escaped_proj_name = xml_escape(out_name);
    project_xml = project_xml.replace(
        "_mcp_pr2resolve_codec_template_20260915",
        &escaped_proj_name,
    );
    project_xml = set_child_text(&project_xml, "ProjectName", &escaped_proj_name);
    members.insert("project.xml".into(), project_xml.into_bytes());
    Ok(())
}

fn write_drp_zip(output_path: &Path, members: &BTreeMap<String, Vec<u8>>) -> NleResult<()> {
    nle_core::atomic_write_with(output_path, |file| -> NleResult<()> {
        let buf = BufWriter::new(file);
        let mut zip = ZipWriter::new(buf);
        let zip_opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        for (name, data) in members {
            zip.start_file(name, zip_opts)
                .map_err(|e| NleError::Archive(e.to_string()))?;
            zip.write_all(data)?;
        }
        let mut buf = zip.finish().map_err(|e| NleError::Archive(e.to_string()))?;
        buf.flush()?;
        Ok(())
    })
}

fn load_template_members() -> NleResult<BTreeMap<String, Vec<u8>>> {
    static TEMPLATE_CACHE: OnceLock<Result<BTreeMap<String, Vec<u8>>, String>> = OnceLock::new();
    let cached = TEMPLATE_CACHE.get_or_init(|| {
        let cursor = Cursor::new(RESOLVE_TEMPLATE_BYTES);
        let mut archive = ZipArchive::new(cursor).map_err(|e| e.to_string())?;
        let mut map = BTreeMap::new();
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
            let mut buf = Vec::with_capacity(entry.size() as usize);
            entry.read_to_end(&mut buf).map_err(|e| e.to_string())?;
            map.insert(entry.name().to_string(), buf);
        }
        Ok(map)
    });
    cached.clone().map_err(NleError::Archive)
}

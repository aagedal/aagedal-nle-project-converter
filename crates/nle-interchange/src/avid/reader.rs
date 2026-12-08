//! High-level Avid Media Composer (`.avp` / `.avb` / project folder) reader producing canonical `nle_core::Project`.

use super::aobj::{
    AObjDoc, AttrValue, CmpoObj, SclpObj, TkfxObj, parse_avid_format_string, parse_avp_bytes,
    parse_cdci, parse_cmpo, parse_file_locator, parse_fill, parse_mdes_locator_ref, parse_pcma,
    parse_pvol, parse_sclp, parse_sequ, parse_settings_format_hint, parse_tccp, parse_tkfx,
    parse_tnfx,
};
use super::effects::{
    decode_pvol_audio, is_title_effect, parse_color_correction, parse_paint_blur_effect,
    parse_titler_plus, parse_transition,
};
use nle_core::{
    Clip, ClipSourceKind, ColorConfig, EffectCategory, EffectInstance, LumetriData, MediaAsset,
    MediaKind, MotionTransform, NleError, NleFormat, NleResult, Project, ProjectBin, ProjectReader,
    Rational, ScalarKeyframe, Sequence, SequenceKind, TitleData, Track, TrackKind, Transition,
    frames_to_timecode,
};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Pure-Rust Avid Media Composer project/bin reader (`.avp`, `.avb`, or project directory).
pub struct AvidReader;

impl ProjectReader for AvidReader {
    fn format(&self) -> NleFormat {
        NleFormat::AvidMediaComposer
    }

    fn read_file(&self, path: &Path) -> NleResult<Project> {
        read_avid_project(path)
    }
}

/// Returns `true` if `path` is a directory containing an Avid `.avp` project file or `.avb` bin file.
pub fn is_avid_project_dir(path: &Path) -> bool {
    if !path.is_dir() {
        return false;
    }
    let Ok(entries) = std::fs::read_dir(path) else {
        return false;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if let Some(ext) = p.extension().and_then(|e| e.to_str())
            && (ext.eq_ignore_ascii_case("avp") || ext.eq_ignore_ascii_case("avb"))
        {
            return true;
        }
    }
    false
}

/// Read an Avid Media Composer project directory, `.avp` file, or `.avb` bin file.
pub fn read_avid_project(path: &Path) -> NleResult<Project> {
    if !path.exists() {
        return Err(NleError::InvalidFormat(format!(
            "Avid project path does not exist: {}",
            path.display()
        )));
    }

    let (project_dir, project_name, explicit_avp, single_bin) = if path.is_dir() {
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("Avid Project")
            .to_string();
        let avp = find_first_with_ext(path, "avp");
        (path.to_path_buf(), name, avp, None)
    } else {
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
            .to_path_buf();
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Avid Project")
            .to_string();
        match ext.as_str() {
            "avp" => (parent, stem, Some(path.to_path_buf()), None),
            "avb" => {
                let avp = find_first_with_ext(&parent, "avp");
                let pname = avp
                    .as_ref()
                    .and_then(|p| p.file_stem())
                    .and_then(|s| s.to_str())
                    .map(ToOwned::to_owned)
                    .unwrap_or(stem);
                (parent, pname, avp, Some(path.to_path_buf()))
            }
            _ => {
                return Err(NleError::InvalidFormat(format!(
                    "Unsupported Avid input '{}'. Expected a project folder, .avp, or .avb file.",
                    path.display()
                )));
            }
        }
    };

    // Optional project-level format hints from .avp and Settings.xml
    let mut default_width = 1920_u32;
    let mut default_height = 1080_u32;
    let mut default_fps = 25.0_f64;
    let mut avp_bin_paths: Vec<PathBuf> = Vec::new();
    let mut metadata = BTreeMap::new();

    if let Some(ref avp_path) = explicit_avp
        && let Ok(bytes) = crate::read_file_bytes_bounded(avp_path, ".avp file")
        && let Ok(info) = parse_avp_bytes(&bytes)
    {
        if let Some(w) = info.raster_width {
            default_width = w;
            if w == 3840 {
                default_height = 2160;
            } else if w == 1280 {
                default_height = 720;
            } else if w == 1920 {
                default_height = 1080;
            }
        }
        let canon_project_dir = std::fs::canonicalize(&project_dir).ok();
        for bp in info.bin_paths {
            let candidate = PathBuf::from(&bp);
            if let Some(canon_dir) = &canon_project_dir {
                if let Ok(canon_cand) = std::fs::canonicalize(&candidate)
                    && canon_cand.starts_with(canon_dir)
                    && canon_cand.is_file()
                {
                    avp_bin_paths.push(canon_cand);
                    continue;
                }
                if let Some(fname) = candidate.file_name() {
                    let local = project_dir.join(fname);
                    if let Ok(canon_local) = std::fs::canonicalize(&local)
                        && canon_local.starts_with(canon_dir)
                        && canon_local.is_file()
                    {
                        avp_bin_paths.push(canon_local);
                    }
                }
            }
        }
    }

    // Check `<ProjectName> Settings.xml` or any `*Settings.xml` in project_dir
    if let Some(settings_path) = find_settings_xml(&project_dir)
        && let Ok(xml) = crate::read_file_string_bounded(&settings_path, "Avid Settings.xml")
        && let Some((w, h, fps)) = parse_settings_format_hint(&xml)
    {
        default_width = w;
        default_height = h;
        default_fps = fps;
        metadata.insert(
            "avid_project_format".into(),
            format!("{w}x{h} @ {fps:.3}fps"),
        );
    }

    // Discover `.avb` bin files
    let bin_files: Vec<(PathBuf, Option<String>)> = if let Some(single) = single_bin {
        vec![(single, None)]
    } else {
        let mut found = Vec::new();
        let mut seen: HashSet<PathBuf> = HashSet::new();
        collect_avb_files(&project_dir, &project_dir, &mut found, &mut seen, 0);
        // Also add any `.avp`-referenced bins that weren't inside project_dir
        for p in avp_bin_paths {
            let canon = std::fs::canonicalize(&p).unwrap_or_else(|_| p.clone());
            if seen.insert(canon) {
                found.push((p, None));
            }
        }
        found.sort_by(|a, b| a.0.cmp(&b.0));
        found
    };

    if bin_files.is_empty() {
        return Err(NleError::InvalidFormat(format!(
            "No Avid .avb bin files found in '{}'",
            path.display()
        )));
    }

    let mut project = Project {
        name: project_name,
        source_format: NleFormat::AvidMediaComposer,
        source_path: Some(path.to_string_lossy().into_owned()),
        color_config: ColorConfig::default(),
        scale_to_frame_size: true,
        bins: Vec::new(),
        media_assets: Vec::new(),
        sequences: Vec::new(),
        metadata,
        custom_metadata_schema: BTreeMap::new(),
        custom_metadata_types: BTreeMap::new(),
    };

    let mut global_media_by_id: HashMap<String, usize> = HashMap::new();
    let mut global_master_to_asset: HashMap<[u8; 8], MediaAsset> = HashMap::new();
    let mut folder_bin_ids: HashMap<String, String> = HashMap::new();
    let mut seq_counter = 0_usize;

    struct StagedBin {
        bin_idx: usize,
        bin_name: String,
        parent_id: Option<String>,
        stage1: ParsedBinStage1,
    }

    // Pass 1: parse all `.avb` bins and build a project-wide MasterClip mob_id -> MediaAsset table
    // so sequences in one bin can resolve MasterClips stored in another bin (e.g. "Sequences" vs "Footage").
    let mut staged_bins = Vec::with_capacity(bin_files.len());
    for (bin_idx, (bin_path, rel_folder)) in bin_files.iter().enumerate() {
        let raw = crate::read_file_bytes_bounded(bin_path, ".avb bin file")?;
        let bin_name = bin_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Bin")
            .to_string();

        // Ensure parent folder bin exists if `.avb` lives in a subfolder
        let parent_id = rel_folder.as_ref().map(|rel| {
            ensure_folder_bins(rel, &mut folder_bin_ids, &mut project.bins)
        });

        let stage1 = parse_avb_stage1(&raw, default_width, default_height, default_fps)?;

        if !stage1.doc.app_version.is_empty() && !project.metadata.contains_key("avid_version") {
            project
                .metadata
                .insert("avid_version".into(), stage1.doc.app_version.clone());
        }

        for (mob_id, asset) in &stage1.master_assets {
            global_master_to_asset
                .entry(*mob_id)
                .or_insert_with(|| asset.clone());
        }

        staged_bins.push(StagedBin {
            bin_idx,
            bin_name,
            parent_id,
            stage1,
        });
    }

    // Pass 2: build sequences using the project-wide MasterClip lookup and assemble bins.
    for staged in staged_bins {
        let mut bin_media_paths = Vec::new();
        for (_, asset) in staged.stage1.master_assets {
            if !asset.path.is_empty() && !bin_media_paths.contains(&asset.path) {
                bin_media_paths.push(asset.path.clone());
            }
            if !global_media_by_id.contains_key(&asset.id) {
                let idx = project.media_assets.len();
                global_media_by_id.insert(asset.id.clone(), idx);
                project.media_assets.push(asset);
            }
        }

        let sequences = build_bin_sequences(
            &staged.stage1.doc,
            &staged.stage1.cmpos,
            &staged.bin_name,
            &global_master_to_asset,
            default_width,
            default_height,
            default_fps,
            &mut seq_counter,
        );

        let mut bin_seq_ids = Vec::new();
        for seq in sequences {
            bin_seq_ids.push(seq.id.clone());
            project.sequences.push(seq);
        }

        project.bins.push(ProjectBin {
            id: format!("avid-bin-{}", staged.bin_idx + 1),
            name: staged.bin_name,
            parent_id: staged.parent_id,
            media_paths: bin_media_paths,
            sequence_ids: bin_seq_ids,
            label_name: None,
            label_preset_index: None,
            metadata: BTreeMap::new(),
            custom_metadata: BTreeMap::new(),
        });
    }

    Ok(project)
}

/// Read a single Avid `.avb` bin file directly.
pub fn read_avid_bin_file(path: &Path) -> NleResult<Project> {
    read_avid_project(path)
}

/// Parse raw `.avb` binary bytes into a canonical `nle_core::Project` (useful for unit tests & in-memory parsing).
pub fn parse_avb_bytes(data: &[u8], bin_name: &str) -> NleResult<Project> {
    let mut seq_counter = 0;
    let parsed = parse_avb_into_parts(data, bin_name, 1920, 1080, 25.0, &mut seq_counter)?;
    let mut metadata = BTreeMap::new();
    if !parsed.app_version.is_empty() {
        metadata.insert("avid_version".into(), parsed.app_version);
    }
    let media_paths = parsed
        .media_assets
        .iter()
        .filter(|a| !a.path.is_empty())
        .map(|a| a.path.clone())
        .collect();
    let seq_ids = parsed.sequences.iter().map(|s| s.id.clone()).collect();
    Ok(Project {
        name: bin_name.to_string(),
        source_format: NleFormat::AvidMediaComposer,
        source_path: None,
        color_config: ColorConfig::default(),
        scale_to_frame_size: true,
        bins: vec![ProjectBin {
            id: "avid-bin-1".into(),
            name: bin_name.to_string(),
            parent_id: None,
            media_paths,
            sequence_ids: seq_ids,
            label_name: None,
            label_preset_index: None,
            metadata: BTreeMap::new(),
            custom_metadata: BTreeMap::new(),
        }],
        media_assets: parsed.media_assets,
        sequences: parsed.sequences,
        metadata,
        custom_metadata_schema: BTreeMap::new(),
        custom_metadata_types: BTreeMap::new(),
    })
}

fn ensure_folder_bins(
    rel_folder: &str,
    folder_bin_ids: &mut HashMap<String, String>,
    bins: &mut Vec<ProjectBin>,
) -> String {
    let mut accum = String::new();
    let mut parent: Option<String> = None;
    for part in rel_folder.split('/').filter(|s| !s.is_empty()) {
        if !accum.is_empty() {
            accum.push('/');
        }
        accum.push_str(part);
        if let Some(existing) = folder_bin_ids.get(&accum) {
            parent = Some(existing.clone());
        } else {
            let id = format!("avid-folder-{}", folder_bin_ids.len() + 1);
            bins.push(ProjectBin {
                id: id.clone(),
                name: part.to_string(),
                parent_id: parent.clone(),
                media_paths: Vec::new(),
                sequence_ids: Vec::new(),
                label_name: None,
                label_preset_index: None,
                metadata: BTreeMap::new(),
                custom_metadata: BTreeMap::new(),
            });
            folder_bin_ids.insert(accum.clone(), id.clone());
            parent = Some(id);
        }
    }
    parent.unwrap_or_default()
}

fn find_first_with_ext(dir: &Path, ext: &str) -> Option<PathBuf> {
    let entries = std::fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_file()
            && p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case(ext))
        {
            return Some(p);
        }
    }
    None
}

fn find_settings_xml(dir: &Path) -> Option<PathBuf> {
    let entries = std::fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_file()
            && let Some(name) = p.file_name().and_then(|s| s.to_str())
            && name.to_ascii_lowercase().ends_with("settings.xml")
        {
            return Some(p);
        }
    }
    None
}

fn collect_avb_files(
    root: &Path,
    dir: &Path,
    out: &mut Vec<(PathBuf, Option<String>)>,
    seen: &mut HashSet<PathBuf>,
    depth: usize,
) {
    const MAX_AVB_SCAN_DEPTH: usize = 32;
    if depth > MAX_AVB_SCAN_DEPTH {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        let p = entry.path();
        let Some(fname) = p.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if fname.starts_with('.') {
            continue;
        }
        if ft.is_dir() {
            let lower = fname.to_ascii_lowercase();
            if matches!(
                lower.as_str(),
                "attic" | "searchdata" | "statistics" | "waveformcache" | "trash" | "avid attic"
            ) {
                continue;
            }
            collect_avb_files(root, &p, out, seen, depth + 1);
        } else if ft.is_file()
            && p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("avb"))
        {
            let canon = std::fs::canonicalize(&p).unwrap_or_else(|_| p.clone());
            if seen.insert(canon) {
                let rel = p
                    .parent()
                    .and_then(|par| par.strip_prefix(root).ok())
                    .map(|r| r.to_string_lossy().replace('\\', "/"))
                    .filter(|s| !s.is_empty());
                out.push((p, rel));
            }
        }
    }
}

struct ParsedBinStage1 {
    doc: AObjDoc,
    cmpos: Vec<CmpoObj>,
    master_assets: Vec<([u8; 8], MediaAsset)>,
}

struct ParsedBinParts {
    app_version: String,
    media_assets: Vec<MediaAsset>,
    sequences: Vec<Sequence>,
}

fn mob_id_hex(id: &[u8; 8]) -> String {
    id.iter().map(|b| format!("{b:02x}")).collect()
}

fn parse_avb_stage1(
    data: &[u8],
    default_width: u32,
    default_height: u32,
    default_fps: f64,
) -> NleResult<ParsedBinStage1> {
    let doc = AObjDoc::parse(data)?;

    // 1. Parse all CMPO objects and index by 8-byte mob_id
    let mut cmpos: Vec<CmpoObj> = Vec::new();
    let mut mob_index: HashMap<[u8; 8], usize> = HashMap::new();
    for (id, obj) in doc.iter_objects() {
        if &obj.class_id == b"CMPO"
            && let Ok(cmpo) = parse_cmpo(id, &obj.body, doc.endian)
        {
            let idx = cmpos.len();
            mob_index.insert(cmpo.mob_id, idx);
            cmpos.push(cmpo);
        }
    }

    // 2. Resolve every MasterClip (`mob_type == 2`) into a canonical `MediaAsset`
    let mut master_assets: Vec<([u8; 8], MediaAsset)> = Vec::new();
    for cmpo in &cmpos {
        if cmpo.mob_type != 2 {
            continue;
        }
        let asset = resolve_master_clip_asset(
            &doc,
            cmpo,
            &cmpos,
            &mob_index,
            default_width,
            default_height,
            default_fps,
        );
        master_assets.push((cmpo.mob_id, asset));
    }

    Ok(ParsedBinStage1 {
        doc,
        cmpos,
        master_assets,
    })
}

#[allow(clippy::too_many_arguments)]
fn build_bin_sequences(
    doc: &AObjDoc,
    cmpos: &[CmpoObj],
    bin_name: &str,
    master_to_asset: &HashMap<[u8; 8], MediaAsset>,
    default_width: u32,
    default_height: u32,
    default_fps: f64,
    seq_counter: &mut usize,
) -> Vec<Sequence> {
    let mut sequences: Vec<Sequence> = Vec::new();
    for cmpo in cmpos {
        if cmpo.mob_type != 1 || cmpo.usage_code != 0 {
            continue;
        }
        *seq_counter += 1;
        let seq = build_sequence(
            doc,
            cmpo,
            *seq_counter,
            bin_name,
            master_to_asset,
            default_width,
            default_height,
            default_fps,
        );
        sequences.push(seq);
    }
    sequences
}

fn parse_avb_into_parts(
    data: &[u8],
    bin_name: &str,
    default_width: u32,
    default_height: u32,
    default_fps: f64,
    seq_counter: &mut usize,
) -> NleResult<ParsedBinParts> {
    let stage1 = parse_avb_stage1(data, default_width, default_height, default_fps)?;
    let mut master_to_asset: HashMap<[u8; 8], MediaAsset> =
        HashMap::with_capacity(stage1.master_assets.len());
    let mut media_assets = Vec::with_capacity(stage1.master_assets.len());
    for (mob_id, asset) in stage1.master_assets {
        master_to_asset.insert(mob_id, asset.clone());
        media_assets.push(asset);
    }
    let sequences = build_bin_sequences(
        &stage1.doc,
        &stage1.cmpos,
        bin_name,
        &master_to_asset,
        default_width,
        default_height,
        default_fps,
        seq_counter,
    );

    Ok(ParsedBinParts {
        app_version: stage1.doc.app_version,
        media_assets,
        sequences,
    })
}

fn find_first_sclp_in_comp(doc: &AObjDoc, comp_ref: u32) -> Option<SclpObj> {
    let mut visited = HashSet::new();
    find_first_sclp_in_comp_inner(doc, comp_ref, &mut visited, 0)
}

fn find_first_sclp_in_comp_inner(
    doc: &AObjDoc,
    comp_ref: u32,
    visited: &mut HashSet<u32>,
    depth: usize,
) -> Option<SclpObj> {
    const MAX_AVID_COMP_DEPTH: usize = 64;
    if depth >= MAX_AVID_COMP_DEPTH || !visited.insert(comp_ref) {
        return None;
    }
    let obj = doc.get(comp_ref)?;
    // Keep `comp_ref` permanently in `visited` when returning `None` (negative memoization)
    // so DAG-shared `SEQU` graphs cannot cause exponential $2^N$ backtracking.
    match &obj.class_id {
        b"SCLP" => parse_sclp(&obj.body, doc.endian).ok(),
        b"SEQU" => {
            let sequ = parse_sequ(&obj.body, doc.endian).ok()?;
            sequ.components
                .iter()
                .find_map(|&cr| find_first_sclp_in_comp_inner(doc, cr, visited, depth + 1))
        }
        _ => None,
    }
}

fn extract_mob_file_path(doc: &AObjDoc, mob: &CmpoObj) -> Option<String> {
    // 1. Check mob.descriptor_ref -> MDES/CDCI/PCMA -> locator_ref -> FILE
    if mob.descriptor_ref != 0
        && let Some(desc) = doc.get(mob.descriptor_ref)
    {
        let loc_ref = match &desc.class_id {
            b"CDCI" => parse_cdci(&desc.body, doc.endian)
                .ok()
                .map(|c| c.locator_ref),
            b"PCMA" => parse_pcma(&desc.body, doc.endian)
                .ok()
                .map(|p| p.locator_ref),
            b"MDES" | b"MDFL" => parse_mdes_locator_ref(&desc.body, doc.endian),
            _ => None,
        };
        if let Some(lr) = loc_ref
            && let Some(loc_obj) = doc.get(lr)
            && &loc_obj.class_id == b"FILE"
            && let Some(p) = parse_file_locator(&loc_obj.body, doc.endian)
        {
            return Some(p);
        }
    }
    None
}

fn extract_mob_start_tc(doc: &AObjDoc, mob: &CmpoObj) -> Option<(i64, u16, bool)> {
    for tr in &mob.trkg.tracks {
        if tr.component_ref == 0 {
            continue;
        }
        let Some(obj) = doc.get(tr.component_ref) else {
            continue;
        };
        if &obj.class_id == b"TCCP"
            && let Ok(tc) = parse_tccp(&obj.body, doc.endian)
        {
            return Some((tc.start_tc as i64, tc.fps, tc.drop_frame));
        }
        if &obj.class_id == b"SEQU"
            && let Ok(seq) = parse_sequ(&obj.body, doc.endian)
        {
            for &cr in &seq.components {
                if let Some(co) = doc.get(cr)
                    && &co.class_id == b"TCCP"
                    && let Ok(tc) = parse_tccp(&co.body, doc.endian)
                {
                    return Some((tc.start_tc as i64, tc.fps, tc.drop_frame));
                }
            }
        }
    }
    None
}

fn resolve_master_clip_asset(
    doc: &AObjDoc,
    master: &CmpoObj,
    cmpos: &[CmpoObj],
    mob_index: &HashMap<[u8; 8], usize>,
    default_width: u32,
    default_height: u32,
    default_fps: f64,
) -> MediaAsset {
    let mut name = master
        .cpnt
        .name
        .clone()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("Clip_{}", master.obj_id));
    let mut width = 0_u32;
    let mut height = 0_u32;
    let mut fps_f64 = if master.cpnt.edit_rate > 0.0 {
        master.cpnt.edit_rate
    } else {
        default_fps
    };
    let mut duration_frames = master.trkg.length as i64;
    let mut audio_channels = 0_u32;
    let mut audio_sample_rate = 48_000_u32;
    let mut has_video = false;
    let mut path = String::new();
    let mut source_tc_frame = 0_i64;
    let mut video_codec: Option<String> = None;
    let mut audio_codec: Option<String> = None;

    // Follow each track of MasterClip -> FileMob -> ImportMob/TapeMob
    for tr in &master.trkg.tracks {
        let Some(sclp) = find_first_sclp_in_comp(doc, tr.component_ref) else {
            continue;
        };
        if sclp.cpnt.media_kind == 1 {
            has_video = true;
        } else if sclp.cpnt.media_kind == 2 {
            audio_channels += 1;
        }

        let Some(&src_idx) = mob_index.get(&sclp.mob_id) else {
            continue;
        };
        let src_mob = &cmpos[src_idx];

        // Inspect FileMob descriptor (CDCI / PCMA)
        if src_mob.descriptor_ref != 0
            && let Some(desc) = doc.get(src_mob.descriptor_ref)
        {
            match &desc.class_id {
                b"CDCI" => {
                    if let Ok(cdci) = parse_cdci(&desc.body, doc.endian) {
                        if cdci.width > 0 {
                            width = cdci.width;
                        }
                        if cdci.height > 0 {
                            height = cdci.height;
                        }
                        if cdci.edit_rate > 0.0 {
                            fps_f64 = cdci.edit_rate;
                        }
                        if cdci.length > 0 && duration_frames == 0 {
                            duration_frames = cdci.length as i64;
                        }
                        if video_codec.is_none() {
                            video_codec = cdci.codec_tag;
                        }
                    }
                }
                b"PCMA" => {
                    if let Ok(pcma) = parse_pcma(&desc.body, doc.endian) {
                        if pcma.sample_rate > 0 {
                            audio_sample_rate = pcma.sample_rate;
                        }
                        if audio_codec.is_none() {
                            audio_codec = Some("Linear PCM".to_string());
                        }
                    }
                }
                _ => {}
            }
        }

        if path.is_empty()
            && let Some(p) = extract_mob_file_path(doc, src_mob)
        {
            path = p;
        }

        // Follow hop 2 (FileMob -> ImportMob/TapeMob) for original source FILE locator and source TC!
        if let Some(first_tr) = src_mob.trkg.tracks.first()
            && let Some(sclp2) = find_first_sclp_in_comp(doc, first_tr.component_ref)
            && let Some(&hop2_idx) = mob_index.get(&sclp2.mob_id)
        {
            let hop2 = &cmpos[hop2_idx];
            if path.is_empty()
                && let Some(p) = extract_mob_file_path(doc, hop2)
            {
                path = p;
            }
            if source_tc_frame == 0 {
                let base_tc = extract_mob_start_tc(doc, hop2);
                if let Some((tc_base, _tc_fps, _tc_df)) = base_tc {
                    source_tc_frame = tc_base + sclp2.start_time as i64;
                } else if sclp2.start_time > 0 {
                    source_tc_frame = sclp2.start_time as i64;
                }
            }
            if name.starts_with("Clip_")
                && let Some(hn) = &hop2.cpnt.name
                && !hn.is_empty()
            {
                name = hn.clone();
            }
        }
    }

    // Fallbacks for file path: MasterClip ATTR `_IMPORTSETTING._SRCFILE -> FILE` or `_USER["UNC Path"]`
    if let Some(m_attrs) = doc.parse_attr(master.cpnt.attrs_ref) {
        if path.is_empty()
            && let Some(imp_ref) = m_attrs.get("_IMPORTSETTING").and_then(AttrValue::as_ref)
            && let Some(imp_attrs) = doc.parse_attr(imp_ref)
            && let Some(file_ref) = imp_attrs.get("_SRCFILE").and_then(AttrValue::as_ref)
            && let Some(file_obj) = doc.get(file_ref)
            && &file_obj.class_id == b"FILE"
            && let Some(p) = parse_file_locator(&file_obj.body, doc.endian)
        {
            path = p;
        }
        if path.is_empty()
            && let Some(user_ref) = m_attrs.get("_USER").and_then(AttrValue::as_ref)
            && let Some(user_attrs) = doc.parse_attr(user_ref)
            && let Some(unc) = user_attrs.get("UNC Path").and_then(AttrValue::as_str)
            && !unc.is_empty()
        {
            path = unc.to_string();
        }
    }

    let media_kind = if has_video {
        MediaKind::Video
    } else if audio_channels > 0 {
        MediaKind::Audio
    } else {
        MediaKind::Unknown
    };

    if has_video && (width == 0 || height == 0) {
        width = default_width;
        height = default_height;
    }

    let frame_rate = Rational::from_fps_approx(fps_f64);
    let source_tc_string = frames_to_timecode(source_tc_frame, frame_rate);

    MediaAsset {
        id: format!("avid-mob-{}", mob_id_hex(&master.mob_id)),
        name,
        path,
        proxy_path: None,
        audio_stream_channels: Vec::new(),
        audio_track_mappings: Vec::new(),
        media_kind,
        width,
        height,
        frame_rate,
        duration_frames: duration_frames.max(1),
        source_tc_frame,
        source_tc_string,
        audio_channels,
        audio_sample_rate,
        color_space: None,
        video_codec,
        audio_codec,
        alpha_mode: nle_core::AlphaMode::Default,
        data_levels: nle_core::DataLevels::Auto,
        pixel_aspect_ratio: None,
        rotation_deg: None,
        label_name: None,
        label_preset_index: None,
        mark_in: None,
        mark_out: None,
        markers: Vec::new(),
        metadata: BTreeMap::new(),
        custom_metadata: BTreeMap::new(),
    }
}

#[allow(clippy::too_many_arguments)]
fn build_sequence(
    doc: &AObjDoc,
    seq_mob: &CmpoObj,
    seq_index: usize,
    bin_name: &str,
    master_to_asset: &HashMap<[u8; 8], MediaAsset>,
    default_width: u32,
    default_height: u32,
    default_fps: f64,
) -> Sequence {
    let seq_attrs = doc.parse_attr(seq_mob.cpnt.attrs_ref).unwrap_or_default();
    let seq_name = seq_mob
        .cpnt
        .name
        .clone()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("{bin_name} Sequence {seq_index}"));

    let mut width = default_width;
    let mut height = default_height;
    let mut fps_f64 = if seq_mob.cpnt.edit_rate > 0.0 {
        seq_mob.cpnt.edit_rate
    } else {
        default_fps
    };
    let mut seq_metadata = BTreeMap::new();

    // Avid's sequence format attribute (note Avid's actual spelling `SEQUERNCE_FORMAT_STRING`)
    if let Some(fmt_str) = seq_attrs
        .get("SEQUERNCE_FORMAT_STRING")
        .or_else(|| seq_attrs.get("SEQUENCE_FORMAT_STRING"))
        .and_then(AttrValue::as_str)
    {
        seq_metadata.insert("avid_sequence_format".into(), fmt_str.to_string());
        let lower_fmt = fmt_str.to_ascii_lowercase();
        if lower_fmt.contains("1080i")
            || lower_fmt.contains("50i")
            || lower_fmt.contains("59.94i")
            || lower_fmt.contains("60i")
            || lower_fmt.contains("25i")
            || lower_fmt.contains("30i")
        {
            seq_metadata.insert("interlaced".into(), "true".into());
        }
        if let Some((w, h, f)) = parse_avid_format_string(fmt_str) {
            width = w;
            height = h;
            if seq_mob.cpnt.edit_rate <= 0.0 {
                fps_f64 = f;
            }
        }
    }

    let mark_in = seq_attrs
        .get("_IN")
        .and_then(AttrValue::as_i32)
        .filter(|&v| v >= 0)
        .map(|v| v as i64);
    let mark_out = seq_attrs
        .get("_OUT")
        .and_then(AttrValue::as_i32)
        .filter(|&v| v >= 0)
        .map(|v| v as i64);

    let mut start_tc_frame = extract_mob_start_tc(doc, seq_mob)
        .map(|(tc, _, _)| tc.max(0))
        .unwrap_or(0);
    let frame_rate = Rational::from_fps_approx(fps_f64);
    let mut video_tracks: Vec<(usize, Track)> = Vec::new();
    let mut audio_tracks: Vec<(usize, Track)> = Vec::new();
    let mut clip_counter = 0_usize;
    let mut fx_counter = 0_usize;

    for tr in &seq_mob.trkg.tracks {
        if tr.component_ref == 0 {
            continue;
        }
        let Some(comp_obj) = doc.get(tr.component_ref) else {
            continue;
        };
        if &comp_obj.class_id == b"TCCP" {
            if let Ok(tc) = parse_tccp(&comp_obj.body, doc.endian) {
                start_tc_frame = tc.start_tc as i64;
            }
            continue;
        }
        if &comp_obj.class_id != b"SEQU" {
            continue;
        }
        let Ok(sequ) = parse_sequ(&comp_obj.body, doc.endian) else {
            continue;
        };

        let kind = match sequ.cpnt.media_kind {
            1 => TrackKind::Video,
            2 => TrackKind::Audio,
            _ => continue,
        };
        let track_num = tr.label.unwrap_or(1).max(1) as usize;

        let tr_attrs = doc.parse_attr(tr.attrs_ref).unwrap_or_default();
        let muted = tr_attrs
            .get("AudioMixerCompMute")
            .and_then(AttrValue::as_i32)
            .is_some_and(|v| v != 0);
        let solo = tr_attrs
            .get("AudioMixerCompSolo")
            .and_then(AttrValue::as_i32)
            .is_some_and(|v| v != 0);

        let (clips, transitions) = parse_track_sequence(
            doc,
            &sequ.components,
            kind,
            frame_rate,
            width,
            height,
            master_to_asset,
            &mut clip_counter,
            &mut fx_counter,
        );

        let track = Track {
            index: track_num,
            kind,
            name: match kind {
                TrackKind::Video => format!("V{track_num}"),
                TrackKind::Audio => format!("A{track_num}"),
            },
            enabled: true,
            locked: false,
            muted,
            solo,
            audio_channels: if kind == TrackKind::Audio { 1 } else { 0 },
            output_bus_id: None,
            extra_output_bus_ids: Vec::new(),
            send_bus_ids: Vec::new(),
            volume_db: 0.0,
            pan: 0.0,
            clips,
            transitions,
            markers: Vec::new(),
        };

        match kind {
            TrackKind::Video => video_tracks.push((track_num, track)),
            TrackKind::Audio => audio_tracks.push((track_num, track)),
        }
    }

    video_tracks.sort_by_key(|(num, _)| *num);
    audio_tracks.sort_by_key(|(num, _)| *num);

    let video_tracks: Vec<Track> = video_tracks.into_iter().map(|(_, t)| t).collect();
    let audio_tracks: Vec<Track> = audio_tracks.into_iter().map(|(_, t)| t).collect();

    let mut seq = Sequence {
        id: format!("avid-seq-{}", mob_id_hex(&seq_mob.mob_id)),
        name: seq_name,
        kind: SequenceKind::Timeline,
        width,
        height,
        frame_rate,
        duration_frames: seq_mob.trkg.length as i64,
        start_tc_frame,
        mark_in,
        mark_out,
        video_tracks,
        audio_tracks,
        subtitle_tracks: Vec::new(),
        audio_buses: Vec::new(),
        markers: Vec::new(),
        metadata: seq_metadata,
    };
    seq.duration_frames = seq.computed_duration_frames();
    seq
}

/// Accumulated payload extracted by unwrapping a nested `TKFX` / `PVOL` / `SCLP` stack.
struct UnwrappedSegment {
    length: i64,
    sclp: Option<SclpObj>,
    title: Option<TitleData>,
    lumetri_effects: Vec<LumetriData>,
    effects: Vec<EffectInstance>,
    volume_db: f64,
    volume_keyframes: Vec<ScalarKeyframe>,
    pan: f64,
}

fn unwrap_segment(
    doc: &AObjDoc,
    comp_ref: u32,
    seq_fps: f64,
    fx_counter: &mut usize,
) -> Option<UnwrappedSegment> {
    let mut visited = HashSet::new();
    unwrap_segment_inner(doc, comp_ref, seq_fps, fx_counter, &mut visited, 0)
}

fn unwrap_segment_inner(
    doc: &AObjDoc,
    comp_ref: u32,
    seq_fps: f64,
    fx_counter: &mut usize,
    visited: &mut HashSet<u32>,
    depth: usize,
) -> Option<UnwrappedSegment> {
    const MAX_AVID_SEG_DEPTH: usize = 64;
    if depth >= MAX_AVID_SEG_DEPTH || !visited.insert(comp_ref) {
        return None;
    }
    let obj = doc.get(comp_ref)?;
    let res = match &obj.class_id {
        b"SCLP" => {
            let sc = parse_sclp(&obj.body, doc.endian).ok()?;
            Some(UnwrappedSegment {
                length: sc.length as i64,
                sclp: Some(sc),
                title: None,
                lumetri_effects: Vec::new(),
                effects: Vec::new(),
                volume_db: 0.0,
                volume_keyframes: Vec::new(),
                pan: 0.0,
            })
        }
        b"PVOL" => {
            let pvol = parse_pvol(&obj.body, doc.endian).ok()?;
            let len = pvol.trkg.length as i64;
            let audio = decode_pvol_audio(doc, &pvol, seq_fps, len);
            let mut inner = pvol
                .trkg
                .tracks
                .iter()
                .filter(|t| t.control_track_ref == 0 && t.component_ref != 0)
                .find_map(|t| {
                    unwrap_segment_from_track_comp(
                        doc,
                        t.component_ref,
                        seq_fps,
                        fx_counter,
                        visited,
                        depth + 1,
                    )
                })
                .unwrap_or(UnwrappedSegment {
                    length: len,
                    sclp: None,
                    title: None,
                    lumetri_effects: Vec::new(),
                    effects: Vec::new(),
                    volume_db: 0.0,
                    volume_keyframes: Vec::new(),
                    pan: 0.0,
                });
            inner.length = len.max(inner.length);
            inner.volume_db = audio.volume_db;
            inner.volume_keyframes = audio.volume_keyframes;
            inner.pan = audio.pan;
            Some(inner)
        }
        b"TKFX" => {
            let tkfx = parse_tkfx(&obj.body, doc.endian, doc).ok()?;
            let len = tkfx.trkg.length as i64;

            // Check if this TKFX is an Avid Titler+ / Title generator
            if is_title_effect(doc, &tkfx) {
                let title = parse_titler_plus(doc, &tkfx);
                return Some(UnwrappedSegment {
                    length: len,
                    sclp: None,
                    title,
                    lumetri_effects: Vec::new(),
                    effects: Vec::new(),
                    volume_db: 0.0,
                    volume_keyframes: Vec::new(),
                    pan: 0.0,
                });
            }

            // Otherwise unwrap inner video/audio segment(s)
            let mut inner = tkfx
                .trkg
                .tracks
                .iter()
                .filter(|t| t.component_ref != 0)
                .find_map(|t| {
                    unwrap_segment_from_track_comp(
                        doc,
                        t.component_ref,
                        seq_fps,
                        fx_counter,
                        visited,
                        depth + 1,
                    )
                })
                .unwrap_or(UnwrappedSegment {
                    length: len,
                    sclp: None,
                    title: None,
                    lumetri_effects: Vec::new(),
                    effects: Vec::new(),
                    volume_db: 0.0,
                    volume_keyframes: Vec::new(),
                    pan: 0.0,
                });
            if len > 0 {
                inner.length = len;
            }

            // Attach this TKFX's effect (Color Correction, Blur/Paint Mask, or generic AVX2 effect)
            attach_tkfx_effect(doc, &tkfx, &mut inner, seq_fps, fx_counter);
            Some(inner)
        }
        _ => None,
    };
    // Keep `comp_ref` permanently in `visited` to prevent exponential DAG backtracking.
    res
}

fn unwrap_segment_from_track_comp(
    doc: &AObjDoc,
    comp_ref: u32,
    seq_fps: f64,
    fx_counter: &mut usize,
    visited: &mut HashSet<u32>,
    depth: usize,
) -> Option<UnwrappedSegment> {
    const MAX_AVID_SEG_DEPTH: usize = 64;
    if depth >= MAX_AVID_SEG_DEPTH || visited.contains(&comp_ref) {
        return None;
    }
    let obj = doc.get(comp_ref)?;
    if &obj.class_id == b"SEQU" {
        visited.insert(comp_ref);
        let sequ = parse_sequ(&obj.body, doc.endian).ok()?;
        sequ.components.iter().find_map(|&cr| {
            let co = doc.get(cr)?;
            if &co.class_id != b"FILL" {
                unwrap_segment_inner(doc, cr, seq_fps, fx_counter, visited, depth + 1)
            } else {
                None
            }
        })
    } else {
        unwrap_segment_inner(doc, comp_ref, seq_fps, fx_counter, visited, depth + 1)
    }
}

fn attach_tkfx_effect(
    doc: &AObjDoc,
    tkfx: &TkfxObj,
    seg: &mut UnwrappedSegment,
    seq_fps: f64,
    fx_counter: &mut usize,
) {
    let eff_id = tkfx.cpnt.effect_id.as_deref().unwrap_or("");
    let lower = eff_id.to_ascii_lowercase();

    if lower.contains("color_correction") || lower.contains("colorcorrection") {
        let order = seg.lumetri_effects.len();
        if let Some(lum) = parse_color_correction(doc, tkfx, order) {
            seg.lumetri_effects.push(lum);
        }
        return;
    }

    if lower.contains("paint_blur")
        || lower.contains("paint_mosaic")
        || lower == "eff_paint"
        || lower.contains("animatte")
    {
        *fx_counter += 1;
        if let Some(fx) = parse_paint_blur_effect(doc, tkfx, *fx_counter, seq_fps, seg.length) {
            // Avid often stacks an outer Blur Effect with BZFX shapes over an empty base Blur Effect shell.
            // If this layer has masks, remove any earlier empty shell with the same match_name;
            // if this layer has NO masks and an inner layer already has masks, skip the empty shell.
            if !fx.masks.is_empty() {
                seg.effects
                    .retain(|e| !(e.match_name == fx.match_name && e.masks.is_empty()));
                seg.effects.push(fx);
            } else if !seg
                .effects
                .iter()
                .any(|e| e.match_name == fx.match_name && !e.masks.is_empty())
            {
                seg.effects.push(fx);
            }
        }
        return;
    }

    // Generic non-title / non-intrinsic Avid AVX2 effect
    if !eff_id.is_empty() {
        *fx_counter += 1;
        let attrs = doc.parse_attr(tkfx.cpnt.attrs_ref).unwrap_or_default();
        let display_name = attrs
            .get("_EFFECT_PLUGIN_NAME")
            .and_then(AttrValue::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or(eff_id)
            .to_string();
        let category = if lower.contains("blur") {
            EffectCategory::Blur
        } else if lower.contains("color") || lower.contains("lut") {
            EffectCategory::Color
        } else if lower.contains("key") || lower.contains("matte") {
            EffectCategory::Keying
        } else if lower.contains("stab") {
            EffectCategory::Stabilization
        } else if lower.contains("warp") || lower.contains("resize") || lower.contains("pip") {
            EffectCategory::Transform
        } else {
            EffectCategory::Other
        };
        seg.effects.push(EffectInstance {
            id: format!("avid-fx-{}", *fx_counter),
            match_name: eff_id.to_string(),
            display_name,
            category,
            media_kind: if tkfx.cpnt.media_kind == 2 {
                TrackKind::Audio
            } else {
                TrackKind::Video
            },
            enabled: true,
            is_intrinsic: false,
            is_animated: false,
            parameters: Vec::new(),
            masks: Vec::new(),
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn parse_track_sequence(
    doc: &AObjDoc,
    components: &[u32],
    track_kind: TrackKind,
    seq_fps: Rational,
    seq_width: u32,
    seq_height: u32,
    master_to_asset: &HashMap<[u8; 8], MediaAsset>,
    clip_counter: &mut usize,
    fx_counter: &mut usize,
) -> (Vec<Clip>, Vec<Transition>) {
    let mut clips: Vec<Clip> = Vec::new();
    let mut transitions: Vec<Transition> = Vec::new();
    let mut cursor: i64 = 0;
    let mut pending_cut_point: i64 = 0;
    let fps_f64 = seq_fps.as_f64().max(1.0);

    for &comp_ref in components {
        let Some(obj) = doc.get(comp_ref) else {
            continue;
        };
        match &obj.class_id {
            b"FILL" => {
                if let Ok(fill) = parse_fill(&obj.body, doc.endian) {
                    let vis_len = (fill.length as i64).saturating_sub(pending_cut_point).max(0);
                    cursor = cursor.saturating_add(vis_len);
                    pending_cut_point = 0;
                }
            }
            b"TNFX" => {
                if let Ok(tnfx) = parse_tnfx(&obj.body, doc.endian) {
                    let length = tnfx.trkg.length as i64;
                    let cut_point = (tnfx.cut_point as i64).clamp(0, length);
                    let tail = (length - cut_point).max(0);

                    // Trim the preceding clip's outgoing handle back to the exact cut point!
                    let cut_frame = (cursor - tail).max(0);
                    if let Some(prev) = clips.last_mut()
                        && prev.end_frame == cursor
                        && prev.duration_frames() > tail
                    {
                        prev.end_frame = cut_frame;
                        prev.source_out_frame = (prev.source_out_frame - tail).max(prev.source_in_frame);
                    }
                    cursor = cut_frame;

                    if let Some(tr) = parse_transition(doc, &tnfx, cut_frame, track_kind) {
                        transitions.push(tr);
                    }
                    pending_cut_point = cut_point;
                }
            }
            b"SCLP" | b"TKFX" | b"PVOL" => {
                let Some(seg) = unwrap_segment(doc, comp_ref, fps_f64, fx_counter) else {
                    pending_cut_point = 0;
                    continue;
                };
                let trim_in = pending_cut_point.min(seg.length);
                let vis_len = seg.length.saturating_sub(trim_in).max(0);
                pending_cut_point = 0;
                if vis_len <= 0 {
                    continue;
                }

                let start_frame = cursor;
                let end_frame = cursor.saturating_add(vis_len);
                cursor = end_frame;

                *clip_counter += 1;

                if let Some(title) = seg.title {
                    // Shift title name nicely
                    let title_name = title
                        .text
                        .lines()
                        .next()
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| format!("Avid Title {}", *clip_counter));
                    clips.push(Clip {
                        id: format!("avid-clip-{}", *clip_counter),
                        name: title_name,
                        media_id: String::new(),
                        media_path: String::new(),
                        media_kind: MediaKind::Video,
                        source_kind: ClipSourceKind::Title,
                        start_frame,
                        end_frame,
                        source_in_frame: trim_in,
                        source_out_frame: trim_in + vis_len,
                        source_fps: seq_fps,
                        source_width: seq_width,
                        source_height: seq_height,
                        title_data: Some(title),
                        motion: MotionTransform::default(),
                        opacity: 100.0,
                        ..Default::default()
                    });
                    continue;
                }

                let Some(sclp) = seg.sclp else {
                    continue;
                };
                let asset = master_to_asset.get(&sclp.mob_id);
                let (media_id, clip_name, media_path, src_fps, src_w, src_h, media_kind) =
                    if let Some(a) = asset {
                        (
                            a.id.clone(),
                            a.name.clone(),
                            a.path.clone(),
                            a.frame_rate,
                            if a.width > 0 { a.width } else { seq_width },
                            if a.height > 0 { a.height } else { seq_height },
                            if track_kind == TrackKind::Audio {
                                MediaKind::Audio
                            } else {
                                a.media_kind
                            },
                        )
                    } else {
                        (
                            format!("avid-mob-{}", mob_id_hex(&sclp.mob_id)),
                            format!("Clip {}", *clip_counter),
                            String::new(),
                            seq_fps,
                            seq_width,
                            seq_height,
                            if track_kind == TrackKind::Audio {
                                MediaKind::Audio
                            } else {
                                MediaKind::Video
                            },
                        )
                    };

                let src_in = (sclp.start_time as i64).saturating_add(trim_in);
                let src_out = src_in.saturating_add(vis_len);

                // Shift clip-local volume keyframes and mask keyframes if incoming handle was trimmed by a transition
                let mut vol_kfs = seg.volume_keyframes;
                let mut effects = seg.effects;
                let mut lumetri_effects = seg.lumetri_effects;
                if trim_in > 0 {
                    let dt = trim_in as f64 / fps_f64;
                    if !vol_kfs.is_empty() {
                        vol_kfs.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
                        let has_at_dt = vol_kfs.iter().any(|k| (k.time_sec - dt).abs() < 1e-4);
                        let mut sampled_at_zero = None;
                        if !has_at_dt {
                            let prev_kf = vol_kfs.iter().rev().find(|k| k.time_sec < dt);
                            let next_kf = vol_kfs.iter().find(|k| k.time_sec > dt);
                            if let Some(p) = prev_kf {
                                let val = if let Some(n) = next_kf {
                                    let span = (n.time_sec - p.time_sec).max(1e-9);
                                    let t = ((dt - p.time_sec) / span).clamp(0.0, 1.0);
                                    p.value + (n.value - p.value) * t
                                } else {
                                    p.value
                                };
                                sampled_at_zero = Some(ScalarKeyframe {
                                    time_sec: 0.0,
                                    value: val,
                                    interpolation: Default::default(),
                                });
                            }
                        }
                        vol_kfs.retain(|k| k.time_sec >= dt - 1e-4);
                        for kf in &mut vol_kfs {
                            kf.time_sec = (kf.time_sec - dt).max(0.0);
                        }
                        if let Some(kf0) = sampled_at_zero {
                            vol_kfs.insert(0, kf0);
                        }
                        vol_kfs.dedup_by(|a, b| (a.time_sec - b.time_sec).abs() < 1e-4);
                    }

                    let shift_mask_kfs = |masks: &mut [nle_core::MaskLayer]| {
                        for mask in masks {
                            if mask.keyframes.is_empty() {
                                continue;
                            }
                            mask.keyframes.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
                            let has_at_dt = mask
                                .keyframes
                                .iter()
                                .any(|k| (k.time_sec - dt).abs() < 1e-4);
                            let mut carry = None;
                            if !has_at_dt
                                && let Some(prev) =
                                    mask.keyframes.iter().rev().find(|k| k.time_sec < dt)
                            {
                                let mut c = prev.clone();
                                c.time_sec = 0.0;
                                carry = Some(c);
                            }
                            mask.keyframes.retain(|k| k.time_sec >= dt - 1e-4);
                            for kf in &mut mask.keyframes {
                                kf.time_sec = (kf.time_sec - dt).max(0.0);
                            }
                            if let Some(kf0) = carry {
                                mask.keyframes.insert(0, kf0);
                            }
                            mask.keyframes
                                .dedup_by(|a, b| (a.time_sec - b.time_sec).abs() < 1e-4);
                        }
                    };
                    for fx in &mut effects {
                        shift_mask_kfs(&mut fx.masks);
                    }
                    for lum in &mut lumetri_effects {
                        shift_mask_kfs(&mut lum.masks);
                    }
                }

                clips.push(Clip {
                    id: format!("avid-clip-{}", *clip_counter),
                    name: clip_name,
                    media_id,
                    media_path,
                    media_kind,
                    source_kind: ClipSourceKind::Media,
                    start_frame,
                    end_frame,
                    source_in_frame: src_in,
                    source_out_frame: src_out,
                    source_fps: src_fps,
                    source_width: src_w,
                    source_height: src_h,
                    audio_channel: if track_kind == TrackKind::Audio {
                        (sclp.track_id as u32).max(1)
                    } else {
                        0
                    },
                    audio_source_channels: Vec::new(),
                    volume_db: seg.volume_db,
                    volume_keyframes: vol_kfs,
                    pan: seg.pan,
                    lumetri_effects,
                    effects,
                    motion: MotionTransform::default(),
                    opacity: 100.0,
                    ..Default::default()
                });
            }
            _ => {}
        }
    }

    (clips, transitions)
}

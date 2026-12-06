//! Local CapCut / JianyingPro project discovery and folder detection.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// Metadata for a locally discovered CapCut / JianyingPro draft project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapCutProjectEntry {
    pub id: String,
    pub name: String,
    pub draft_dir: PathBuf,
    pub draft_json_path: PathBuf,
    pub cover_path: Option<PathBuf>,
    /// Project duration in microseconds (from `root_meta_info.json` / `draft_meta_info.json`).
    pub duration_us: u64,
    /// Last-modified timestamp in microseconds since UNIX epoch (best-effort).
    pub modified_us: u64,
    /// Creation timestamp in microseconds since UNIX epoch (best-effort).
    pub created_us: u64,
    /// Canvas width when sniffed from `draft_info.json` header.
    pub width: Option<u32>,
    /// Canvas height when sniffed from `draft_info.json` header.
    pub height: Option<u32>,
    /// True if `draft_info.json` / `draft_content.json` does not begin with plain JSON `{`.
    pub is_encrypted: bool,
    /// Parent CapCut drafts root directory where this project was found.
    pub source_root: PathBuf,
}

/// Result of scanning default or custom local CapCut draft roots.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CapCutDiscoveryResult {
    pub searched_roots: Vec<PathBuf>,
    pub projects: Vec<CapCutProjectEntry>,
}

/// Filenames used by CapCut / JianyingPro desktop for the main timeline JSON.
/// macOS uses `draft_info.json`; Windows uses `draft_content.json` (and some builds write both).
pub const CAPCUT_DRAFT_JSON_FILENAMES: &[&str] = &["draft_info.json", "draft_content.json"];

/// Returns true if `path` is a CapCut draft JSON file (`draft_info.json` or `draft_content.json`).
pub fn is_capcut_draft_file(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    path.file_name()
        .and_then(|s| s.to_str())
        .is_some_and(|name| {
            CAPCUT_DRAFT_JSON_FILENAMES
                .iter()
                .any(|cand| name.eq_ignore_ascii_case(cand))
        })
}

fn cross_os_basename(raw: &str) -> Option<&str> {
    raw.trim()
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty() && *s != "." && *s != "..")
}

/// Resolve the primary CapCut timeline JSON file inside a project folder (or return `path` itself
/// if it already points at a CapCut draft JSON file).
pub fn resolve_capcut_draft_json(path: &Path) -> Option<PathBuf> {
    if is_capcut_draft_file(path) {
        return nle_core::local_media_probe_allowed(path).then(|| path.to_path_buf());
    }
    if !path.is_dir() {
        return None;
    }
    for name in CAPCUT_DRAFT_JSON_FILENAMES {
        let candidate = path.join(name);
        if candidate.is_file() && nle_core::local_media_probe_allowed(&candidate) {
            return Some(candidate);
        }
    }
    None
}

/// Returns true if `path` is a CapCut project draft directory containing `draft_info.json`
/// or `draft_content.json`.
pub fn is_capcut_project_dir(path: &Path) -> bool {
    path.is_dir() && resolve_capcut_draft_json(path).is_some()
}

/// Returns true if `path` looks like a CapCut projects root directory (e.g. `com.lveditor.draft`)
/// containing `root_meta_info.json` or child draft folders.
pub fn is_capcut_draft_root(path: &Path) -> bool {
    if !path.is_dir() {
        return false;
    }
    if path.join("root_meta_info.json").is_file() {
        return true;
    }
    if let Ok(entries) = std::fs::read_dir(path) {
        for entry in entries.flatten().take(32) {
            let p = entry.path();
            if p.is_dir() && is_capcut_project_dir(&p) {
                return true;
            }
        }
    }
    false
}

/// Standard OS locations where CapCut / JianyingPro desktop stores local project drafts.
pub fn default_capcut_draft_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();

    #[cfg(target_os = "macos")]
    {
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            // Direct download CapCut desktop for macOS
            roots.push(home.join("Movies/CapCut/User Data/Projects/com.lveditor.draft"));
            // Mac App Store sandboxed CapCut container
            roots.push(home.join(
                "Library/Containers/com.lemon.lvoverseas/Data/Movies/CapCut/User Data/Projects/com.lveditor.draft",
            ));
            // JianyingPro (Chinese edition, identical draft format)
            roots.push(home.join("Movies/JianyingPro/User Data/Projects/com.lveditor.draft"));
            roots.push(home.join(
                "Library/Containers/com.lemon.lvpro/Data/Movies/JianyingPro/User Data/Projects/com.lveditor.draft",
            ));
        }
    }

    #[cfg(target_os = "windows")]
    {
        if let Some(local_app_data) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
            roots.push(local_app_data.join(r"CapCut\User Data\Projects\com.lveditor.draft"));
            roots.push(local_app_data.join(r"JianyingPro\User Data\Projects\com.lveditor.draft"));
        }
        if let Some(user_profile) = std::env::var_os("USERPROFILE").map(PathBuf::from) {
            let fallback =
                user_profile.join(r"AppData\Local\CapCut\User Data\Projects\com.lveditor.draft");
            if !roots.contains(&fallback) {
                roots.push(fallback);
            }
        }
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            roots.push(home.join("Movies/CapCut/User Data/Projects/com.lveditor.draft"));
            roots.push(home.join(".local/share/CapCut/User Data/Projects/com.lveditor.draft"));
        }
    }

    roots
}

/// Discover local CapCut projects across all standard OS draft directories.
pub fn discover_local_capcut_projects() -> CapCutDiscoveryResult {
    let searched_roots = default_capcut_draft_roots();
    let mut projects = Vec::new();
    let mut seen_dirs: HashSet<PathBuf> = HashSet::new();

    for root in &searched_roots {
        if !root.is_dir() {
            continue;
        }
        for entry in discover_capcut_projects_in_root(root) {
            let key = std::fs::canonicalize(&entry.draft_dir)
                .unwrap_or_else(|_| entry.draft_dir.clone());
            if seen_dirs.insert(key) {
                projects.push(entry);
            }
        }
    }

    sort_projects_desc(&mut projects);
    CapCutDiscoveryResult {
        searched_roots,
        projects,
    }
}

/// Discover CapCut projects inside a specific drafts root folder (such as `com.lveditor.draft`,
/// a CapCut `User Data` / `Projects` folder, or a single draft project folder).
pub fn discover_capcut_projects_in_root(root: &Path) -> Vec<CapCutProjectEntry> {
    if !root.is_dir() {
        return Vec::new();
    }

    // If the user pointed at `User Data` or `Projects`, descend at most one step to `com.lveditor.draft`
    // without unbounded recursion (guards against symlink cycles like `com.lveditor.draft -> .`).
    let effective_root_owned: PathBuf;
    let root = {
        let nested_draft_root = root.join("Projects").join("com.lveditor.draft");
        let direct_draft_root = root.join("com.lveditor.draft");
        if nested_draft_root.is_dir() {
            effective_root_owned = nested_draft_root;
            effective_root_owned.as_path()
        } else if direct_draft_root.is_dir() {
            effective_root_owned = direct_draft_root;
            effective_root_owned.as_path()
        } else {
            root
        }
    };

    // If the user picked a single CapCut project folder directly, return just that project.
    if is_capcut_project_dir(root) {
        let parent = root
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(root);
        return inspect_capcut_project_dir(root, Some(parent), None)
            .into_iter()
            .collect();
    }

    let canon_root = std::fs::canonicalize(root).ok();

    let mut projects = Vec::new();
    let mut seen_dirs: HashSet<PathBuf> = HashSet::new();

    // 1. Read `root_meta_info.json` if available (fast index with display names, durations, and timestamps).
    let root_meta_path = root.join("root_meta_info.json");
    if root_meta_path.is_file()
        && let Ok(raw) = crate::read_file_string_bounded(&root_meta_path, "CapCut root_meta_info")
        && let Ok(val) = serde_json::from_str::<Value>(&raw)
        && let Some(store) = val.get("all_draft_store").and_then(Value::as_array)
    {
        for item in store {
            let fold_path_raw = item
                .get("draft_fold_path")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty());
            // Resolve either the recorded path (if it stays inside `root`) or `<root>/<folder_name>` (for relocated copies).
            let candidate_dir = fold_path_raw.and_then(|raw| {
                let is_inside_root = |p: &Path| -> bool {
                    if !p.is_dir() {
                        return false;
                    }
                    match (&canon_root, std::fs::canonicalize(p).ok()) {
                        (Some(cr), Some(cp)) => cp.starts_with(cr),
                        _ => false,
                    }
                };
                let direct = PathBuf::from(raw);
                if is_inside_root(&direct) {
                    Some(direct)
                } else {
                    cross_os_basename(raw)
                        .map(|n| root.join(n))
                        .filter(|local| is_inside_root(local))
                }
            });
            let Some(draft_dir) = candidate_dir else {
                continue;
            };
            let key = std::fs::canonicalize(&draft_dir).unwrap_or_else(|_| draft_dir.clone());
            // Always record `seen_dirs` BEFORE filtering invisible/removed drafts so Pass 2
            // directory scanning does not re-surface deleted or hidden drafts still on disk.
            if !seen_dirs.insert(key) {
                continue;
            }
            if item
                .get("draft_is_invisible")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            {
                continue;
            }
            if item
                .get("tm_draft_removed")
                .and_then(Value::as_u64)
                .unwrap_or(0)
                > 0
            {
                continue;
            }
            if let Some(entry) = inspect_capcut_project_dir(&draft_dir, Some(root), Some(item)) {
                projects.push(entry);
            }
        }
    }

    // 2. Also scan immediate subdirectories so unlisted or copied draft folders are always found.
    if let Ok(entries) = std::fs::read_dir(root) {
        for dir_entry in entries.flatten() {
            let Ok(ft) = dir_entry.file_type() else {
                continue;
            };
            if !ft.is_dir() {
                continue;
            }
            let name = dir_entry.file_name();
            if name.to_str().is_some_and(|s| s.starts_with('.')) {
                continue;
            }
            let draft_dir = dir_entry.path();
            if !is_capcut_project_dir(&draft_dir) {
                continue;
            }
            let key = std::fs::canonicalize(&draft_dir).unwrap_or_else(|_| draft_dir.clone());
            if !seen_dirs.insert(key) {
                continue;
            }
            if let Some(entry) = inspect_capcut_project_dir(&draft_dir, Some(root), None) {
                projects.push(entry);
            }
        }
    }

    sort_projects_desc(&mut projects);
    projects
}

/// Inspect a single CapCut project directory and build a lightweight [`CapCutProjectEntry`].
pub fn inspect_capcut_project_dir(
    draft_dir: &Path,
    source_root: Option<&Path>,
    root_meta_item: Option<&Value>,
) -> Option<CapCutProjectEntry> {
    let draft_json_path = resolve_capcut_draft_json(draft_dir)?;
    let folder_name = draft_dir
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("CapCut Project")
        .to_string();

    // Parse `draft_meta_info.json` if present (small file, typically < 100 KB).
    let meta_val: Option<Value> = {
        let meta_path = draft_dir.join("draft_meta_info.json");
        if meta_path.is_file() {
            crate::read_file_string_bounded(&meta_path, "CapCut draft_meta_info")
                .ok()
                .and_then(|s| serde_json::from_str(&s).ok())
        } else {
            None
        }
    };

    let pick_str = |key: &str| -> Option<String> {
        root_meta_item
            .and_then(|v| v.get(key))
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                meta_val
                    .as_ref()
                    .and_then(|v| v.get(key))
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
            })
            .map(ToString::to_string)
    };
    let pick_u64 = |key: &str| -> u64 {
        root_meta_item
            .and_then(|v| v.get(key))
            .and_then(Value::as_u64)
            .filter(|&n| n > 0)
            .or_else(|| {
                meta_val
                    .as_ref()
                    .and_then(|v| v.get(key))
                    .and_then(Value::as_u64)
                    .filter(|&n| n > 0)
            })
            .unwrap_or(0)
    };

    let id = pick_str("draft_id").unwrap_or_else(|| folder_name.clone());
    let name = pick_str("draft_name").unwrap_or_else(|| folder_name.clone());
    let duration_us = pick_u64("tm_duration");
    let created_us = pick_u64("tm_draft_create");
    let mut modified_us = pick_u64("tm_draft_modified");
    if modified_us == 0
        && let Ok(md) = std::fs::metadata(&draft_json_path)
        && let Ok(st) = md.modified()
        && let Ok(dur) = st.duration_since(UNIX_EPOCH)
    {
        modified_us = dur.as_micros() as u64;
    }

    // Resolve cover thumbnail if present inside the draft folder (contained within `draft_dir`).
    let canon_draft_dir = std::fs::canonicalize(draft_dir).ok();
    let is_cover_inside_draft = |p: &Path| -> bool {
        if !p.is_file() {
            return false;
        }
        match (&canon_draft_dir, std::fs::canonicalize(p).ok()) {
            (Some(cd), Some(cp)) => cp.starts_with(cd),
            _ => false,
        }
    };
    let cover_path = pick_str("draft_cover")
        .and_then(|raw| {
            let p = PathBuf::from(&raw);
            if is_cover_inside_draft(&p) {
                Some(p)
            } else {
                cross_os_basename(&raw)
                    .map(|n| draft_dir.join(n))
                    .filter(|local| is_cover_inside_draft(local))
            }
        })
        .or_else(|| {
            let default_cover = draft_dir.join("draft_cover.jpg");
            is_cover_inside_draft(&default_cover).then_some(default_cover)
        });

    let (is_encrypted, width, height) = sniff_draft_json_header(&draft_json_path);

    Some(CapCutProjectEntry {
        id,
        name,
        draft_dir: draft_dir.to_path_buf(),
        draft_json_path,
        cover_path,
        duration_us,
        modified_us,
        created_us,
        width,
        height,
        is_encrypted,
        source_root: source_root
            .map(Path::to_path_buf)
            .unwrap_or_else(|| {
                draft_dir
                    .parent()
                    .filter(|p| !p.as_os_str().is_empty())
                    .unwrap_or(draft_dir)
                    .to_path_buf()
            }),
    })
}

/// Sniff the first few KB of `draft_info.json` / `draft_content.json` to detect
/// whether it is plain JSON (starts with `{`) or encrypted, and opportunistically extract
/// `canvas_config.width` / `canvas_config.height` without parsing the full multi-MB JSON.
fn sniff_draft_json_header(path: &Path) -> (bool, Option<u32>, Option<u32>) {
    let Ok(mut f) = std::fs::File::open(path) else {
        return (true, None, None);
    };
    let mut buf = [0u8; 4096];
    let mut total = 0usize;
    while total < buf.len() {
        match f.read(&mut buf[total..]) {
            Ok(0) => break,
            Ok(n) => total += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return (true, None, None),
        }
    }
    let slice = &buf[..total];
    // Strip optional UTF-8 BOM and leading ASCII whitespace.
    let stripped = slice.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(slice);
    let first_non_ws = stripped.iter().copied().find(|b| !b.is_ascii_whitespace());
    if first_non_ws != Some(b'{') {
        return (true, None, None);
    }

    let head = String::from_utf8_lossy(stripped);
    let (width, height) = if let Some(idx) = head.find("\"canvas_config\"") {
        let sub = &head[idx..];
        if let (Some(l), Some(r)) = (sub.find('{'), sub.find('}'))
            && r > l
            && let Ok(obj) = serde_json::from_str::<Value>(&sub[l..=r])
        {
            (
                obj.get("width")
                    .and_then(Value::as_u64)
                    .and_then(|v| u32::try_from(v).ok())
                    .filter(|&v| v > 0),
                obj.get("height")
                    .and_then(Value::as_u64)
                    .and_then(|v| u32::try_from(v).ok())
                    .filter(|&v| v > 0),
            )
        } else {
            (None, None)
        }
    } else {
        (None, None)
    };

    (false, width, height)
}

fn sort_projects_desc(projects: &mut [CapCutProjectEntry]) {
    projects.sort_by(|a, b| {
        b.modified_us
            .cmp(&a.modified_us)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
}

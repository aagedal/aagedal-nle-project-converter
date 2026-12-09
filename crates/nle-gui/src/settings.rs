use gpui_kit::Global;
use nle_core::{FcpNoteMapping, NleFormat};
use nle_effects::CustomMappingRule;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Application appearance preference.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppAppearance {
    #[default]
    System,
    Light,
    Dark,
}

impl AppAppearance {
    pub const ALL: &'static [(Self, &'static str)] = &[
        (Self::System, "System"),
        (Self::Light, "Light"),
        (Self::Dark, "Dark"),
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Light => "Light",
            Self::Dark => "Dark",
        }
    }

    pub const fn next(self) -> Self {
        match self {
            Self::System => Self::Light,
            Self::Light => Self::Dark,
            Self::Dark => Self::System,
        }
    }
}

/// Default policy applied to detected effects when opening a project.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DefaultEffectPolicy {
    #[default]
    Recommended,
    MarkerOnly,
    SkipAll,
}

impl DefaultEffectPolicy {
    pub const ALL: &'static [(Self, &'static str)] = &[
        (
            Self::Recommended,
            "Recommended (Auto-Convert + Suggested Equivalents)",
        ),
        (Self::MarkerOnly, "Drop Effects + Place Review Markers"),
        (Self::SkipAll, "Skip All Non-Native Effects"),
    ];
}

pub const MAX_RECENT_PROJECTS: usize = 6;

/// Persistent user settings for Aagedal NLE Project Converter.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    #[serde(default)]
    pub appearance: AppAppearance,
    pub default_target_format: NleFormat,
    pub default_effect_policy: DefaultEffectPolicy,
    pub auto_reveal_output: bool,
    pub show_shortcut_hints: bool,
    pub remember_last_directory: bool,
    pub last_directory: Option<String>,
    pub recent_projects: Vec<String>,

    // Default conversion options applied to new sessions / projects
    pub default_include_bins: bool,
    pub default_include_unused_media: bool,
    pub default_include_markers: bool,
    pub default_include_clip_colors: bool,
    pub default_include_lumetri: bool,
    pub default_inject_fx_markers: bool,
    pub default_flatten_nested: bool,
    pub default_extract_bundle_media: bool,
    #[serde(default)]
    pub default_fcp_note_mapping: FcpNoteMapping,

    // Default media path relinker rules
    pub auto_fill_relink: bool,
    pub default_relink_from: String,
    pub default_relink_to: String,

    // Persistent default effect & transition mappings (e.g. Premiere Whip -> Resolve Push)
    #[serde(default)]
    pub custom_mapping_rules: Vec<CustomMappingRule>,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            appearance: AppAppearance::System,
            default_target_format: NleFormat::DaVinciResolve,
            default_effect_policy: DefaultEffectPolicy::Recommended,
            auto_reveal_output: false,
            show_shortcut_hints: true,
            remember_last_directory: true,
            last_directory: None,
            recent_projects: Vec::new(),
            default_include_bins: true,
            default_include_unused_media: true,
            default_include_markers: true,
            default_include_clip_colors: true,
            default_include_lumetri: true,
            default_inject_fx_markers: true,
            default_flatten_nested: false,
            default_extract_bundle_media: true,
            default_fcp_note_mapping: FcpNoteMapping::Description,
            auto_fill_relink: true,
            default_relink_from: String::new(),
            default_relink_to: String::new(),
            custom_mapping_rules: Vec::new(),
        }
    }
}

impl AppSettings {
    pub fn settings_path() -> Option<PathBuf> {
        dirs::config_dir().map(|dir| dir.join("aagedal-nle-converter").join("settings.json"))
    }

    pub fn load() -> Self {
        Self::settings_path()
            .and_then(|p| Self::load_from_path(&p).ok())
            .unwrap_or_default()
    }

    pub fn load_from_path(path: &Path) -> Result<Self, String> {
        let raw = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        let mut settings = serde_json::from_str::<Self>(&raw).map_err(|e| e.to_string())?;
        // Clamp default_target_format to supported writable output formats
        if matches!(
            settings.default_target_format,
            NleFormat::AvidMediaComposer | NleFormat::CapCut
        ) {
            settings.default_target_format = NleFormat::DaVinciResolve;
        }
        Ok(settings)
    }

    pub fn save_to_path(&self, path: &Path) -> Result<(), String> {
        let json = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        nle_core::atomic_write_bytes(path, &json).map_err(|e| e.to_string())
    }

    /// Return the configured last directory without touching the filesystem on the UI thread.
    /// Callers should validate `.is_dir()` on a background thread before passing to file dialogs.
    pub fn last_dir_path(&self) -> Option<PathBuf> {
        if !self.remember_last_directory {
            return None;
        }
        self.last_directory
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
    }

    pub fn record_recent_project(&mut self, path: &Path) -> bool {
        let path_str = path.to_string_lossy().into_owned();
        if path_str.trim().is_empty() {
            return false;
        }
        if self.recent_projects.first().map(String::as_str) == Some(path_str.as_str()) {
            return false;
        }
        self.recent_projects.retain(|p| p != &path_str);
        self.recent_projects.insert(0, path_str);
        self.recent_projects.truncate(MAX_RECENT_PROJECTS);
        true
    }

    /// Add or replace a persistent default mapping rule for the same
    /// `(source_nle, target_nle, is_transition, source_pattern)`.
    pub fn upsert_custom_mapping_rule(&mut self, rule: CustomMappingRule) {
        let pat_lower = rule.source_pattern.trim().to_ascii_lowercase();
        if pat_lower.is_empty() {
            return;
        }
        if let Some(existing) = self.custom_mapping_rules.iter_mut().find(|r| {
            r.source_nle == rule.source_nle
                && r.target_nle == rule.target_nle
                && r.is_transition == rule.is_transition
                && r.source_pattern.trim().eq_ignore_ascii_case(&pat_lower)
        }) {
            *existing = rule;
        } else {
            self.custom_mapping_rules.push(rule);
        }
    }

    pub fn remove_custom_mapping_rule(&mut self, rule_id: &str) {
        self.custom_mapping_rules.retain(|r| r.id != rule_id);
    }
}

/// GPUI Global wrapper around `AppSettings`.
pub struct AppSettingsGlobal(pub AppSettings);

impl Global for AppSettingsGlobal {}

/// Coalesced, serialized persistence queue for `settings.json`.
///
/// Calling [`enqueue_settings_save`] on the UI thread immediately stores the latest snapshot;
/// background workers call [`flush_queued_settings_save`], which acquires a dedicated I/O mutex
/// and writes only the newest queued snapshot. Out-of-order background tasks can never overwrite
/// newer settings with a stale snapshot or race on `std::fs::rename`.
static PENDING_SETTINGS_SAVE: std::sync::Mutex<Option<AppSettings>> = std::sync::Mutex::new(None);
static SETTINGS_SAVE_IO_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Enqueue `snapshot` as the newest settings state to persist to disk.
pub fn enqueue_settings_save(snapshot: AppSettings) {
    let mut pending = PENDING_SETTINGS_SAVE
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    *pending = Some(snapshot);
}

/// Flush the latest enqueued settings snapshot to the default settings path, serialized against
/// any other concurrent flush calls.
pub fn flush_queued_settings_save() -> Result<(), String> {
    let path = AppSettings::settings_path()
        .ok_or_else(|| "Could not resolve settings directory".to_string())?;
    flush_queued_settings_save_to_path(&path)
}

fn flush_queued_settings_save_to_path(path: &Path) -> Result<(), String> {
    let _io_guard = SETTINGS_SAVE_IO_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    loop {
        let next = {
            let mut pending = PENDING_SETTINGS_SAVE
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            pending.take()
        };
        let Some(snapshot) = next else {
            return Ok(());
        };
        snapshot.save_to_path(path)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_roundtrip_on_disk() {
        let dir = std::env::temp_dir().join("aagedal_nle_settings_test");
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("nested").join("settings.json");

        let s = AppSettings {
            appearance: AppAppearance::Light,
            default_target_format: NleFormat::PremierePro,
            default_effect_policy: DefaultEffectPolicy::MarkerOnly,
            auto_reveal_output: true,
            show_shortcut_hints: false,
            default_flatten_nested: true,
            default_relink_from: "D:\\Media".to_string(),
            default_relink_to: "/Volumes/RAID/Media".to_string(),
            last_directory: Some("/tmp".to_string()),
            ..Default::default()
        };

        s.save_to_path(&path).expect("save settings");
        let loaded = AppSettings::load_from_path(&path).expect("load settings");
        assert_eq!(loaded, s);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn partial_json_falls_back_to_defaults() {
        let partial = r#"{"auto_reveal_output": true}"#;
        let parsed: AppSettings = serde_json::from_str(partial).expect("parse partial json");
        assert!(parsed.auto_reveal_output);
        assert_eq!(parsed.appearance, AppAppearance::System);
        assert_eq!(parsed.default_target_format, NleFormat::DaVinciResolve);
        assert!(parsed.default_include_bins);
        assert!(parsed.show_shortcut_hints);
        assert!(parsed.default_extract_bundle_media);
        assert!(parsed.recent_projects.is_empty());
    }

    #[test]
    fn recent_projects_deduplicates_and_caps_at_max() {
        let mut s = AppSettings::default();
        for i in 0..8 {
            assert!(s.record_recent_project(Path::new(&format!("/tmp/proj_{i}.prproj"))));
        }
        assert_eq!(s.recent_projects.len(), MAX_RECENT_PROJECTS);
        assert_eq!(s.recent_projects[0], "/tmp/proj_7.prproj");

        // Re-recording the most recent entry is a no-op
        assert!(!s.record_recent_project(Path::new("/tmp/proj_7.prproj")));

        // Re-recording an older entry promotes it to the front without duplicates
        assert!(s.record_recent_project(Path::new("/tmp/proj_3.prproj")));
        assert_eq!(s.recent_projects.len(), MAX_RECENT_PROJECTS);
        assert_eq!(s.recent_projects[0], "/tmp/proj_3.prproj");
        assert_eq!(
            s.recent_projects
                .iter()
                .filter(|p| p.as_str() == "/tmp/proj_3.prproj")
                .count(),
            1
        );
    }

    #[test]
    fn coalesced_settings_save_never_overwrites_newer_snapshot_with_older_one() {
        let dir = std::env::temp_dir().join(format!(
            "aagedal_nle_coalesced_settings_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("settings.json");

        // Simulate back-to-back UI mutations (e.g. remember_directory followed by record_recent_project)
        let s1 = AppSettings {
            last_directory: Some("/Volumes/ShootA".into()),
            ..Default::default()
        };
        let mut s2 = s1.clone();
        s2.record_recent_project(Path::new("/Volumes/ShootA/Ep01.drp"));

        enqueue_settings_save(s1);
        enqueue_settings_save(s2.clone());

        // Even if multiple background workers flush concurrently, disk must end up with `s2`!
        let p1 = path.clone();
        let p2 = path.clone();
        let t1 = std::thread::spawn(move || flush_queued_settings_save_to_path(&p1));
        let t2 = std::thread::spawn(move || flush_queued_settings_save_to_path(&p2));
        t1.join().unwrap().unwrap();
        t2.join().unwrap().unwrap();

        let loaded = AppSettings::load_from_path(&path).unwrap();
        assert_eq!(loaded, s2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn custom_mapping_rules_upsert_remove_and_roundtrip() {
        use nle_effects::MappingAction;

        let dir = std::env::temp_dir().join(format!(
            "aagedal_nle_custom_rules_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("settings.json");

        let mut s = AppSettings::default();
        s.upsert_custom_mapping_rule(CustomMappingRule {
            id: "r1".into(),
            source_nle: NleFormat::PremierePro,
            target_nle: NleFormat::DaVinciResolve,
            is_transition: true,
            source_pattern: "Whip".into(),
            action: MappingAction::MapToEquivalent {
                target_effect_id: "Push".into(),
                target_display_name: "Push (Enable Motion Blur)".into(),
                add_review_marker: true,
            },
            note: "Enable Motion Blur".into(),
        });
        // Upserting same pattern (case-insensitive) replaces in place instead of duplicating
        s.upsert_custom_mapping_rule(CustomMappingRule {
            id: "r2".into(),
            source_nle: NleFormat::PremierePro,
            target_nle: NleFormat::DaVinciResolve,
            is_transition: true,
            source_pattern: "whip".into(),
            action: MappingAction::MapToEquivalent {
                target_effect_id: "Push".into(),
                target_display_name: "Push (Motion Blur 0.6)".into(),
                add_review_marker: true,
            },
            note: "Motion Blur 0.6".into(),
        });
        assert_eq!(s.custom_mapping_rules.len(), 1);
        assert_eq!(s.custom_mapping_rules[0].id, "r2");

        s.save_to_path(&path).unwrap();
        let loaded = AppSettings::load_from_path(&path).unwrap();
        assert_eq!(loaded.custom_mapping_rules, s.custom_mapping_rules);

        s.remove_custom_mapping_rule("r2");
        assert!(s.custom_mapping_rules.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

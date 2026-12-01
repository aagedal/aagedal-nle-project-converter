pub mod catalog;
pub mod mapper;
pub mod plugins;

pub use catalog::{
    EffectRule, MappingFidelity, TargetEffectOption, builtin_effect_catalog,
    builtin_effect_catalog_ref, find_catalog_rule,
};
pub use mapper::{
    DetectedEffectGroup, EffectApplicationSummary, EffectMappingPlan, EffectMappingPreset,
    MappingAction, UserEffectDecisions, analyze_project_effects,
    analyze_project_effects_with_plugins, apply_effect_decisions,
};
pub use plugins::{
    CrossNlePluginSummary, InstalledPlugin, InstalledPluginRegistry, PluginFormat,
    normalize_plugin_name,
};

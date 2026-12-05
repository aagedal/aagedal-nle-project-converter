pub mod catalog;
pub mod mapper;
pub mod plugins;

pub use catalog::{
    EffectRule, KnownNleItem, MappingFidelity, TargetEffectOption, builtin_effect_catalog,
    builtin_effect_catalog_ref, find_catalog_rule, find_catalog_rule_for_conversion,
    find_catalog_rule_for_source_and_kind, known_items_for_nle,
};
pub use mapper::{
    CustomMappingRule, DetectedEffectGroup, EffectApplicationSummary, EffectMappingPlan,
    EffectMappingPreset, MappingAction, UserEffectDecisions, analyze_project_effects,
    analyze_project_effects_with_plugins, apply_custom_mapping_rules, apply_effect_decisions,
};
pub use plugins::{
    CrossNlePluginSummary, InstalledPlugin, InstalledPluginRegistry, PluginFormat,
    normalize_plugin_name,
};

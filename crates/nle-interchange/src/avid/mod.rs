//! Pure-Rust Avid Media Composer (`.avp` / `.avb` / project folder) reader.
//!
//! Decodes Avid `DomainDJBO` / `AObjDoc` binary project & bin files directly without
//! Media Composer or AAF exports, extracting:
//! - Project & bin hierarchy (`.avp`, `Settings.xml`, nested `.avb` bins)
//! - Full `MasterMob → FileMob → ImportMob` media paths, interlaced/progressive raster sizes,
//!   source timecodes, and multi-channel audio metadata
//! - Multi-track video & individually trimmed mono audio tracks (`A1..AN`, exact `audio_channel` mapping)
//! - Video & audio transitions (`EFF2_BLEND_DISSOLVE`, `BLEND_AUDIO_DISSOLVE`, wipes/dips) with
//!   frame-accurate cut-point handle trimming
//! - Audio clip gain, pan (`PVOL`), and volume automation keyframes (`CTRL`)
//! - Avid Titler+ titles (`AVUP` `AvidAVX1003000000` database + `_TTEXT` UTF-8 fallback)
//! - Avid Paint / Blur Effect masks (`BZFX` Bezier / Ellipse / Quad) and 2D tracker curves
//!   (`TKMN` / `TKPA` / `TKDA` / `PRCL`, including negative pre-trim frame offsets)
//! - Avid Color Correction (`EFF2_RGB_COLOR_CORRECTION`) primary grades

pub mod aobj;
pub mod effects;
pub mod reader;

pub use reader::{
    AvidReader, is_avid_project_dir, parse_avb_bytes, read_avid_bin_file, read_avid_project,
};

#[cfg(test)]
mod tests;

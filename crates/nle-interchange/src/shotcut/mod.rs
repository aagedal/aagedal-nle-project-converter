pub mod reader;
pub mod writer;

pub use reader::{ShotcutReader, is_shotcut_mlt_str, parse_shotcut_str, read_shotcut_file};
pub use writer::{ShotcutWriter, encode_shotcut_str, write_shotcut_file};

#[cfg(test)]
mod tests;

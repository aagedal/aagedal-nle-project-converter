pub mod cfb;
pub mod codec;
pub mod reader;
pub mod writer;

pub use reader::{AafReader, parse_aaf_bytes, read_aaf_file};
pub use writer::{AafWriter, write_aaf_file};

#[cfg(test)]
mod tests;

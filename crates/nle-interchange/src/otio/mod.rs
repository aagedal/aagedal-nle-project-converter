pub mod reader;
pub mod writer;

pub use reader::{OtioReader, extract_otioz_media, parse_otio_str, read_otio_file};
pub use writer::{OtioWriter, write_otio_file};

#[cfg(test)]
mod tests;

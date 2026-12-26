pub mod audio;
pub mod color;
pub mod reader;
pub mod time;
pub mod writer;

pub use reader::{FcpXmlReader, parse_fcpxml_str, read_fcpxml_file};
pub use writer::{FcpXmlWriter, write_fcpxml_file};

#[cfg(test)]
mod tests;

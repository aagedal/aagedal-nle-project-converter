pub mod reader;
pub mod schema;
pub mod writer;

pub use reader::{FilmCraftReader, parse_filmcraft_str, read_filmcraft_file};
pub use schema::{FILMCRAFT_FORMAT_ID, FILMCRAFT_SCHEMA_VERSION};
pub use writer::{FilmCraftWriter, encode_filmcraft_str, write_filmcraft_file};

#[cfg(test)]
mod tests;

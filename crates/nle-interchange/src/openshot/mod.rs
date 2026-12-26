pub mod reader;
pub mod schema;
pub mod writer;

pub use reader::{OpenShotReader, parse_openshot_str, read_openshot_file};
pub use schema::{LIBOPENSHOT_VERSION, OPENSHOT_QT_VERSION};
pub use writer::{OpenShotWriter, encode_openshot_str, write_openshot_file};

#[cfg(test)]
mod tests;

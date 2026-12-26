pub mod audio;
pub mod binary;
pub mod grade;
pub mod reader;
pub mod state;
pub mod timemap;
pub mod titles;
pub mod windows;
pub mod writer;

pub use reader::{ResolveReader, read_drp_file};
pub use writer::{ResolveWriter, write_drp_file};

#[cfg(test)]
mod tests;

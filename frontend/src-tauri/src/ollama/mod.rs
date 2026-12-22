#[expect(clippy::module_inception, reason = "keep the upstream public module path")]
pub mod ollama;
pub mod commands;
pub mod metadata;

pub use ollama::*;
// Don't re-export commands to avoid conflicts - lib.rs will import directly

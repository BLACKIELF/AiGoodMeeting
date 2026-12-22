#[expect(clippy::module_inception, reason = "keep the upstream public module path")]
pub mod analytics;
pub mod commands;

pub use analytics::*;
// Don't re-export commands to avoid conflicts - lib.rs will import directly

#[expect(clippy::module_inception, reason = "keep the upstream public module path")]
pub mod api;
pub mod commands;

pub use api::*;
// Don't re-export commands to avoid conflicts - lib.rs will import directly

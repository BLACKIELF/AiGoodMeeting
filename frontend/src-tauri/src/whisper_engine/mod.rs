#[expect(clippy::module_inception, reason = "keep the upstream public module path")]
pub mod whisper_engine;
pub mod acceleration;
mod decode;
pub(crate) const CHINESE_PROMPT: &str = "以下是普通话会议记录，使用简体中文和准确标点。";
pub mod commands;
pub mod system_monitor;
pub mod parallel_processor;
pub mod parallel_commands;
// pub mod stderr_suppressor;

pub use whisper_engine::*;
pub use acceleration::*;
pub use commands::*;
pub use system_monitor::*;
pub use parallel_processor::*;
pub use parallel_commands::*;
// pub use stderr_suppressor::*;

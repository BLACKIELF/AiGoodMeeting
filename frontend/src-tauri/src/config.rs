//! Application configuration constants
//!
//! Centralized definitions for default models and settings.
//! Used across database initialization, import, and retranscription.

/// Default Whisper model for transcription when no preference is configured.
/// This is the recommended balance of accuracy and speed.
pub const DEFAULT_WHISPER_MODEL: &str = "large-v3-turbo";

/// Default Parakeet model for transcription when no preference is configured.
/// This is the quantized version optimized for speed.
pub const DEFAULT_PARAKEET_MODEL: &str = "parakeet-tdt-0.6b-v3-int8";

/// Whisper model catalog with metadata for all supported models.
/// Used by both WhisperEngine::discover_models() and discover_models_standalone().
///
/// Format: (name, filename, size_mb, accuracy, speed, description)
pub const WHISPER_MODEL_CATALOG: &[(&str, &str, u32, &str, &str, &str)] = &[
    // Standard f16 models (full precision)
    ("tiny", "ggml-tiny.bin", 74, "Decent", "Very Fast", "Fastest processing, good for real-time use"),
    ("base", "ggml-base.bin", 142, "Good", "Fast", "Good balance of speed and accuracy"),
    ("small", "ggml-small.bin", 466, "Good", "Medium", "Better accuracy, moderate speed"),
    ("medium", "ggml-medium.bin", 1463, "High", "Slow", "High accuracy for professional use"),
    ("large-v3-turbo", "ggml-large-v3-turbo.bin", 1549, "High", "Medium", "Best accuracy with improved speed"),
    ("large-v3", "ggml-large-v3.bin", 2951, "High", "Slow", "Most Accurate, latest large model"),

    // Q5_1 quantized models (balanced speed/accuracy, slightly better quality than Q5_0)
    ("tiny-q5_1", "ggml-tiny-q5_1.bin", 31, "Decent", "Very Fast", "Quantized tiny model, ~50% faster processing"),
    ("base-q5_1", "ggml-base-q5_1.bin", 57, "Good", "Fast", "Quantized base model, good speed/accuracy balance"),
    ("small-q5_1", "ggml-small-q5_1.bin", 181, "Good", "Fast", "Quantized small model, faster than f16 version"),

    // Q5_0 quantized models (balanced speed/accuracy)
    ("medium-q5_0", "ggml-medium-q5_0.bin", 514, "High", "Medium", "Quantized medium model, professional quality"),
    ("large-v3-turbo-q5_0", "ggml-large-v3-turbo-q5_0.bin", 547, "High", "Medium", "Quantized large model, best balance"),
    ("large-v3-q5_0", "ggml-large-v3-q5_0.bin", 1031, "High", "Slow", "Quantized large model, high accuracy"),
];

/// This edition ships a zh-CN UI. Prefer a usable local multilingual model,
/// including quantized variants, before suggesting a download.
pub(crate) fn default_transcript_config() -> crate::api::TranscriptConfig {
    let dir = crate::whisper_engine::commands::get_models_directory();
    crate::api::TranscriptConfig {
        provider: "localWhisper".into(),
        model: preferred_whisper(dir.as_deref()).into(),
        api_key: None,
    }
}

pub(crate) fn valid_whisper_header(bytes: &[u8]) -> bool {
    matches!(bytes.get(..4), Some(b"ggml" | b"GGUF" | b"ggmf" | b"lmgg" | b"FUGU" | b"fmgg"))
}

fn preferred_whisper(dir: Option<&std::path::Path>) -> &'static str {
    use std::io::Read;
    let Some(dir) = dir else { return DEFAULT_WHISPER_MODEL };
    let priority = ["large-v3-turbo", "large-v3-turbo-q5_0", "large-v3", "large-v3-q5_0",
        "medium", "medium-q5_0", "small", "small-q5_1", "base", "base-q5_1", "tiny", "tiny-q5_1"];
    priority.into_iter().find(|name| {
        let Some((_, filename, size, ..)) = WHISPER_MODEL_CATALOG.iter().find(|entry| entry.0 == *name)
            else { return false };
        let path = dir.join(filename);
        if !path.metadata().is_ok_and(|m| m.is_file() && m.len() / 1048576 >= (*size as f64 * 0.9) as u64) {
            return false;
        }
        let mut header = [0u8; 8];
        std::fs::File::open(path).and_then(|mut f| f.read_exact(&mut header)).is_ok()
            && valid_whisper_header(&header)
    }).unwrap_or(DEFAULT_WHISPER_MODEL)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    #[test]
    fn chinese_defaults_reuse_valid_models_only() {
        let dir = tempfile::tempdir().unwrap();
        let pick = || preferred_whisper(Some(dir.path()));
        assert_eq!(pick(), "large-v3-turbo");
        let model = |name: &str, header: &[u8]| {
            let mut file = std::fs::File::create(dir.path().join(format!("ggml-{name}.bin"))).unwrap();
            file.write_all(header).unwrap();
            file.set_len(160 * 1048576).unwrap();
        };
        model("tiny", b"lmgg");
        model("base", b"junk");
        assert_eq!(pick(), "tiny");
        model("base", b"lmgg");
        assert_eq!(pick(), "base");
        assert_eq!(default_transcript_config().provider, "localWhisper");
    }
}

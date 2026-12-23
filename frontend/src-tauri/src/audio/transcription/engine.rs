// audio/transcription/engine.rs
//
// TranscriptionEngine enum and model initialization/validation logic.

use super::provider::TranscriptionProvider;
use std::sync::Arc;
use tauri::{AppHandle, Manager, Runtime};

// ============================================================================
// TRANSCRIPTION ENGINE ENUM
// ============================================================================

// Transcription engine abstraction to support multiple providers
#[derive(Clone)]
pub enum TranscriptionEngine {
    Whisper(Arc<crate::whisper_engine::WhisperEngine>), // Direct access (backward compat)
    Parakeet(Arc<crate::parakeet_engine::ParakeetEngine>), // Direct access (backward compat)
    Provider(Arc<dyn TranscriptionProvider>),           // Trait-based (preferred for new code)
}

impl TranscriptionEngine {
    /// Check if the engine has a model loaded
    pub async fn is_model_loaded(&self) -> bool {
        match self {
            Self::Whisper(engine) => engine.is_model_loaded().await,
            Self::Parakeet(engine) => engine.is_model_loaded().await,
            Self::Provider(provider) => provider.is_model_loaded().await,
        }
    }

    /// Get the current model name
    pub async fn get_current_model(&self) -> Option<String> {
        match self {
            Self::Whisper(engine) => engine.get_current_model().await,
            Self::Parakeet(engine) => engine.get_current_model().await,
            Self::Provider(provider) => provider.get_current_model().await,
        }
    }

    /// Get the provider name for logging
    pub fn provider_name(&self) -> &str {
        match self {
            Self::Whisper(_) => "Whisper (direct)",
            Self::Parakeet(_) => "Parakeet (direct)",
            Self::Provider(provider) => provider.provider_name(),
        }
    }
}

// ============================================================================
// MODEL VALIDATION AND INITIALIZATION
// ============================================================================

/// Resolve and validate once, before opening the devices. The worker must
/// retain this same engine, including any local fallback chosen on startup.
pub async fn get_or_init_transcription_engine<R: Runtime>(
    app: &AppHandle<R>,
) -> Result<TranscriptionEngine, String> {
    let config = crate::api::api::api_get_transcript_config(app.clone(), app.state(), None)
        .await?
        .unwrap_or_else(crate::config::default_transcript_config);

    match config.provider.as_str() {
        "localWhisper" => {
            use crate::whisper_engine::commands;
            commands::whisper_init().await?;
            commands::load_available_whisper(&config.model).await?;
            let engine = commands::WHISPER_ENGINE
                .lock()
                .unwrap()
                .clone()
                .ok_or("本地 Whisper 尚未初始化")?;
            Ok(TranscriptionEngine::Whisper(engine))
        }
        "parakeet" => {
            use crate::parakeet_engine::commands;
            commands::parakeet_init().await?;
            commands::parakeet_validate_model_ready_with_config(app).await?;
            let engine = commands::PARAKEET_ENGINE
                .lock()
                .unwrap()
                .clone()
                .ok_or("Parakeet 尚未初始化")?;
            Ok(TranscriptionEngine::Parakeet(engine))
        }
        other => Err(format!(
            "本地录音不支持 {other}，请在设置中选择本地 Whisper 或 Parakeet。"
        )),
    }
}

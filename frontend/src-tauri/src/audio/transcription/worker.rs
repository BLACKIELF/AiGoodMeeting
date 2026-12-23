// audio/transcription/worker.rs
//
// Serial live transcription with independently polled diagnostics.

use super::diagnostics::Diagnostics;
use super::engine::TranscriptionEngine;
use super::provider::{TranscriptResult, TranscriptionError};
use crate::audio::recording_saver::{TranscriptSegment, TranscriptWriter};
use crate::audio::AudioChunk;
use log::{info, warn};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Runtime};

// Sequence counter for transcript updates
static SEQUENCE_COUNTER: AtomicU64 = AtomicU64::new(0);

// Speech detection flag - reset per recording session
static SPEECH_DETECTED_EMITTED: AtomicBool = AtomicBool::new(false);

/// Reset the speech detected flag for a new recording session
pub fn reset_speech_detected_flag() {
    SPEECH_DETECTED_EMITTED.store(false, Ordering::SeqCst);
    info!(
        "🔍 SPEECH_DETECTED_EMITTED reset to: {}",
        SPEECH_DETECTED_EMITTED.load(Ordering::SeqCst)
    );
}

/// Returns true if the transcript text is non-trivial and should be emitted.
/// Filters empty/whitespace-only text; no confidence gating is applied.
fn should_emit_transcript(text: &str) -> bool {
    !text.trim().is_empty()
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct TranscriptUpdate {
    pub text: String,
    pub timestamp: String, // Wall-clock time for reference (e.g., "14:30:05")
    pub source: String,
    pub sequence_id: u64,
    pub chunk_start_time: f64, // Legacy field, kept for compatibility
    pub is_partial: bool,
    pub confidence: f32,
    // NEW: Recording-relative timestamps for playback sync
    pub audio_start_time: f64, // Seconds from recording start (e.g., 125.3)
    pub audio_end_time: f64,   // Seconds from recording start (e.g., 128.6)
    pub duration: f64,         // Segment duration in seconds (e.g., 3.3)
}

/// Owned by one ordered recording task. Batch jobs never share live context.
#[derive(Default)]
struct RollingPrompt {
    tail: String,
    last_end: Option<f64>,
    non_chinese: bool,
    language: Option<String>,
}

impl RollingPrompt {
    fn prepare(&mut self, start: f64, language: &str) -> Option<String> {
        if self.last_end.is_some_and(|end| start - end > 12.)
            || self.language.as_deref() != Some(language)
        {
            *self = Self {
                language: Some(language.into()),
                ..Self::default()
            };
        }
        // The application shell is zh-CN. Keep auto language detection enabled.
        match language {
            "zh" => Some(format!(
                "{}{}",
                crate::whisper_engine::CHINESE_PROMPT,
                self.tail
            )),
            "auto" if !self.non_chinese => Some(format!(
                "{}{}",
                crate::whisper_engine::CHINESE_PROMPT,
                self.tail
            )),
            _ if !self.tail.is_empty() => Some(self.tail.clone()),
            _ => None,
        }
    }

    fn accept(&mut self, text: &str, end: f64) {
        let clean = text.trim().replace(char::is_control, " ");
        if clean.chars().any(char::is_alphabetic)
            && !clean.chars().any(|c| ('一'..='鿿').contains(&c))
        {
            self.non_chinese = true;
        }
        if !self.tail.is_empty() {
            self.tail.push(' ');
        }
        self.tail.push_str(&clean);
        self.tail = self
            .tail
            .chars()
            .rev()
            .take(80)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        self.last_end = Some(end);
    }
}

fn click(samples: usize, rms: f32) -> bool {
    samples < 2400 && rms < 0.008
}

fn retry_empty(samples: usize, rms: f32, empty: bool, rejected: bool) -> bool {
    empty && !rejected && samples >= 7200 && rms >= 0.015
}

/// One consumer preserves order. The timer continues polling meters while a
/// decoder is running. Dropping the task drops the pending inference future.
pub(crate) fn start_transcription_task<R: Runtime>(
    app: AppHandle<R>,
    mut receiver: tokio::sync::mpsc::UnboundedReceiver<AudioChunk>,
    session: Arc<crate::audio::recording_state::RecordingState>,
    writer: TranscriptWriter,
    engine: TranscriptionEngine,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut stats = Diagnostics::default();
        stats.model = engine.get_current_model().await.unwrap_or_default();
        stats.engine = match &engine {
            TranscriptionEngine::Whisper(_) => "localWhisper",
            TranscriptionEngine::Parakeet(_) => "parakeet",
            TranscriptionEngine::Provider(p) => p.provider_name(),
        }
        .into();
        stats.acceleration = if matches!(engine, TranscriptionEngine::Whisper(_)) {
            use crate::whisper_engine::WhisperCompiledBackend as Backend;
            match Backend::current() {
                Backend::Metal => "Metal GPU",
                Backend::Cpu => "CPU",
                Backend::Cuda => "CUDA GPU",
                Backend::HipBlas => "HIP GPU",
                Backend::Vulkan => "Vulkan GPU",
            }
        } else {
            "CPU"
        };
        let mut prompt = RollingPrompt::default();
        let mut ticks = tokio::time::interval(Duration::from_millis(500));
        ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            let chunk = tokio::select! {
                _ = ticks.tick() => {
                    stats.emit(&app, &session, receiver.len(), true);
                    continue;
                }
                chunk = receiver.recv() => match chunk { Some(c) => c, None => break }
            };
            let start = chunk.timestamp;
            let duration = chunk.data.len() as f64 / chunk.sample_rate as f64;
            let began = Instant::now();
            let mut retried = false;
            stats.busy = true;
            stats.emit(&app, &session, receiver.len(), false);
            let result = {
                let work = transcribe_chunk(&engine, chunk, &mut prompt, &mut retried);
                tokio::pin!(work);
                loop {
                    tokio::select! {
                        result = &mut work => break result,
                        _ = ticks.tick() => stats.emit(&app, &session, receiver.len(), true),
                    }
                }
            };
            stats.segments_retried += u64::from(retried);
            let reason = match result {
                Ok((result, _)) if should_emit_transcript(&result.text) => {
                    if !SPEECH_DETECTED_EMITTED.swap(true, Ordering::SeqCst) {
                        let _ = app.emit(
                            "speech-detected",
                            serde_json::json!({"message":"Speech activity detected"}),
                        );
                    }
                    let update = TranscriptUpdate {
                        text: result.text.trim().to_owned(),
                        timestamp: format_current_timestamp(),
                        source: "Audio".into(),
                        sequence_id: SEQUENCE_COUNTER.fetch_add(1, Ordering::SeqCst),
                        chunk_start_time: start,
                        is_partial: result.is_partial,
                        confidence: result.confidence.unwrap_or(0.85),
                        audio_start_time: start,
                        audio_end_time: start + duration,
                        duration,
                    };
                    let emitted = app.emit("transcript-update", &update);
                    let writer = writer.clone();
                    let saved = tokio::task::spawn_blocking(move || {
                        writer.add_transcript_segment(TranscriptSegment {
                            id: format!("seg_{}", update.sequence_id),
                            text: update.text,
                            audio_start_time: update.audio_start_time,
                            audio_end_time: update.audio_end_time,
                            duration: update.duration,
                            display_time: update.timestamp,
                            confidence: update.confidence,
                            sequence_id: update.sequence_id,
                        });
                    })
                    .await;
                    if let Err(error) = saved {
                        warn!("Transcript persistence task failed: {error}");
                    }
                    emitted.err().map(|_| "文字发送失败")
                }
                Ok((_, rejected)) => Some(if rejected {
                    "过滤重复或片尾字幕"
                } else {
                    "未识别到文字"
                }),
                Err(TranscriptionError::AudioTooShort { .. }) => Some("极短低能量杂音"),
                Err(error) => {
                    warn!("Transcription failed: {error}");
                    let _ = app.emit("transcription-warning", error.to_string());
                    let _ = app.emit("transcription-error", serde_json::json!({
                        "error": error.to_string(), "userMessage": "此段转写失败，请检查本地模型。",
                        "actionable": false, "phase": "active"
                    }));
                    Some("转写失败")
                }
            };
            stats.record(began.elapsed(), reason);
            stats.emit(&app, &session, receiver.len(), false);
            let completed = stats.segments_empty + stats.segments_emitted;
            let queued = completed + receiver.len() as u64;
            let _ = app.emit("transcription-progress", serde_json::json!({
                "worker_id": 0, "chunks_completed": completed, "chunks_queued": queued,
                "progress_percentage": completed * 100 / queued, "message": format!("转写 {completed}/{queued}")
            }));
        }
        let _ = app.emit("transcription-queue-complete", serde_json::json!({
            "total_chunks": stats.segments_empty + stats.segments_emitted, "message": "转写队列已处理完毕"
        }));
    })
}

async fn transcribe_chunk(
    engine: &TranscriptionEngine,
    chunk: AudioChunk,
    prompt: &mut RollingPrompt,
    retried: &mut bool,
) -> Result<(TranscriptResult, bool), TranscriptionError> {
    let audio = if chunk.sample_rate == 16000 {
        chunk.data
    } else {
        crate::audio::audio_processing::resample_audio(&chunk.data, chunk.sample_rate, 16000)
    };
    let n = audio.len();
    let rms = (audio.iter().map(|s| s * s).sum::<f32>() / n.max(1) as f32).sqrt();
    if click(n, rms) {
        return Err(TranscriptionError::AudioTooShort {
            samples: n,
            minimum: 2400,
        });
    }
    let language = crate::get_language_preference_internal();
    let failure = |e: anyhow::Error| TranscriptionError::EngineFailed(e.to_string());
    match engine {
        TranscriptionEngine::Whisper(whisper) => {
            let seed = prompt.prepare(chunk.timestamp, language.as_deref().unwrap_or("auto"));
            let mut decoded = whisper
                .decode(audio.clone(), language.clone(), seed.clone(), false)
                .await
                .map_err(failure)?;
            if retry_empty(n, rms, decoded.text.is_empty(), decoded.rejected) {
                *retried = true;
                info!(
                    "Retrying empty Whisper segment {} ({n} samples, rms={rms:.3})",
                    chunk.chunk_id
                );
                decoded = whisper
                    .decode(audio, language, seed, true)
                    .await
                    .map_err(failure)?;
            }
            if decoded.rejected {
                *prompt = RollingPrompt::default();
            } else if should_emit_transcript(&decoded.text) {
                prompt.accept(&decoded.text, chunk.timestamp + n as f64 / 16000.);
            }
            Ok((
                TranscriptResult {
                    text: decoded.text,
                    confidence: Some(decoded.confidence),
                    is_partial: false,
                },
                decoded.rejected,
            ))
        }
        TranscriptionEngine::Parakeet(parakeet) => {
            let text = parakeet.transcribe_audio(audio).await.map_err(failure)?;
            Ok((
                TranscriptResult {
                    text,
                    confidence: None,
                    is_partial: false,
                },
                false,
            ))
        }
        TranscriptionEngine::Provider(provider) => {
            Ok((provider.transcribe(audio, language).await?, false))
        }
    }
}

fn format_current_timestamp() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();

    let hours = (now.as_secs() / 3600) % 24;
    let minutes = (now.as_secs() / 60) % 60;
    let seconds = now.as_secs() % 60;

    format!("{:02}:{:02}:{:02}", hours, minutes, seconds)
}

/// Format recording-relative time as [MM:SS]
#[allow(dead_code)]
fn format_recording_time(seconds: f64) -> String {
    let total_seconds = seconds.floor() as u64;
    let minutes = total_seconds / 60;
    let secs = total_seconds % 60;

    format!("[{:02}:{:02}]", minutes, secs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_short_acknowledgements() {
        assert!(should_emit_transcript("Yes"));
        assert!(should_emit_transcript("ok"));
    }

    #[test]
    fn drops_empty_and_whitespace_only() {
        assert!(!should_emit_transcript(""));
        assert!(!should_emit_transcript("   "));
    }

    #[test]
    fn rolling_prompt_is_bounded_and_language_aware() {
        let mut p = RollingPrompt::default();
        let seed = crate::whisper_engine::CHINESE_PROMPT;
        assert_eq!(p.prepare(0., "auto").as_deref(), Some(seed));
        p.accept(&"会议".repeat(60), 3.);
        assert_eq!(p.tail.chars().count(), 80);
        assert!(p.prepare(4., "auto").unwrap().starts_with(seed));
        p.accept("Thanks for joining", 6.);
        assert!(!p.prepare(7., "auto").unwrap().contains(seed));
        assert_eq!(p.prepare(18.1, "auto").as_deref(), Some(seed));
        assert_eq!(p.prepare(19., "en"), None);
        assert_eq!(p.prepare(20., "zh").as_deref(), Some(seed));
        assert!(RollingPrompt::default().tail.is_empty());
    }

    #[test]
    fn retry_requires_clear_voice_and_an_unfiltered_empty_pass() {
        assert!(retry_empty(7200, 0.015, true, false));
        assert!(!retry_empty(7199, 0.015, true, false));
        assert!(!retry_empty(7200, 0.014, true, false));
        assert!(!retry_empty(7200, 0.015, false, false));
        assert!(!retry_empty(7200, 0.015, true, true));
    }

    #[test]
    fn tiny_click_gate_is_conjunctive() {
        assert!(click(2399, 0.007));
        assert!(!click(2400, 0.001));
        assert!(!click(1000, 0.008));
    }
}

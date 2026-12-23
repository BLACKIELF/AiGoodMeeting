use super::WhisperEngine;
use anyhow::Result;
use std::{ffi::c_void, time::Instant};
use tokio_util::sync::CancellationToken;
use whisper_rs::{FullParams, SamplingStrategy, WhisperContext};

pub(crate) struct Decoded {
    pub text: String,
    pub confidence: f32,
    pub rejected: bool,
}

pub(super) struct DecodeRequest {
    pub audio: Vec<f32>,
    pub language: Option<String>,
    pub prompt: Option<String>,
    pub retry: bool,
    pub cancel: CancellationToken,
    pub deadline: Option<Instant>,
}

unsafe extern "C" fn abort_requested(data: *mut c_void) -> bool {
    // SAFETY: run() keeps this immutable request alive until full() returns.
    let request = unsafe { &*data.cast::<DecodeRequest>() };
    request.cancel.is_cancelled() || request.deadline.is_some_and(|time| Instant::now() >= time)
}

fn pad_short(audio: &mut Vec<f32>) {
    if audio.len() < 19200 {
        let n = audio.len();
        audio.resize(n + 9600, 0.);
        audio.copy_within(..n, 4800);
        audio[..4800].fill(0.);
    }
}

pub(super) fn run(ctx: &WhisperContext, mut request: DecodeRequest) -> Result<Decoded> {
    pad_short(&mut request.audio);
    let config = crate::audio::HardwareProfile::detect().get_whisper_config();
    let mut params = FullParams::new(SamplingStrategy::BeamSearch {
        beam_size: config.beam_size as i32,
        patience: 1.0,
    });
    let (language, translate) = match request.language.as_deref() {
        Some("auto") | None => (None, false),
        Some("auto-translate") => (None, true),
        lang => (lang, false),
    };
    params.set_n_threads(config.max_threads.unwrap_or(4).clamp(1, 8) as i32);
    params.set_language(language);
    params.set_translate(translate);
    if let Some(prompt) = &request.prompt {
        params.set_initial_prompt(prompt);
    }
    params.set_no_timestamps(true);
    params.set_token_timestamps(false);
    params.set_print_special(false);
    params.set_print_progress(false);
    params.set_print_realtime(false);
    params.set_print_timestamps(false);
    params.set_suppress_blank(true);
    params.set_suppress_non_speech_tokens(true);
    params.set_temperature(if request.retry { 0.2 } else { 0.0 });
    params.set_temperature_inc(if request.retry { 0.0 } else { 0.2 });
    params.set_no_speech_thold(if request.retry { 0.85 } else { 0.65 });
    params.set_entropy_thold(2.4);
    params.set_logprob_thold(-1.0);
    params.set_max_len(200);
    params.set_single_segment(false);
    // SAFETY: whisper.cpp calls this synchronously within full(), including
    // on its compute threads. The shared request outlives the state and has
    // no mutable accesses, and the callback only reads thread-safe fields.
    unsafe {
        params.set_abort_callback(Some(abort_requested));
        params.set_abort_callback_user_data(std::ptr::from_ref(&request).cast_mut().cast());
    }
    let mut state = ctx.create_state()?;
    state.full(params, &request.audio)?;
    let mut text = String::new();
    let mut sum = 0.0;
    let mut count = 0;
    for i in 0..state.full_n_segments()? {
        let segment = state.full_get_segment_text_lossy(i)?;
        if segment.trim().is_empty() {
            continue;
        }
        if !text.is_empty() {
            text.push(' ');
        }
        text.push_str(segment.trim());
        for j in 0..state.full_n_tokens(i)? {
            // Exclude timestamps, language IDs and other control tokens.
            if state.full_get_token_id(i, j)? < ctx.token_eot() {
                let probability = state.full_get_token_prob(i, j)?;
                if probability.is_finite() {
                    sum += probability.clamp(0., 1.);
                    count += 1;
                }
            }
        }
    }
    let cleaned = WhisperEngine::clean_repetitive_text(&text);
    Ok(Decoded {
        rejected: !text.is_empty() && cleaned.is_empty(),
        text: cleaned,
        confidence: sum / count.max(1) as f32,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn padding_is_symmetric_and_only_for_short_audio() {
        for n in [1600, 19199, 19200] {
            let mut audio = vec![0.2; n];
            pad_short(&mut audio);
            let pad = if n < 19200 { 4800 } else { 0 };
            assert_eq!(audio.len(), n + 2 * pad);
            assert!(audio[..pad]
                .iter()
                .chain(&audio[pad + n..])
                .all(|x| *x == 0.));
            assert_eq!(audio[pad..pad + n], vec![0.2; n]);
        }
    }

    #[test]
    fn native_abort_checks_task_cancellation_and_retry_deadline() {
        let mut request = DecodeRequest {
            audio: vec![],
            language: None,
            prompt: None,
            retry: true,
            cancel: CancellationToken::new(),
            deadline: None,
        };
        let aborted = |r: &DecodeRequest| {
            // SAFETY: r remains borrowed until the synchronous callback returns.
            unsafe { abort_requested(std::ptr::from_ref(r).cast_mut().cast()) }
        };
        assert!(!aborted(&request));
        request.deadline = Some(Instant::now());
        assert!(aborted(&request));
        request.deadline = None;
        request.cancel.cancel();
        assert!(aborted(&request));
    }
}

//! Bounded live segmentation over Silero probabilities. Silero's batch transition
//! API retains the entire open utterance until silence, even after an outer split.
use super::vad::SpeechSegment;
use silero_rs::VadConfig;
use std::collections::VecDeque;

const MS: usize = 16;
const OVERLAP: usize = 300 * MS;

pub(super) struct LiveVad {
    config: VadConfig,
    pre_roll: VecDeque<f32>,
    audio: Vec<f32>,
    start: usize,
    voiced: usize,
    silent: usize,
    emitted_until: usize,
}

impl LiveVad {
    pub fn new(config: VadConfig) -> Self {
        Self {
            config,
            pre_roll: VecDeque::new(),
            audio: Vec::new(),
            start: 0,
            voiced: 0,
            silent: 0,
            emitted_until: 0,
        }
    }

    pub fn speaking(&self) -> bool {
        self.voiced >= self.config.min_speech_time.as_millis() as usize * MS
    }

    fn remember(&mut self, frame: &[f32]) {
        self.pre_roll.extend(frame);
        let keep = self.config.pre_speech_pad.as_millis() as usize * MS;
        self.pre_roll
            .drain(..self.pre_roll.len().saturating_sub(keep));
    }

    pub fn push(
        &mut self,
        frame: &[f32],
        probability: f32,
        offset: usize,
        max_ms: u32,
    ) -> Option<SpeechSegment> {
        if self.audio.is_empty() {
            if probability < self.config.positive_speech_threshold {
                self.remember(frame);
                return None;
            }
            self.start = offset - self.pre_roll.len();
            self.audio.extend(self.pre_roll.drain(..));
        }
        self.audio.extend_from_slice(frame);
        if probability >= self.config.negative_speech_threshold {
            self.voiced += frame.len();
            self.silent = 0;
        } else {
            self.silent += frame.len();
            if !self.speaking() {
                let rejected = std::mem::take(&mut self.audio);
                self.remember(&rejected);
                self.voiced = 0;
                self.silent = 0;
                return None;
            }
            if self.silent >= self.config.redemption_time.as_millis() as usize * MS {
                let post = self.config.post_speech_pad.as_millis() as usize * MS;
                let end = (self.audio.len() - self.silent + post).min(self.audio.len());
                let trailing = self.audio.split_off(end);
                // finish() computes the last voiced sample in the trimmed buffer.
                self.silent -= trailing.len();
                let segment = self.finish();
                self.remember(&trailing);
                return segment;
            }
        }
        let hard = max_ms.clamp(2000, 15000) as usize * MS;
        let soft = hard.min(12000 * MS);
        if self.speaking() && self.audio.len() >= soft {
            // Choose the middle of a quiet 20 ms frame. Never re-emit an
            // overlap-only tail when the speaker stops at a split.
            let from = soft - 1500 * MS;
            let frame_size = 20 * MS;
            let cut = self.audio[from..soft]
                .chunks_exact(frame_size)
                .enumerate()
                .map(|(i, f)| {
                    (
                        from + i * frame_size + frame_size / 2,
                        f.iter().map(|v| v * v).sum::<f32>(),
                    )
                })
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map_or(hard.min(self.audio.len()), |(i, _)| i);
            let segment = self.segment(cut);
            self.emitted_until = self.start + cut;
            self.audio.drain(..cut - OVERLAP);
            self.start += cut - OVERLAP;
            self.silent = self.silent.min(self.audio.len());
            return Some(segment);
        }
        None
    }

    fn segment(&self, len: usize) -> SpeechSegment {
        SpeechSegment {
            samples: self.audio[..len].to_vec(),
            start_timestamp_ms: self.start as f64 / MS as f64,
            end_timestamp_ms: (self.start + len) as f64 / MS as f64,
            confidence: 0.9,
        }
    }

    pub fn finish(&mut self) -> Option<SpeechSegment> {
        let voiced_end = self.start + self.audio.len().saturating_sub(self.silent);
        let segment = (self.speaking() && voiced_end > self.emitted_until)
            .then(|| self.segment(self.audio.len()));
        self.audio.clear();
        self.silent = 0;
        self.voiced = 0;
        segment
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::vad::ContinuousVadProcessor;

    #[test]
    fn monologue_splits_at_energy_minimum_with_exact_overlap() {
        let mut vad = LiveVad::new(ContinuousVadProcessor::config(650, true));
        let mut audio = vec![0.2; 72 * 16000];
        audio[11000 * MS..11020 * MS].fill(0.001);
        let mut segments = vec![];
        for (i, frame) in audio.chunks(480).enumerate() {
            segments.extend(vad.push(frame, 0.8, i * 480, 15000));
            assert!(vad.audio.len() <= 15000 * MS);
        }
        assert!(segments.len() >= 6);
        assert_eq!(segments[0].end_timestamp_ms, 11010.0);
        segments.extend(vad.finish());
        assert!(vad.finish().is_none());
        assert_eq!(segments.last().unwrap().end_timestamp_ms, 72000.);
        for pair in segments.windows(2) {
            assert!((10000 * MS..=12000 * MS).contains(&pair[0].samples.len()));
            assert_eq!(pair[0].end_timestamp_ms - pair[1].start_timestamp_ms, 300.);
            let start = pair[1].start_timestamp_ms as usize * MS;
            assert_eq!(pair[1].samples, audio[start..start + pair[1].samples.len()]);
        }
    }

    #[test]
    fn hysteresis_padding_and_redemption_preserve_short_voice() {
        let mut vad = LiveVad::new(ContinuousVadProcessor::config(650, true));
        let mut segments = vec![];
        for i in 0..50 {
            let p = match i {
                20 => 0.41,
                21..=27 => 0.28,
                _ => 0.1,
            };
            segments.extend(vad.push(&[p; 480], p, i * 480, 15000));
            if i < 49 {
                assert!(segments.is_empty());
            }
        }
        assert_eq!(segments.len(), 1);
        assert_eq!(segments[0].start_timestamp_ms, 250.);
        assert_eq!(segments[0].end_timestamp_ms, 1240.);
    }

    #[test]
    fn short_final_word_after_overlap_is_preserved_once() {
        let mut vad = LiveVad::new(ContinuousVadProcessor::config(650, true));
        let mut segments = vec![];
        // With a minimum at 11.89 s, the last word extends just 110 ms
        // past the cut. Trimming the post-pad must not erase the word.
        let mut audio = vec![0.25; 12000 * MS];
        audio[11880 * MS..11900 * MS].fill(0.001);
        for (i, frame) in audio.chunks(480).enumerate() {
            segments.extend(vad.push(frame, 0.9, i * 480, 15000));
        }
        for i in 400..422 {
            segments.extend(vad.push(&[0.; 480], 0., i * 480, 15000));
        }
        assert_eq!(segments.len(), 2);
        assert_eq!(segments[0].end_timestamp_ms, 11890.);
        assert_eq!(segments[1].start_timestamp_ms, 11590.);
        assert_eq!(segments[1].end_timestamp_ms, 12400.);
        assert!(vad.finish().is_none());
    }
}

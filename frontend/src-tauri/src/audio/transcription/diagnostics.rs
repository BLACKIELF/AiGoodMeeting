use serde::Serialize;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Runtime};

#[derive(Default)]
pub(crate) struct InputLevels {
    pub mic_enabled: bool,
    pub vad_error: bool,
    sums: [f64; 3],
    frames: [usize; 3],
    clipping: bool,
    speaking: bool,
}

impl InputLevels {
    pub fn update(&mut self, mic: &[f32], system: &[f32], mixed: &[f32], speaking: bool) {
        self.speaking = speaking;
        for (i, input) in [mic, system, mixed].into_iter().enumerate() {
            for &sample in input {
                self.clipping |= sample.abs() >= 0.999;
                self.sums[i] += (sample * sample) as f64;
            }
            self.frames[i] += input.len();
        }
    }

    fn read(&mut self) -> [f32; 3] {
        let levels =
            std::array::from_fn(|i| (self.sums[i] / self.frames[i].max(1) as f64).sqrt() as f32);
        self.sums = [0.; 3];
        self.frames = [0; 3];
        levels
    }
}

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub(super) struct Diagnostics {
    pub engine: String,
    pub model: String,
    pub language: String,
    pub acceleration: &'static str,
    mic_rms: f32,
    system_rms: f32,
    mixed_rms: f32,
    input_warning: Option<&'static str>,
    vad_state: &'static str,
    pub queue_depth: usize,
    pub segments_emitted: u64,
    pub segments_empty: u64,
    pub segments_retried: u64,
    avg_latency_ms: u64,
    pub last_drop_reason: Option<&'static str>,
    #[serde(skip)]
    last_mic_signal: Option<Instant>,
    #[serde(skip)]
    elapsed: Duration,
    #[serde(skip)]
    pub busy: bool,
}

impl Diagnostics {
    pub fn record(&mut self, elapsed: Duration, drop_reason: Option<&'static str>) {
        self.elapsed += elapsed;
        self.busy = false;
        if let Some(reason) = drop_reason {
            self.last_drop_reason = Some(reason);
            self.segments_empty += 1;
        } else {
            self.segments_emitted += 1;
        }
        self.avg_latency_ms =
            self.elapsed.as_millis() as u64 / (self.segments_emitted + self.segments_empty);
    }

    fn sample(&mut self, input: &mut InputLevels) {
        [self.mic_rms, self.system_rms, self.mixed_rms] = input.read();
        if self.mic_rms > 0.0001 {
            self.last_mic_signal = Some(Instant::now());
        }
        let quiet = self
            .last_mic_signal
            .get_or_insert_with(Instant::now)
            .elapsed()
            >= Duration::from_secs(3);
        self.input_warning = if self.engine == "parakeet" {
            Some("Parakeet v3 仅支持欧洲语言，中文请切换到本地 Whisper")
        } else if input.clipping {
            Some("输入接近削波，请降低音量")
        } else if input.mic_enabled && quiet {
            Some("麦克风无信号，请检查输入设备")
        } else {
            None
        };
        input.clipping = false;
        if std::mem::take(&mut input.vad_error) {
            self.last_drop_reason = Some("语音检测失败");
        }
        self.vad_state = if self.busy {
            "transcribing"
        } else if input.speaking {
            "speech"
        } else {
            "listening"
        };
    }

    pub fn emit<R: Runtime>(
        &mut self,
        app: &AppHandle<R>,
        state: &crate::audio::recording_state::RecordingState,
        depth: usize,
        tick: bool,
    ) {
        self.queue_depth = depth;
        self.language = crate::get_language_preference_internal().unwrap_or_else(|| "auto".into());
        if tick {
            self.sample(&mut state.input_levels.lock().unwrap());
        } else if self.busy {
            self.vad_state = "transcribing";
        } else {
            self.vad_state = if state.input_levels.lock().unwrap().speaking {
                "speech"
            } else {
                "listening"
            };
        }
        let _ = app.emit("transcription-diagnostics", &*self);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payload_levels_and_counters_are_per_session() {
        let mut d = Diagnostics::default();
        let mut input = InputLevels::default();
        input.update(&[0.3; 20], &[0.4; 20], &[0.7; 20], true);
        d.sample(&mut input);
        assert_eq!(d.vad_state, "speech");
        assert!((d.mixed_rms - 0.7).abs() < 1e-6);
        d.record(Duration::from_millis(300), Some("空白"));
        d.record(Duration::from_millis(100), None);
        let json = serde_json::to_value(&d).unwrap();
        assert_eq!(json["avgLatencyMs"], 200);
        assert_eq!(json["segmentsEmitted"], 1);
        assert_eq!(json["segmentsEmpty"], 1);
        assert_eq!(json["segmentsRetried"], 0);
        d.busy = true;
        d.engine = "parakeet".into();
        d.sample(&mut input);
        assert_eq!(d.vad_state, "transcribing");
        assert!(d.input_warning.unwrap().contains("Whisper"));
        assert_eq!(d.mic_rms, 0.);
        assert_eq!(Diagnostics::default().segments_empty, 0);
    }

    #[test]
    fn missing_mic_warning_requires_an_enabled_input_and_recovers() {
        let mut stats = Diagnostics {
            last_mic_signal: Some(Instant::now() - Duration::from_secs(4)),
            ..Default::default()
        };
        let mut input = InputLevels::default();
        stats.sample(&mut input);
        assert!(stats.input_warning.is_none());
        input.mic_enabled = true;
        stats.sample(&mut input);
        assert!(stats.input_warning.unwrap().contains("麦克风"));
        input.update(&[1.0], &[], &[0.97], true);
        stats.sample(&mut input);
        assert!(stats.input_warning.unwrap().contains("削波"));
        input.update(&[0.2], &[], &[0.2], false);
        stats.sample(&mut input);
        assert!(stats.input_warning.is_none());
    }
}

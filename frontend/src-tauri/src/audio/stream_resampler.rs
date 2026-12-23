use anyhow::Result;
use rubato::{
    Resampler, SincFixedIn, SincInterpolationParameters, SincInterpolationType, WindowFunction,
};

/// Keep both the fractional phase and the FIR history across input callbacks.
/// Count only real frames. SincFixedIn already returns a shorter first block for FIR latency.
pub(super) struct StreamResampler {
    sinc: SincFixedIn<f32>,
    pending: Vec<f32>,
    rate: usize,
    received: usize,
    emitted: usize,
}

impl StreamResampler {
    pub fn new(rate: u32) -> Result<Self> {
        anyhow::ensure!(rate > 0, "invalid input sample rate");
        let sinc = SincFixedIn::new(
            16000.0 / rate as f64,
            1.0,
            SincInterpolationParameters {
                sinc_len: 192,
                f_cutoff: 0.92,
                interpolation: SincInterpolationType::Cubic,
                oversampling_factor: 128,
                window: WindowFunction::BlackmanHarris2,
            },
            480,
            1,
        )?;
        Ok(Self {
            sinc,
            pending: Vec::with_capacity(480),
            rate: rate as usize,
            received: 0,
            emitted: 0,
        })
    }

    pub fn feed(&mut self, mut input: &[f32], finish: bool) -> Result<Vec<f32>> {
        self.received += input.len();
        let target = self.received * 16000 / self.rate;
        let mut out = Vec::with_capacity(target - self.emitted);
        while !input.is_empty() || (finish && self.emitted < target) {
            let n = self.sinc.input_frames_next();
            let take = input.len().min(n - self.pending.len());
            self.pending.extend_from_slice(&input[..take]);
            input = &input[take..];
            if !finish && self.pending.len() < n {
                break;
            }
            self.pending.resize(n, 0.);
            let output = self.sinc.process(&[&self.pending], None)?;
            self.pending.clear();
            let count = output[0].len().min(target - self.emitted);
            out.extend_from_slice(&output[0][..count]);
            self.emitted += count;
        }
        if finish {
            self.pending.clear();
            self.sinc.reset();
            self.received = 0;
            self.emitted = 0;
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn run(input: &[f32], rate: u32, chunk: usize) -> Vec<f32> {
        let mut r = StreamResampler::new(rate).unwrap();
        let mut result = vec![];
        for block in input.chunks(chunk) {
            result.extend(r.feed(block, false).unwrap());
        }
        result.extend(r.feed(&[], true).unwrap());
        assert!(r.feed(&[], true).unwrap().is_empty());
        assert_eq!(result.len(), input.len() * 16000 / rate as usize);
        result
    }

    #[test]
    fn phase_and_count_survive_ragged_callbacks_and_flush() {
        for rate in [48000, 44100] {
            let input: Vec<_> = (0..rate + 137).map(|i| (i as f32 * 0.17).sin()).collect();
            let whole = run(&input, rate, input.len());
            assert_eq!(whole, run(&input, rate, 127));
            assert!(whole[whole.len() - 32..].iter().any(|x| x.abs() > 0.8));
        }
    }

    #[test]
    fn rejects_above_nyquist_without_muting_speech_band() {
        let rms = |hz: f32| {
            let input: Vec<_> = (0..48000)
                .map(|i| (i as f32 * std::f32::consts::TAU * hz / 48000.).sin())
                .collect();
            let out = run(&input, 48000, 511);
            (out[200..15800].iter().map(|x| x * x).sum::<f32>() / 15600.).sqrt()
        };
        assert!(rms(5000.) > 0.65);
        assert!(rms(11000.) < 0.005);
    }
}

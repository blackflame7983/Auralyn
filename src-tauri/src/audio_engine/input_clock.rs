use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

use rubato::{
    Resampler, SincFixedIn, SincInterpolationParameters, SincInterpolationType, WindowFunction,
};
use serde::{Deserialize, Serialize};

const CHUNK: usize = 128;

pub fn supported(
    enabled: bool,
    host: &str,
    input_rate: u32,
    output_rate: u32,
    channels: usize,
    split: bool,
) -> bool {
    enabled
        && host.eq_ignore_ascii_case("wasapi")
        && input_rate == 48_000
        && output_rate == 48_000
        && (channels == 1 || channels == 2)
        && !split
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub enabled: bool,
    pub ready: bool,
    pub failed: bool,
    pub started: bool,
    pub target_frames: usize,
    pub declared_filter_delay_frames: usize,
    pub correction_ppm: f64,
    pub prefill_frames: u64,
    pub reset_count: u64,
}

pub struct Shared {
    target_frames: usize,
    declared_filter_delay_frames: usize,
    started: AtomicBool,
    failed: AtomicBool,
    correction_bits: AtomicU64,
    prefill_frames: AtomicU64,
    reset_count: AtomicU64,
}

impl Shared {
    pub fn allow_output(&self, queued: usize, requested: usize) -> bool {
        if self.started.load(Ordering::Acquire) {
            return true;
        }
        if queued.saturating_sub(requested) < self.target_frames {
            return false;
        }
        self.started.store(true, Ordering::Release);
        true
    }
    pub fn note_prefill(&self, frames: usize) {
        self.prefill_frames
            .fetch_add(frames as u64, Ordering::Relaxed);
    }
    pub fn snapshot(&self) -> Snapshot {
        let failed = self.failed.load(Ordering::Acquire);
        Snapshot {
            enabled: true,
            ready: !failed,
            failed,
            started: self.started.load(Ordering::Acquire),
            target_frames: self.target_frames,
            declared_filter_delay_frames: self.declared_filter_delay_frames,
            correction_ppm: f64::from_bits(self.correction_bits.load(Ordering::Relaxed)),
            prefill_frames: self.prefill_frames.load(Ordering::Relaxed),
            reset_count: self.reset_count.load(Ordering::Relaxed),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClockError {
    InvalidGeometry,
    Resampler,
}

struct Controller {
    filtered: f64,
    integral: f64,
}
impl Controller {
    fn new(target: f64) -> Self {
        Self {
            filtered: target,
            integral: 0.0,
        }
    }
    fn update(&mut self, queued: f64, target: f64, rate: f64, dt: f64) -> f64 {
        self.filtered += dt / (0.5 + dt) * (queued - self.filtered);
        let error = (self.filtered - target) / rate;
        self.integral = (self.integral + 0.0025 * error * dt).clamp(-0.0015, 0.0015);
        // 段階的な速度変化でも128frame量子の余裕を残す。積分項は定常差だけを追う。
        (-(0.2 * error + self.integral)).clamp(-0.002, 0.002)
    }
}

pub struct InputClock {
    rate: usize,
    channels: usize,
    resampler: SincFixedIn<f32>,
    input: Vec<Vec<f32>>,
    output: Vec<Vec<f32>>,
    interleaved: Vec<f32>,
    collected: usize,
    controller: Controller,
    shared: Arc<Shared>,
}

impl InputClock {
    pub fn new(rate: usize, channels: usize) -> anyhow::Result<Self> {
        anyhow::ensure!(
            rate == 48_000 && (channels == 1 || channels == 2),
            "入力クロック補正のレート・チャンネル数が不正です"
        );
        let params = SincInterpolationParameters {
            sinc_len: 128,
            f_cutoff: 0.93,
            interpolation: SincInterpolationType::Linear,
            oversampling_factor: 128,
            window: WindowFunction::BlackmanHarris2,
        };
        let resampler = SincFixedIn::<f32>::new(1.0, 1.005, params, CHUNK, channels)?;
        let output = resampler.output_buffer_allocate(true);
        let interleaved = vec![0.0; resampler.output_frames_max() * channels];
        // 非同期callbackの位相反転と128frame量子に、10ms一周期分の余裕を加える。
        let target = rate / 50;
        let shared = Arc::new(Shared {
            target_frames: target,
            declared_filter_delay_frames: resampler.output_delay(),
            started: AtomicBool::new(false),
            failed: AtomicBool::new(false),
            correction_bits: AtomicU64::new(0.0_f64.to_bits()),
            prefill_frames: AtomicU64::new(0),
            reset_count: AtomicU64::new(0),
        });
        Ok(Self {
            rate,
            channels,
            resampler,
            input: vec![vec![0.0; CHUNK]; channels],
            output,
            interleaved,
            collected: 0,
            controller: Controller::new(target as f64),
            shared,
        })
    }
    pub fn shared(&self) -> Arc<Shared> {
        Arc::clone(&self.shared)
    }
    pub fn reset(&mut self) {
        self.resampler.reset();
        self.collected = 0;
        self.input.iter_mut().for_each(|ch| ch.fill(0.0));
        self.output.iter_mut().for_each(|ch| ch.fill(0.0));
        self.interleaved.fill(0.0);
        self.controller = Controller::new(self.shared.target_frames as f64);
        self.shared
            .correction_bits
            .store(0.0_f64.to_bits(), Ordering::Relaxed);
        self.shared.started.store(false, Ordering::Release);
        self.shared.reset_count.fetch_add(1, Ordering::Relaxed);
    }
    pub fn process(
        &mut self,
        input: &[f32],
        queued_frames: usize,
        mut emit: impl FnMut(&[f32]),
    ) -> Result<(), ClockError> {
        let result = self.process_inner(input, queued_frames, &mut emit);
        if result.is_err() {
            self.shared.failed.store(true, Ordering::Release);
        }
        result
    }
    fn process_inner(
        &mut self,
        input: &[f32],
        queued_frames: usize,
        emit: &mut impl FnMut(&[f32]),
    ) -> Result<(), ClockError> {
        if !input.len().is_multiple_of(self.channels) {
            return Err(ClockError::InvalidGeometry);
        }
        let frames = input.len() / self.channels;
        if frames == 0 {
            return Ok(());
        }
        let correction = if self.shared.started.load(Ordering::Acquire) {
            self.controller.update(
                queued_frames as f64,
                self.shared.target_frames as f64,
                self.rate as f64,
                frames as f64 / self.rate as f64,
            )
        } else {
            self.controller = Controller::new(self.shared.target_frames as f64);
            0.0
        };
        self.resampler
            .set_resample_ratio_relative(1.0 + correction, true)
            .map_err(|_| ClockError::Resampler)?;
        self.shared
            .correction_bits
            .store((correction * 1_000_000.0).to_bits(), Ordering::Relaxed);
        for frame in input.chunks_exact(self.channels) {
            for (ch, sample) in frame.iter().enumerate() {
                self.input[ch][self.collected] = if sample.is_finite() { *sample } else { 0.0 };
            }
            self.collected += 1;
            if self.collected == CHUNK {
                let (consumed, produced) = self
                    .resampler
                    .process_into_buffer(&self.input, &mut self.output, None)
                    .map_err(|_| ClockError::Resampler)?;
                if consumed != CHUNK || produced > self.interleaved.len() / self.channels {
                    return Err(ClockError::InvalidGeometry);
                }
                for i in 0..produced {
                    for ch in 0..self.channels {
                        self.interleaved[i * self.channels + ch] = self.output[ch][i];
                    }
                }
                emit(&self.interleaved[..produced * self.channels]);
                self.collected = 0;
            }
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp_verification_allocator::allocation_counts;

    #[test]
    fn supported_is_strict() {
        assert!(supported(true, "WASAPI", 48_000, 48_000, 2, false));
        assert!(supported(true, "wasapi", 48_000, 48_000, 1, false));
        assert!(!supported(false, "WASAPI", 48_000, 48_000, 2, false));
        assert!(!supported(true, "ASIO", 48_000, 48_000, 2, false));
        assert!(!supported(true, "WASAPI", 44_100, 48_000, 2, false));
        assert!(!supported(true, "WASAPI", 48_000, 48_000, 3, false));
        assert!(!supported(true, "WASAPI", 48_000, 48_000, 2, true));
        assert!(InputClock::new(0, 2).is_err());
        assert!(InputClock::new(48_000, 0).is_err());
    }

    #[test]
    fn prefill_waits_once_and_statistics_survive_reset() {
        let mut clock = InputClock::new(48_000, 2).unwrap();
        let shared = clock.shared();
        let target = shared.snapshot().target_frames;
        assert!(!shared.allow_output(target + 127, 128));
        shared.note_prefill(128);
        assert!(shared.allow_output(target + 128, 128));
        assert!(shared.allow_output(0, 128));
        clock.reset();
        assert!(!shared.allow_output(target + 127, 128));
        let snapshot = shared.snapshot();
        assert_eq!(snapshot.prefill_frames, 128);
        assert_eq!(snapshot.reset_count, 1);
        assert_eq!(snapshot.target_frames, 960);
        assert_eq!(snapshot.declared_filter_delay_frames, 64);
    }

    #[test]
    fn synthetic_clock_model_is_bounded_for_an_hour_and_steps() {
        // 連続値モデルは実機や実時間性能の検証ではない。
        for (ppm, step) in [-500.0, -37.0, 37.0, 500.0]
            .into_iter()
            .flat_map(|ppm| [(ppm, false), (ppm, true)])
        {
            let mut controller = Controller::new(480.0);
            let mut queue = 480.0;
            for tick in 0..360_000 {
                let drift = if !step || tick < 180_000 { ppm } else { -ppm } * 1e-6;
                let correction = controller.update(queue, 480.0, 48_000.0, 0.01);
                assert!(correction.is_finite() && correction.abs() <= 0.002);
                queue += 480.0 * ((1.0 + drift) * (1.0 + correction) - 1.0);
                let bounds = if step { 260.0..700.0 } else { 370.0..590.0 };
                assert!(
                    bounds.contains(&queue),
                    "ppm={ppm} tick={tick} queue={queue}"
                );
            }
        }
        let mut controller = Controller::new(480.0);
        for _ in 0..100_000 {
            assert!(controller.update(100_000.0, 480.0, 48_000.0, 0.01).abs() <= 0.002);
        }
        assert!(controller.integral.abs() <= 0.0015);
    }

    #[test]
    fn quantized_clock_model_keeps_a_chunk_of_margin_through_rate_reversal() {
        // 128frame単位の生成数と整数消費を含むclockモデル。実Sinc・実機の代替にはしない。
        for ppm in [-500.0, -37.0, 37.0, 500.0] {
            let mut controller = Controller::new(480.0);
            let mut queue = 480_i64;
            let mut input_fraction = 0.0_f64;
            let mut input_carry = 0_usize;
            let mut output_fraction = 0.0_f64;
            for tick in 0..360_000 {
                let drift = if tick < 180_000 { ppm } else { -ppm } * 1e-6;
                let correction = controller.update(queue as f64, 480.0, 48_000.0, 0.01);
                input_fraction += 480.0 * (1.0 + drift);
                let captured = input_fraction.floor() as usize;
                input_fraction -= captured as f64;
                input_carry += captured;
                while input_carry >= CHUNK {
                    input_carry -= CHUNK;
                    output_fraction += CHUNK as f64 * (1.0 + correction);
                    let generated = output_fraction.floor() as i64;
                    output_fraction -= generated as f64;
                    queue += generated;
                }
                assert!(queue >= 480, "ppm={ppm} tick={tick} queue={queue}");
                queue -= 480;
                assert!(
                    (128..900).contains(&queue),
                    "ppm={ppm} tick={tick} queue={queue}"
                );
            }
        }
    }

    #[test]
    fn asynchronous_callback_phase_crossings_keep_reserve_for_an_hour() {
        // 出力通知が周期内で揺れ、入力との順序が逆転するモデル。実機の代替ではない。
        let target = InputClock::new(48_000, 2)
            .unwrap()
            .shared()
            .snapshot()
            .target_frames;
        for (ppm, input_frames, output_frames) in [-500.0, -37.0, 37.0, 500.0]
            .into_iter()
            .flat_map(|ppm| [(ppm, 480, 480), (ppm, 480, 512), (ppm, 512, 512)])
        {
            let mut controller = Controller::new(target as f64);
            let mut recovery =
                crate::audio_engine::queue_recovery::Recovery::new(24_000, 48_000, 1, 3)
                    .with_minimum_block(target);
            let mut queued = 0_i64;
            let mut input_index = 0_usize;
            let mut output_index = 0_usize;
            let mut carry = 0_usize;
            let mut fraction = 0.0_f64;
            let mut started = false;
            let mut max_burst = 0_usize;
            let input_period = input_frames as f64 / 48_000.0;
            let output_period = output_frames as f64 / 48_000.0;
            while output_index * output_frames < 3600 * 48_000 {
                let input_time = input_index as f64 * input_period / (1.0 + ppm * 1e-6);
                let n = output_index as f64;
                let output_time =
                    n * output_period + 0.0018 * (n * 0.071).sin() + 0.0007 * (n * 0.17).sin();
                if input_time <= output_time {
                    let correction = if started {
                        controller.update(queued as f64, target as f64, 48_000.0, input_period)
                    } else {
                        0.0
                    };
                    carry += input_frames;
                    let before = queued;
                    while carry >= CHUNK {
                        carry -= CHUNK;
                        fraction += CHUNK as f64 * (1.0 + correction);
                        let generated = fraction.floor();
                        fraction -= generated;
                        queued += generated as i64;
                    }
                    max_burst = max_burst.max((queued - before) as usize);
                    input_index += 1;
                } else {
                    assert_eq!(
                        recovery.begin_block(queued as usize, output_frames, max_burst, false),
                        0
                    );
                    assert!(!recovery.active(), "通常のreserveを滞留回復しない");
                    assert_eq!(recovery.status(), 0);
                    assert_eq!(recovery.next_gain(), 1.0);
                    if started || queued >= (target + output_frames) as i64 {
                        started = true;
                        assert!(
                            queued >= output_frames as i64,
                            "ppm={ppm} output={output_index} queue={queued}"
                        );
                        queued -= output_frames as i64;
                        assert!(queued < 2400, "モデルのqueue上限を超過");
                    }
                    output_index += 1;
                }
            }
        }
    }

    #[test]
    fn sinc_callbacks_are_allocation_free_and_reset_discards_history() {
        for channels in [1, 2] {
            let mut clock = InputClock::new(48_000, channels).unwrap();
            let shared = clock.shared();
            assert!(shared.allow_output(shared.snapshot().target_frames + 128, 128));
            let mut input = vec![0.25; 513 * channels];
            input[0] = f32::NAN;
            let mut output = vec![0.0; 2048 * channels];
            let mut written = 0;
            let counts = allocation_counts(|| {
                for frame_count in [3, 127, 1, 256, 126] {
                    let end = frame_count * channels;
                    clock
                        .process(&input[..end], 700, |samples| {
                            output[written..written + samples.len()].copy_from_slice(samples);
                            written += samples.len();
                        })
                        .unwrap();
                }
            });
            assert_eq!(counts, (0, 0));
            assert!(written > 0 && output[..written].iter().all(|x| x.is_finite()));
            assert!(shared.snapshot().correction_ppm.abs() <= 2000.0);
            assert_eq!(allocation_counts(|| clock.reset()), (0, 0));
            input.fill(0.0);
            written = 0;
            clock
                .process(&input, 0, |samples| {
                    output[written..written + samples.len()].copy_from_slice(samples);
                    written += samples.len();
                })
                .unwrap();
            assert!(output[..written].iter().all(|x| *x == 0.0));
            if channels == 2 {
                clock.reset();
                input.fill(0.5);
                written = 0;
                clock
                    .process(&input, 0, |samples| {
                        output[written..written + samples.len()].copy_from_slice(samples);
                        written += samples.len();
                    })
                    .unwrap();
                assert!(output[..written]
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .all(|pair| pair[0].to_bits() == pair[1].to_bits()));
                assert_eq!(
                    clock.process(&[0.0], 0, |_| {}),
                    Err(ClockError::InvalidGeometry)
                );
                assert!(shared.snapshot().failed);
            }
        }
    }
}

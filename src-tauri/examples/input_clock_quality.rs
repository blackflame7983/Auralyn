//! オフライン入力クロック音質評価。音声デバイスは操作しない。
use anyhow::{bail, Context, Result};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::VecDeque;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use vst_host_lib::audio_engine::input_clock::InputClock;

const RATE: usize = 48_000;
const CHANNELS: usize = 2;
const BLOCK: usize = 480;
const CAPACITY_FRAMES: usize = RATE * 4;

fn wav(path: &Path, samples: &[f32]) -> Result<()> {
    let spec = hound::WavSpec {
        channels: 2,
        sample_rate: RATE as u32,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let mut writer = hound::WavWriter::create(path, spec)?;
    for &sample in samples {
        writer.write_sample(sample)?;
    }
    writer.finalize()?;
    Ok(())
}
fn raw_bytes(samples: &[f32]) -> Vec<u8> {
    let mut result = Vec::with_capacity(samples.len() * 4);
    for sample in samples {
        result.extend_from_slice(&sample.to_le_bytes());
    }
    result
}
fn main() -> Result<()> {
    let mut output: Option<PathBuf> = None;
    let mut input_path: Option<PathBuf> = None;
    let mut ppm = 37.0_f64;
    let mut seconds = 70_usize;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--help" | "-h" => {
                println!("Offline model only; no audio devices.\n--output <new-directory> [--ppm <-500..500>] [--seconds <integer, default 70>] [--input-f32 <48k stereo interleaved f32le>]");
                return Ok(());
            }
            "--output" => output = Some(args.next().context("--output requires a path")?.into()),
            "--input-f32" => {
                input_path = Some(args.next().context("--input-f32 requires a path")?.into())
            }
            "--ppm" => ppm = args.next().context("--ppm requires a number")?.parse()?,
            "--seconds" => {
                seconds = args
                    .next()
                    .context("--seconds requires an integer")?
                    .parse()?
            }
            _ => bail!("unknown argument: {arg}"),
        }
    }
    anyhow::ensure!(
        ppm.is_finite() && ppm.abs() <= 500.0,
        "ppm must be finite and between -500 and 500"
    );
    anyhow::ensure!((1..=3600).contains(&seconds), "seconds must be 1..3600");
    let out = output.context("--output is required")?;
    let frames = seconds.checked_mul(RATE).context("duration overflow")?;
    let sample_count = frames
        .checked_mul(CHANNELS)
        .context("sample count overflow")?;
    let input = if let Some(path) = &input_path {
        let data = fs::read(path).context("read input f32le")?;
        let required = sample_count.checked_mul(4).context("input size overflow")?;
        anyhow::ensure!(
            data.len() >= required && data.len().is_multiple_of(8),
            "input must contain at least seconds of complete stereo f32le frames"
        );
        let samples: Vec<f32> = data[..required]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|x| f32::from_le_bytes([x[0], x[1], x[2], x[3]]))
            .collect();
        anyhow::ensure!(
            samples.iter().all(|x| x.is_finite()),
            "input must contain only finite samples"
        );
        samples
    } else {
        let mut samples = Vec::with_capacity(sample_count);
        for i in 0..frames {
            let t = i as f64 / RATE as f64;
            let v = (0.1
                * [100.0, 1000.0, 10000.0]
                    .iter()
                    .map(|f| (std::f64::consts::TAU * f * t).sin())
                    .sum::<f64>()) as f32;
            samples.extend_from_slice(&[v, v]);
        }
        samples
    };
    // 既存ディレクトリには一切書き込まない。
    fs::create_dir(&out).context("output must be a new directory with an existing parent")?;
    let bytes = raw_bytes(&input);
    let hash = format!("{:x}", Sha256::digest(&bytes));
    fs::write(out.join("raw-input.f32"), &bytes)?;
    fs::write(
        out.join("raw-input.sha256"),
        format!("{hash}  raw-input.f32\n"),
    )?;
    wav(&out.join("before.wav"), &input)?;

    let mut clock = InputClock::new(RATE, CHANNELS)?;
    let shared = clock.shared();
    let mut queue = VecDeque::with_capacity(CAPACITY_FRAMES * CHANNELS);
    let mut after = Vec::with_capacity(sample_count);
    let mut telemetry = BufWriter::new(File::create(out.join("timeline.jsonl"))?);
    let input_period = BLOCK as f64 / (RATE as f64 * (1.0 + ppm * 1e-6));
    let output_period = BLOCK as f64 / RATE as f64;
    let horizon = frames as f64 / (RATE as f64 * (1.0 + ppm * 1e-6));
    let mut in_event = 0usize;
    let mut out_event = 0usize;
    let mut prefill = 0usize;
    let mut underflow = 0usize;
    let mut max_queue = 0usize;
    let mut min_started_queue = usize::MAX;
    let mut next_log = 1.0;
    loop {
        let ti = in_event as f64 * input_period;
        let to = out_event as f64 * output_period;
        if to >= horizon && (in_event * BLOCK >= frames || ti >= horizon) {
            break;
        }
        if in_event * BLOCK < frames && ti <= to && ti < horizon {
            let start = in_event * BLOCK * CHANNELS;
            let mut overflow = false;
            clock
                .process(
                    &input[start..start + BLOCK * CHANNELS],
                    queue.len() / CHANNELS,
                    |samples| {
                        if queue.len() + samples.len() > CAPACITY_FRAMES * CHANNELS {
                            overflow = true;
                        } else {
                            queue.extend(samples.iter().copied());
                        }
                    },
                )
                .map_err(|err| anyhow::anyhow!("clock processing failed: {err:?}"))?;
            anyhow::ensure!(
                !overflow,
                "model queue capacity exceeded; no results are valid"
            );
            in_event += 1;
            max_queue = max_queue.max(queue.len() / CHANNELS);
        } else if to < horizon {
            let queued = queue.len() / CHANNELS;
            if shared.allow_output(queued, BLOCK) {
                min_started_queue = min_started_queue.min(queued);
                for _ in 0..BLOCK * CHANNELS {
                    match queue.pop_front() {
                        Some(v) => after.push(v),
                        None => {
                            after.push(0.0);
                            underflow += 1;
                        }
                    }
                }
            } else {
                shared.note_prefill(BLOCK);
                prefill += BLOCK;
                after.resize(after.len() + BLOCK * CHANNELS, 0.0);
            }
            out_event += 1;
            if to >= next_log {
                let snap = shared.snapshot();
                serde_json::to_writer(
                    &mut telemetry,
                    &json!({"timeSeconds":to,"queueFrames":queue.len()/CHANNELS,"correctionPpm":snap.correction_ppm,"ratio":1.0+snap.correction_ppm*1e-6,"started":snap.started,"prefillFrames":prefill,"underflowFrames":underflow/CHANNELS}),
                )?;
                writeln!(telemetry)?;
                next_log += 1.0;
            }
        } else {
            break;
        }
    }
    telemetry.flush()?;
    let snapshot = shared.snapshot();
    fs::write(out.join("after.f32"), raw_bytes(&after))?;
    wav(&out.join("after.wav"), &after)?;
    let stats = json!({
        "model":"offline event simulation; not a physical device or real-time test",
        "inputKind":if input_path.is_some() {"external-f32le"} else {"multitone"},
        "inputSha256":hash,"sampleRateHz":RATE,"channels":CHANNELS,"inputFrames":frames,
        "outputFrames":after.len()/CHANNELS,"seconds":seconds,"ppm":ppm,
        "expectedAnalogFrequencyScale":1.0+ppm*1e-6,
        "expectedSteadyRatio":1.0/(1.0+ppm*1e-6),
        "inputCallbackFrames":BLOCK,"outputRequestFrames":BLOCK,
        "prefillFrames":prefill,"startedUnderflowFrames":underflow/CHANNELS,
        "droppedFrames":0,"finalQueueFrames":queue.len()/CHANNELS,"maxQueueFrames":max_queue,
        "minStartedQueueFrames":if min_started_queue==usize::MAX {None} else {Some(min_started_queue)},
        "flushRecorded":false,"snapshot":snapshot
    });
    fs::write(out.join("stats.json"), serde_json::to_vec_pretty(&stats)?)?;
    Ok(())
}

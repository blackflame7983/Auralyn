//! 実入力・保存・再生先を使わず、同じ送信実装から小さい合成音を送る。
use std::time::{Duration, Instant};
use vst_host_lib::audio_engine::obs_bridge::Publisher;
fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    anyhow::ensure!(
        args.len() >= 3,
        "usage: obs_pcm_sender ENDPOINT SECONDS [RATE] [PPM]"
    );
    let seconds: f64 = args[2].parse()?;
    anyhow::ensure!(
        seconds.is_finite() && seconds > 0.0 && seconds <= 7200.0,
        "seconds: 0..7200"
    );
    let rate: u32 = args.get(3).map(|v| v.parse()).transpose()?.unwrap_or(48000);
    let ppm: f64 = args.get(4).map(|v| v.parse()).transpose()?.unwrap_or(0.0);
    anyhow::ensure!(ppm.is_finite() && ppm.abs() <= 1000.0, "ppm: -1000..1000");
    let publisher = Publisher::create(&args[1], rate)?;
    let mut sender = publisher.sender()?;
    let begin = Instant::now();
    let mut frame = 0u64;
    while begin.elapsed().as_secs_f64() < seconds {
        {
            let mut block = sender.block();
            for _ in 0..256 {
                let value = (frame as f64 * 440.0 * std::f64::consts::TAU / rate as f64).sin()
                    as f32
                    * 0.05;
                block.push([value, -value]);
                frame += 1;
            }
            block.complete();
        }
        let deadline =
            begin + Duration::from_secs_f64(frame as f64 / (rate as f64 * (1.0 + ppm / 1e6)));
        if let Some(delay) = deadline.checked_duration_since(Instant::now()) {
            std::thread::sleep(delay);
        }
    }
    publisher.stop();
    println!("sent_frames={frame} rate={rate} requested_ppm={ppm}");
    Ok(())
}

//! セットアップの「マイクを確認」（#351）：選んだマイクの音量だけを読む。録音も再生もしない。
//!
//! 音声エンジンとは別の短命のプロセス（`audio_engine.exe --mic-check`）でマイクを開く。
//! 止めるときはプロセスごと終わらせるので、ドライバーが応答しなくてもマイクが開いたまま残らない。
//! 子は標準出力へ1行に1つの JSON を書く。音そのものは渡さない。

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, Command, Stdio};
use std::sync::{mpsc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{anyhow, ensure, Context, Result};
use cpal::traits::{DeviceTrait, StreamTrait};
use ringbuf::traits::{Consumer, Split};
use ringbuf::HeapRb;
use serde::{Deserialize, Serialize};

use crate::audio_engine::devices::DeviceManager;

pub const ARG: &str = "--mic-check";
/// 親が止め損ねても、マイクを開いたままにしない上限（画面の確認は、開くのを待つ時間を含めて20秒）。
const WORKER_LIMIT: Duration = Duration::from_secs(30);

/// 子からの1行。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Reading {
    /// 50 ms の窓のピークと実効値（一番大きいチャンネル）。
    Level { peak: f32, rms: f32 },
    /// 開けなかったか、途中で読めなくなった。中身は OS の原文。
    Failed(String),
}

/// 子を持つのは一度に1つ。前の子が終わる（マイクが閉じる）まで、次の子を作らない。
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
/// 音声を始める前に、マイクが閉じるのを待つ上限。画面を長く止めない。
const CLOSE_WAIT: Duration = Duration::from_millis(300);

/// 動いている確認。破棄すると、子を終わらせてマイクを閉じる。
///
/// 子の生成と終了は専用のスレッドで行う。ドライバーが応答せず、終わらせた子が残っても、画面を止めない。
pub struct MicCheck {
    readings: mpsc::Receiver<Reading>,
    ended: bool,
    /// 破棄すると、スレッドが子を終わらせる。
    stop: mpsc::Sender<()>,
    closed: mpsc::Receiver<()>,
}

impl MicCheck {
    /// 選んだマイクを開く。`id` があれば、名前が同じ別の機器へは切り替えない。失敗は `poll` で届く。
    pub fn start(name: &str, id: Option<&str>) -> Result<Self> {
        let exe = std::env::current_exe()?.with_file_name("audio_engine.exe");
        let mut command = Command::new(exe);
        command.args([ARG, id.unwrap_or_default(), name]);
        Self::spawn(command)
    }

    fn spawn(command: Command) -> Result<Self> {
        let (sender, readings) = mpsc::channel();
        let (stop, stopped) = mpsc::channel();
        let (closing, closed) = mpsc::channel();
        std::thread::Builder::new()
            .name("mic-check".into())
            .spawn(move || {
                // 終わると（`closing` の破棄で）、マイクが閉じたことを `close` へ知らせる。
                let _closing = closing;
                let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
                // 順番を待つ間に取り消されていたら、開かない。
                if stopped.try_recv() == Err(mpsc::TryRecvError::Disconnected) {
                    return;
                }
                let failed = sender.clone();
                match Worker::spawn(command, sender) {
                    Ok(_worker) => {
                        drop(failed);
                        let _ = stopped.recv();
                    }
                    Err(error) => {
                        let _ = failed.send(Reading::Failed(format!("{error:#}")));
                    }
                }
            })?;
        Ok(Self {
            readings,
            ended: false,
            stop,
            closed,
        })
    }

    /// 前に呼んでから届いた分。子が黙って終わったときは、最後に1回だけ `Failed` を返す。
    pub fn poll(&mut self) -> Vec<Reading> {
        let mut read = Vec::new();
        while !self.ended {
            match self.readings.try_recv() {
                Ok(reading) => {
                    self.ended = matches!(reading, Reading::Failed(_));
                    read.push(reading);
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.ended = true;
                    read.push(Reading::Failed(String::new()));
                }
            }
        }
        read
    }

    /// 終わらせて、マイクが閉じるのを短く待つ（音声を始める前）。
    pub fn close(self) {
        let Self { stop, closed, .. } = self;
        drop(stop);
        let _ = closed.recv_timeout(CLOSE_WAIT);
    }
}

/// 子のプロセス。破棄で終わらせる。
struct Worker {
    child: Child,
    #[cfg(windows)]
    _job: crate::process_job::Job,
}

impl Worker {
    fn spawn(mut command: Command, sender: mpsc::Sender<Reading>) -> Result<Self> {
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        #[cfg(windows)]
        let job = crate::process_job::Job::new_kill_on_drop().context("job unavailable")?;
        let child = command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        // ここから先の失敗は、`worker` の破棄で子を終わらせる。
        let mut worker = Self {
            child,
            #[cfg(windows)]
            _job: job,
        };
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawHandle;
            let handle = windows::Win32::Foundation::HANDLE(worker.child.as_raw_handle());
            ensure!(worker._job.assign(handle), "job assignment failed");
        }
        let stdout = worker.child.stdout.take().context("no stdout")?;
        std::thread::Builder::new()
            .name("mic-check-read".into())
            .spawn(move || {
                for line in BufReader::new(stdout).lines() {
                    let Ok(line) = line else { break };
                    let Ok(reading) = serde_json::from_str(&line) else {
                        continue;
                    };
                    if sender.send(reading).is_err() {
                        break;
                    }
                }
            })?;
        Ok(worker)
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// 子の入口。引数が確認の依頼でなければ `false`。
pub fn run_worker_if_asked() -> bool {
    let args: Vec<String> = std::env::args().collect();
    let [_, flag, id, name] = args.as_slice() else {
        return false;
    };
    if flag != ARG {
        return false;
    }
    if let Err(error) = listen(id, name) {
        write_line(&Reading::Failed(format!("{error:#}")));
    }
    true
}

/// 親がいなくなっていたら `false`。
fn write_line(reading: &Reading) -> bool {
    let Ok(line) = serde_json::to_string(reading) else {
        return false;
    };
    let mut out = std::io::stdout().lock();
    writeln!(out, "{line}").and_then(|()| out.flush()).is_ok()
}

fn listen(id: &str, name: &str) -> Result<()> {
    let host = cpal::default_host();
    let device = if id.is_empty() {
        DeviceManager::resolve_input_device(&host, name)
    } else {
        DeviceManager::resolve_input_device_by_id(&host, id)
    }
    .ok_or_else(|| anyhow!("input device not found"))?;
    let config = device.default_input_config()?;
    ensure!(
        config.sample_format() == cpal::SampleFormat::F32,
        "unsupported sample format: {}",
        config.sample_format()
    );
    let (producer, mut windows) = HeapRb::<window::Window>::new(64).split();
    let mut meter = window::WindowMeter::new(
        usize::from(config.channels()),
        config.sample_rate() / 20,
        producer,
    );
    let (lost, failed) = mpsc::channel();
    let stream = device.build_input_stream(
        &config.into(),
        move |data: &[f32], _: &cpal::InputCallbackInfo| meter.push(data),
        move |error: cpal::StreamError| {
            let _ = lost.send(error.to_string());
        },
        None,
    )?;
    stream.play()?;
    let started = Instant::now();
    while started.elapsed() < WORKER_LIMIT {
        std::thread::sleep(Duration::from_millis(20));
        if let Ok(error) = failed.try_recv() {
            return Err(anyhow!(error));
        }
        while let Some(window) = windows.try_pop() {
            if !write_line(&Reading::Level {
                peak: window.peak,
                rms: window.rms,
            }) {
                return Ok(());
            }
        }
    }
    Ok(())
}

/// 入力の callback の中で動く部分。確保もロックもしない。
#[cfg_attr(not(test), deny(clippy::disallowed_methods, clippy::disallowed_types))]
mod window {
    use ringbuf::traits::{Producer, Split};
    use ringbuf::HeapRb;

    /// 見るチャンネルの上限。
    const CHANNELS: usize = 8;

    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Window {
        pub peak: f32,
        pub rms: f32,
    }

    pub struct WindowMeter {
        channels: usize,
        frames: u32,
        seen: u32,
        peak: f32,
        squares: [f64; CHANNELS],
        out: <HeapRb<Window> as Split>::Prod,
    }

    impl WindowMeter {
        pub fn new(channels: usize, frames: u32, out: <HeapRb<Window> as Split>::Prod) -> Self {
            Self {
                channels: channels.max(1),
                frames: frames.max(1),
                seen: 0,
                peak: 0.0,
                squares: [0.0; CHANNELS],
                out,
            }
        }

        pub fn push(&mut self, data: &[f32]) {
            for frame in data.chunks_exact(self.channels) {
                for (sum, sample) in self.squares.iter_mut().zip(frame) {
                    let sample = if sample.is_finite() { *sample } else { 0.0 };
                    self.peak = self.peak.max(sample.abs());
                    *sum += f64::from(sample) * f64::from(sample);
                }
                self.seen += 1;
                if self.seen == self.frames {
                    self.finish();
                }
            }
        }

        fn finish(&mut self) {
            let loudest = self.squares.iter().copied().fold(0.0, f64::max);
            // 読む側が止まって満杯なら捨てる。
            let _ = self.out.try_push(Window {
                peak: self.peak,
                rms: (loudest / f64::from(self.frames)).sqrt() as f32,
            });
            self.seen = 0;
            self.peak = 0.0;
            self.squares = [0.0; CHANNELS];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HELPER: &str = "AURALYN_MIC_CHECK_TEST_HELPER";

    /// この試験の実行ファイルを、子の代わりに使う。
    fn helper(mode: &str) -> Command {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command.args([
            "--exact",
            "mic_check::tests::mic_check_process_helper",
            "--nocapture",
        ]);
        command.env(HELPER, mode);
        command
    }

    #[test]
    fn mic_check_process_helper() {
        let Ok(mode) = std::env::var(HELPER) else {
            return;
        };
        println!();
        write_line(&Reading::Level {
            peak: 0.5,
            rms: 0.25,
        });
        match mode.as_str() {
            "hang" => std::thread::sleep(Duration::from_secs(30)),
            "fail" => {
                write_line(&Reading::Failed("lost".into()));
            }
            _ => {}
        }
    }

    fn read_until_failed(check: &mut MicCheck) -> Vec<Reading> {
        let started = Instant::now();
        let mut all = Vec::new();
        while started.elapsed() < Duration::from_secs(10) {
            all.extend(check.poll());
            if matches!(all.last(), Some(Reading::Failed(_))) {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        all
    }

    #[test]
    fn levels_and_the_reason_of_a_failure_arrive_in_order() {
        let level = Reading::Level {
            peak: 0.5,
            rms: 0.25,
        };
        let mut check = MicCheck::spawn(helper("fail")).unwrap();
        assert_eq!(
            read_until_failed(&mut check),
            [level.clone(), Reading::Failed("lost".into())]
        );
        assert!(check.poll().is_empty());
        drop(check);
        // 黙って終わった子も、失敗として1回だけ知らせる。
        let mut check = MicCheck::spawn(helper("exit")).unwrap();
        assert_eq!(
            read_until_failed(&mut check),
            [level, Reading::Failed(String::new())]
        );
        assert!(check.poll().is_empty());
    }

    fn wait_for_a_level(check: &mut MicCheck) {
        let started = Instant::now();
        while check.poll().is_empty() {
            assert!(started.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn dropping_a_check_ends_the_process_before_the_next_one_opens() {
        let mut first = MicCheck::spawn(helper("hang")).unwrap();
        wait_for_a_level(&mut first);
        drop(first);
        // 前の子は30秒眠る。終わらせていなければ、次の子は順番を待ったまま始まらない。
        let mut next = MicCheck::spawn(helper("hang")).unwrap();
        wait_for_a_level(&mut next);
        let (closed, wait) = (next.closed, Duration::from_secs(10));
        drop(next.stop);
        assert_eq!(
            closed.recv_timeout(wait),
            Err(mpsc::RecvTimeoutError::Disconnected)
        );
    }

    #[test]
    fn a_program_that_cannot_start_is_reported_as_a_failure() {
        let mut check = MicCheck::spawn(Command::new("auralyn-no-such-program")).unwrap();
        let read = read_until_failed(&mut check);
        assert!(matches!(&read[..], [Reading::Failed(reason)] if !reason.is_empty()));
    }

    #[test]
    fn a_window_reports_the_loudest_channel_and_ignores_broken_samples() {
        let (producer, mut windows) = HeapRb::<window::Window>::new(4).split();
        let mut meter = window::WindowMeter::new(2, 4, producer);
        // 左は無音、右だけに音。窓は callback の区切りをまたぐ。
        meter.push(&[0.0, 0.5, 0.0, -0.5]);
        assert!(windows.try_pop().is_none());
        meter.push(&[0.0, 0.5, 0.0, -0.5, f32::NAN, 0.0]);
        let window = windows.try_pop().unwrap();
        assert_eq!((window.peak, window.rms), (0.5, 0.5));
        meter.push(&[0.0; 6]);
        let window = windows.try_pop().unwrap();
        assert_eq!((window.peak, window.rms), (0.0, 0.0));
    }
}

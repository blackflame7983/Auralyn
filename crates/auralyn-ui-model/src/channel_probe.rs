//! ASIO 多チャンネル入力の 2 段階＋任意一時停止相関によるチャンネル探索状態機械。
//!
//! - Step A（再生中観測・約 2.5 秒）:
//!   - 通知が 1 件も届かなかった → `NoTelemetry`（無音と区別）
//!   - 活性ステレオ組が 0 組 → `NoSignalDetected`（PATCH INSERT OFF は原因にしない）
//!   - 活性ステレオ組が 1 組 → `SingleCandidate`（即座に第一候補として提示。必要なら任意で一時停止確認へ進める）
//!   - 活性ステレオ組が 2 組以上（マイク同時鳴動や複数バス）→ Step B（一時停止→再再生相関）へ進む
//! - Step B（最大 15 秒待機または手動「止めました」→ 先頭 0.5 秒余韻除外 → 再再生確認）:
//!   - 自動検出は 1 サンプルでの誤発火（マイクが一瞬黙る・曲間）を防ぐため、**0.7 秒以上の持続**を要求する。
//!   - 12 dB 以上の低下または −46 dBFS 以下への停止応答＋再再生立ち上がりで連動した組だけを抽出。
//! - 世代番号（`stream_generation`）と単調連番（`seq`）で古い通知を無視する。

use std::time::{Duration, Instant};

/// 探索対象とする最大ステレオ組数（16 ステレオ組 = 32ch）。
pub const MAX_PROBE_PAIRS: usize = 16;

/// 再生中とみなす最小ピーク（約 −34 dBFS）。
pub const ACTIVE_THRESHOLD: f32 = 0.02;

/// 一時停止中とみなす絶対無音閾値（約 −46 dBFS）。
pub const PAUSE_SILENCE_THRESHOLD: f32 = 0.005;

/// 停止応答とみなす最小低下比（4.0 倍 ≒ 12 dB 低下）。
pub const PAUSE_DROP_RATIO: f32 = 4.0;

/// Step A（再生中観測）の計測時間。
pub const PLAYBACK_WINDOW: Duration = Duration::from_millis(2_500);

/// 一時停止・再再生を待つ最大時間（別ウィンドウへ移って操作する人間時間を確保）。
pub const USER_ACTION_TIMEOUT: Duration = Duration::from_secs(15);

/// 一時停止・再再生の自動検出に必要な持続時間（瞬間的な発話停止や曲間での誤発火を防ぐ）。
pub const AUTO_TRANSITION_HOLD: Duration = Duration::from_millis(700);

/// 一時停止直後のフェード・リバーブ余韻を捨てる時間。
pub const PAUSE_SETTLE: Duration = Duration::from_millis(500);

/// 一時停止中の実測時間（余韻除外後）。
pub const PAUSE_MEASURE_WINDOW: Duration = Duration::from_millis(1_500);

/// 再再生確認の実測時間。
pub const RESUME_MEASURE_WINDOW: Duration = Duration::from_millis(2_000);

/// エンジンから届くチャンネル探索サンプル。
#[derive(Clone, Debug)]
pub struct ProbeSample<'a> {
    pub stream_generation: u64,
    pub seq: u64,
    pub peaks: &'a [f32],
}

/// 候補ステレオ組の観測根拠（0 始まりチャンネル番号 `[left, right]`）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PairEvidence {
    pub pair: [usize; 2],
    pub play1_peak: f32,
    pub pause_peak: Option<f32>,
    pub play2_peak: Option<f32>,
}

/// チャンネル探索の最終結果。
#[derive(Clone, Debug, PartialEq)]
pub enum ProbeOutcome {
    /// エンジンからチャンネル探索サンプルが 1 件も届かなかった（無音と区別する）。
    NoTelemetry,
    /// Step A で音が届いている組が 0 件（音量不足・別出力先・別ドライバー等）。
    NoSignalDetected,
    /// Step A で活性組が 1 件だけだった（即採用可能。任意で一時停止確認も可能）。
    SingleCandidate(PairEvidence),
    /// Step B の一時停止→再再生相関で 1 件に絞り込めた。
    ConfirmedSingle(PairEvidence),
    /// Step B でも複数組が連動した（断定せず並べて選択させる）。
    MultipleCandidates(Vec<PairEvidence>),
    /// Step B で一時停止・再再生に連動する組が 0 件だった（定常ノイズやマイクのみ等）。
    NoCorrelatedPair,
    /// 待機タイムアウト。
    TimedOut,
    /// 利用者がキャンセルした（元のチャンネル選択を変えない）。
    Cancelled,
}

/// チャンネル探索の進行段階。
#[derive(Clone, Debug, PartialEq)]
pub enum ProbePhase {
    /// Step A: 再生中の全ステレオ組を観測中。
    ObservingPlayback { started_at: Instant },
    /// Step A で 1 組だけ検出済み（即採用するか、任意で一時停止確認へ進める）。
    SingleCandidateReady(PairEvidence),
    /// Step B-1: 利用者が曲を一時停止するのを待機中（最大 15 秒、または手動 `[止めました]`）。
    AwaitingPause {
        started_at: Instant,
        active_pairs: Vec<[usize; 2]>,
    },
    /// Step B-2: 一時停止を確認済み。先頭 0.5 秒の余韻を捨ててから 1.5 秒計測する。
    MeasuringPause {
        started_at: Instant,
        active_pairs: Vec<[usize; 2]>,
    },
    /// Step B-3: 利用者が曲を再び再生するのを待機中（最大 15 秒、または手動 `[再生しました]`）。
    AwaitingResume {
        started_at: Instant,
        active_pairs: Vec<[usize; 2]>,
    },
    /// Step B-4: 再再生の立ち上がりを 2 秒計測中。
    MeasuringResume {
        started_at: Instant,
        active_pairs: Vec<[usize; 2]>,
    },
    /// 完了（採用・やり直し・詳細設定へ分岐）。
    Finished(ProbeOutcome),
}

/// 再生→（必要なら一時停止→再再生）の相関判定を行う純粋状態機械。
#[derive(Clone, Debug)]
pub struct ChannelProbeSession {
    stream_generation: u64,
    last_seq: Option<u64>,
    phase: ProbePhase,
    /// 観測された最大有効ステレオ組数（奇数チャンネル時に存在しない右チャンネルを組まない）。
    observed_pairs: usize,
    step_a_samples: usize,
    pause_samples: usize,
    resume_samples: usize,
    /// 各組が連続して「停止状態」を保っている開始時刻（自動検出の持続判定用）。
    drop_since: [Option<Instant>; MAX_PROBE_PAIRS],
    /// 各組が連続して「再再生状態」を保っている開始時刻（自動検出の持続判定用）。
    resume_since: [Option<Instant>; MAX_PROBE_PAIRS],
    play1: [f32; MAX_PROBE_PAIRS],
    pause: [f32; MAX_PROBE_PAIRS],
    play2: [f32; MAX_PROBE_PAIRS],
}

impl ChannelProbeSession {
    /// 指定ストリーム世代で Step A（再生中観測）を開始する。
    pub fn start(stream_generation: u64, now: Instant) -> Self {
        Self {
            stream_generation,
            last_seq: None,
            phase: ProbePhase::ObservingPlayback { started_at: now },
            observed_pairs: 0,
            step_a_samples: 0,
            pause_samples: 0,
            resume_samples: 0,
            drop_since: [None; MAX_PROBE_PAIRS],
            resume_since: [None; MAX_PROBE_PAIRS],
            play1: [0.0; MAX_PROBE_PAIRS],
            pause: [0.0; MAX_PROBE_PAIRS],
            play2: [0.0; MAX_PROBE_PAIRS],
        }
    }

    /// 現在の進行段階を返す。
    pub fn phase(&self) -> &ProbePhase {
        &self.phase
    }

    /// Step A で 1 組だけ見つかった状態から、任意で Step B（一時停止確認）へ進む。
    pub fn verify_single_with_pause(&mut self, now: Instant) -> bool {
        let ProbePhase::SingleCandidateReady(evidence) = self.phase else {
            return false;
        };
        self.pause = [0.0; MAX_PROBE_PAIRS];
        self.play2 = [0.0; MAX_PROBE_PAIRS];
        self.pause_samples = 0;
        self.resume_samples = 0;
        self.drop_since = [None; MAX_PROBE_PAIRS];
        self.resume_since = [None; MAX_PROBE_PAIRS];
        self.phase = ProbePhase::AwaitingPause {
            started_at: now,
            active_pairs: vec![evidence.pair],
        };
        true
    }

    /// 利用者が「曲を止めました」ボタンを押したときに一時停止計測へ移る。
    pub fn mark_paused(&mut self, now: Instant) -> bool {
        let ProbePhase::AwaitingPause { active_pairs, .. } = &self.phase else {
            return false;
        };
        self.pause = [0.0; MAX_PROBE_PAIRS];
        self.pause_samples = 0;
        self.drop_since = [None; MAX_PROBE_PAIRS];
        self.phase = ProbePhase::MeasuringPause {
            started_at: now,
            active_pairs: active_pairs.clone(),
        };
        true
    }

    /// 利用者が「もう一度再生しました」ボタンを押したときに再再生計測へ移る。
    pub fn mark_resumed(&mut self, now: Instant) -> bool {
        let ProbePhase::AwaitingResume { active_pairs, .. } = &self.phase else {
            return false;
        };
        self.play2 = [0.0; MAX_PROBE_PAIRS];
        self.resume_samples = 0;
        self.resume_since = [None; MAX_PROBE_PAIRS];
        self.phase = ProbePhase::MeasuringResume {
            started_at: now,
            active_pairs: active_pairs.clone(),
        };
        true
    }

    /// 探索をキャンセルする（既に確定済みの `Finished` 結果は上書きしない）。
    pub fn cancel(&mut self) {
        if !matches!(self.phase, ProbePhase::Finished(_)) {
            self.phase = ProbePhase::Finished(ProbeOutcome::Cancelled);
        }
    }

    /// エンジンからのチャンネル探索サンプルを取り込み、状態を進める。
    pub fn ingest(&mut self, sample: ProbeSample<'_>, now: Instant) -> &ProbePhase {
        if sample.stream_generation != self.stream_generation {
            return &self.phase;
        }
        if self.last_seq.is_some_and(|prev| sample.seq <= prev) {
            return &self.phase;
        }
        self.last_seq = Some(sample.seq);

        let (pair_count, pair_peaks) = collapse_stereo_peaks(sample.peaks);
        self.observed_pairs = self.observed_pairs.max(pair_count);

        match &self.phase {
            ProbePhase::ObservingPlayback { started_at } => {
                self.step_a_samples += 1;
                accumulate_max(&mut self.play1, &pair_peaks, pair_count);
                if now.saturating_duration_since(*started_at) >= PLAYBACK_WINDOW {
                    self.finish_step_a(now);
                }
            }
            ProbePhase::AwaitingPause {
                started_at,
                active_pairs,
            } => {
                // 活性組のうち 1 組が AUTO_TRANSITION_HOLD 以上連続して落ちたときだけ自動で停止計測へ移る。
                let mut sustained_drop = false;
                for &pair in active_pairs {
                    let idx = pair[0] / 2;
                    let p1 = self.play1[idx];
                    let cur = pair_peaks[idx];
                    let dropped =
                        cur <= PAUSE_SILENCE_THRESHOLD || (p1 / cur.max(1e-6)) >= PAUSE_DROP_RATIO;
                    if dropped {
                        let since = *self.drop_since[idx].get_or_insert(now);
                        if now.saturating_duration_since(since) >= AUTO_TRANSITION_HOLD {
                            sustained_drop = true;
                        }
                    } else {
                        self.drop_since[idx] = None;
                    }
                }
                if sustained_drop {
                    self.pause = [0.0; MAX_PROBE_PAIRS];
                    self.pause_samples = 0;
                    self.drop_since = [None; MAX_PROBE_PAIRS];
                    self.phase = ProbePhase::MeasuringPause {
                        started_at: now,
                        active_pairs: active_pairs.clone(),
                    };
                } else if now.saturating_duration_since(*started_at) >= USER_ACTION_TIMEOUT {
                    self.phase = ProbePhase::Finished(ProbeOutcome::TimedOut);
                }
            }
            ProbePhase::MeasuringPause {
                started_at,
                active_pairs,
            } => {
                let elapsed = now.saturating_duration_since(*started_at);
                // 先頭 0.5 秒はフェードやリバーブ余韻を除外する。
                if elapsed >= PAUSE_SETTLE {
                    self.pause_samples += 1;
                    accumulate_max(&mut self.pause, &pair_peaks, pair_count);
                }
                if elapsed >= PAUSE_SETTLE + PAUSE_MEASURE_WINDOW {
                    if self.pause_samples == 0 {
                        self.phase = ProbePhase::Finished(ProbeOutcome::NoTelemetry);
                    } else {
                        self.resume_since = [None; MAX_PROBE_PAIRS];
                        self.phase = ProbePhase::AwaitingResume {
                            started_at: now,
                            active_pairs: active_pairs.clone(),
                        };
                    }
                }
            }
            ProbePhase::AwaitingResume {
                started_at,
                active_pairs,
            } => {
                // 停止中に落ちていた組が AUTO_TRANSITION_HOLD 以上連続して立ち上がったら自動で再再生計測へ移る。
                let mut sustained_resume = false;
                for &pair in active_pairs {
                    let idx = pair[0] / 2;
                    let cur = pair_peaks[idx];
                    let paused = self.pause[idx];
                    let resumed = cur >= ACTIVE_THRESHOLD
                        && (paused <= PAUSE_SILENCE_THRESHOLD
                            || (cur / paused.max(1e-6)) >= PAUSE_DROP_RATIO);
                    if resumed {
                        let since = *self.resume_since[idx].get_or_insert(now);
                        if now.saturating_duration_since(since) >= AUTO_TRANSITION_HOLD {
                            sustained_resume = true;
                        }
                    } else {
                        self.resume_since[idx] = None;
                    }
                }
                if sustained_resume {
                    self.play2 = [0.0; MAX_PROBE_PAIRS];
                    self.resume_samples = 1;
                    accumulate_max(&mut self.play2, &pair_peaks, pair_count);
                    self.resume_since = [None; MAX_PROBE_PAIRS];
                    self.phase = ProbePhase::MeasuringResume {
                        started_at: now,
                        active_pairs: active_pairs.clone(),
                    };
                } else if now.saturating_duration_since(*started_at) >= USER_ACTION_TIMEOUT {
                    self.phase = ProbePhase::Finished(ProbeOutcome::TimedOut);
                }
            }
            ProbePhase::MeasuringResume {
                started_at,
                active_pairs,
            } => {
                self.resume_samples += 1;
                accumulate_max(&mut self.play2, &pair_peaks, pair_count);
                if now.saturating_duration_since(*started_at) >= RESUME_MEASURE_WINDOW {
                    self.finish_step_b(active_pairs.clone());
                }
            }
            ProbePhase::SingleCandidateReady(_) | ProbePhase::Finished(_) => {}
        }
        &self.phase
    }

    /// 時刻経過だけを進める（サンプルが途絶えた場合のタイムアウト・無通知判定用）。
    pub fn tick(&mut self, now: Instant) -> &ProbePhase {
        match &self.phase {
            ProbePhase::ObservingPlayback { started_at }
                if now.saturating_duration_since(*started_at) >= PLAYBACK_WINDOW =>
            {
                self.finish_step_a(now);
            }
            ProbePhase::AwaitingPause { started_at, .. }
            | ProbePhase::AwaitingResume { started_at, .. }
                if now.saturating_duration_since(*started_at) >= USER_ACTION_TIMEOUT =>
            {
                self.phase = ProbePhase::Finished(ProbeOutcome::TimedOut);
            }
            ProbePhase::MeasuringPause {
                started_at,
                active_pairs,
            } if now.saturating_duration_since(*started_at)
                >= PAUSE_SETTLE + PAUSE_MEASURE_WINDOW =>
            {
                if self.pause_samples == 0 {
                    self.phase = ProbePhase::Finished(ProbeOutcome::NoTelemetry);
                } else {
                    self.resume_since = [None; MAX_PROBE_PAIRS];
                    self.phase = ProbePhase::AwaitingResume {
                        started_at: now,
                        active_pairs: active_pairs.clone(),
                    };
                }
            }
            ProbePhase::MeasuringResume {
                started_at,
                active_pairs,
            } if now.saturating_duration_since(*started_at) >= RESUME_MEASURE_WINDOW => {
                self.finish_step_b(active_pairs.clone());
            }
            _ => {}
        }
        &self.phase
    }

    fn finish_step_a(&mut self, now: Instant) {
        if self.step_a_samples == 0 {
            self.phase = ProbePhase::Finished(ProbeOutcome::NoTelemetry);
            return;
        }
        let active: Vec<[usize; 2]> = self.play1[..self.observed_pairs]
            .iter()
            .enumerate()
            .filter(|(_, &peak)| peak >= ACTIVE_THRESHOLD)
            .map(|(idx, _)| [idx * 2, idx * 2 + 1])
            .collect();
        self.phase = match active.len() {
            0 => ProbePhase::Finished(ProbeOutcome::NoSignalDetected),
            1 => {
                let pair = active[0];
                let idx = pair[0] / 2;
                ProbePhase::SingleCandidateReady(PairEvidence {
                    pair,
                    play1_peak: self.play1[idx],
                    pause_peak: None,
                    play2_peak: None,
                })
            }
            _ => {
                self.drop_since = [None; MAX_PROBE_PAIRS];
                ProbePhase::AwaitingPause {
                    started_at: now,
                    active_pairs: active,
                }
            }
        };
    }

    fn finish_step_b(&mut self, active_pairs: Vec<[usize; 2]>) {
        if self.resume_samples == 0 {
            self.phase = ProbePhase::Finished(ProbeOutcome::NoTelemetry);
            return;
        }
        let candidates =
            evaluate_correlated_pairs(&active_pairs, &self.play1, &self.pause, &self.play2);
        self.phase = match candidates.len() {
            0 => ProbePhase::Finished(ProbeOutcome::NoCorrelatedPair),
            1 => ProbePhase::Finished(ProbeOutcome::ConfirmedSingle(candidates[0])),
            _ => ProbePhase::Finished(ProbeOutcome::MultipleCandidates(candidates)),
        };
    }
}

/// 偶数ペアのみステレオ組として畳み込む（奇数チャンネル時に存在しない右チャンネルを捏造しない）。
fn collapse_stereo_peaks(peaks: &[f32]) -> (usize, [f32; MAX_PROBE_PAIRS]) {
    let pair_count = (peaks.len() / 2).min(MAX_PROBE_PAIRS);
    let mut out = [0.0f32; MAX_PROBE_PAIRS];
    for (idx, slot) in out.iter_mut().take(pair_count).enumerate() {
        let l = peaks[idx * 2];
        let r = peaks[idx * 2 + 1];
        let lv = if l.is_finite() && l >= 0.0 { l } else { 0.0 };
        let rv = if r.is_finite() && r >= 0.0 { r } else { 0.0 };
        *slot = lv.max(rv);
    }
    (pair_count, out)
}

fn accumulate_max(
    acc: &mut [f32; MAX_PROBE_PAIRS],
    sample: &[f32; MAX_PROBE_PAIRS],
    pair_count: usize,
) {
    for (dst, &src) in acc
        .iter_mut()
        .zip(sample.iter())
        .take(pair_count.min(MAX_PROBE_PAIRS))
    {
        if src > *dst {
            *dst = src;
        }
    }
}

fn evaluate_correlated_pairs(
    active_pairs: &[[usize; 2]],
    play1: &[f32; MAX_PROBE_PAIRS],
    pause: &[f32; MAX_PROBE_PAIRS],
    play2: &[f32; MAX_PROBE_PAIRS],
) -> Vec<PairEvidence> {
    let mut matched = Vec::new();
    for &pair in active_pairs {
        let idx = pair[0] / 2;
        let p1 = play1[idx];
        let ps = pause[idx];
        let p2 = play2[idx];
        let valid_play = p1 >= ACTIVE_THRESHOLD && p2 >= ACTIVE_THRESHOLD;
        let clear_drop = ps <= PAUSE_SILENCE_THRESHOLD
            || ((p1 / ps.max(1e-6)) >= PAUSE_DROP_RATIO && (p2 / ps.max(1e-6)) >= PAUSE_DROP_RATIO);
        if valid_play && clear_drop {
            matched.push(PairEvidence {
                pair,
                play1_peak: p1,
                pause_peak: Some(ps),
                play2_peak: Some(p2),
            });
        }
    }
    matched
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(peaks: &[(usize, f32)]) -> [f32; 32] {
        let mut buf = [0.0f32; 32];
        for &(ch, val) in peaks {
            buf[ch] = val;
        }
        buf
    }

    #[test]
    fn zero_telemetry_is_distinguished_from_silence() {
        let t0 = Instant::now();
        let mut probe = ChannelProbeSession::start(1, t0);
        probe.tick(t0 + PLAYBACK_WINDOW);
        assert_eq!(
            probe.phase(),
            &ProbePhase::Finished(ProbeOutcome::NoTelemetry)
        );

        let mut probe_silent = ChannelProbeSession::start(1, t0);
        let quiet = frame(&[(6, 0.002), (7, 0.002)]);
        probe_silent.ingest(
            ProbeSample {
                stream_generation: 1,
                seq: 1,
                peaks: &quiet,
            },
            t0 + PLAYBACK_WINDOW,
        );
        assert_eq!(
            probe_silent.phase(),
            &ProbePhase::Finished(ProbeOutcome::NoSignalDetected)
        );
    }

    #[test]
    fn single_active_pair_offers_instant_shortcut_and_ignores_odd_tail_channel() {
        let t0 = Instant::now();
        let mut probe = ChannelProbeSession::start(1, t0);
        // 3ch のみ（組 0-1 は無音、奇数末尾 ch 2 にだけ音）→ 存在しない ch 3 を捏造しない。
        let odd_only = [0.0, 0.0, 0.8];
        probe.ingest(
            ProbeSample {
                stream_generation: 1,
                seq: 1,
                peaks: &odd_only,
            },
            t0 + PLAYBACK_WINDOW,
        );
        assert_eq!(
            probe.phase(),
            &ProbePhase::Finished(ProbeOutcome::NoSignalDetected)
        );

        let mut probe2 = ChannelProbeSession::start(1, t0);
        let music = frame(&[(6, 0.45), (7, 0.42)]);
        probe2.ingest(
            ProbeSample {
                stream_generation: 1,
                seq: 1,
                peaks: &music,
            },
            t0 + PLAYBACK_WINDOW,
        );
        assert!(matches!(
            probe2.phase(),
            ProbePhase::SingleCandidateReady(ev) if ev.pair == [6, 7]
        ));
        assert!(probe2.verify_single_with_pause(t0 + PLAYBACK_WINDOW));
        assert!(matches!(probe2.phase(), ProbePhase::AwaitingPause { .. }));
    }

    #[test]
    fn brief_mic_silence_does_not_auto_trigger_pause_or_misclassify_mic_as_music() {
        let t0 = Instant::now();
        let mut probe = ChannelProbeSession::start(10, t0);

        // Step A: マイク (1/2) と音楽 (7/8) が同時に鳴っている。
        let both = frame(&[(0, 0.25), (1, 0.24), (6, 0.50), (7, 0.48)]);
        probe.ingest(
            ProbeSample {
                stream_generation: 10,
                seq: 1,
                peaks: &both,
            },
            t0 + PLAYBACK_WINDOW,
        );
        assert!(matches!(probe.phase(), ProbePhase::AwaitingPause { .. }));

        // マイクが一瞬（300ms）黙っても AUTO_TRANSITION_HOLD (700ms) 未満なので誤発火しない。
        let music_only = frame(&[(6, 0.50), (7, 0.48)]);
        let t1 = t0 + PLAYBACK_WINDOW + Duration::from_millis(200);
        probe.ingest(
            ProbeSample {
                stream_generation: 10,
                seq: 2,
                peaks: &music_only,
            },
            t1,
        );
        probe.ingest(
            ProbeSample {
                stream_generation: 10,
                seq: 3,
                peaks: &music_only,
            },
            t1 + Duration::from_millis(300),
        );
        assert!(matches!(probe.phase(), ProbePhase::AwaitingPause { .. }));

        // マイクが再び発話すると drop_since がリセットされる。
        probe.ingest(
            ProbeSample {
                stream_generation: 10,
                seq: 4,
                peaks: &both,
            },
            t1 + Duration::from_millis(400),
        );
        assert!(matches!(probe.phase(), ProbePhase::AwaitingPause { .. }));

        // 利用者が手動で「止めました」を押し、7/8 だけが止まる。
        let t_pause = t1 + Duration::from_secs(2);
        assert!(probe.mark_paused(t_pause));

        // 先頭 0.5 秒のフェード余韻は除外。
        probe.ingest(
            ProbeSample {
                stream_generation: 10,
                seq: 5,
                peaks: &frame(&[(0, 0.25), (6, 0.30)]),
            },
            t_pause + Duration::from_millis(200),
        );
        let paused_music = frame(&[(0, 0.22), (6, 0.001), (7, 0.001)]);
        probe.ingest(
            ProbeSample {
                stream_generation: 10,
                seq: 6,
                peaks: &paused_music,
            },
            t_pause + PAUSE_SETTLE + Duration::from_millis(500),
        );
        let t_wait_resume = t_pause + PAUSE_SETTLE + PAUSE_MEASURE_WINDOW;
        probe.ingest(
            ProbeSample {
                stream_generation: 10,
                seq: 7,
                peaks: &paused_music,
            },
            t_wait_resume,
        );
        assert!(matches!(probe.phase(), ProbePhase::AwaitingResume { .. }));

        // 再再生が 700ms 持続してから MeasuringResume へ進み、7/8 が確定する。
        let t_resume_start = t_wait_resume + Duration::from_secs(1);
        probe.ingest(
            ProbeSample {
                stream_generation: 10,
                seq: 8,
                peaks: &both,
            },
            t_resume_start,
        );
        assert!(matches!(probe.phase(), ProbePhase::AwaitingResume { .. }));
        let t_resume_entered = t_resume_start + AUTO_TRANSITION_HOLD;
        probe.ingest(
            ProbeSample {
                stream_generation: 10,
                seq: 9,
                peaks: &both,
            },
            t_resume_entered,
        );
        assert!(matches!(probe.phase(), ProbePhase::MeasuringResume { .. }));
        probe.ingest(
            ProbeSample {
                stream_generation: 10,
                seq: 10,
                peaks: &both,
            },
            t_resume_entered + RESUME_MEASURE_WINDOW,
        );

        match probe.phase() {
            ProbePhase::Finished(ProbeOutcome::ConfirmedSingle(ev)) => {
                assert_eq!(ev.pair, [6, 7]);
                assert!(ev.pause_peak.unwrap() <= PAUSE_SILENCE_THRESHOLD);
            }
            other => panic!("7/8 だけが確定すべき: {other:?}"),
        }

        // 確定済みの Finished 結果は cancel() で上書きされない。
        probe.cancel();
        assert!(matches!(
            probe.phase(),
            ProbePhase::Finished(ProbeOutcome::ConfirmedSingle(ev)) if ev.pair == [6, 7]
        ));
    }

    #[test]
    fn multiple_correlated_buses_and_timeout_work_reliably() {
        let t0 = Instant::now();
        let mut probe = ChannelProbeSession::start(2, t0);
        let dual = frame(&[(6, 0.4), (8, 0.35)]);

        // 古い世代のサンプルは無視。
        probe.ingest(
            ProbeSample {
                stream_generation: 1,
                seq: 99,
                peaks: &dual,
            },
            t0 + PLAYBACK_WINDOW,
        );
        assert!(matches!(
            probe.phase(),
            ProbePhase::ObservingPlayback { .. }
        ));

        probe.ingest(
            ProbeSample {
                stream_generation: 2,
                seq: 1,
                peaks: &dual,
            },
            t0 + PLAYBACK_WINDOW,
        );
        let t_drop0 = t0 + PLAYBACK_WINDOW + Duration::from_secs(1);
        let silent = frame(&[]);
        // 持続ドロップで自動遷移。
        probe.ingest(
            ProbeSample {
                stream_generation: 2,
                seq: 2,
                peaks: &silent,
            },
            t_drop0,
        );
        let t_pause = t_drop0 + AUTO_TRANSITION_HOLD;
        probe.ingest(
            ProbeSample {
                stream_generation: 2,
                seq: 3,
                peaks: &silent,
            },
            t_pause,
        );
        assert!(matches!(probe.phase(), ProbePhase::MeasuringPause { .. }));

        // 逆順 seq は無視。
        probe.ingest(
            ProbeSample {
                stream_generation: 2,
                seq: 2,
                peaks: &dual,
            },
            t_pause + PAUSE_SETTLE + Duration::from_millis(200),
        );
        let t_resume_wait = t_pause + PAUSE_SETTLE + PAUSE_MEASURE_WINDOW;
        probe.ingest(
            ProbeSample {
                stream_generation: 2,
                seq: 4,
                peaks: &silent,
            },
            t_resume_wait,
        );
        assert!(probe.mark_resumed(t_resume_wait + Duration::from_millis(500)));
        let t_resumed = t_resume_wait + Duration::from_millis(500);
        probe.ingest(
            ProbeSample {
                stream_generation: 2,
                seq: 5,
                peaks: &dual,
            },
            t_resumed + RESUME_MEASURE_WINDOW,
        );

        match probe.phase() {
            ProbePhase::Finished(ProbeOutcome::MultipleCandidates(list)) => {
                assert_eq!(list.len(), 2);
                assert_eq!(list[0].pair, [6, 7]);
                assert_eq!(list[1].pair, [8, 9]);
            }
            other => panic!("複数候補として返すべき: {other:?}"),
        }

        // タイムアウト確認。
        let mut timeout_probe = ChannelProbeSession::start(3, t0);
        timeout_probe.ingest(
            ProbeSample {
                stream_generation: 3,
                seq: 1,
                peaks: &dual,
            },
            t0 + PLAYBACK_WINDOW,
        );
        timeout_probe.tick(t0 + PLAYBACK_WINDOW + USER_ACTION_TIMEOUT);
        assert_eq!(
            timeout_probe.phase(),
            &ProbePhase::Finished(ProbeOutcome::TimedOut)
        );
    }
}

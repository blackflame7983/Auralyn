//! 非永続バッファ段階試行の状態機械（GPUI 非依存）。
//!
//! 仕様 4.6 の安全ルールと公平比較条件を純粋モデルとして保証する：
//! - 試行中は `last_audio_config.json`・履歴・LKG を書き換えない（`is_freezing_lkg()` で凍結）。
//! - 要求バッファと実バッファの不一致は、エンジン側が元構成を復元した上で `DriverFixed` を返す。
//! - 無音区間（出力ピーク −40 dBFS 未満・ミュート・音量 0%・停止・窓非表示）およびスリープ復帰ジャンプを除外し、
//!   連続した 60 秒実再生窓（5 秒超の中断で窓をリセット）を計測してエンジンの 60 秒統計窓と一致させる。
//! - 60 秒到達後は `AwaitingFinalStats` で最新の最終統計応答を待ってから判定し、欠測を改善と誤認しない。
//! - 計測中に VST・バイパス・プリセットが変更された場合は `Invalidated` とし、誤帰属を防ぐ。
//! - 確定保存・ロールバック失敗時は試行 ID と復旧操作を保持したまま再試行・復元できる。

use crate::diagnostics::Stats;
use crate::known_good::FLOWING_PEAK_THRESHOLD;
use crate::session::{Event, Phase};
use auralyn_core::stability::{
    evaluate_trial_verdict, BufferStep, TrialVerdict, TrialWindowMetrics,
};
use std::time::Instant;

/// 比較計測の対象とする実再生時間（秒・無音区間は除外）。
pub const TRIAL_MEASURE_SECS: f32 = 60.0;

/// メーター通知間隔の上限（これを超えるジャンプはスリープ復帰や停止とみなし加算しない）。
const MAX_METER_GAP_SECS: f32 = 2.0;

/// 連続した無音・中断がこの秒数を超えたら 60 秒窓をやり直し、エンジンの直近 60 秒統計窓とずれないようにする。
const CONTIGUOUS_GAP_RESET_SECS: f32 = 5.0;

/// 1段大きいバッファを試せない理由。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrialBlocker {
    /// ASIO のドライバーがバッファを固定している。
    DriverFixed { current: u32 },
    /// 試せる段がもう無い。
    NoLarger,
    /// 音声が動いていない（開始・停止の途中を含む）。
    Busy,
    /// 操作ロック中。
    Locked,
    /// 通過確認かチャンネルの探索の途中。
    Verifying,
}

/// 試すバッファ、または試せない理由。待っても変わらない理由を先に伝える。
pub fn trial_start(
    step: &BufferStep,
    phase: Phase,
    locked: bool,
    verifying: bool,
) -> Result<u32, TrialBlocker> {
    let next = match step {
        BufferStep::Try(step) => step.proposed_buffer_size,
        BufferStep::DriverFixed {
            current_buffer_size,
        } => {
            return Err(TrialBlocker::DriverFixed {
                current: *current_buffer_size,
            })
        }
        BufferStep::NoLarger => return Err(TrialBlocker::NoLarger),
    };
    if phase != Phase::Running {
        Err(TrialBlocker::Busy)
    } else if locked {
        Err(TrialBlocker::Locked)
    } else if verifying {
        Err(TrialBlocker::Verifying)
    } else {
        Ok(next)
    }
}

/// エンジンからの非永続試行開始結果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrialStartOutcome {
    /// 要求どおりのバッファサイズで試行を開始した。
    Started { actual_buffer: u32 },
    /// 要求バッファが反映されなかったため、エンジン側で元構成へ復元済み。
    DriverFixed {
        requested: u32,
        actual: u32,
        is_asio: bool,
    },
}

/// 試行の開始か復元の失敗と、そのときのエンジンの状態。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrialFailure {
    pub message: String,
    /// 音声が動いている（断った・元へ戻した・止められず試行の構成のまま）。
    pub running: bool,
    /// エンジンが試行を持ったままで、元に戻す操作をもう一度送れる。
    pub restorable: bool,
}

impl TrialFailure {
    /// 断ったときは開始の結果が別に届かないので、待っている画面を今の稼働状態へ戻す。
    pub fn settles(&self, phase: Phase) -> Option<Event> {
        (phase == Phase::Starting).then_some(if self.running {
            Event::Started
        } else {
            Event::Stopped
        })
    }

    /// 戻せる試行が残っていれば、試行の ID を持ったまま再試行を待つ。
    fn phase(self, trial_id: u64) -> TrialPhase {
        if self.restorable {
            TrialPhase::RollbackFailed {
                trial_id,
                message: self.message,
            }
        } else {
            TrialPhase::StartFailed {
                message: self.message,
            }
        }
    }
}

/// バッファ試行の状態。
#[derive(Clone, Debug, Default, PartialEq)]
pub enum TrialPhase {
    #[default]
    Idle,
    /// 非永続の試行開始を要求し、実際の `Started.buffer_size` 応答を待っている。
    StartingTrial {
        trial_id: u64,
        requested_buffer: u32,
        before: TrialWindowMetrics,
    },
    /// 要求バッファが反映されず、元構成へ復元済み（ASIO 固定バッファまたは WASAPI 代替適用）。
    DriverFixed {
        requested_buffer: u32,
        actual_buffer: u32,
        is_asio: bool,
    },
    /// 変更後バッファで連続 60 秒の実再生窓を計測中（無音・ミュート・音量 0%・窓非表示を除外）。
    Measuring {
        trial_id: u64,
        actual_buffer: u32,
        before: TrialWindowMetrics,
        active_secs: f32,
        target_secs: f32,
        gap_secs: f32,
        latest_late: u64,
        latest_underflow: u64,
        latest_max_jitter_us: u64,
        last_meter_at: Option<Instant>,
        last_tick_at: Option<Instant>,
    },
    /// 60 秒到達後、最終の `ReadStats` 応答を待ってから判定する。
    AwaitingFinalStats {
        trial_id: u64,
        actual_buffer: u32,
        active_secs: f32,
        before: TrialWindowMetrics,
        latest_max_jitter_us: u64,
    },
    /// 最終統計を取得できなかった（0 扱いで改善と誤認せず再取得または復元を案内する）。
    StatsUnavailable {
        trial_id: u64,
        actual_buffer: u32,
        before: TrialWindowMetrics,
    },
    /// 計測中に VST やプリセットなど比較条件が変化したため計測を無効化した。
    Invalidated {
        trial_id: u64,
        actual_buffer: u32,
        before: TrialWindowMetrics,
    },
    /// 前後の同一実再生時間比較が完了し、利用者の判断を待つ。
    Comparing {
        trial_id: u64,
        actual_buffer: u32,
        before: TrialWindowMetrics,
        after: TrialWindowMetrics,
        verdict: TrialVerdict,
    },
    /// 確定保存を実行中（二重操作を防ぐ）。
    Committing {
        trial_id: u64,
        actual_buffer: u32,
        before: TrialWindowMetrics,
        after: TrialWindowMetrics,
        verdict: TrialVerdict,
    },
    /// 確定保存に失敗（元構成へのロールバックと再保存を保持）。
    CommitFailed {
        trial_id: u64,
        actual_buffer: u32,
        before: TrialWindowMetrics,
        after: TrialWindowMetrics,
        verdict: TrialVerdict,
        message: String,
    },
    /// 元の構成へ復元中。
    RollingBack { trial_id: u64 },
    /// 復元に失敗（再ロールバック操作を保持）。
    RollbackFailed { trial_id: u64, message: String },
    /// 試行に失敗した（エンジンに戻すべき試行は残っていない）。
    StartFailed { message: String },
}

/// 毎フレーム計測へ渡す入力。
#[derive(Clone, Copy, Debug)]
pub struct TrialTickInput {
    pub running: bool,
    pub muted: bool,
    pub output_gain_positive: bool,
    pub window_hidden: bool,
    /// 新着メーター通知があるフレームだけ `Some((input_peak, output_peak))`。
    pub fresh_peaks: Option<(f32, f32)>,
}

/// バッファ段階試行のセッション管理。
#[derive(Clone, Debug, Default)]
pub struct BufferTrialSession {
    phase: TrialPhase,
    next_id: u64,
}

impl BufferTrialSession {
    pub fn phase(&self) -> &TrialPhase {
        &self.phase
    }

    /// エンジン側で未確定の試行が有効な状態の ID を返す。
    pub fn active_trial_id(&self) -> Option<u64> {
        match &self.phase {
            TrialPhase::StartingTrial { trial_id, .. }
            | TrialPhase::Measuring { trial_id, .. }
            | TrialPhase::AwaitingFinalStats { trial_id, .. }
            | TrialPhase::StatsUnavailable { trial_id, .. }
            | TrialPhase::Invalidated { trial_id, .. }
            | TrialPhase::Comparing { trial_id, .. }
            | TrialPhase::Committing { trial_id, .. }
            | TrialPhase::CommitFailed { trial_id, .. }
            | TrialPhase::RollingBack { trial_id, .. }
            | TrialPhase::RollbackFailed { trial_id, .. } => Some(*trial_id),
            TrialPhase::Idle | TrialPhase::DriverFixed { .. } | TrialPhase::StartFailed { .. } => {
                None
            }
        }
    }

    /// 試行中（LKG 自動・明示更新、通過確認・探索・手動接続変更を凍結すべき状態）か。
    pub fn is_freezing_lkg(&self) -> bool {
        self.active_trial_id().is_some()
    }

    /// 開始・復元・保存などエンジン応答を待っている過渡状態か。
    pub fn is_transitioning(&self) -> bool {
        matches!(
            self.phase,
            TrialPhase::StartingTrial { .. }
                | TrialPhase::RollingBack { .. }
                | TrialPhase::Committing { .. }
        )
    }

    /// 計測中で定期的な統計ポーリングが必要か。
    pub fn needs_stats_poll(&self) -> bool {
        matches!(self.phase, TrialPhase::Measuring { .. })
    }

    /// 新しい非永続バッファ試行を開始要求する。払い出した `trial_id` を返す。
    pub fn begin(
        &mut self,
        original_actual_buffer: u32,
        requested_buffer: u32,
        before_stats: &Stats,
    ) -> u64 {
        self.next_id = self.next_id.wrapping_add(1).max(1);
        let trial_id = self.next_id;
        let health = before_stats.health.unwrap_or_default();
        let before = TrialWindowMetrics {
            buffer_size: original_actual_buffer,
            active_playback_secs: health.window_secs.max(1) as f32,
            late_count: health.recent_late,
            underflow_count: health.recent_underflow,
            // 累計グリッチは窓比較と尺度が違うため比較対象から外す。
            glitch_delta: 0,
            max_jitter_us: before_stats.max_jitter_us,
        };
        self.phase = TrialPhase::StartingTrial {
            trial_id,
            requested_buffer,
            before,
        };
        trial_id
    }

    /// エンジンからの試行開始応答を反映する。
    pub fn on_trial_started(
        &mut self,
        trial_id: u64,
        result: Result<TrialStartOutcome, TrialFailure>,
        now: Instant,
    ) {
        let TrialPhase::StartingTrial {
            trial_id: expected,
            before,
            ..
        } = self.phase.clone()
        else {
            return;
        };
        if trial_id != expected {
            return;
        }
        match result {
            Ok(TrialStartOutcome::DriverFixed {
                requested,
                actual,
                is_asio,
            }) => {
                self.phase = TrialPhase::DriverFixed {
                    requested_buffer: requested,
                    actual_buffer: actual,
                    is_asio,
                };
            }
            Ok(TrialStartOutcome::Started { actual_buffer }) => {
                self.phase = TrialPhase::Measuring {
                    trial_id,
                    actual_buffer,
                    before,
                    active_secs: 0.0,
                    target_secs: TRIAL_MEASURE_SECS,
                    gap_secs: 0.0,
                    latest_late: 0,
                    latest_underflow: 0,
                    latest_max_jitter_us: 0,
                    last_meter_at: None,
                    last_tick_at: Some(now),
                };
            }
            Err(failure) => self.phase = failure.phase(trial_id),
        }
    }

    /// 計測中に VST 並び・バイパス・プリセットなど比較条件が変わったら計測を無効化する。
    pub fn on_conditions_changed(&mut self) {
        match self.phase.clone() {
            TrialPhase::Measuring {
                trial_id,
                actual_buffer,
                before,
                ..
            }
            | TrialPhase::AwaitingFinalStats {
                trial_id,
                actual_buffer,
                before,
                ..
            } => {
                self.phase = TrialPhase::Invalidated {
                    trial_id,
                    actual_buffer,
                    before,
                };
            }
            _ => {}
        }
    }

    /// 無効化後・統計欠測後に同じ試行バッファのまま 60 秒計測をやり直す。
    pub fn restart_measuring(&mut self, now: Instant) -> bool {
        match self.phase.clone() {
            TrialPhase::Invalidated {
                trial_id,
                actual_buffer,
                before,
            }
            | TrialPhase::StatsUnavailable {
                trial_id,
                actual_buffer,
                before,
            } => {
                self.phase = TrialPhase::Measuring {
                    trial_id,
                    actual_buffer,
                    before,
                    active_secs: 0.0,
                    target_secs: TRIAL_MEASURE_SECS,
                    gap_secs: 0.0,
                    latest_late: 0,
                    latest_underflow: 0,
                    latest_max_jitter_us: 0,
                    last_meter_at: None,
                    last_tick_at: Some(now),
                };
                true
            }
            _ => false,
        }
    }

    /// 最終統計欠測から最終統計の再取得を要求する。
    pub fn retry_final_stats(&mut self) -> bool {
        let TrialPhase::StatsUnavailable {
            trial_id,
            actual_buffer,
            before,
        } = self.phase.clone()
        else {
            return false;
        };
        self.phase = TrialPhase::AwaitingFinalStats {
            trial_id,
            actual_buffer,
            active_secs: TRIAL_MEASURE_SECS,
            before,
            latest_max_jitter_us: 0,
        };
        true
    }

    /// 稼働統計の応答を反映する。`AwaitingFinalStats` 中は最終応答で初めて `Comparing` へ遷移する。
    pub fn ingest_stats(&mut self, stats: Option<&Stats>) {
        match &mut self.phase {
            TrialPhase::Measuring {
                latest_late,
                latest_underflow,
                latest_max_jitter_us,
                ..
            } => {
                if let Some(s) = stats {
                    *latest_max_jitter_us = (*latest_max_jitter_us).max(s.max_jitter_us);
                    if let Some(health) = s.health {
                        *latest_late = health.recent_late;
                        *latest_underflow = health.recent_underflow;
                    }
                }
            }
            TrialPhase::AwaitingFinalStats {
                trial_id,
                actual_buffer,
                active_secs,
                before,
                latest_max_jitter_us,
            } => {
                let Some(s) = stats else {
                    self.phase = TrialPhase::StatsUnavailable {
                        trial_id: *trial_id,
                        actual_buffer: *actual_buffer,
                        before: before.clone(),
                    };
                    return;
                };
                let Some(health) = s.health else {
                    self.phase = TrialPhase::StatsUnavailable {
                        trial_id: *trial_id,
                        actual_buffer: *actual_buffer,
                        before: before.clone(),
                    };
                    return;
                };
                let max_jitter_us = (*latest_max_jitter_us).max(s.max_jitter_us);
                let after = TrialWindowMetrics {
                    buffer_size: *actual_buffer,
                    active_playback_secs: (*active_secs).max(health.window_secs.max(1) as f32),
                    late_count: health.recent_late,
                    underflow_count: health.recent_underflow,
                    glitch_delta: 0,
                    max_jitter_us,
                };
                let verdict = evaluate_trial_verdict(before, &after);
                self.phase = TrialPhase::Comparing {
                    trial_id: *trial_id,
                    actual_buffer: *actual_buffer,
                    before: before.clone(),
                    after,
                    verdict,
                };
            }
            _ => {}
        }
    }

    /// 毎フレームの実再生時間を進める。60 秒到達で `AwaitingFinalStats` へ移った瞬間だけ `true` を返す。
    pub fn tick(&mut self, input: TrialTickInput, now: Instant) -> bool {
        let TrialPhase::Measuring {
            trial_id,
            actual_buffer,
            before,
            active_secs,
            target_secs,
            gap_secs,
            latest_max_jitter_us,
            last_meter_at,
            last_tick_at,
            ..
        } = &mut self.phase
        else {
            return false;
        };

        let tick_dt = last_tick_at
            .map(|prev| now.saturating_duration_since(prev).as_secs_f32())
            .unwrap_or(0.0);
        *last_tick_at = Some(now);

        let playing_conditions =
            input.running && !input.muted && input.output_gain_positive && !input.window_hidden;

        if !playing_conditions {
            *last_meter_at = None;
            *gap_secs += tick_dt;
            if *gap_secs >= CONTIGUOUS_GAP_RESET_SECS {
                *active_secs = 0.0;
                *gap_secs = 0.0;
            }
            return false;
        }

        // 新着メーター通知が来たフレームだけ実再生時間・無音判定を更新する。
        if let Some((_in_peak, out_peak)) = input.fresh_peaks {
            let audible = out_peak.is_finite() && out_peak >= FLOWING_PEAK_THRESHOLD;
            let meter_dt = last_meter_at
                .map(|prev| now.saturating_duration_since(prev).as_secs_f32())
                .unwrap_or(0.0);
            *last_meter_at = Some(now);

            // スリープ復帰や長時間の通知途絶（> 2 秒）は加算せず中断扱いとする。
            if meter_dt > MAX_METER_GAP_SECS {
                *gap_secs += meter_dt;
                if *gap_secs >= CONTIGUOUS_GAP_RESET_SECS {
                    *active_secs = 0.0;
                    *gap_secs = 0.0;
                }
                return false;
            }

            if audible {
                *active_secs += meter_dt;
                *gap_secs = 0.0;
            } else {
                *gap_secs += meter_dt;
                if *gap_secs >= CONTIGUOUS_GAP_RESET_SECS {
                    *active_secs = 0.0;
                    *gap_secs = 0.0;
                }
            }
        } else if tick_dt > MAX_METER_GAP_SECS {
            *last_meter_at = None;
            *gap_secs += tick_dt;
            if *gap_secs >= CONTIGUOUS_GAP_RESET_SECS {
                *active_secs = 0.0;
                *gap_secs = 0.0;
            }
        }

        if *active_secs >= *target_secs {
            self.phase = TrialPhase::AwaitingFinalStats {
                trial_id: *trial_id,
                actual_buffer: *actual_buffer,
                active_secs: *active_secs,
                before: before.clone(),
                latest_max_jitter_us: *latest_max_jitter_us,
            };
            return true;
        }
        false
    }

    /// 確定保存を開始し、対象 `trial_id` を返す（二重操作を防止）。
    pub fn begin_commit(&mut self) -> Option<u64> {
        match self.phase.clone() {
            TrialPhase::Comparing {
                trial_id,
                actual_buffer,
                before,
                after,
                verdict,
            }
            | TrialPhase::CommitFailed {
                trial_id,
                actual_buffer,
                before,
                after,
                verdict,
                ..
            } => {
                self.phase = TrialPhase::Committing {
                    trial_id,
                    actual_buffer,
                    before,
                    after,
                    verdict,
                };
                Some(trial_id)
            }
            _ => None,
        }
    }

    pub fn on_committed(&mut self, trial_id: u64, result: Result<(), String>) {
        let TrialPhase::Committing {
            trial_id: expected,
            actual_buffer,
            before,
            after,
            verdict,
        } = self.phase.clone()
        else {
            return;
        };
        if trial_id != expected {
            return;
        }
        self.phase = match result {
            Ok(()) => TrialPhase::Idle,
            Err(message) => TrialPhase::CommitFailed {
                trial_id,
                actual_buffer,
                before,
                after,
                verdict,
                message,
            },
        };
    }

    /// ロールバック開始時に `trial_id` を返して `RollingBack` へ移る。
    pub fn begin_rollback(&mut self) -> Option<u64> {
        let trial_id = match self.phase {
            TrialPhase::Measuring { trial_id, .. }
            | TrialPhase::AwaitingFinalStats { trial_id, .. }
            | TrialPhase::StatsUnavailable { trial_id, .. }
            | TrialPhase::Invalidated { trial_id, .. }
            | TrialPhase::Comparing { trial_id, .. }
            | TrialPhase::CommitFailed { trial_id, .. }
            | TrialPhase::RollbackFailed { trial_id, .. } => trial_id,
            _ => return None,
        };
        self.phase = TrialPhase::RollingBack { trial_id };
        Some(trial_id)
    }

    pub fn on_rolled_back(&mut self, trial_id: u64, result: Result<(), TrialFailure>) {
        if self.phase != (TrialPhase::RollingBack { trial_id }) {
            return;
        }
        self.phase = match result {
            Ok(()) => TrialPhase::Idle,
            Err(failure) => failure.phase(trial_id),
        };
    }

    /// この試行の開始か復元の応答を待っているか。
    pub fn awaits(&self, trial_id: u64) -> bool {
        match self.phase {
            TrialPhase::StartingTrial { trial_id: id, .. }
            | TrialPhase::RollingBack { trial_id: id } => id == trial_id,
            _ => false,
        }
    }

    /// 開始の操作に使う状態。応答を待つ間はエンジンがまだ止めて始め直している途中なので、途切れて止まっていても
    /// 結果を待っているものとして扱う（ここで始めると、古い試行の応答が新しい開始の結果に見える）。
    pub fn start_phase(&self, phase: Phase) -> Phase {
        if phase.can_start() && self.is_transitioning() {
            Phase::Starting
        } else {
            phase
        }
    }

    /// 音声が止まった。応答を待っている試行と戻せる試行は、エンジンが元の構成を持っているので ID を残す。
    pub fn on_audio_stopped(&mut self) {
        if !matches!(
            self.phase,
            TrialPhase::StartingTrial { .. }
                | TrialPhase::RollingBack { .. }
                | TrialPhase::RollbackFailed { .. }
        ) {
            self.reset();
        }
    }

    /// 案内・失敗表示を閉じる。
    pub fn reset(&mut self) {
        self.phase = TrialPhase::Idle;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diagnostics::Health;
    use std::time::Duration;

    fn sample_stats(late: u64, underflow: u64, glitches: u64) -> Stats {
        Stats {
            loaded: 2,
            enabled: 2,
            pending_unload: 0,
            burned: 0,
            max_jitter_us: 2_000,
            glitches,
            added_delay: (0, 0),
            health: Some(Health {
                recent_late: late,
                recent_underflow: underflow,
                window_secs: 60,
            }),
        }
    }

    fn failed(message: &str, running: bool, restorable: bool) -> TrialFailure {
        TrialFailure {
            message: message.into(),
            running,
            restorable,
        }
    }

    #[test]
    fn a_refused_trial_returns_the_screen_to_the_running_audio() {
        let mut session = BufferTrialSession::default();
        let id = session.begin(128, 256, &sample_stats(12, 3, 5));
        let refused = failed("busy", true, false);
        let waiting = Phase::Running.next(Event::RestartRequested);
        assert_eq!(
            refused.settles(waiting).map(|event| waiting.next(event)),
            Some(Phase::Running)
        );
        session.on_trial_started(id, Err(refused), Instant::now());
        assert_eq!(
            session.phase(),
            &TrialPhase::StartFailed {
                message: "busy".into()
            }
        );
        assert!(!session.is_freezing_lkg());
        // 開始の結果が先に届いていれば、画面はもう合っている。
        assert_eq!(failed("busy", true, true).settles(Phase::Running), None);
        assert_eq!(failed("busy", false, true).settles(Phase::Stopped), None);
        assert_eq!(
            failed("busy", false, true).settles(Phase::Starting),
            Some(Event::Stopped)
        );
    }

    #[test]
    fn a_trial_that_could_not_be_restored_keeps_its_id_for_a_retry() {
        let mut session = BufferTrialSession::default();
        let id = session.begin(128, 256, &sample_stats(12, 3, 5));
        session.on_trial_started(id, Err(failed("busy", false, true)), Instant::now());
        assert!(session.is_freezing_lkg());
        assert_eq!(session.begin_rollback(), Some(id));

        // エンジンがもう試行を持っていなければ、再試行を出し続けない。
        session.on_rolled_back(id, Err(failed("gone", true, false)));
        assert_eq!(session.begin_rollback(), None);
        assert!(!session.is_freezing_lkg());
    }

    #[test]
    fn a_stop_before_the_answer_keeps_the_trial_restorable() {
        let mut session = BufferTrialSession::default();
        let id = session.begin(128, 256, &sample_stats(12, 3, 5));
        session.on_audio_stopped();
        assert!(session.awaits(id));
        assert!(!session.awaits(id + 1), "別の試行の応答");
        session.on_trial_started(id, Err(failed("unplugged", false, true)), Instant::now());
        assert_eq!(session.begin_rollback(), Some(id));
        session.on_audio_stopped();
        assert!(session.awaits(id));
        session.on_rolled_back(id, Err(failed("unplugged", false, true)));
        session.on_audio_stopped();
        assert_eq!(session.begin_rollback(), Some(id));
        session.on_rolled_back(id, Ok(()));

        // 計測に入っていれば、止まったところで終える。
        let id = session.begin(128, 256, &sample_stats(12, 3, 5));
        let started = TrialStartOutcome::Started { actual_buffer: 256 };
        session.on_trial_started(id, Ok(started), Instant::now());
        session.on_audio_stopped();
        assert_eq!(session.phase(), &TrialPhase::Idle);
    }

    #[test]
    fn a_new_start_waits_for_the_answer_to_the_trial() {
        let mut session = BufferTrialSession::default();
        assert_eq!(session.start_phase(Phase::Stopped), Phase::Stopped);
        let id = session.begin(128, 256, &sample_stats(12, 3, 5));
        session.on_audio_stopped();
        assert!(!session.start_phase(Phase::Stopped).can_start());
        assert_eq!(session.start_phase(Phase::Running), Phase::Running);
        // 応答が届けば、戻せなかった試行が残っていても始められる。
        session.on_trial_started(id, Err(failed("unplugged", false, true)), Instant::now());
        assert!(session.start_phase(Phase::Stopped).can_start());
        assert_eq!(session.begin_rollback(), Some(id));
        assert!(!session.start_phase(Phase::Stopped).can_start());
        session.on_rolled_back(id, Ok(()));
        assert!(session.start_phase(Phase::Stopped).can_start());
    }

    #[test]
    fn a_trial_that_cannot_start_says_why() {
        let step = BufferStep::Try(auralyn_core::stability::BufferStepProposal {
            current_buffer_size: 128,
            proposed_buffer_size: 256,
            sample_rate_hz: 48_000,
            current_latency_ms: 2.7,
            proposed_latency_ms: 5.3,
            added_latency_ms: 2.6,
        });
        for (phase, locked, verifying, expected) in [
            (Phase::Running, false, false, Ok(256)),
            (Phase::Running, true, true, Err(TrialBlocker::Locked)),
            (Phase::Running, false, true, Err(TrialBlocker::Verifying)),
            (Phase::Starting, true, true, Err(TrialBlocker::Busy)),
        ] {
            assert_eq!(trial_start(&step, phase, locked, verifying), expected);
        }
        // 待っても変わらない理由は、ロックや確認中より先に伝える。
        let fixed = BufferStep::DriverFixed {
            current_buffer_size: 64,
        };
        assert_eq!(
            trial_start(&fixed, Phase::Running, true, true),
            Err(TrialBlocker::DriverFixed { current: 64 })
        );
        assert_eq!(
            trial_start(&BufferStep::NoLarger, Phase::Running, true, true),
            Err(TrialBlocker::NoLarger)
        );
    }

    #[test]
    fn driver_fixed_distinguishes_asio_and_wasapi_and_unfreezes_lkg() {
        let mut session = BufferTrialSession::default();
        let t0 = Instant::now();
        let id = session.begin(64, 128, &sample_stats(12, 4, 10));
        assert!(session.is_freezing_lkg());

        session.on_trial_started(
            id,
            Ok(TrialStartOutcome::DriverFixed {
                requested: 128,
                actual: 64,
                is_asio: true,
            }),
            t0,
        );
        assert_eq!(
            session.phase(),
            &TrialPhase::DriverFixed {
                requested_buffer: 128,
                actual_buffer: 64,
                is_asio: true,
            }
        );
        // エンジン側が元構成を復元済みなので凍結は解除されている。
        assert!(!session.is_freezing_lkg());
    }

    #[test]
    fn awaits_final_stats_after_contiguous_60s_and_rejects_missing_stats() {
        let mut session = BufferTrialSession::default();
        let t0 = Instant::now();
        let id = session.begin(128, 256, &sample_stats(15, 4, 200));
        session.on_trial_started(
            id,
            Ok(TrialStartOutcome::Started { actual_buffer: 256 }),
            t0,
        );

        // 出力音量 0% では入力が鳴っていても積算されない。
        for sec in 1..=10 {
            assert!(!session.tick(
                TrialTickInput {
                    running: true,
                    muted: false,
                    output_gain_positive: false,
                    window_hidden: false,
                    fresh_peaks: Some((0.5, 0.0)),
                },
                t0 + Duration::from_secs(sec),
            ));
        }
        // 60 秒連続の有効出力（1 秒刻みで新着メーター到着）。
        let mut reached = false;
        for sec in 11..=75 {
            if session.tick(
                TrialTickInput {
                    running: true,
                    muted: false,
                    output_gain_positive: true,
                    window_hidden: false,
                    fresh_peaks: Some((0.2, 0.2)),
                },
                t0 + Duration::from_secs(sec),
            ) {
                reached = true;
                break;
            }
        }
        assert!(reached);
        assert!(matches!(
            session.phase(),
            TrialPhase::AwaitingFinalStats { .. }
        ));

        // 統計欠測なら改善と誤認せず StatsUnavailable になる。
        session.ingest_stats(None);
        assert!(matches!(
            session.phase(),
            TrialPhase::StatsUnavailable { .. }
        ));

        // 再取得で有効な最終統計が届けば Comparing へ遷移。
        assert!(session.retry_final_stats());
        session.ingest_stats(Some(&sample_stats(1, 0, 205)));
        let TrialPhase::Comparing {
            verdict,
            before,
            after,
            ..
        } = session.phase()
        else {
            panic!("expected Comparing");
        };
        assert_eq!(*verdict, TrialVerdict::Improved);
        assert_eq!(before.glitch_delta, 0);
        assert_eq!(after.glitch_delta, 0);
    }

    #[test]
    fn long_pause_resets_contiguous_window_and_sleep_jump_is_not_counted() {
        let mut session = BufferTrialSession::default();
        let t0 = Instant::now();
        let id = session.begin(128, 256, &sample_stats(12, 3, 5));
        session.on_trial_started(
            id,
            Ok(TrialStartOutcome::Started { actual_buffer: 256 }),
            t0,
        );

        // 20 秒再生
        for sec in 0..=20 {
            session.tick(
                TrialTickInput {
                    running: true,
                    muted: false,
                    output_gain_positive: true,
                    window_hidden: false,
                    fresh_peaks: Some((0.2, 0.2)),
                },
                t0 + Duration::from_secs(sec),
            );
        }
        // スリープ復帰（10 秒ジャンプ）→ 加算されず、5 秒超の中断により窓リセット。
        session.tick(
            TrialTickInput {
                running: true,
                muted: false,
                output_gain_positive: true,
                window_hidden: false,
                fresh_peaks: Some((0.2, 0.2)),
            },
            t0 + Duration::from_secs(30),
        );
        let TrialPhase::Measuring { active_secs, .. } = session.phase() else {
            panic!("expected Measuring");
        };
        assert_eq!(*active_secs, 0.0);
    }

    #[test]
    fn condition_change_invalidates_and_commit_or_rollback_failure_keeps_recovery() {
        let mut session = BufferTrialSession::default();
        let t0 = Instant::now();
        let id = session.begin(128, 256, &sample_stats(12, 3, 5));
        session.on_trial_started(
            id,
            Ok(TrialStartOutcome::Started { actual_buffer: 256 }),
            t0,
        );

        // VST 変更で無効化
        session.on_conditions_changed();
        assert!(matches!(session.phase(), TrialPhase::Invalidated { .. }));
        assert!(session.restart_measuring(t0));

        // 60 秒経過 + 最終統計 -> Comparing
        for sec in 0..=62 {
            if session.tick(
                TrialTickInput {
                    running: true,
                    muted: false,
                    output_gain_positive: true,
                    window_hidden: false,
                    fresh_peaks: Some((0.2, 0.2)),
                },
                t0 + Duration::from_secs(sec),
            ) {
                break;
            }
        }
        session.ingest_stats(Some(&sample_stats(0, 0, 5)));

        // 保存開始 -> 二重保存拒否 -> 保存失敗しても CommitFailed でロールバック可能
        assert_eq!(session.begin_commit(), Some(id));
        assert_eq!(session.begin_commit(), None);
        session.on_committed(id, Err("disk full".into()));
        assert!(matches!(session.phase(), TrialPhase::CommitFailed { .. }));
        assert!(session.is_freezing_lkg());

        // ロールバック失敗しても RollbackFailed で再ロールバック可能
        assert_eq!(session.begin_rollback(), Some(id));
        session.on_rolled_back(id, Err(failed("busy", true, true)));
        assert!(matches!(session.phase(), TrialPhase::RollbackFailed { .. }));
        assert_eq!(session.begin_rollback(), Some(id));
        session.on_rolled_back(id, Ok(()));
        assert_eq!(session.phase(), &TrialPhase::Idle);
        assert!(!session.is_freezing_lkg());
    }
}

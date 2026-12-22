//! Last-Known-Good（実信号 60 秒継続判定）と通過確認テストの UI 状態機械。
//!
//! GPUI に依存しない純粋モデルとして、以下を守る：
//! - 単なる微小ノイズ（`!all(== 0.0)`）では `last_flowing_good` を記録しない（−40 dBFS 以上を 60 秒継続）。
//! - チャンネル探索・通過確認テスト・バッファ試行中は記録を凍結する。
//! - 通過確認テストの UI 状態は、緊急ミュート・音量変更・停止・画面離脱で即座に無効化する。

use auralyn_core::route_eval::PassThroughAnswer;
use std::time::{Duration, Instant};

/// `last_flowing_good` として認める最小ピーク（−40 dBFS = 0.01）。
pub const FLOWING_PEAK_THRESHOLD: f32 = 0.01;

/// `last_flowing_good` を記録するまでの継続実再生時間（60 秒）。
pub const FLOWING_SUSTAINED_DURATION: Duration = Duration::from_secs(60);

/// 曲の合間などの短い静寂を許容する上限（3 秒超の無音でリセット）。
pub const FLOWING_GAP_TOLERANCE: Duration = Duration::from_secs(3);

/// 通過確認テストの標準継続時間（秒）。
pub const PASS_THROUGH_DURATION_SECS: u32 = 10;

/// 実信号（入出力とも −40 dBFS 以上）の 60 秒継続を計測する純粋トラッカー。
#[derive(Clone, Debug, Default)]
pub struct FlowingGoodTracker {
    accumulated: Duration,
    last_tick: Option<Instant>,
    last_audible: Option<Instant>,
    recorded_this_session: bool,
}

/// トラッカーへ渡す現在フレームの条件。
#[derive(Clone, Copy, Debug)]
pub struct FlowingGoodInput {
    pub running: bool,
    pub muted: bool,
    pub output_gain_positive: bool,
    /// チャンネル探索・通過確認テスト・バッファ試行中は `true` にして更新を凍結する。
    pub frozen: bool,
    pub input_peak: f32,
    pub output_peak: f32,
}

impl FlowingGoodTracker {
    /// セッション停止・機器変更時に計測を初期化する。
    pub fn reset(&mut self) {
        self.accumulated = Duration::ZERO;
        self.last_tick = None;
        self.last_audible = None;
        self.recorded_this_session = false;
    }

    /// 毎 tick の更新を行い、今回のセッションで初めて 60 秒到達した瞬間だけ `true` を返す。
    pub fn update(&mut self, input: FlowingGoodInput, now: Instant) -> bool {
        if !input.running || input.muted || !input.output_gain_positive || input.frozen {
            self.accumulated = Duration::ZERO;
            self.last_tick = None;
            self.last_audible = None;
            if !input.running {
                self.recorded_this_session = false;
            }
            return false;
        }
        if self.recorded_this_session {
            return false;
        }
        let audible = input.input_peak.is_finite()
            && input.output_peak.is_finite()
            && input.input_peak >= FLOWING_PEAK_THRESHOLD
            && input.output_peak >= FLOWING_PEAK_THRESHOLD;

        if audible {
            if let Some(prev) = self.last_tick {
                let delta = now.saturating_duration_since(prev);
                // 長時間のスリープジャンプを 1 tick で 60 秒と誤算しないよう 1 秒へ丸める。
                self.accumulated += delta.min(Duration::from_secs(1));
            }
            self.last_audible = Some(now);
        } else if self
            .last_audible
            .is_none_or(|at| now.saturating_duration_since(at) > FLOWING_GAP_TOLERANCE)
        {
            self.accumulated = Duration::ZERO;
            self.last_audible = None;
        }
        self.last_tick = Some(now);

        if self.accumulated >= FLOWING_SUSTAINED_DURATION {
            self.recorded_this_session = true;
            return true;
        }
        false
    }
}

/// 通過確認テストの UI 側状態機械（実際の減衰・TTL 解除はエンジン側が独立所有する）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum PassThroughUi {
    #[default]
    Idle,
    /// エンジンへ開始コマンド送信済み、応答待ち。
    Starting { test_id: u64 },
    /// −24 dB 減衰中（最大 10 秒で自動解除。回答またはキャンセルでも即時解除）。
    Attenuating {
        test_id: u64,
        started_at: Instant,
        duration_secs: u32,
    },
    /// 減衰は終わったが、利用者の 4 択回答を待っている状態。
    AwaitingAnswer { test_id: u64 },
    /// 利用者が回答した（結果表示と次の一手へ）。
    Answered(PassThroughAnswer),
    /// 開始前提不足やエラーで中止。
    Failed(String),
}

impl PassThroughUi {
    /// 進行中（LKG 更新を凍結すべき状態）か。
    pub fn is_busy(&self) -> bool {
        matches!(self, Self::Starting { .. } | Self::Attenuating { .. })
    }

    /// テスト開始要求を送った直後の遷移。
    pub fn begin(&mut self, test_id: u64) {
        *self = Self::Starting { test_id };
    }

    /// エンジンからの開始応答を反映する。
    pub fn on_started(
        &mut self,
        test_id: u64,
        result: Result<(), String>,
        duration_secs: u32,
        now: Instant,
    ) {
        if !matches!(self, Self::Starting { test_id: cur } if *cur == test_id) {
            return;
        }
        match result {
            Ok(()) => {
                *self = Self::Attenuating {
                    test_id,
                    started_at: now,
                    duration_secs,
                };
            }
            Err(err) => {
                *self = Self::Failed(err);
            }
        }
    }

    /// 時刻経過を進める（10 秒経過で減衰表示を終了し回答待ちへ移る）。
    pub fn tick(&mut self, now: Instant) {
        if let Self::Attenuating {
            test_id,
            started_at,
            duration_secs,
        } = *self
        {
            if now.saturating_duration_since(started_at)
                >= Duration::from_secs(u64::from(duration_secs))
            {
                *self = Self::AwaitingAnswer { test_id };
            }
        }
    }

    /// 残り秒数（減衰中のみ）。
    pub fn remaining_secs(&self, now: Instant) -> Option<u32> {
        let Self::Attenuating {
            started_at,
            duration_secs,
            ..
        } = *self
        else {
            return None;
        };
        let total = Duration::from_secs(u64::from(duration_secs));
        let elapsed = now.saturating_duration_since(started_at);
        Some(
            total
                .saturating_sub(elapsed)
                .as_secs()
                .min(u64::from(duration_secs)) as u32,
        )
    }

    /// 利用者が 4 択を選んだとき（回答を記録し、呼び出し側で減衰解除を送る）。
    pub fn answer(&mut self, answer: PassThroughAnswer) -> bool {
        if matches!(self, Self::Attenuating { .. } | Self::AwaitingAnswer { .. }) {
            *self = Self::Answered(answer);
            true
        } else {
            false
        }
    }

    /// 緊急ミュート・音量変更・停止・画面離脱・キャンセルで即座に待機へ戻す。
    pub fn interrupt(&mut self) {
        if matches!(
            self,
            Self::Starting { .. } | Self::Attenuating { .. } | Self::AwaitingAnswer { .. }
        ) {
            *self = Self::Idle;
        }
    }

    /// 結果表示を閉じる。
    pub fn reset(&mut self) {
        *self = Self::Idle;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flowing_tracker_requires_minus_40_dbfs_for_60_seconds_and_respects_freeze() {
        let mut tracker = FlowingGoodTracker::default();
        let t0 = Instant::now();

        // −40 dBFS 未満の微小ノイズでは 120 秒経っても発火しない。
        for sec in 0..=120 {
            let fired = tracker.update(
                FlowingGoodInput {
                    running: true,
                    muted: false,
                    output_gain_positive: true,
                    frozen: false,
                    input_peak: 0.005,
                    output_peak: 0.005,
                },
                t0 + Duration::from_secs(sec),
            );
            assert!(!fired);
        }

        // 凍結中（通過確認テスト等）は積算しない。
        let t1 = t0 + Duration::from_secs(200);
        for sec in 0..=70 {
            assert!(!tracker.update(
                FlowingGoodInput {
                    running: true,
                    muted: false,
                    output_gain_positive: true,
                    frozen: true,
                    input_peak: 0.2,
                    output_peak: 0.2,
                },
                t1 + Duration::from_secs(sec),
            ));
        }

        // 60 秒連続で −40 dBFS 以上なら 1 回だけ発火する（2 秒の曲間ギャップも許容）。
        let t2 = t1 + Duration::from_secs(100);
        let mut fired_count = 0;
        for sec in 0..=70 {
            let quiet_gap = sec == 20 || sec == 21;
            let peak = if quiet_gap { 0.0 } else { 0.05 };
            if tracker.update(
                FlowingGoodInput {
                    running: true,
                    muted: false,
                    output_gain_positive: true,
                    frozen: false,
                    input_peak: peak,
                    output_peak: peak,
                },
                t2 + Duration::from_secs(sec),
            ) {
                fired_count += 1;
            }
        }
        assert_eq!(fired_count, 1);
    }

    #[test]
    fn pass_through_ui_transitions_and_interrupts_cleanly() {
        let mut ui = PassThroughUi::Idle;
        let t0 = Instant::now();
        ui.begin(1);
        assert!(ui.is_busy());

        ui.on_started(1, Ok(()), 10, t0);
        assert_eq!(ui.remaining_secs(t0 + Duration::from_secs(3)), Some(7));

        // 10 秒経過で回答待ちへ。
        ui.tick(t0 + Duration::from_secs(10));
        assert_eq!(ui, PassThroughUi::AwaitingAnswer { test_id: 1 });
        assert!(!ui.is_busy());

        // 回答で確定。
        assert!(ui.answer(PassThroughAnswer::ClearlyQuieter));
        assert_eq!(
            ui,
            PassThroughUi::Answered(PassThroughAnswer::ClearlyQuieter)
        );

        // 減衰中に割り込み（緊急ミュート等）が入ると即 Idle へ戻る。
        ui.begin(2);
        ui.on_started(2, Ok(()), 10, t0);
        ui.interrupt();
        assert_eq!(ui, PassThroughUi::Idle);
    }
}

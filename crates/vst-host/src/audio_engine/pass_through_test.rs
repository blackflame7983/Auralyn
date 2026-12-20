//! 通過確認テスト専用の独立 RT 一時相対減衰段（−24 dB・エンジン管理 TTL・無割当）。
//!
//! 既存の緊急ミュート（`muted`）・ユーザー出力音量（`output_gain`）・`gpui_levels.json` には
//! 一切触れず、独立した乗算段としてのみ動作する。
//! - 減衰量は常に −24 dB（完全ミュート 0.0 は使わない）。
//! - 期限（最大 10 秒）は RT コールバック内のサンプル数カウントで自動満了し、UI 停止・IPC 切断時も必ず元（1.0）へ戻る。
//! - 緊急ミュート・音量変更・停止・用途切替・ストリーム世代変更が起きたら即座に無効化し、緊急ミュートを絶対に外さない。
#![cfg_attr(not(test), deny(clippy::disallowed_methods, clippy::disallowed_types))]

use crate::audio_engine::gain_ramp::GainRamp;
use std::sync::atomic::{AtomicU64, Ordering};

/// 通過確認テストの一時相対減衰量（dB）。完全ミュートは使わない。
pub const ATTENUATION_DB: f32 = -24.0;

/// −24 dB のリニアゲイン倍率（`10^(-24/20) ≈ 0.06309573`）。
pub const ATTENUATION_LINEAR: f32 = 0.063_095_73;

/// 通過確認テストの最大継続時間（秒）。
pub const MAX_DURATION_SECS: u32 = 10;

/// 制御スレッドと RT 出力スレッド間で通過確認テストの状態をロックフリー共有する。
///
/// 世代と有効ビット・テスト ID・秒数を原子値で保持し、RT 側では一切の確保・ロックを行わない。
pub struct PassThroughControl {
    /// bit 0: active、bit 1..=63: command revision（単調増加）
    state: AtomicU64,
    /// 許可されたストリーム世代。異なる世代の RT コールバックでは絶対に減衰しない。
    stream_generation: AtomicU64,
    /// 現在のテスト ID（要求と結果の照合用）。
    test_id: AtomicU64,
    /// 要求継続時間（秒・1..=MAX_DURATION_SECS に丸める）。
    duration_secs: AtomicU64,
}

impl Default for PassThroughControl {
    fn default() -> Self {
        Self::new()
    }
}

impl PassThroughControl {
    pub fn new() -> Self {
        Self {
            state: AtomicU64::new(0),
            stream_generation: AtomicU64::new(0),
            test_id: AtomicU64::new(0),
            duration_secs: AtomicU64::new(0),
        }
    }

    /// 通過確認テストを開始する（継続時間は `1..=MAX_DURATION_SECS` 秒へ制限、`0` 秒は無効）。
    /// `muted` / `output_gain` には一切触れない。`fetch_update` で revision の単調増加を保証する。
    pub fn start(&self, test_id: u64, stream_generation: u64, duration_secs: u32) -> bool {
        if duration_secs == 0 {
            return false;
        }
        let clamped = u64::from(duration_secs.min(MAX_DURATION_SECS));
        self.stream_generation
            .store(stream_generation, Ordering::Release);
        self.test_id.store(test_id, Ordering::Release);
        self.duration_secs.store(clamped, Ordering::Release);
        let _ = self
            .state
            .try_update(Ordering::AcqRel, Ordering::Acquire, |raw| {
                let next_rev = (raw >> 1).wrapping_add(1);
                Some((next_rev << 1) | 1)
            });
        true
    }

    /// 利用者の回答・キャンセル・画面離脱で減衰を終了する。
    pub fn cancel(&self) {
        let _ = self
            .state
            .try_update(Ordering::AcqRel, Ordering::Acquire, |raw| {
                let next_rev = (raw >> 1).wrapping_add(1);
                Some(next_rev << 1)
            });
    }

    /// 緊急ミュート・出力音量変更・停止・用途切替などのユーザー操作により即座にテストを無効化する。
    /// 減衰解除のみを行い、緊急ミュートや変更後の音量には一切干渉しない。
    pub fn invalidate_on_user_action(&self) {
        self.cancel();
    }

    /// 指定ストリーム世代に対して現在アクティブか。
    pub fn is_active_for(&self, stream_generation: u64) -> bool {
        let raw = self.state.load(Ordering::Acquire);
        (raw & 1) == 1 && self.stream_generation.load(Ordering::Acquire) == stream_generation
    }

    /// 現在のテスト ID を返す。
    pub fn current_test_id(&self) -> u64 {
        self.test_id.load(Ordering::Acquire)
    }

    fn snapshot(&self) -> (u64, bool, u64, u64) {
        let raw = self.state.load(Ordering::Acquire);
        let active = (raw & 1) == 1;
        let rev = raw >> 1;
        let gen = self.stream_generation.load(Ordering::Acquire);
        let secs = self.duration_secs.load(Ordering::Acquire);
        (rev, active, gen, secs)
    }

    /// RT 側で TTL 満了したとき、同一リビジョンのままなら active ビットを 0 へ落とす。
    fn mark_expired_if_revision(&self, expected_rev: u64) {
        let expected = (expected_rev << 1) | 1;
        let next = expected_rev << 1;
        let _ = self
            .state
            .compare_exchange(expected, next, Ordering::AcqRel, Ordering::Acquire);
    }
}

/// RT 出力スレッドが所有する一時相対減衰器（完全無割当・20 ms 線形ランプ・サンプル精度 TTL）。
pub struct PassThroughAttenuator {
    sample_rate_hz: u32,
    stream_generation: u64,
    last_revision: u64,
    remaining_frames: u64,
    active_attenuation: bool,
    ramp: GainRamp,
}

impl PassThroughAttenuator {
    pub fn new(sample_rate_hz: u32, stream_generation: u64) -> Self {
        Self {
            sample_rate_hz: sample_rate_hz.max(1),
            stream_generation,
            last_revision: 0,
            remaining_frames: 0,
            active_attenuation: false,
            ramp: GainRamp::new(1.0, sample_rate_hz.max(1)),
        }
    }

    /// 制御側の最新状態をロックフリーで取り込み、現在ブロックの目標ゲインを決める。
    pub fn sync(&mut self, control: &PassThroughControl) {
        let (rev, active, target_gen, secs) = control.snapshot();
        if rev != self.last_revision {
            self.last_revision = rev;
            if active && target_gen == self.stream_generation && secs > 0 {
                let clamped_secs = secs.min(u64::from(MAX_DURATION_SECS));
                self.remaining_frames = clamped_secs.saturating_mul(u64::from(self.sample_rate_hz));
                self.active_attenuation = true;
                self.ramp.set_target(ATTENUATION_LINEAR);
            } else {
                self.remaining_frames = 0;
                self.active_attenuation = false;
                self.ramp.set_target(1.0);
            }
        } else if self.active_attenuation && (!active || target_gen != self.stream_generation) {
            self.remaining_frames = 0;
            self.active_attenuation = false;
            self.ramp.set_target(1.0);
        }
    }

    /// 1 フレーム分の相対倍率（`ATTENUATION_LINEAR..=1.0`）を返し、RT 側 TTL を進める。
    #[inline]
    pub fn next_frame_gain(&mut self, control: &PassThroughControl) -> f32 {
        if self.active_attenuation {
            if self.remaining_frames == 0 {
                self.active_attenuation = false;
                self.ramp.set_target(1.0);
                control.mark_expired_if_revision(self.last_revision);
            } else {
                self.remaining_frames -= 1;
                if self.remaining_frames == 0 {
                    self.active_attenuation = false;
                    self.ramp.set_target(1.0);
                    control.mark_expired_if_revision(self.last_revision);
                }
            }
        }
        self.ramp.next()
    }

    /// ステレオブロックへ独立した一時相対減衰を適用する（無割当・非ブロッキング）。
    pub fn process_stereo_block(
        &mut self,
        control: &PassThroughControl,
        left: &mut [f32],
        right: &mut [f32],
    ) {
        self.sync(control);
        let frames = left.len().min(right.len());
        for i in 0..frames {
            let gain = self.next_frame_gain(control);
            left[i] *= gain;
            right[i] *= gain;
        }
    }

    /// 現在減衰中か（ランプ解除前か）。
    pub fn is_attenuating(&self) -> bool {
        self.active_attenuation
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp_verification_allocator::allocation_counts;

    #[test]
    fn rt_attenuation_ramps_smoothly_expires_by_engine_ttl_and_never_allocates() {
        let rate = 48_000u32;
        let control = PassThroughControl::new();
        let mut rt = PassThroughAttenuator::new(rate, 7);

        let mut left = [1.0f32; 256];
        let mut right = [0.5f32; 256];

        // 開始前は等倍（1.0）のまま。
        assert_eq!(
            allocation_counts(|| {
                rt.process_stereo_block(&control, &mut left, &mut right);
            }),
            (0, 0)
        );
        assert_eq!(left[0], 1.0);
        assert_eq!(right[0], 0.5);

        // 1 秒テストを開始（要求 99 秒は MAX_DURATION_SECS=10 へ丸める確認も後で行う）。
        assert!(control.start(42, 7, 1));
        assert!(control.is_active_for(7));
        assert_eq!(control.current_test_id(), 42);

        // ランプ中＋保持＋TTL 満了＋ランプ復帰まで完全 0-alloc。
        let mut prev_gain = 1.0f32;
        let max_step = 1.0 / (rate as f32 * 0.020) + 1e-4;
        let mut min_seen = 1.0f32;

        let allocs = allocation_counts(|| {
            // 1.1 秒分（52,800 フレーム）回せば 1 秒 TTL 満了＋20ms 復帰が完了する。
            for _ in 0..52_800 {
                rt.sync(&control);
                let g = rt.next_frame_gain(&control);
                assert!(
                    (g - prev_gain).abs() <= max_step,
                    "急変が発生: prev={prev_gain}, cur={g}"
                );
                assert!((ATTENUATION_LINEAR - 1e-5..=1.0 + 1e-5).contains(&g));
                min_seen = min_seen.min(g);
                prev_gain = g;
            }
        });
        assert_eq!(allocs, (0, 0));
        assert!((min_seen - ATTENUATION_LINEAR).abs() < 1e-4);
        assert_eq!(prev_gain, 1.0);
        assert!(!rt.is_attenuating());
        // UI 側から cancel を呼ばなくてもエンジン側 TTL で自動終了している。
        assert!(!control.is_active_for(7));
    }

    #[test]
    fn user_action_invalidation_clamps_ttl_and_releases_attenuation_independently() {
        let rate = 48_000u32;
        let control = PassThroughControl::new();
        let mut rt = PassThroughAttenuator::new(rate, 3);

        // 上限超過（30秒）は 10 秒へクランプされる。
        assert!(control.start(100, 3, 30));
        rt.sync(&control);
        assert!(rt.is_attenuating());
        assert_eq!(
            rt.remaining_frames,
            u64::from(MAX_DURATION_SECS) * u64::from(rate)
        );

        // 減衰途中（20ms）で無効化を呼ぶと、独立減衰だけが 1.0 へ戻る。
        for _ in 0..960 {
            let _ = rt.next_frame_gain(&control);
        }
        control.invalidate_on_user_action();

        assert!(!control.is_active_for(3));
        let mut final_attenuation = 0.0f32;
        for _ in 0..1_200 {
            rt.sync(&control);
            final_attenuation = rt.next_frame_gain(&control);
        }
        assert_eq!(final_attenuation, 1.0);
        assert!(!rt.is_attenuating());
    }

    #[test]
    fn mismatched_stream_generation_and_zero_duration_never_attenuate() {
        let control = PassThroughControl::new();
        assert!(!control.start(1, 5, 0));

        assert!(control.start(2, 5, 5));
        // 別世代（世代 6）の RT コールバックでは絶対に減衰しない。
        let mut rt_other_gen = PassThroughAttenuator::new(48_000, 6);
        let mut left = [0.8f32; 64];
        let mut right = [0.8f32; 64];
        rt_other_gen.process_stereo_block(&control, &mut left, &mut right);
        assert_eq!(left[63], 0.8);
        assert!(!rt_other_gen.is_attenuating());
    }
}

//! 音切れ診断とバッファ段階試行の共有ドメイン契約（UI 非依存・JSON 契約）。
//!
//! GPUI・診断エンジン・将来の MCP ツール（`auralyn_get_stability_report` /
//! `auralyn_propose_buffer_trial`）が同じ閾値・段階候補・前後比較判定を使うための単一の正本。

use crate::routing::{Confidence, HealthStatus};
use serde::{Deserialize, Serialize};

/// 直近窓の遅着警告閾値（`processing_watch.rs`・`auralyn-ui-model/diagnostics.rs` と同一）。
pub const RECENT_LATE_WARN: u64 = 10;
/// 直近窓のアンダーフロー（音切れ）警告閾値。
pub const RECENT_UNDERFLOW_WARN: u64 = 3;

/// 段階試行で提案する標準バッファサイズ列（64 → 128 → 256 → 512）。
pub const STABLE_BUFFER_LADDER: [u32; 4] = [64, 128, 256, 512];

/// 稼働統計と現在設定から安定性レポートを組み立てるための入力。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StabilitySnapshot {
    pub running: bool,
    pub host: String,
    pub sample_rate_hz: Option<u32>,
    pub current_buffer_size: Option<u32>,
    pub buffer_size_range: Option<(u32, u32)>,
    pub active_vst_count: usize,
    pub compare_bypassed: bool,
    pub max_jitter_us: u64,
    pub total_glitches: u64,
    pub recent_late: Option<u64>,
    pub recent_underflow: Option<u64>,
    pub window_secs: Option<u32>,
}

/// 音切れ診断の総合状態。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StabilityStatus {
    Stopped,
    Healthy,
    Warning,
}

/// バッファサイズを 1 段階増やす試行案。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BufferStepProposal {
    pub current_buffer_size: u32,
    pub proposed_buffer_size: u32,
    pub sample_rate_hz: u32,
    pub current_latency_ms: f32,
    pub proposed_latency_ms: f32,
    pub added_latency_ms: f32,
}

/// 音切れ改善のための構造化推奨アクション（閉じた enum）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum StabilityRecommendation {
    /// バッファサイズを 1 段階大きくして非永続で試行する。
    TryBufferStep(BufferStepProposal),
    /// ドライバー側でバッファが固定されている（ASIO パネルで変更が必要）。
    AdjustDriverPanel { current_buffer_size: u32 },
    /// 既にバッファが大きい、または機器上限のため VST 負荷の切り分けへ進む。
    IsolateVstLoad,
}

/// 安定性診断の最終レポート（`auralyn_get_stability_report` 互換）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StabilityReport {
    pub status: StabilityStatus,
    pub confidence: Confidence,
    pub health: HealthStatus,
    pub recent_late: u64,
    pub recent_underflow: u64,
    pub window_secs: u32,
    pub max_jitter_us: u64,
    pub total_glitches: u64,
    pub recommendation: Option<StabilityRecommendation>,
}

/// 同一実再生時間窓（無音区間除外）で比較するための前後計測値。
/// `max_jitter_us` と `glitch_delta` は窓単位でない環境差を避けるため参考値とし、
/// 合否判定（[`evaluate_trial_verdict`]）は 1 分あたりの音切れ・遅着率のみで行う。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrialWindowMetrics {
    pub buffer_size: u32,
    pub active_playback_secs: f32,
    pub late_count: u64,
    pub underflow_count: u64,
    /// 参考値（合否判定には使わない）。
    pub glitch_delta: u64,
    /// 参考値（ストリーム開始来の最大値のため合否判定には使わない）。
    pub max_jitter_us: u64,
}

impl TrialWindowMetrics {
    /// 実再生 1 分あたりの遅着回数（無音・0 秒時は 0.0）。
    pub fn late_per_min(&self) -> f32 {
        per_minute(self.late_count, self.active_playback_secs)
    }

    /// 実再生 1 分あたりの音切れ（アンダーフロー）回数（無音・0 秒時は 0.0）。
    pub fn underflow_per_min(&self) -> f32 {
        per_minute(self.underflow_count, self.active_playback_secs)
    }
}

fn per_minute(count: u64, secs: f32) -> f32 {
    if !secs.is_finite() || secs <= 0.0 {
        return 0.0;
    }
    (count as f32) * 60.0 / secs
}

/// バッファ試行の前後比較判定。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TrialVerdict {
    /// 音切れ・遅着率が改善した。
    Improved,
    /// 目立った変化がない（VST 負荷切り分けの候補）。
    NoChange,
    /// 変化前より悪化した（元に戻すことを推奨）。
    Worse,
}

/// 現在のバッファサイズより 1 段階大きい安定値を返す。
/// 機器の許容範囲に収まらない場合や既に最大段（512 以上）の場合は `None`。
pub fn next_stable_buffer(current: u32, range: Option<(u32, u32)>) -> Option<u32> {
    let (min_buf, max_buf) = range.unwrap_or((1, u32::MAX));
    if min_buf >= max_buf {
        return None;
    }
    STABLE_BUFFER_LADDER
        .into_iter()
        .find(|&candidate| candidate > current && candidate >= min_buf && candidate <= max_buf)
}

/// バッファサイズとサンプルレートから 1 バッファ分の遅延（ms）を計算する。
pub fn buffer_latency_ms(buffer_size: u32, sample_rate_hz: u32) -> f32 {
    if sample_rate_hz == 0 {
        return 0.0;
    }
    (buffer_size as f32) * 1000.0 / (sample_rate_hz as f32)
}

/// 現在の稼働統計から音切れ診断と改善提案を生成する（副作用ゼロ）。
pub fn diagnose_stability(input: &StabilitySnapshot) -> StabilityReport {
    let recent_late = input.recent_late.unwrap_or(0);
    let recent_underflow = input.recent_underflow.unwrap_or(0);
    let window_secs = input.window_secs.unwrap_or(60);

    if !input.running {
        return StabilityReport {
            status: StabilityStatus::Stopped,
            confidence: Confidence::Unverified,
            health: HealthStatus::Ok,
            recent_late,
            recent_underflow,
            window_secs,
            max_jitter_us: input.max_jitter_us,
            total_glitches: input.total_glitches,
            recommendation: None,
        };
    }

    let has_health = input.recent_late.is_some() && input.recent_underflow.is_some();
    let warns = has_health
        && (recent_late >= RECENT_LATE_WARN || recent_underflow >= RECENT_UNDERFLOW_WARN);

    if !warns {
        return StabilityReport {
            status: StabilityStatus::Healthy,
            confidence: if has_health {
                Confidence::Verified
            } else {
                Confidence::Unverified
            },
            health: HealthStatus::Ok,
            recent_late,
            recent_underflow,
            window_secs,
            max_jitter_us: input.max_jitter_us,
            total_glitches: input.total_glitches,
            recommendation: None,
        };
    }

    let recommendation = build_recommendation(input);

    StabilityReport {
        status: StabilityStatus::Warning,
        confidence: Confidence::Verified,
        health: HealthStatus::ActionNeeded,
        recent_late,
        recent_underflow,
        window_secs,
        max_jitter_us: input.max_jitter_us,
        total_glitches: input.total_glitches,
        recommendation,
    }
}

/// 今のバッファから1段大きくできるか。音切れの警告の有無では変わらない。
#[derive(Debug, Clone, PartialEq)]
pub enum BufferStep {
    Try(BufferStepProposal),
    /// ASIO のドライバーがバッファを固定している。
    DriverFixed {
        current_buffer_size: u32,
    },
    /// 試せる段がもう無い（または今の大きさが分からない）。
    NoLarger,
}

/// 今の接続で試せる、1段大きいバッファ（副作用ゼロ）。
pub fn next_buffer_step(input: &StabilitySnapshot) -> BufferStep {
    let Some(current) = input.current_buffer_size else {
        return BufferStep::NoLarger;
    };
    // 固定範囲（min == max）を報告する ASIO は、ドライバーの設定画面でしか変えられない。
    if is_asio(input)
        && input
            .buffer_size_range
            .is_some_and(|(min_b, max_b)| min_b == max_b)
    {
        return BufferStep::DriverFixed {
            current_buffer_size: current,
        };
    }
    let Some(proposed) = next_stable_buffer(current, input.buffer_size_range) else {
        return BufferStep::NoLarger;
    };
    let rate = input.sample_rate_hz.filter(|&r| r > 0).unwrap_or(48_000);
    let current_ms = buffer_latency_ms(current, rate);
    let proposed_ms = buffer_latency_ms(proposed, rate);
    BufferStep::Try(BufferStepProposal {
        current_buffer_size: current,
        proposed_buffer_size: proposed,
        sample_rate_hz: rate,
        current_latency_ms: current_ms,
        proposed_latency_ms: proposed_ms,
        added_latency_ms: (proposed_ms - current_ms).max(0.0),
    })
}

fn is_asio(input: &StabilitySnapshot) -> bool {
    input.host.eq_ignore_ascii_case("asio")
}

fn build_recommendation(input: &StabilitySnapshot) -> Option<StabilityRecommendation> {
    match next_buffer_step(input) {
        BufferStep::Try(step) => return Some(StabilityRecommendation::TryBufferStep(step)),
        BufferStep::DriverFixed {
            current_buffer_size,
        } => {
            return Some(StabilityRecommendation::AdjustDriverPanel {
                current_buffer_size,
            })
        }
        BufferStep::NoLarger => {}
    }
    if input.active_vst_count > 0 && !input.compare_bypassed {
        Some(StabilityRecommendation::IsolateVstLoad)
    } else {
        input
            .current_buffer_size
            .filter(|_| is_asio(input))
            .map(|cur| StabilityRecommendation::AdjustDriverPanel {
                current_buffer_size: cur,
            })
    }
}

/// 変更前と変更後の同一実再生時間窓（1 分あたり発生率）を公平に比較する。
pub fn evaluate_trial_verdict(
    before: &TrialWindowMetrics,
    after: &TrialWindowMetrics,
) -> TrialVerdict {
    let u_before = before.underflow_per_min();
    let u_after = after.underflow_per_min();
    let l_before = before.late_per_min();
    let l_after = after.late_per_min();

    // 音切れ（アンダーフロー）率を最優先で比較する。
    let u_eps = 0.25;
    if u_after + u_eps < u_before {
        return TrialVerdict::Improved;
    }
    if u_after > u_before + u_eps {
        return TrialVerdict::Worse;
    }

    // アンダーフロー率が同程度なら遅着率を比較する（累計グリッチ・最大ジッターは参考値）。
    let l_eps = 1.0;
    if l_after + l_eps < l_before {
        return TrialVerdict::Improved;
    }
    if l_after > l_before + l_eps {
        return TrialVerdict::Worse;
    }

    TrialVerdict::NoChange
}

#[cfg(test)]
mod tests {
    use super::*;

    fn warning_snapshot() -> StabilitySnapshot {
        StabilitySnapshot {
            running: true,
            host: "WASAPI".into(),
            sample_rate_hz: Some(48_000),
            current_buffer_size: Some(128),
            buffer_size_range: Some((64, 1024)),
            active_vst_count: 2,
            compare_bypassed: false,
            max_jitter_us: 2_400,
            total_glitches: 5,
            recent_late: Some(12),
            recent_underflow: Some(4),
            window_secs: Some(60),
        }
    }

    #[test]
    fn proposes_next_step_with_latency_delta_when_warning() {
        let report = diagnose_stability(&warning_snapshot());
        assert_eq!(report.status, StabilityStatus::Warning);
        assert_eq!(report.confidence, Confidence::Verified);
        assert_eq!(report.health, HealthStatus::ActionNeeded);
        let Some(StabilityRecommendation::TryBufferStep(step)) = report.recommendation else {
            panic!("expected TryBufferStep");
        };
        assert_eq!(step.current_buffer_size, 128);
        assert_eq!(step.proposed_buffer_size, 256);
        assert!((step.added_latency_ms - 2.6667).abs() < 0.05);
    }

    #[test]
    fn healthy_and_stopped_snapshots_do_not_propose_trial() {
        let mut healthy = warning_snapshot();
        healthy.recent_late = Some(9);
        healthy.recent_underflow = Some(2);
        let rep = diagnose_stability(&healthy);
        assert_eq!(rep.status, StabilityStatus::Healthy);
        assert!(rep.recommendation.is_none());

        let mut stopped = warning_snapshot();
        stopped.running = false;
        let rep = diagnose_stability(&stopped);
        assert_eq!(rep.status, StabilityStatus::Stopped);
        assert_eq!(rep.confidence, Confidence::Unverified);
        assert!(rep.recommendation.is_none());
    }

    #[test]
    fn a_larger_buffer_can_be_tried_without_a_warning() {
        let mut healthy = warning_snapshot();
        healthy.recent_late = Some(0);
        healthy.recent_underflow = Some(0);
        assert!(diagnose_stability(&healthy).recommendation.is_none());
        let BufferStep::Try(step) = next_buffer_step(&healthy) else {
            panic!("警告が無くても1段大きくできる");
        };
        // 警告が出たときの提案と同じ段。
        assert_eq!(
            diagnose_stability(&warning_snapshot()).recommendation,
            Some(StabilityRecommendation::TryBufferStep(step))
        );

        healthy.current_buffer_size = Some(512);
        assert_eq!(next_buffer_step(&healthy), BufferStep::NoLarger);
        healthy.current_buffer_size = None;
        assert_eq!(next_buffer_step(&healthy), BufferStep::NoLarger);

        healthy.host = "ASIO".into();
        healthy.current_buffer_size = Some(64);
        healthy.buffer_size_range = Some((64, 64));
        assert_eq!(
            next_buffer_step(&healthy),
            BufferStep::DriverFixed {
                current_buffer_size: 64
            }
        );
    }

    #[test]
    fn fixed_asio_range_recommends_driver_panel_and_large_buffer_isolates_vst() {
        let mut fixed = warning_snapshot();
        fixed.host = "ASIO".into();
        fixed.current_buffer_size = Some(64);
        fixed.buffer_size_range = Some((64, 64));
        let rep = diagnose_stability(&fixed);
        assert_eq!(
            rep.recommendation,
            Some(StabilityRecommendation::AdjustDriverPanel {
                current_buffer_size: 64
            })
        );

        let mut large = warning_snapshot();
        large.current_buffer_size = Some(512);
        let rep = diagnose_stability(&large);
        assert_eq!(
            rep.recommendation,
            Some(StabilityRecommendation::IsolateVstLoad)
        );
    }

    #[test]
    fn verdict_compares_normalized_rates_fairly() {
        let before = TrialWindowMetrics {
            buffer_size: 128,
            active_playback_secs: 60.0,
            late_count: 15,
            underflow_count: 4,
            glitch_delta: 4,
            max_jitter_us: 3_000,
        };
        let improved = TrialWindowMetrics {
            buffer_size: 256,
            active_playback_secs: 60.0,
            late_count: 2,
            underflow_count: 0,
            glitch_delta: 0,
            max_jitter_us: 1_200,
        };
        let same = TrialWindowMetrics {
            buffer_size: 256,
            active_playback_secs: 30.0,
            late_count: 7,
            underflow_count: 2, // 4/min と同率
            glitch_delta: 4,
            max_jitter_us: 2_800,
        };
        let worse = TrialWindowMetrics {
            buffer_size: 256,
            active_playback_secs: 60.0,
            late_count: 18,
            underflow_count: 8,
            glitch_delta: 8,
            max_jitter_us: 4_500,
        };

        assert_eq!(
            evaluate_trial_verdict(&before, &improved),
            TrialVerdict::Improved
        );
        assert_eq!(
            evaluate_trial_verdict(&before, &same),
            TrialVerdict::NoChange
        );
        assert_eq!(evaluate_trial_verdict(&before, &worse), TrialVerdict::Worse);
    }
}

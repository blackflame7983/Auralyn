//! 設定の画面の診断：音声処理の稼働統計（読み込み済みの VST の数・最大ジッター・グリッチ回数・直近の遅着と音切れの可能性）。

/// 直近の遅着がこの回数以上なら多いと知らせる（`auralyn-core::stability` / `processing_watch.rs` と単一の正本を共有）。
pub use auralyn_core::stability::{RECENT_LATE_WARN, RECENT_UNDERFLOW_WARN};

/// 直近の遅着と、音切れの可能性（キューが空だった回数）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Health {
    pub recent_late: u64,
    pub recent_underflow: u64,
    pub window_secs: u32,
}

impl Health {
    pub fn warns(&self) -> bool {
        self.recent_late >= RECENT_LATE_WARN || self.recent_underflow >= RECENT_UNDERFLOW_WARN
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    pub loaded: u32,
    pub enabled: u32,
    pub pending_unload: u32,
    pub burned: u32,
    pub max_jitter_us: u64,
    pub glitches: u64,
    /// VST が申告した遅延とノイズ低減の計算上の遅延の小計（サンプル）と、その周波数で換算した長さ（µs）。
    /// 機器・バッファ・OBS の分は含まず、測った値でもない（docs/LATENCY_MEASUREMENTS.md）。
    pub added_delay: (u32, u64),
    pub health: Option<Health>,
}

impl Stats {
    /// 最大ジッターの表示（「1.23 ms」）。
    pub fn jitter(&self) -> String {
        format!("{:.2} ms", self.max_jitter_us as f64 / 1000.0)
    }

    /// 加工で増える遅延の表示（「12.3 ms（592 samples）」の、ms と samples）。
    pub fn added_delay(&self) -> (String, u32) {
        let (samples, us) = self.added_delay;
        (format!("{:.1}", us as f64 / 1000.0), samples)
    }
}

/// 配信ミックス（オケ・配信音を仕上げる VST）の診断。
/// 読めなかった項目（止まっている・使っていない）は `None`。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mix {
    /// オケを取得したフレーム数と、そのうち信号があったフレーム数。
    pub captured: Option<(u64, u64)>,
    pub queued: Option<u64>,
    pub correction_ppm: Option<i32>,
    pub discontinuities: Option<u64>,
    pub timestamp_errors: Option<u64>,
    pub nonfinite: Option<u64>,
    pub discarded: Option<u64>,
    pub primary_queued: Option<u64>,
    pub primary_correction_ppm: Option<i32>,
    pub underruns: Option<u64>,
    pub voice_frames: Option<u32>,
    pub attached: Option<bool>,
    pub ready: Option<bool>,
    pub failed: Option<bool>,
    pub packets: Option<u64>,
    pub sample_rate: Option<u32>,
    pub transport_frames: Option<u32>,
    pub declared_frames: Option<u32>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warns_at_the_same_bounds_as_the_engine() {
        let health = |late, underflow| Health {
            recent_late: late,
            recent_underflow: underflow,
            window_secs: 60,
        };
        assert!(!health(9, 2).warns());
        assert!(health(10, 0).warns());
        assert!(health(0, 3).warns());
    }

    #[test]
    fn jitter_is_shown_in_milliseconds() {
        let stats = Stats {
            max_jitter_us: 1234,
            ..Stats::default()
        };
        assert_eq!(stats.jitter(), "1.23 ms");
    }

    #[test]
    fn added_delay_is_shown_in_tenths_of_a_millisecond_with_samples() {
        let stats = Stats {
            added_delay: (592, 12_333),
            ..Stats::default()
        };
        assert_eq!(stats.added_delay(), ("12.3".to_owned(), 592));
        assert_eq!(Stats::default().added_delay(), ("0.0".to_owned(), 0));
    }
}

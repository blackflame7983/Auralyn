//! ホームの「声の通り道」の帯（DESIGN.md 10.5）。各段の ON/OFF と、いま下げている量。

use std::time::{Duration, Instant};

/// 一番強く下げた量を保つ時間。送信ごとの細かい揺れで数字が読めなくならないようにする。
pub const HOLD: Duration = Duration::from_millis(800);

/// 段の表示。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shown {
    Off,
    On,
    /// いま下げている量（dB、1 以上の整数）。
    Down(u32),
}

/// `held` は `Hold::amount`（止まっている間は `None`）。四捨五入して 1 dB に届かない量は出さない。
pub fn shown(on: bool, held: Option<f32>) -> Shown {
    if !on {
        return Shown::Off;
    }
    match held.map(f32::round) {
        Some(db) if db >= 1.0 => Shown::Down(db as u32),
        _ => Shown::On,
    }
}

/// 段が掛けたゲイン（dB、負が下げた）を受け、保つ時間のあいだは一番強く下げた量を出す。
#[derive(Clone, Copy, Debug, Default)]
pub struct Hold {
    amount: Option<f32>,
    at: Option<Instant>,
}

impl Hold {
    /// `gain_db` は段が働いていないとき `None`。
    pub fn receive(&mut self, gain_db: Option<f32>, now: Instant) {
        let amount = gain_db.filter(|db| db.is_finite()).map(|db| (-db).max(0.0));
        let expired = self
            .at
            .is_none_or(|at| now.saturating_duration_since(at) >= HOLD);
        let stronger = match (amount, self.amount) {
            (Some(new), Some(held)) => new >= held,
            (Some(_), None) => true,
            (None, _) => false,
        };
        if expired || stronger {
            self.amount = amount;
            self.at = amount.map(|_| now);
        }
    }

    pub fn amount(&self) -> Option<f32> {
        self.amount
    }
}

/// 帯の3つの段（ノイズ低減・声を整える・大きな音を抑える）が下げた量。
#[derive(Clone, Copy, Debug, Default)]
pub struct Reductions {
    pub noise: Hold,
    pub voice: Hold,
    pub peak: Hold,
}

impl Reductions {
    pub fn receive(&mut self, [noise, voice, peak]: [Option<f32>; 3], now: Instant) {
        self.noise.receive(noise, now);
        self.voice.receive(voice, now);
        self.peak.receive(peak, now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_wins_and_small_amounts_read_as_on() {
        assert_eq!(shown(false, Some(12.0)), Shown::Off);
        assert_eq!(shown(true, None), Shown::On);
        assert_eq!(shown(true, Some(0.4)), Shown::On);
        assert_eq!(shown(true, Some(0.6)), Shown::Down(1));
        assert_eq!(shown(true, Some(6.4)), Shown::Down(6));
    }

    #[test]
    fn hold_keeps_the_strongest_until_it_expires() {
        let start = Instant::now();
        let mut hold = Hold::default();
        hold.receive(Some(-6.0), start);
        hold.receive(Some(-2.0), start + Duration::from_millis(100));
        assert_eq!(hold.amount(), Some(6.0));
        hold.receive(Some(-9.0), start + Duration::from_millis(200));
        assert_eq!(hold.amount(), Some(9.0));
        hold.receive(Some(-2.0), start + Duration::from_millis(200) + HOLD);
        assert_eq!(hold.amount(), Some(2.0));
    }

    #[test]
    fn hold_reads_a_gain_above_zero_as_no_reduction_and_drops_a_stopped_stage() {
        let start = Instant::now();
        let mut hold = Hold::default();
        hold.receive(Some(3.0), start);
        assert_eq!(hold.amount(), Some(0.0));
        hold.receive(Some(f32::NAN), start + HOLD);
        assert_eq!(hold.amount(), None);
        hold.receive(None, start + HOLD * 2);
        assert_eq!(hold.amount(), None);
    }

    #[test]
    fn a_missing_stage_waits_for_the_hold_before_clearing() {
        let start = Instant::now();
        let mut hold = Hold::default();
        hold.receive(Some(-4.0), start);
        hold.receive(None, start + Duration::from_millis(100));
        assert_eq!(hold.amount(), Some(4.0));
        hold.receive(None, start + HOLD);
        assert_eq!(hold.amount(), None);
    }
}

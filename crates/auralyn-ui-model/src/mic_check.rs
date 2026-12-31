//! セットアップの「マイクを確認」（#351）：選んだマイクに声が届いているかの判定。
//!
//! 音量の窓（50 ms ごとの実効値）を順に受け、声とみなせる大きさが続いたら「反応あり」とする。
//! 一度反応したら、終わるまで取り消さない。見分けているのは音の大きさだけで、声かどうかは分からない。

use std::time::{Duration, Instant};

/// マイクが開いて最初の音量が届いてから、自動で止めるまで。
pub const LISTEN: Duration = Duration::from_secs(15);
/// 最初の音量が届くのを待つ長さ。過ぎたら、開けなかったものとする。
pub const OPEN: Duration = Duration::from_secs(5);
/// 「反応あり」とみなす実効値（−45 dBFS）。推定値で、実機のマイクで調整する。
const VOICE: f32 = 0.005_623_413;
/// これ以上なら「音はあるが小さい」とみなす実効値（−60 dBFS）。推定値。
const FAINT: f32 = 0.001;
/// 続けて `VOICE` 以上だった窓の数。1つでは、クリックの音だけで反応してしまう。
const SUSTAINED: u8 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Heard,
    /// 音はあるが、小さいか短い。
    Weak,
    Silent,
    /// 開けなかったか、途中で読めなくなった。
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// マイクが開くのを待っている。
    Opening,
    Listening {
        heard: bool,
    },
    Done(Outcome),
}

/// 1回の確認。
#[derive(Clone, Debug)]
pub struct Check {
    started: Instant,
    first: Option<Instant>,
    run: u8,
    heard: bool,
    faint: bool,
    done: Option<Outcome>,
}

impl Check {
    pub fn new(now: Instant) -> Self {
        Self {
            started: now,
            first: None,
            run: 0,
            heard: false,
            faint: false,
            done: None,
        }
    }

    /// 窓1つ分の実効値（0〜1）。不正な値は無音として数える。
    pub fn level(&mut self, rms: f32, now: Instant) {
        if self.done.is_some() {
            return;
        }
        let rms = if rms.is_finite() { rms } else { 0.0 };
        self.first.get_or_insert(now);
        if rms >= VOICE {
            self.run = self.run.saturating_add(1);
        } else {
            self.run = 0;
        }
        self.heard |= self.run >= SUSTAINED;
        self.faint |= rms >= FAINT;
    }

    /// 機器を開けなかったか、途中で読めなくなった。反応を見たあとなら、その結果を残す。
    pub fn fail(&mut self) {
        self.done.get_or_insert(if self.heard {
            Outcome::Heard
        } else {
            Outcome::Failed
        });
    }

    /// 時刻を進めて、今の段階を返す。
    pub fn stage(&mut self, now: Instant) -> Stage {
        if self.done.is_none() {
            self.done = match self.first {
                None => {
                    (now.saturating_duration_since(self.started) >= OPEN).then_some(Outcome::Failed)
                }
                Some(first) => {
                    (now.saturating_duration_since(first) >= LISTEN).then_some(if self.heard {
                        Outcome::Heard
                    } else if self.faint {
                        Outcome::Weak
                    } else {
                        Outcome::Silent
                    })
                }
            };
        }
        match self.done {
            Some(outcome) => Stage::Done(outcome),
            None if self.first.is_none() => Stage::Opening,
            None => Stage::Listening { heard: self.heard },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(levels: &[f32]) -> (Check, Instant) {
        let now = Instant::now();
        let mut check = Check::new(now);
        for level in levels {
            check.level(*level, now);
        }
        (check, now)
    }

    #[test]
    fn a_sustained_voice_is_heard_while_listening_and_stays_heard() {
        let (mut check, now) = feed(&[0.02, 0.02]);
        assert_eq!(check.stage(now), Stage::Listening { heard: false });
        check.level(0.02, now);
        check.level(0.0, now);
        assert_eq!(check.stage(now), Stage::Listening { heard: true });
        assert_eq!(check.stage(now + LISTEN), Stage::Done(Outcome::Heard));
    }

    #[test]
    fn clicks_and_quiet_sounds_are_weak_and_nothing_is_silent() {
        for levels in [&[0.5, 0.0, 0.5, 0.5, 0.0][..], &[0.002; 20]] {
            let (mut check, now) = feed(levels);
            assert_eq!(check.stage(now + LISTEN), Stage::Done(Outcome::Weak));
        }
        for levels in [&[0.0; 20], &[f32::NAN; 20], &[f32::INFINITY; 20]] {
            let (mut check, now) = feed(levels);
            assert_eq!(check.stage(now + LISTEN), Stage::Done(Outcome::Silent));
        }
    }

    #[test]
    fn a_microphone_that_never_answers_fails() {
        let (mut check, now) = feed(&[]);
        assert_eq!(
            check.stage(now + OPEN - Duration::from_millis(1)),
            Stage::Opening
        );
        assert_eq!(check.stage(now + OPEN), Stage::Done(Outcome::Failed));
        // 終わったあとに届いた音量で、結果を変えない。
        for _ in 0..5 {
            check.level(0.5, now + OPEN);
        }
        assert_eq!(check.stage(now + OPEN), Stage::Done(Outcome::Failed));
    }

    #[test]
    fn a_lost_microphone_fails_unless_it_was_already_heard() {
        let (mut check, now) = feed(&[0.0]);
        check.fail();
        assert_eq!(check.stage(now), Stage::Done(Outcome::Failed));
        let (mut check, now) = feed(&[0.1; 3]);
        check.fail();
        assert_eq!(check.stage(now), Stage::Done(Outcome::Heard));
    }

    #[test]
    fn the_time_to_listen_starts_when_the_microphone_opens() {
        let now = Instant::now();
        let mut check = Check::new(now);
        let opened = now + Duration::from_secs(4);
        check.level(0.0, opened);
        assert_eq!(
            check.stage(opened + LISTEN - Duration::from_millis(1)),
            Stage::Listening { heard: false }
        );
        assert_eq!(check.stage(opened + LISTEN), Stage::Done(Outcome::Silent));
        // 終わったあとに読めなくなっても、結果を変えない。
        check.fail();
        assert_eq!(check.stage(opened + LISTEN), Stage::Done(Outcome::Silent));
    }

    #[test]
    fn the_thresholds_themselves_count() {
        let (mut check, now) = feed(&[VOICE; 3]);
        assert_eq!(check.stage(now), Stage::Listening { heard: true });
        let (mut check, now) = feed(&[FAINT]);
        assert_eq!(check.stage(now + LISTEN), Stage::Done(Outcome::Weak));
    }
}

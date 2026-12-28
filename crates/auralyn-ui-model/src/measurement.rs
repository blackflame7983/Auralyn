//! 周囲の音の測定（ノイズ低減の「測定値で調整」の元になる）：状態の読み方と、押せるボタン。
//!
//! 測定は「3秒測る → 結果を確かめる → 話していないと確かめて採用する」の順。エンジンは測定ごとに
//! `epoch`・`generation` を付け、開始・中止・採用はその組で頼む（古い画面の操作で別の測定を変えない）。

/// 測定の状態。知らない状態は読めないものとして扱う（`parse` が `None`）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// 今の条件ではまだ測っていない。
    Idle,
    Capturing,
    /// 測り終わり、採用するか確かめているところ。
    Review,
    Approved,
    /// 測れたが使えない（無音・短すぎるなど）。
    Invalid,
    /// 前の測定が、今の条件では確かめられていない。
    Stale,
}

impl State {
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "idle" => Some(Self::Idle),
            "capturing" => Some(Self::Capturing),
            "review" => Some(Self::Review),
            "approved" => Some(Self::Approved),
            "invalid" => Some(Self::Invalid),
            "stale" => Some(Self::Stale),
            _ => None,
        }
    }
}

/// 測定の結果についての注意。知らない注意は `Uncertain`（判別できない）にまとめる。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quality {
    NonFinite,
    Silent,
    Clipped,
    Short,
    Variable,
    Uncertain,
}

impl Quality {
    pub fn parse(text: &str) -> Self {
        match text {
            "nonFinite" => Self::NonFinite,
            "silent" => Self::Silent,
            "clipped" => Self::Clipped,
            "short" => Self::Short,
            "variable" => Self::Variable,
            _ => Self::Uncertain,
        }
    }
}

/// 測定の組。開始・中止・採用はこれを添えて頼む。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Take {
    pub epoch: String,
    pub generation: String,
}

/// エンジンから読んだ測定。
#[derive(Clone, Debug, PartialEq)]
pub struct Measurement {
    pub take: Take,
    pub state: State,
    /// 測定中の進み（0〜1）。
    pub progress: f32,
    pub quality: Vec<Quality>,
    /// 以前に採用した値が残っている。
    pub previous: bool,
    /// 測った周囲の音の大きさ（1 を満振幅とする RMS）。
    pub rms: f32,
    /// エンジンが薦める抑え方（0〜1）。「測定値で調整」は、採用するとこの値へ寄せる（この値そのものにはならない）。
    pub recommended: f32,
}

/// 薦める抑え方の段。エンジンの4つの値（0.55・0.68・0.82・0.92）の間で分ける。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Advice {
    Light,
    Medium,
    Strong,
    Strongest,
}

/// 採用する前に見せる結果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Finding {
    /// 周囲の音の大きさ（dBFS、整数に丸める）。
    pub level_db: i32,
    pub advice: Advice,
}

/// 画面から頼むこと。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Read,
    Start(Take),
    Cancel(Take),
    Approve(Take),
}

impl Measurement {
    pub fn can_start(&self) -> bool {
        self.state != State::Capturing
    }

    pub fn can_cancel(&self) -> bool {
        self.state == State::Capturing
    }

    /// 採用は、結果を確かめているときに、話していないと確かめた（`quiet`）ときだけ。
    pub fn can_approve(&self, quiet: bool) -> bool {
        self.state == State::Review && quiet
    }

    /// 以前の値が残っている旨は、今の測定を採用していないときだけ出す。
    pub fn shows_previous(&self) -> bool {
        self.previous && self.state != State::Approved
    }

    /// 採用するかを決めるための結果。確かめているときだけで、値がおかしければ出さない。
    pub fn finding(&self) -> Option<Finding> {
        if self.state != State::Review || !self.recommended.is_finite() {
            return None;
        }
        let level = 20.0 * self.rms.log10();
        level.is_finite().then(|| Finding {
            level_db: level.round() as i32,
            advice: match self.recommended {
                mix if mix < 0.6 => Advice::Light,
                mix if mix < 0.75 => Advice::Medium,
                mix if mix < 0.87 => Advice::Strong,
                _ => Advice::Strongest,
            },
        })
    }

    /// 進みの百分率（測定中だけ）。
    pub fn percent(&self) -> Option<u32> {
        (self.state == State::Capturing)
            .then(|| (self.progress.clamp(0.0, 1.0) * 100.0).round() as u32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn take(generation: &str) -> Take {
        Take {
            epoch: "e".into(),
            generation: generation.into(),
        }
    }

    fn measurement(state: State) -> Measurement {
        Measurement {
            take: take("1"),
            state,
            progress: 0.42,
            quality: Vec::new(),
            previous: true,
            rms: 0.01,
            recommended: 0.68,
        }
    }

    #[test]
    fn unknown_states_are_unreadable_and_unknown_quality_is_uncertain() {
        assert_eq!(State::parse("review"), Some(State::Review));
        assert_eq!(State::parse("Review"), None);
        assert_eq!(Quality::parse("clipped"), Quality::Clipped);
        assert_eq!(Quality::parse("new"), Quality::Uncertain);
    }

    #[test]
    fn buttons_follow_the_state() {
        let capturing = measurement(State::Capturing);
        assert!(!capturing.can_start() && capturing.can_cancel());
        assert_eq!(capturing.percent(), Some(42));
        let review = measurement(State::Review);
        assert!(review.can_start() && !review.can_cancel());
        assert!(!review.can_approve(false) && review.can_approve(true));
        assert!(!measurement(State::Approved).can_approve(true));
        assert_eq!(review.percent(), None);
    }

    #[test]
    fn the_finding_shows_only_while_reviewing_and_with_usable_values() {
        for (rms, recommended, level_db, advice) in [
            (0.001, 0.55, -60, Advice::Light),
            (0.01, 0.68, -40, Advice::Medium),
            (0.02, 0.82, -34, Advice::Strong),
            (0.1, 0.92, -20, Advice::Strongest),
        ] {
            let review = Measurement {
                rms,
                recommended,
                ..measurement(State::Review)
            };
            assert_eq!(review.finding(), Some(Finding { level_db, advice }));
        }
        for state in [
            State::Idle,
            State::Capturing,
            State::Approved,
            State::Invalid,
            State::Stale,
        ] {
            assert_eq!(measurement(state).finding(), None, "{state:?}");
        }
        for (rms, recommended) in [(0.0, 0.55), (f32::NAN, 0.55), (0.01, f32::NAN)] {
            let broken = Measurement {
                rms,
                recommended,
                ..measurement(State::Review)
            };
            assert_eq!(broken.finding(), None, "{rms} {recommended}");
        }
    }

    #[test]
    fn previous_value_note_hides_once_approved() {
        assert!(measurement(State::Stale).shows_previous());
        assert!(!measurement(State::Approved).shows_previous());
    }
}

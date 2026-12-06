//! 大きな音を抑える（ピーク保護）と、配信用の true-peak 制限。エンジンの状態から、画面に出す注記を決める。
//!
//! 設定はアプリの中だけで持ち、再起動すると OFF と既定の値に戻る。

/// どちらの制限か。天井と復帰時間の範囲はどちらも同じ。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Limit {
    /// 大きな音を抑える（出力音量の後、配信用と自分用のそれぞれ）。
    Sample,
    /// 配信用 true-peak 制限（分離した配信用出力の最終段だけ。先読みの遅れがある）。
    TruePeak,
}

impl Limit {
    pub const ALL: [Limit; 2] = [Limit::Sample, Limit::TruePeak];
}

/// true-peak 制限だけが返す、先読みの状態。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lookahead {
    /// 分離した配信用出力で、いま効いている。
    pub applied: bool,
    /// いま抑えている量（dB）。
    pub reduction_db: f32,
    /// 配信用に足した遅れ（サンプル）。
    pub samples: u32,
}

/// エンジンが返したピーク保護の状態。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Peak {
    pub enabled: bool,
    /// 天井（dBFS）。
    pub ceiling_db: f32,
    /// 復帰時間（ms）。
    pub release_ms: f32,
    /// 音声処理が動いている。
    pub running: bool,
    /// 設定の反映を待っている。
    pub pending: bool,
    /// true-peak 制限のときだけ。
    pub lookahead: Option<Lookahead>,
}

/// スイッチの下に出す注記。ON/OFF はスイッチだけが示すので、読めない・反映待ち・停止のときだけ出す。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Note {
    Unknown,
    Pending,
    Stopped,
    /// ON だが、配信用の出力を分けていないので効いていない（true-peak 制限だけ）。
    NotApplied,
}

/// 天井の範囲と刻み（エンジンの `peak_protection::Config::validate` と同じ範囲）。
pub const CEILING_DB: (f32, f32, f32) = (-12.0, -0.1, 0.1);
/// 復帰時間の範囲と刻み。
pub const RELEASE_MS: (f32, f32, f32) = (20.0, 1000.0, 10.0);
/// ダブルクリックで戻す値。エンジンの既定（sample・true-peak とも）と同じ。
pub const DEFAULT_CEILING_DB: f32 = -1.0;
pub const DEFAULT_RELEASE_MS: f32 = 100.0;

/// スライダーの値を、刻みにそろえて範囲に収める（浮動小数の誤差でエンジンに断られないように）。
pub fn snap((min, max, step): (f32, f32, f32), value: f32) -> f32 {
    ((value / step).round() * step).clamp(min, max)
}

/// 画面を見ている間、500ms ごとに読み直すか。反映待ちのあいだと、ON の true-peak 制限
/// （「いま抑えている量」はホストが読むたびに戻すので読み続けないと古い値が残る）。
pub fn polls(peak: Option<Peak>) -> bool {
    peak.is_some_and(|peak| peak.pending || (peak.enabled && peak.lookahead.is_some()))
}

/// 読んだ値にスライダーを合わせるか。変えた命令への返事（断られたときを含む）なら合わせる。
/// 読み直しだけなら、天井か復帰時間が変わったときだけ動かす。`dragging`（つまみを動かしている間）は動かさない
/// （動かしている間に送った値より古い読みが後から届くと、つまみが戻って跳ねるため）。
pub fn moves_sliders(before: Option<Peak>, after: Peak, answered: bool, dragging: bool) -> bool {
    let limits = |peak: Peak| (peak.ceiling_db, peak.release_ms);
    answered || (!dragging && before.map(limits) != Some(limits(after)))
}

/// true-peak 制限がいま下げている量（dB）。ON で、分けた配信用の出力に効いているときだけ。
/// 500ms ごとに読み直した値をそのまま使う（`polls`）。
fn acting_reduction(peak: Option<Peak>) -> Option<f32> {
    peak.filter(|peak| peak.enabled)?
        .lookahead
        .filter(|lookahead| lookahead.applied)
        .map(|lookahead| lookahead.reduction_db)
}

/// true-peak 制限の「いま抑えている量」を出す所。同じ量は1か所だけに出す（DESIGN 6）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Reduction {
    /// 音づくりの「いまの効き」の列の行。
    Effect(f32),
    /// 制限のカードの1行。
    Card(f32),
}

/// `running` は音声が動いているか（「いまの効き」の列は、止まっている間は量を出さない）。
/// 動いていて ON で分けた配信用の出力に効いている間は列が出し、ほかの間（止まっている・OFF・分けていない）は
/// 読めていればカードが出す。
pub fn reduction(peak: Option<Peak>, running: bool) -> Option<Reduction> {
    match acting_reduction(peak) {
        Some(db) if running => Some(Reduction::Effect(db)),
        _ => Some(Reduction::Card(peak?.lookahead?.reduction_db)),
    }
}

/// `None` は状態を読めていない（音声が止まっているときも読めない）。
pub fn notes(peak: Option<Peak>) -> Vec<Note> {
    match peak {
        None => vec![Note::Unknown],
        Some(peak) => [
            (peak.pending, Note::Pending),
            (!peak.running, Note::Stopped),
            (
                peak.enabled && peak.lookahead.is_some_and(|l| !l.applied),
                Note::NotApplied,
            ),
        ]
        .into_iter()
        .filter_map(|(show, note)| show.then_some(note))
        .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn peak(running: bool, pending: bool) -> Option<Peak> {
        Some(Peak {
            enabled: true,
            ceiling_db: -1.0,
            release_ms: 100.0,
            running,
            pending,
            lookahead: None,
        })
    }

    #[test]
    fn notes_only_for_unknown_pending_or_stopped() {
        assert_eq!(notes(None), [Note::Unknown]);
        assert_eq!(notes(peak(true, false)), []);
        assert_eq!(notes(peak(true, true)), [Note::Pending]);
        assert_eq!(notes(peak(false, true)), [Note::Pending, Note::Stopped]);
        let unsplit = |enabled| {
            Some(Peak {
                enabled,
                lookahead: Some(Lookahead {
                    applied: false,
                    reduction_db: 0.0,
                    samples: 0,
                }),
                ..peak(true, false).unwrap()
            })
        };
        assert_eq!(notes(unsplit(true)), [Note::NotApplied]);
        assert_eq!(notes(unsplit(false)), []);
        assert!(polls(unsplit(true)) && !polls(unsplit(false)));
        assert!(polls(peak(true, true)) && !polls(peak(true, false)) && !polls(None));
    }

    #[test]
    fn rereads_move_sliders_only_when_the_limits_changed() {
        let read = peak(true, false).unwrap();
        let moved = Peak {
            ceiling_db: -2.0,
            ..read
        };
        assert!(moves_sliders(None, read, false, false));
        assert!(!moves_sliders(Some(read), read, false, false));
        assert!(moves_sliders(Some(read), moved, false, false));
        assert!(moves_sliders(Some(read), read, true, false));
        // 動かしている間の読み直しは、値が違ってもつまみを戻さない。離したときの返事は合わせる。
        assert!(!moves_sliders(Some(read), moved, false, true));
        assert!(!moves_sliders(None, read, false, true));
        assert!(moves_sliders(Some(read), moved, true, true));
    }

    #[test]
    fn true_peak_reduction_shows_only_while_it_acts_on_the_split_output() {
        let true_peak = |enabled, applied| {
            Some(Peak {
                enabled,
                lookahead: Some(Lookahead {
                    applied,
                    reduction_db: 3.5,
                    samples: 64,
                }),
                ..peak(true, false).unwrap()
            })
        };
        assert_eq!(acting_reduction(true_peak(true, true)), Some(3.5));
        assert_eq!(acting_reduction(true_peak(true, false)), None);
        assert_eq!(acting_reduction(true_peak(false, true)), None);
        assert_eq!(acting_reduction(peak(true, false)), None, "sample の制限");
        assert_eq!(acting_reduction(None), None);
    }

    #[test]
    fn true_peak_reduction_is_shown_in_one_place() {
        let true_peak = |enabled, applied| {
            Some(Peak {
                enabled,
                lookahead: Some(Lookahead {
                    applied,
                    reduction_db: 3.5,
                    samples: 64,
                }),
                ..peak(true, false).unwrap()
            })
        };
        // 動いていて効いている間は「いまの効き」の列だけ。
        assert_eq!(
            reduction(true_peak(true, true), true),
            Some(Reduction::Effect(3.5))
        );
        // 列が量を出さない間は、カードが出す。
        assert_eq!(
            reduction(true_peak(true, true), false),
            Some(Reduction::Card(3.5)),
            "止まっている"
        );
        assert_eq!(
            reduction(true_peak(false, true), true),
            Some(Reduction::Card(3.5)),
            "OFF"
        );
        assert_eq!(
            reduction(true_peak(true, false), true),
            Some(Reduction::Card(3.5)),
            "分けていない"
        );
        assert_eq!(reduction(peak(true, false), true), None, "sample の制限");
        assert_eq!(reduction(None, true), None);
    }

    #[test]
    fn snap_keeps_values_on_the_step_and_inside_the_range() {
        assert_eq!(snap(CEILING_DB, -1.04), -1.0);
        assert_eq!(snap(CEILING_DB, -0.02), -0.1);
        assert_eq!(snap(CEILING_DB, -20.0), -12.0);
        assert_eq!(snap(RELEASE_MS, 104.0), 100.0);
        assert_eq!(snap(RELEASE_MS, 5.0), 20.0);
        assert_eq!(snap(RELEASE_MS, 2000.0), 1000.0);
    }
}

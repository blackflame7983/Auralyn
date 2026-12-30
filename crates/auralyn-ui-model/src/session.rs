//! 音声の開始・停止の状態（先頭の帯の状態の札と、開始・停止のボタン）。
//!
//! 利用者の操作（開始・停止）と、エンジンからの結果（開始した・止まった・失敗した）だけで進む。
//! 操作の結果を待つあいだはボタンを押せなくし、同じ操作を重ねて送らない。

/// 音声の状態。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// 起動の準備中（保存した VST の復元と、保存した入出力の確認）。エンジンはまだ命令を受け取らない。
    /// 途中でエンジンが落ちても、準備が終わるまでは停止中にしない（始める操作を先に受けると、
    /// 準備が終わった知らせや次に落ちた知らせが、その開始の結果に見える。#1091）。
    Launching,
    /// 保存した入出力の設定がない。開始を押すと、保存した設定を読み直す（今までの版で設定した後に、起動し直さずに始められる）。
    Unconfigured,
    Stopped,
    /// 開始を送り、結果を待っている。
    Starting,
    Running,
    /// 停止を送り、結果を待っている。
    Stopping,
}

/// 状態を進める出来事。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// 起動の準備が終わり、命令を受け取れるようになった。
    Ready,
    /// 利用者が開始を押した。またはエンジンが、待たせていた開始を実行し始めた。
    StartRequested,
    /// 利用者が停止を押した。
    StopRequested,
    /// 動いている接続の一部（入力のペア）を替えて始め直す。止まった知らせを挟んでも、開始の結果を待つ。
    RestartRequested,
    Started,
    /// 止まった（利用者の停止、またはストリームの異常）。
    Stopped,
    StartFailed,
    StopFailed,
    /// 保存した設定がないと分かった。
    NoSavedConfig,
}

impl Phase {
    /// 起動の直後。保存した設定を読み終えるまで操作を待つ。
    pub const LAUNCH: Phase = Phase::Launching;

    /// 出来事を受けた後の状態。今の状態で意味のない出来事では変わらない。
    #[must_use]
    pub fn next(self, event: Event) -> Phase {
        match (self, event) {
            (Phase::Launching, Event::Ready) => Phase::Stopped,
            (Phase::Launching, Event::Stopped) => Phase::Launching,
            (Phase::Stopped | Phase::Unconfigured, Event::StartRequested) => Phase::Starting,
            (Phase::Running, Event::StopRequested) => Phase::Stopping,
            (Phase::Running, Event::RestartRequested) => Phase::Starting,
            (_, Event::Started) => Phase::Running,
            (Phase::Unconfigured, Event::Stopped) => Phase::Unconfigured,
            (_, Event::Stopped) => Phase::Stopped,
            (Phase::Launching | Phase::Starting, Event::StartFailed) => Phase::Stopped,
            (Phase::Stopping, Event::StopFailed) => Phase::Running,
            (_, Event::NoSavedConfig) => Phase::Unconfigured,
            (phase, _) => phase,
        }
    }

    /// 結果を待っている。帯のボタンを押せなくする。
    pub fn busy(self) -> bool {
        matches!(self, Phase::Launching | Phase::Starting | Phase::Stopping)
    }

    /// 止まっていて、始められる。
    pub fn can_start(self) -> bool {
        matches!(self, Phase::Stopped | Phase::Unconfigured)
    }

    /// 音が流れている（または止める途中で、まだ流れている）。
    pub fn running(self) -> bool {
        matches!(self, Phase::Running | Phase::Stopping)
    }
}

/// 帯の経過時間。時間の桁も常に出し、10時間まで幅を変えない。
pub fn elapsed_label(seconds: u64) -> String {
    format!(
        "{}:{:02}:{:02}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    )
}

/// 比較（効果を外して聴く）を入れられない理由。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompareBlocker {
    Stopped,
    Locked,
    /// 通している VST が無いので、外しても音が変わらない。
    NoVst,
}

/// 音量の向き。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Input,
    Output,
}

/// 反映できていない音量。入力と出力を別に覚え、片方が直っても、もう片方の案内を残す。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Unapplied {
    input: bool,
    output: bool,
}

impl Unapplied {
    /// 失敗した（`true`）・反映できた（`false`）。それまでの状態を返す。
    pub fn set(&mut self, side: Side, failed: bool) -> bool {
        let slot = match side {
            Side::Input => &mut self.input,
            Side::Output => &mut self.output,
        };
        std::mem::replace(slot, failed)
    }

    /// 出力音量が 0% だと分かっているか。`shown_zero` は画面の値が 0%。
    /// 反映できていなければ、実際には音が出ることがあるので、0% と案内しない。
    pub fn output_is_zero(self, shown_zero: bool) -> bool {
        shown_zero && !self.output
    }

    /// 出力音量を反映できていないか。
    pub fn output(self) -> bool {
        self.output
    }

    /// 送り直す音量。
    pub fn sides(self) -> impl Iterator<Item = Side> {
        [(Side::Input, self.input), (Side::Output, self.output)]
            .into_iter()
            .filter_map(|(side, failed)| failed.then_some(side))
    }

    pub fn is_empty(self) -> bool {
        self == Self::default()
    }
}

/// 緊急ミュートの表示。エンジンが確かめた状態と、急ぎで頼んで先に出した「ミュート中」を分けて持つ。
#[derive(Clone, Copy, Debug)]
pub struct Mute {
    confirmed: bool,
    /// 急ぎで頼んだ。解除の知らせか失敗が届くまで残す。
    urgent: bool,
    shown: bool,
}

/// 緊急ミュートを押したときにすること。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MutePress {
    Urgent,
    Set(bool),
    Ignore,
}

impl Mute {
    pub fn new(confirmed: bool) -> Self {
        Self {
            confirmed,
            urgent: false,
            shown: confirmed,
        }
    }

    pub fn shown(self) -> bool {
        self.shown
    }

    pub fn request_urgent(&mut self) {
        self.urgent = true;
        self.shown = true;
    }

    /// エンジンの知らせ。
    pub fn answered(&mut self, muted: bool) {
        self.confirmed = muted;
        self.shown = muted;
        self.urgent &= muted;
    }

    /// ミュートを入れられなかった。前に確かめたミュートは残っているので、確かめた状態へ戻す。
    pub fn refused(&mut self) {
        self.urgent = false;
        self.shown = self.confirmed;
    }

    /// `busy` は、使い道の切り替えかバッファの試しの再起動の途中。急ぎで入れたあとの連打を、解除に替えない。
    pub fn press(self, busy: bool) -> MutePress {
        if !self.shown && busy {
            MutePress::Urgent
        } else if self.shown && self.urgent && (busy || !self.confirmed) {
            MutePress::Ignore
        } else {
            MutePress::Set(!self.shown)
        }
    }
}

/// 画面から比較を `bypass` にできない理由。`passing` は通している VST の数（並びを読み終えていなければ `None`）。
pub fn compare_unavailable(
    bypass: bool,
    running: bool,
    locked: bool,
    passing: Option<usize>,
) -> Option<CompareBlocker> {
    compare_blocker(bypass, running, locked)
        .or_else(|| (bypass && passing == Some(0)).then_some(CompareBlocker::NoVst))
}

/// 比較中に、比べる VST が無くなったか。並びを読み終えていない間は、無くなったと決めつけない。
pub fn compare_is_over(bypassed: bool, running: bool, passing: Option<usize>) -> bool {
    bypassed && running && passing == Some(0)
}

/// 比較を `bypass` にできない理由。戻す（効果を戻す）のはいつでもできる。
/// 入れるのは音が流れているときだけで、本番中（操作ロック中）は入れない。
pub fn compare_blocker(bypass: bool, running: bool, locked: bool) -> Option<CompareBlocker> {
    if !bypass {
        None
    } else if !running {
        Some(CompareBlocker::Stopped)
    } else if locked {
        Some(CompareBlocker::Locked)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unapplied_output_volume_is_not_called_zero() {
        let mut volumes = Unapplied::default();
        assert!(volumes.output_is_zero(true));
        assert!(!volumes.output_is_zero(false));
        volumes.set(Side::Output, true);
        assert!(!volumes.output_is_zero(true));
        volumes.set(Side::Output, false);
        volumes.set(Side::Input, true);
        assert!(volumes.output_is_zero(true));
    }

    #[test]
    fn each_volume_failure_stays_until_that_side_is_applied() {
        let mut volumes = Unapplied::default();
        assert!(volumes.is_empty());
        assert!(!volumes.set(Side::Input, true));
        assert!(!volumes.set(Side::Output, true));
        assert!(volumes.set(Side::Output, true));
        assert_eq!(
            volumes.sides().collect::<Vec<_>>(),
            [Side::Input, Side::Output]
        );
        assert!(volumes.set(Side::Output, false));
        assert_eq!(volumes.sides().collect::<Vec<_>>(), [Side::Input]);
        assert!(volumes.set(Side::Input, false));
        assert!(volumes.is_empty() && !volumes.set(Side::Input, false));
    }

    #[test]
    fn elapsed_label_keeps_hours() {
        assert_eq!(elapsed_label(0), "0:00:00");
        assert_eq!(elapsed_label(59), "0:00:59");
        assert_eq!(elapsed_label(3_661), "1:01:01");
        assert_eq!(elapsed_label(36_000), "10:00:00");
    }

    #[test]
    fn pressing_an_urgent_mute_again_never_releases_it() {
        let mut mute = Mute::new(false);
        assert_eq!(mute.press(false), MutePress::Set(true));
        assert_eq!(mute.press(true), MutePress::Urgent);
        mute.request_urgent();
        assert!(mute.shown());
        assert_eq!(mute.press(true), MutePress::Ignore);
        // 途中が終わっても、知らせが届くまでは解除しない。
        assert_eq!(mute.press(false), MutePress::Ignore);
        mute.answered(true);
        assert_eq!(mute.press(true), MutePress::Ignore);
        assert_eq!(mute.press(false), MutePress::Set(false));
        mute.answered(false);
        assert_eq!(mute.press(true), MutePress::Urgent);
    }

    #[test]
    fn a_refused_mute_returns_to_the_confirmed_state() {
        let mut mute = Mute::new(false);
        mute.request_urgent();
        mute.refused();
        assert!(!mute.shown());
        assert_eq!(mute.press(true), MutePress::Urgent);
        // 先の要求が効いていれば、後の失敗で「ミュート中」を消さない。
        mute.answered(true);
        mute.refused();
        assert!(mute.shown());
        assert_eq!(mute.press(false), MutePress::Set(false));
    }

    #[test]
    fn compare_needs_a_vst_that_is_on() {
        assert_eq!(compare_unavailable(true, true, false, Some(1)), None);
        assert_eq!(
            compare_unavailable(true, true, false, Some(0)),
            Some(CompareBlocker::NoVst)
        );
        // 読み終えていない並びを 0 件と決めつけない。
        assert_eq!(compare_unavailable(true, true, false, None), None);
        // 止まっている・ロック中の理由を先に出す。戻すのはいつでもできる。
        assert_eq!(
            compare_unavailable(true, false, false, Some(0)),
            Some(CompareBlocker::Stopped)
        );
        assert_eq!(compare_unavailable(false, true, true, Some(0)), None);

        assert!(compare_is_over(true, true, Some(0)));
        assert!(!compare_is_over(true, true, Some(1)));
        assert!(!compare_is_over(true, true, None));
        assert!(!compare_is_over(true, false, Some(0)));
        assert!(!compare_is_over(false, true, Some(0)));
    }

    #[test]
    fn compare_can_always_be_undone_but_not_started_while_locked() {
        assert_eq!(compare_blocker(false, false, true), None);
        assert_eq!(
            compare_blocker(true, false, false),
            Some(CompareBlocker::Stopped)
        );
        assert_eq!(
            compare_blocker(true, true, true),
            Some(CompareBlocker::Locked)
        );
        assert_eq!(compare_blocker(true, true, false), None);
    }

    #[test]
    fn restart_waits_for_the_start_result() {
        let restarting = Phase::Running.next(Event::RestartRequested);
        assert_eq!(restarting, Phase::Starting);
        assert!(restarting.busy());
        assert_eq!(restarting.next(Event::Started), Phase::Running);
        assert_eq!(restarting.next(Event::StartFailed), Phase::Stopped);
        assert_eq!(Phase::Stopped.next(Event::RestartRequested), Phase::Stopped);
    }

    #[test]
    fn start_waits_for_the_engine_before_running() {
        let phase = Phase::Stopped.next(Event::StartRequested);
        assert_eq!(phase, Phase::Starting);
        assert!(phase.busy());
        assert_eq!(phase.next(Event::Started), Phase::Running);
    }

    #[test]
    fn failed_start_returns_to_stopped() {
        assert_eq!(Phase::Starting.next(Event::StartFailed), Phase::Stopped);
    }

    #[test]
    fn failed_stop_keeps_running() {
        let phase = Phase::Running.next(Event::StopRequested);
        assert!(phase.busy());
        assert_eq!(phase.next(Event::StopFailed), Phase::Running);
    }

    #[test]
    fn stream_error_while_running_stops() {
        assert_eq!(Phase::Running.next(Event::Stopped), Phase::Stopped);
    }

    #[test]
    fn repeated_presses_are_ignored_while_waiting() {
        assert_eq!(Phase::Starting.next(Event::StartRequested), Phase::Starting);
        assert_eq!(Phase::Stopping.next(Event::StopRequested), Phase::Stopping);
        assert_eq!(Phase::Stopped.next(Event::StopRequested), Phase::Stopped);
    }

    #[test]
    fn missing_config_can_be_retried() {
        let phase = Phase::LAUNCH.next(Event::NoSavedConfig);
        assert_eq!(phase, Phase::Unconfigured);
        assert_eq!(phase.next(Event::Stopped), Phase::Unconfigured);
        let retried = phase.next(Event::StartRequested);
        assert_eq!(retried, Phase::Starting);
        assert_eq!(retried.next(Event::NoSavedConfig), Phase::Unconfigured);
        assert_eq!(retried.next(Event::Started), Phase::Running);
    }

    /// 起動時の復元中に VST が何度落ちても、準備が終わるまで再開を受けない。終わってからの再開は実行中になる（#1091）。
    #[test]
    fn a_crash_while_launching_waits_until_ready_before_a_start() {
        let crashed = Phase::LAUNCH.next(Event::Stopped);
        assert!(crashed.busy() && !crashed.can_start());
        assert_eq!(crashed.next(Event::StartRequested), crashed);
        assert_eq!(crashed.next(Event::Stopped), crashed);
        let ready = crashed.next(Event::Ready);
        assert_eq!(ready, Phase::Stopped);
        let started = ready.next(Event::StartRequested).next(Event::Started);
        assert_eq!(started, Phase::Running);
    }

    #[test]
    fn ready_does_not_cancel_a_requested_start() {
        for phase in [Phase::Starting, Phase::Running, Phase::Unconfigured] {
            assert_eq!(phase.next(Event::Ready), phase);
        }
    }

    /// 再開が順番を待つ間に、前の操作でまた落ちても、実行し始めた知らせで結果を待ち直す（#1091）。
    #[test]
    fn a_crash_before_a_queued_start_does_not_hide_its_result() {
        let crashed = Phase::Stopped
            .next(Event::StartRequested)
            .next(Event::Stopped);
        assert_eq!(crashed, Phase::Stopped);
        let began = crashed.next(Event::StartRequested);
        assert_eq!(began, Phase::Starting);
        assert_eq!(began.next(Event::Started), Phase::Running);
    }

    #[test]
    fn launching_ends_when_the_saved_config_cannot_be_read() {
        assert_eq!(Phase::LAUNCH.next(Event::StartFailed), Phase::Stopped);
    }

    #[test]
    fn running_covers_stopping() {
        assert!(Phase::Running.running());
        assert!(Phase::Stopping.running());
        assert!(!Phase::Starting.running());
        assert!(Phase::Unconfigured.can_start() && !Phase::Starting.can_start());
    }
}

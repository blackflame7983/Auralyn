//! 接続の画面：接続方式・マイク・出力先の選び方。
//!
//! 機器の一覧と保存した設定から、最初に選んでおく項目を決める。ASIO はドライバー1つが入出力の両方を受け持つ。
//! 周波数とバッファの候補は、機器が知らせた範囲で絞る。

use crate::session::Phase;
use crate::setup::{is_playback_input, Choice};
use crate::shortcuts::Action;

/// エンジンが見つけた機器。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub host: String,
    /// 機器を引き当てる名前（保存にも使う）。
    pub name: String,
    /// 画面に出す名前（どの機器か分かる正式な名前）。無ければ `name` を出す。
    pub label: Option<String>,
    pub id: Option<String>,
    pub is_input: bool,
    pub is_default: bool,
    /// チャンネル数（分からなければ 0）。
    pub channels: u16,
    /// 受け付ける周波数（Hz）の範囲。分からなければ `None`。
    pub rates: Option<Vec<(u32, u32)>>,
    /// 受け付けるバッファ（サンプル数）の範囲。分からなければ `None`。
    pub buffers: Option<(u32, u32)>,
}

/// 保存した設定のうち、機器を選ぶのに使う部分。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Saved {
    pub host: String,
    pub input: Option<String>,
    pub input_id: Option<String>,
    pub output: Option<String>,
    pub output_id: Option<String>,
    pub sample_rate: Option<u32>,
    pub buffer_size: Option<u32>,
    /// ASIO のチャンネルの割り当て。
    pub routing: Option<Routing>,
    /// 入力の使い道。
    pub purpose: Purpose,
    /// アプリの音声を入力にしていたら、そのアプリ。
    pub app: Option<AppSource>,
}

/// 入力の使い道（2つ）。音楽なら声向けの処理を省く。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Purpose {
    #[default]
    Voice,
    Music,
}

/// 用途の切り替え。下書きは停止と保存を確認するまで現在の接続と別に持つ。
#[derive(Default, Debug)]
pub enum Switch {
    #[default]
    Idle,
    Confirm(Option<Box<Saved>>),
    Waiting(Option<Box<Saved>>),
}

impl Switch {
    pub fn ask(&mut self, draft: Option<Saved>) {
        if matches!(self, Self::Idle) {
            *self = Self::Confirm(draft.map(Box::new));
        }
    }

    pub fn cancel(&mut self) {
        if matches!(self, Self::Confirm(_)) {
            *self = Self::Idle;
        }
    }

    pub fn confirm(&mut self) -> bool {
        let Self::Confirm(draft) = self else {
            return false;
        };
        *self = Self::Waiting(draft.take());
        true
    }

    /// 初回の使い道選びなど、確認画面を挟まずに切り替えるときに待つ状態へ移す。
    pub fn start_immediately(&mut self) -> bool {
        if !matches!(self, Self::Idle) {
            return false;
        }
        *self = Self::Waiting(None);
        true
    }

    pub fn finish(&mut self) -> Option<Saved> {
        let Self::Waiting(draft) = self else {
            return None;
        };
        let next = draft.take();
        *self = Self::Idle;
        next.map(|d| *d)
    }
}

/// 使い道の切り替えの画面が出ている間に、ショートカットの操作を受けるか。
/// 確認中はミュートの操作だけ（見えていない画面の設定を変えない）。切り替え中はミュートを入れるだけで、解除しない。
pub fn switch_allows(change: &Switch, action: &Action, muted: bool) -> bool {
    match change {
        Switch::Idle => true,
        Switch::Confirm(_) => matches!(action, Action::MuteOn | Action::MuteToggle),
        Switch::Waiting(_) => match action {
            Action::MuteOn => true,
            Action::MuteToggle => !muted,
            _ => false,
        },
    }
}

/// 機器の一覧を読めたか。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DevicesState {
    /// まだ届いていない。
    #[default]
    Loading,
    Ready,
    /// 読めなかった。
    Failed,
}

/// 帯のボタンを押したときにすること。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BandAction {
    /// 保存した入出力で開始する。
    StartSaved,
    Stop,
    /// 保存した機器がつながっているかを、一覧が届くまで判断できない。
    CheckingDevices,
    /// 保存した機器が見つからないので、接続の画面で選び直す。
    NeedDevices,
    /// 使い道を切り替えたあとなので、接続の画面で確かめてから始める。
    CheckSwitch,
    /// 開始・停止の結果を待っている。
    Busy,
}

/// `can_resume` は保存した機器が一覧にあるか（[`can_resume`]）、`has_next_draft` は切り替え先で確かめる接続があるか。
/// 一覧を読めなかったときは機器の有無が分からないので、開始を試して結果に任せる。
pub fn band_action(
    phase: Phase,
    devices: DevicesState,
    can_resume: bool,
    has_next_draft: bool,
) -> BandAction {
    match phase {
        Phase::Launching | Phase::Starting | Phase::Stopping => BandAction::Busy,
        Phase::Running => BandAction::Stop,
        Phase::Unconfigured | Phase::Stopped if has_next_draft => BandAction::CheckSwitch,
        Phase::Unconfigured => BandAction::StartSaved,
        Phase::Stopped => match devices {
            DevicesState::Loading => BandAction::CheckingDevices,
            DevicesState::Ready if !can_resume => BandAction::NeedDevices,
            DevicesState::Ready | DevicesState::Failed => BandAction::StartSaved,
        },
    }
}

/// 音楽鑑賞で、開始を主ボタンにする場所。1つしか返さないので、同時に2つにならない（DESIGN 2.1）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrimaryStart {
    /// 上の帯の開始。
    Band,
    /// 接続のページの「この設定で開始」。
    Page,
}

/// `unsaved` は、機器の一覧を読み終えて、保存した接続が無いと分かったか。
/// 初めての開始に失敗すると停止中になるが、帯から始められる接続はまだ無いので、ページに残す。
pub fn primary_start(phase: Phase, unsaved: bool) -> Option<PrimaryStart> {
    match phase {
        Phase::Unconfigured => Some(PrimaryStart::Page),
        Phase::Stopped if unsaved => Some(PrimaryStart::Page),
        Phase::Stopped => Some(PrimaryStart::Band),
        Phase::Launching | Phase::Starting | Phase::Running | Phase::Stopping => None,
    }
}

#[test]
fn a_failed_first_start_keeps_the_primary_start_on_the_page() {
    use crate::session::Event;

    let first = Phase::LAUNCH.next(Event::NoSavedConfig);
    assert_eq!(primary_start(first, true), Some(PrimaryStart::Page));
    let failed = first.next(Event::StartRequested).next(Event::StartFailed);
    assert_eq!(primary_start(failed, true), Some(PrimaryStart::Page));
    // 保存した接続があれば、失敗しても帯からもう一度始められる。
    let retry = Phase::Stopped
        .next(Event::StartRequested)
        .next(Event::StartFailed);
    assert_eq!(primary_start(retry, false), Some(PrimaryStart::Band));
    assert_eq!(primary_start(Phase::Running, false), None);
    assert_eq!(primary_start(Phase::Starting, true), None);
}

#[test]
fn start_immediately_only_runs_from_idle() {
    let mut change = Switch::default();
    assert!(change.start_immediately());
    assert!(matches!(change, Switch::Waiting(None)));
    assert!(!change.start_immediately());
    assert_eq!(change.finish(), None);
    assert!(matches!(change, Switch::Idle));

    change.ask(None);
    assert!(!change.start_immediately());
}

#[test]
fn switching_does_not_apply_a_cancelled_or_failed_draft() {
    let mut change = Switch::default();
    change.ask(Some(Saved::default()));
    change.cancel();
    assert!(!change.confirm());
    change.ask(Some(Saved::default()));
    assert!(change.confirm());
    assert!(!change.confirm());
    change.cancel();
    assert!(change.finish().is_some());
    change.ask(None);
    assert!(change.confirm());
    assert_eq!(change.finish(), None);
    assert!(matches!(change, Switch::Idle));
}

impl Purpose {
    pub const ALL: [Purpose; 2] = [Purpose::Voice, Purpose::Music];

    /// 切り替え先。
    pub fn other(self) -> Purpose {
        match self {
            Purpose::Voice => Purpose::Music,
            Purpose::Music => Purpose::Voice,
        }
    }
}

/// 「はじめての設定」で選んだ使い道を、接続の画面の選択へ引き継ぐための状態。
/// 引き継ぐのは専用のリンクで移ったときだけ。あとから手で選んだ使い道と、保存した接続の使い道が優先する。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Handoff {
    /// 利用者が選んだ使い道（まだリンクで移っていない）。選んでいない初期値は入れない。
    picked: Option<Purpose>,
    /// リンクで引き継いだ使い道。手で選び直すか、保存した接続が届くまで続く。
    held: Option<Purpose>,
    /// 「はじめての設定」から直接始めた接続の受け取り方。
    start: SetupStart,
}

/// 「はじめての設定」から始めた接続が、保存されて一覧と一緒に届くまでの状態。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum SetupStart {
    #[default]
    Idle,
    /// 「かんたん」で始め、結果を待っている。前の接続が保存されているので、届いた一覧はまだ採用しない。
    Requested,
    /// 始めた。保存した接続が届いたら、接続の画面の選択に採用する。
    Pending,
    /// 始めたあとに、接続の画面の選択を手で変えた。届いても上書きしない。
    Edited,
    /// 初回の保存を受け取った、またはおすすめのつなぎ方を引き継いだ。続けて届く一覧でも、下書きを保つ。
    Draft,
}

/// 機器の一覧が届いたときの、接続の画面の選択の扱い。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arrival {
    /// いつもの読み直し。
    Refresh,
    /// 「はじめての設定」で始めた接続を、入力元と使い道まで採用する。
    Adopt,
    /// 始めたあとに手で変えた選択を保つ。
    Keep,
}

impl Handoff {
    /// 「はじめての設定」から開始を頼んだ。
    pub fn start_from_setup(&mut self) {
        self.start = SetupStart::Pending;
    }

    /// 「かんたん」から開始を頼んだ。引き継ぎと下書きは終え、始まったら（`started`）次の一覧で採用する。
    pub fn start_from_guided(&mut self) {
        *self = Self {
            start: SetupStart::Requested,
            ..Self::default()
        };
    }

    /// 読めない VST を除いて、「かんたん」の開始を送り直した。断られたあとに手で変えた選択は保つ。
    pub fn retry_from_guided(&mut self) {
        if self.start == SetupStart::Idle {
            self.start = SetupStart::Requested;
        }
    }

    /// 頼んだ接続で始まった。このあと届く一覧には、始めた接続が保存されている。
    pub fn started(&mut self) {
        if self.start == SetupStart::Requested {
            self.start = SetupStart::Pending;
        }
    }

    /// 開始に失敗した（始め直しに失敗して元の接続へ戻ったときも）。接続の画面の選択は変えない。
    /// 待つ間に手で変えた選択は下書きとして残し、次の一覧で上書きしない。
    pub fn start_failed(&mut self) {
        self.start = match self.start {
            SetupStart::Edited | SetupStart::Draft => SetupStart::Draft,
            SetupStart::Idle | SetupStart::Requested | SetupStart::Pending => SetupStart::Idle,
        };
    }

    /// 接続の画面で、使い道のほかの選択を手で変えた。
    pub fn edited(&mut self) {
        if matches!(self.start, SetupStart::Requested | SetupStart::Pending) {
            self.start = SetupStart::Edited;
        }
    }

    /// おすすめのつなぎ方から、接続の画面の選択へ下書きを入れた。適用するまで一覧で上書きしない。
    pub fn drafted(&mut self) {
        self.edited();
        if self.start == SetupStart::Idle {
            self.start = SetupStart::Draft;
        }
    }

    /// 機器の一覧が届いた。保存した接続がまだ無ければ、届くまで待つ。
    pub fn arrive(&mut self, saved: Option<&Saved>) -> Arrival {
        if saved.is_none() {
            return Arrival::Refresh;
        }
        match self.start {
            SetupStart::Idle | SetupStart::Requested | SetupStart::Draft => Arrival::Refresh,
            SetupStart::Pending => {
                *self = Self::default();
                Arrival::Adopt
            }
            SetupStart::Edited => {
                self.start = SetupStart::Draft;
                self.held = None;
                self.picked = None;
                Arrival::Keep
            }
        }
    }

    /// ページを開いたときと開始後の両方で一覧を頼むことがある。
    /// 下書きは接続の画面から適用するまで、どちらの応答でも保持する。
    pub fn keeps_draft(&self) -> bool {
        matches!(self.start, SetupStart::Edited | SetupStart::Draft)
    }

    /// アプリの一覧を入れ直すときに選び直すアプリ（候補の id と音の元）。選んでいたもの、無ければ保存したもの。
    /// 下書きの間は、選んでいないアプリを保存したアプリで埋めない（選んだつもりのない音で始めないように）。
    pub fn app_to_keep<'a>(
        &self,
        current: Option<&'a (String, AppSource)>,
        saved: Option<&'a AppSource>,
    ) -> Option<(Option<&'a str>, &'a AppSource)> {
        current
            .map(|(id, source)| (Some(id.as_str()), source))
            .or_else(|| {
                saved
                    .filter(|_| !self.keeps_draft())
                    .map(|source| (None, source))
            })
    }

    /// 「はじめての設定」で使い道を選んだ。接続の画面の選択はまだ変えない。
    pub fn pick(&mut self, purpose: Purpose) {
        self.picked = Some(purpose);
    }

    /// 専用のリンクで接続の画面へ移った。選択に入れる使い道（引き継ぐものが無ければ `None`）。
    pub fn follow_link(&mut self) -> Option<Purpose> {
        self.held = self.picked.take().or(self.held);
        self.held
    }

    /// 接続の画面で使い道を選び直した。前の引き継ぎで上書きしない。
    pub fn clear(&mut self) {
        self.edited();
        *self = Self {
            start: self.start,
            ..Self::default()
        };
    }

    /// 選択肢を入れ直すときに選ぶ使い道。`current` は今の選択（まだ一度も入れていなければ `None`）。
    pub fn purpose(&mut self, current: Option<Purpose>, saved: Option<&Saved>) -> Purpose {
        match (self.held, saved) {
            (Some(_), Some(saved)) => {
                self.held = None;
                saved.purpose
            }
            (Some(held), None) => held,
            (None, _) => current
                .or(saved.map(|saved| saved.purpose))
                .unwrap_or_default(),
        }
    }
}

/// まだ一度も始めていない（保存した接続が無い）音楽か。選んだ方式と機器を、一覧の読み直しで替えない。
pub fn keeps_unsaved(purpose: Purpose, saved: Option<&Saved>) -> bool {
    purpose == Purpose::Music && saved.is_none()
}

/// 接続の画面で選んでいる方式と機器。一覧を読み直しても同じものを選び、消えていれば別の機器に替えず選択を外す。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Picks {
    /// 最後に選んだ方式。一覧から消えている間も覚えておく。
    host: Option<String>,
    input: Choice,
    output: Choice,
    /// 入力を手で選んだか（`false` は自動で選んだもの）。
    by_hand: bool,
    /// 欄を手で変えたときの使い道。まだ始めていなければ、一覧を読み直してもその使い道の選択を保つ。
    edited: Option<Purpose>,
}

impl Picks {
    /// 使い道 `purpose` の欄を手で変えた。
    pub fn edited(&mut self, purpose: Purpose) {
        self.edited = Some(purpose);
    }

    /// まだ始めていない接続の選択を、一覧の読み直しで替えないか。
    /// `unstarted` は、`saved` が使い道の切り替えで引き継いだ、まだ始めていない接続か。手で直したら、それで上書きしない。
    pub fn keeps(&self, purpose: Purpose, saved: Option<&Saved>, unstarted: bool) -> bool {
        keeps_unsaved(purpose, saved)
            || ((saved.is_none() || unstarted) && self.edited == Some(purpose))
    }

    /// 入力の欄を手で選んだ。
    pub fn input_picked(&mut self) {
        self.by_hand = true;
    }

    /// `host` は、機器を最後に入れた方式と同じか。
    pub fn same_host(&self, host: &str) -> bool {
        self.host.as_deref() == Some(host)
    }

    /// 欄で今選んでいる入力と出力先（`labels` の形）を取り込む。一覧を入れ直す前に、入れ直す前の一覧で呼ぶ。
    pub fn sync(&mut self, devices: &[Device], input: Option<&str>, output: Option<&str>) {
        let Some(host) = &self.host else {
            return;
        };
        for (choice, is_input, label) in [
            (&mut self.input, true, input),
            (&mut self.output, false, output),
        ] {
            let choices = of_host(devices, host, is_input);
            let row = label.and_then(|label| labels(&choices).iter().position(|l| l == label));
            choice.sync(row, &choices);
        }
    }

    /// 方式 `host` の欄に入れる周波数とバッファ（`None` は自動）。`keep` なら、欄の方式が同じ範囲で今の欄の値
    /// `shown` を保つ。そうでなければ保存した値。機器を入れ直す前に呼ぶ。
    pub fn values(
        &self,
        keep: bool,
        host: &str,
        shown: (Option<u32>, Option<u32>),
        saved: Option<&Saved>,
    ) -> (Option<u32>, Option<u32>) {
        if keep && self.same_host(host) {
            shown
        } else {
            (
                saved_value(saved, host, |s| s.sample_rate),
                saved_value(saved, host, |s| s.buffer_size),
            )
        }
    }

    /// 選択を保つときに選ぶ方式。選んでいた方式が一覧に無ければ、ほかの方式に替えない。
    pub fn host_row(&self, hosts: &[String], saved: Option<&Saved>) -> Option<usize> {
        match &self.host {
            Some(host) => hosts.iter().position(|h| h == host),
            None => initial_host(hosts, saved),
        }
    }

    /// 方式 `host`（選んでいなければ空）の入力と出力先で選ぶ行。`keep` なら前の選択を保つ。
    pub fn refresh(
        &mut self,
        keep: bool,
        devices: &[Device],
        host: &str,
        purpose: Purpose,
        saved: Option<&Saved>,
    ) -> (Option<usize>, Option<usize>) {
        // 方式が一覧から消えた（空）だけなら覚えたままにし、機器の選択は下で外れる。
        if !keep || (!host.is_empty() && !self.same_host(host)) {
            *self = Self {
                host: (!host.is_empty()).then(|| host.to_owned()),
                edited: self.edited.filter(|_| keep),
                ..Self::default()
            };
        }
        let inputs = of_host(devices, host, true);
        let outputs = of_host(devices, host, false);
        let input = first_input(&inputs, host, purpose, saved);
        let output = restored_device(&outputs, saved, false);
        if !keep {
            return (input, output);
        }
        (
            self.input.refresh(&inputs, input),
            self.output.refresh(&outputs, output),
        )
    }

    /// 保存した接続が無いまま使い道が変わった。入力を選び直すなら `Some`（中の `None` は選択を外す）。
    /// `selected` は、入力の欄で何か選んでいるか。
    pub fn purpose_changed(
        &mut self,
        devices: &[Device],
        host: &str,
        purpose: Purpose,
        selected: bool,
    ) -> Option<Option<usize>> {
        let row = first_input(&of_host(devices, host, true), host, purpose, None);
        // 自動で選んだマイクは音楽へ持ち込まない。声へ戻したら、空の欄に既定のマイクを入れる。
        let change = if selected {
            row.is_none() && !self.by_hand
        } else {
            purpose == Purpose::Voice && row.is_some()
        };
        change.then(|| {
            self.input = Choice::Unset;
            self.by_hand = false;
            row
        })
    }
}

/// 最初に選んでおく入力。保存した接続が無い音楽では、既定のマイクを選ばない（ASIO はドライバーなので選ぶ）。
fn first_input(
    inputs: &[&Device],
    host: &str,
    purpose: Purpose,
    saved: Option<&Saved>,
) -> Option<usize> {
    if keeps_unsaved(purpose, saved) && !shares_device(host) {
        return None;
    }
    let row = restored_device(inputs, saved, true)?;
    // この方式で覚えた接続が無い声では、機器を持たない汎用の ASIO ドライバーを、専用のものより先に勧めない（#463）。
    // ASIO には OS の既定が無く、cpal は先頭を既定と答えるので、既定の印は見ない。
    // 音楽は、再生音を受ける Voicemeeter を使うことが多いので替えない。
    let guessed = saved.is_none_or(|saved| saved.host != host);
    if guessed && purpose == Purpose::Voice && shares_device(host) {
        let dedicated = inputs.iter().position(|d| !is_generic_asio(&d.name));
        return dedicated.or(Some(row));
    }
    Some(row)
}

/// 特定の機器のものでない ASIO ドライバーか。名前で見分ける（一覧から隠さず、最初に選ぶのを後回しにするだけ）。
fn is_generic_asio(name: &str) -> bool {
    const GENERIC: [&str; 6] = [
        "realtekasio",
        "asio4all",
        "flexasio",
        "genericlowlatency",
        "asio2wasapi",
        "voicemeeter",
    ];
    let name: String = name
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_ascii_lowercase();
    GENERIC.iter().any(|generic| name.contains(generic))
}

/// 入力にするアプリの音声。`route` はアプリが音を出している出力先（原音の出力先）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppSource {
    pub key: String,
    pub name: String,
    pub route: String,
}

/// 開始に使う入力。アプリの `candidate_id` は一覧を読み直すまで有効。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Input {
    Device(Device),
    App {
        candidate_id: String,
        source: AppSource,
    },
}

/// アプリの音声を選べる接続方式（WASAPI だけ）。
pub fn allows_app(host: &str) -> bool {
    host.eq_ignore_ascii_case("WASAPI")
}

/// 最初にアプリの音声を選んでおくか。同じ接続方式でアプリを保存していたとき。
pub fn starts_with_app(saved: Option<&Saved>, host: &str) -> bool {
    saved.is_some_and(|s| s.app.is_some() && s.host == host) && allows_app(host)
}

/// ASIO の出力の返し方（3つ）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Output {
    /// 保存済みの接続を維持する。同じ番号の出力があればそこへ、なければ出力 1/2。
    #[default]
    Legacy,
    /// 指定した出力のペアへ送る。
    Independent([usize; 2]),
    /// 選んだ入力と同じ番号の出力へ返す（Voicemeeter Insert など）。
    Insert,
}

/// ASIO のチャンネルの割り当て。`input` が `None` なら入力のペアはホストに任せる。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Routing {
    pub input: Option<[usize; 2]>,
    pub output: Output,
}

impl Output {
    /// 選択欄の並び（指定・Insert・従来）での位置。
    pub fn row(self) -> usize {
        match self {
            Output::Independent(_) => 0,
            Output::Insert => 1,
            Output::Legacy => 2,
        }
    }

    /// 選択欄の位置から。「指定」で出力のペアが分からなければ 1/2。
    pub fn from_row(row: Option<usize>, pair: Option<[usize; 2]>) -> Output {
        match row {
            Some(0) => Output::Independent(pair.unwrap_or([0, 1])),
            Some(1) => Output::Insert,
            _ => Output::Legacy,
        }
    }
}

/// 選択欄のラベル（`labels` の形）から機器を探す。
pub fn by_label<'a>(
    devices: &'a [Device],
    host: &str,
    is_input: bool,
    label: &str,
) -> Option<&'a Device> {
    let choices = of_host(devices, host, is_input);
    let row = labels(&choices).iter().position(|l| l == label)?;
    choices.get(row).copied()
}

/// 入力・出力のペアの候補。端数の最後は左右同じ（モノラル）。`keep` が候補に無ければ足す
/// （チャンネル数が分からなくても、保存した番号を消さない）。
pub fn pairs(channels: u16, keep: Option<[usize; 2]>) -> Vec<[usize; 2]> {
    let mut pairs = crate::mix::pairs(channels);
    if let Some(keep) = keep.filter(|keep| !pairs.contains(keep)) {
        pairs.push(keep);
    }
    pairs
}

/// ASIO 以外で送る割り当て（入力 1/2 を出力 1/2 へ）。
pub const SYSTEM_ROUTING: Routing = Routing {
    input: Some([0, 1]),
    output: Output::Independent([0, 1]),
};

/// 最初のペア。モノラルの機器なら左右とも 1 番。
pub fn first_pair(channels: u16) -> [usize; 2] {
    [0, usize::from(channels != 1)]
}

/// 機器を選んだときに最初に入れておく割り当て。
/// 保存した同じドライバーなら保存した割り当て（返し方が無ければ従来の返し方）、違う機器なら最初のペアを同じ番号の出力へ。
pub fn initial_routing(saved: Option<&Saved>, input: &Device) -> Routing {
    let first = first_pair(input.channels);
    let same = saved.filter(|saved| is_saved_input(saved, input));
    match same {
        Some(saved) => saved.routing.unwrap_or(Routing {
            input: Some(first),
            output: Output::Legacy,
        }),
        None => Routing {
            input: Some(first),
            output: Output::Independent(first),
        },
    }
}

/// 音楽鑑賞で Voicemeeter の Insert 用 ASIO ドライバーを選んでいるか。
pub fn music_insert(purpose: Purpose, device: &Device) -> bool {
    purpose == Purpose::Music
        && shares_device(&device.host)
        && device
            .name
            .eq_ignore_ascii_case("Voicemeeter Insert Virtual ASIO")
}

/// 入力のペアを選ぶまで始められないか。Insert 用ドライバーは機種で番号が違い、任せるとエンジンが 1/2 で始める。
pub fn needs_input_pair(purpose: Purpose, input: &Device, routing: Routing) -> bool {
    music_insert(purpose, input) && routing.input.is_none()
}

/// VAIO の左右を同じ番号に返せる候補。実際のチャンネル数が判明したら、その範囲を優先する。
pub fn offers_vaio(purpose: Purpose, input: &Device, output: &Device) -> bool {
    music_insert(purpose, input)
        && [input.channels, output.channels]
            .into_iter()
            .all(|channels| channels == 0 || channels >= 8)
}

/// 使い道ごとの最初の割り当て。音楽で Insert 用ドライバーの保存した割り当てが無ければ、同じ番号へ返す。
/// 入力のペアは `initial_routing` のまま（機種と配線は分からないので、7/8 を自動で選ばない）。
pub fn routing_for(purpose: Purpose, saved: Option<&Saved>, input: &Device) -> Routing {
    let routing = initial_routing(saved, input);
    if music_insert(purpose, input) && !saved.is_some_and(|saved| is_saved_input(saved, input)) {
        Routing {
            output: Output::Insert,
            ..routing
        }
    } else {
        routing
    }
}

/// 使い道を替えたあとの割り当て。返し方が前の使い道の最初のままなら新しい使い道の最初にし、選び直していれば保つ。
pub fn repurposed_routing(
    from: Purpose,
    to: Purpose,
    saved: Option<&Saved>,
    input: &Device,
    current: Routing,
) -> Routing {
    if from != to && current.output == routing_for(from, saved, input).output {
        Routing {
            output: routing_for(to, saved, input).output,
            ..current
        }
    } else {
        current
    }
}

/// 選択欄に出すペア。音楽の Insert 用ドライバーでチャンネル数が分からなければ、
/// Voicemeeter Banana の VAIO（7/8）も手で選べるようにする。
pub fn offered_pairs(
    purpose: Purpose,
    device: &Device,
    keep: Option<[usize; 2]>,
) -> Vec<[usize; 2]> {
    if device.channels != 0 || !music_insert(purpose, device) {
        return pairs(device.channels, keep);
    }
    let mut offered = vec![[0, 1], [6, 7]];
    if let Some(keep) = keep.filter(|keep| !offered.contains(keep)) {
        offered.push(keep);
    }
    offered
}

/// 保存した接続の入力の機器か（ID か名前が同じ、同じ接続方式の機器）。
pub fn is_saved_input(saved: &Saved, device: &Device) -> bool {
    saved.host == device.host
        && (saved.input_id.is_some() && saved.input_id == device.id
            || saved.input.as_deref() == Some(device.name.as_str()))
}

/// 動いている接続が ASIO の機器（アプリの音声でない）なら、その入力のペア。割り当てが無ければエンジンと同じく 1-2。
pub fn running_asio_pair(
    host: &str,
    from_app: bool,
    input: Option<[usize; 2]>,
) -> Option<[usize; 2]> {
    (shares_device(&canonical_host(host)) && !from_app).then(|| input.unwrap_or([0, 1]))
}

const ASIO: &str = "ASIO";
const WASAPI: &str = "WASAPI";

/// 声を仮想ケーブルへ送るとき、受け側のアプリで選ぶ入力の名前。マイクの声を WASAPI で送るときだけ案内する。
pub fn receiver_input(
    purpose: Purpose,
    app_source: bool,
    host: &str,
    output: &str,
) -> Option<String> {
    (purpose == Purpose::Voice && !app_source && host == WASAPI)
        .then(|| crate::music::cable_capture_name(output))
        .flatten()
}

/// WASAPI の共有モードは、Windows のサウンド設定と同じ周波数でないと開始できない。
pub fn uses_system_rate(host: &str) -> bool {
    host == WASAPI
}

/// ASIO では、選んだドライバーが入出力の両方を受け持つ（出力は選ばせない）。
pub fn shares_device(host: &str) -> bool {
    host == ASIO
}

/// 接続方式の名前をそろえる。エンジンは一覧で「Wasapi」、動いている機器と保存した設定では「WASAPI」と
/// 書くので、大文字小文字の違いを同じ方式として ASIO・WASAPI の表記にする（ほかの名前はそのまま）。
pub fn canonical_host(host: &str) -> String {
    [ASIO, WASAPI]
        .into_iter()
        .find(|known| known.eq_ignore_ascii_case(host))
        .unwrap_or(host)
        .to_owned()
}

/// 接続方式の一覧。一覧に出てきた順で、重ねない。
pub fn hosts(devices: &[Device]) -> Vec<String> {
    let mut hosts: Vec<String> = Vec::new();
    for device in devices {
        if !hosts.contains(&device.host) {
            hosts.push(device.host.clone());
        }
    }
    hosts
}

/// 保存した方式が消えたら未選択。初回だけ WASAPI か先頭を勧める。
pub fn initial_host(hosts: &[String], saved: Option<&Saved>) -> Option<usize> {
    let find = |name: &str| hosts.iter().position(|host| host == name);
    if let Some(saved) = saved {
        return find(&saved.host);
    }
    find(WASAPI).or_else(|| (!hosts.is_empty()).then_some(0))
}

/// その接続方式の入力（または出力）の機器。
pub fn of_host<'a>(devices: &'a [Device], host: &str, is_input: bool) -> Vec<&'a Device> {
    devices
        .iter()
        .filter(|device| device.host == host && device.is_input == is_input)
        .collect()
}

/// 最初に選ぶ機器（`choices` の中の位置）：保存した ID、同じ名前、`default_device` の順。
/// 保存した設定は、同じ接続方式のときだけ使う。
pub fn initial_device(choices: &[&Device], saved: Option<&Saved>, is_input: bool) -> Option<usize> {
    let saved = saved.filter(|saved| choices.first().is_some_and(|d| d.host == saved.host));
    let (id, name) = match saved {
        Some(saved) if is_input => (saved.input_id.as_deref(), saved.input.as_deref()),
        Some(saved) => (saved.output_id.as_deref(), saved.output.as_deref()),
        None => (None, None),
    };
    let find = |matches: &dyn Fn(&Device) -> bool| choices.iter().position(|d| matches(d));
    id.and_then(|id| find(&|d| d.id.as_deref() == Some(id)))
        .or_else(|| name.and_then(|name| find(&|d| d.name == name)))
        .or_else(|| default_device(choices, is_input))
}

/// 覚えた機器が無いときに選ぶもの。OS の既定が1つに決まるときだけ選び、無ければほかの候補で補わない。
/// 既定の入力が再生音の取り込みなら、マイクのつもりで選んだことにしない。
/// ASIO には OS の既定が無く、候補はドライバーなので先頭を選ぶ。
fn default_device(choices: &[&Device], is_input: bool) -> Option<usize> {
    if shares_device(&choices.first()?.host) {
        return Some(choices.iter().position(|d| d.is_default).unwrap_or(0));
    }
    let mut defaults = (0..choices.len()).filter(|&row| choices[row].is_default);
    let row = defaults.next().filter(|_| defaults.next().is_none())?;
    (!is_input || !is_playback_input(&choices[row].name)).then_some(row)
}

/// 候補の推薦と、前回の送出先への復帰を区別する。ID があれば名前だけでは復帰しない。
fn restored_device(choices: &[&Device], saved: Option<&Saved>, input: bool) -> Option<usize> {
    let row = initial_device(choices, saved, input)?;
    let Some(saved) = saved.filter(|s| s.host == choices[row].host) else {
        return Some(row);
    };
    let (id, name) = if input {
        (saved.input_id.as_deref(), saved.input.as_deref())
    } else {
        (saved.output_id.as_deref(), saved.output.as_deref())
    };
    let matches = |device: &&Device| match id {
        Some(id) => !id.is_empty() && device.id.as_deref() == Some(id),
        None => name.is_some_and(|name| !name.is_empty() && device.name == name),
    };
    (matches(&choices[row]) && choices.iter().filter(|d| matches(d)).count() == 1).then_some(row)
}

/// 帯から保存済みの接続を始めてよいか。アプリの生存確認はホストが行う。
pub fn can_resume(devices: &[Device], saved: &Saved) -> bool {
    let found = |input| {
        restored_device(&of_host(devices, &saved.host, input), Some(saved), input).is_some()
    };
    (saved.app.is_some() || found(true)) && found(false)
}

/// 選択肢に出す名前（`label` があればそれ）。同じ名前の機器が2台以上あれば、2台目から「名前 (2)」のように番号を付けて見分ける。
/// 選択肢は名前で選んだ行を覚えるので、名前が重なると選んだ機器と違う機器で始まってしまう。
pub fn labels(choices: &[&Device]) -> Vec<String> {
    let mut labels: Vec<String> = Vec::new();
    for device in choices {
        let name = device.label.as_deref().unwrap_or(&device.name);
        let mut label = name.to_owned();
        let mut number = 1;
        while labels.contains(&label) {
            number += 1;
            label = format!("{name} ({number})");
        }
        labels.push(label);
    }
    labels
}

/// よく使う周波数（Hz）とバッファ（サンプル数）。機器の範囲が分からないときは、これをそのまま出す。
pub const COMMON_RATES: [u32; 5] = [44_100, 48_000, 88_200, 96_000, 192_000];
pub const COMMON_BUFFERS: [u32; 7] = [64, 128, 256, 512, 1024, 2048, 4096];

/// 周波数の候補。WASAPI は出力の範囲、ASIO は入出力の両方の範囲に入るものだけ。
/// 範囲の端の値と、範囲に入る保存した値（`keep`）も候補に入れる。
pub fn rates(input: &Device, output: &Device, asio: bool, keep: Option<u32>) -> Vec<u32> {
    let relevant: Vec<&Vec<(u32, u32)>> = if asio {
        [input, output]
            .iter()
            .filter_map(|d| d.rates.as_ref())
            .collect()
    } else {
        output.rates.iter().collect()
    };
    let ends = relevant
        .iter()
        .flat_map(|ranges| ranges.iter().flat_map(|&(a, b)| [a, b]));
    let mut rates: Vec<u32> = COMMON_RATES
        .into_iter()
        .chain(ends)
        .chain(keep)
        .filter(|&rate| {
            rate > 0
                && relevant
                    .iter()
                    .all(|ranges| ranges.iter().any(|&(min, max)| (min..=max).contains(&rate)))
        })
        .collect();
    rates.sort_unstable();
    rates.dedup();
    rates
}

/// バッファの候補。範囲が分かれば、その中のよく使う値（無ければ範囲の両端）。範囲に入る保存した値（`keep`）も入れる。
pub fn buffers(device: &Device, keep: Option<u32>) -> Vec<u32> {
    let (min, max) = device.buffers.unwrap_or((1, u32::MAX));
    let inside = |size: &u32| (min..=max).contains(size);
    let mut sizes: Vec<u32> = COMMON_BUFFERS.into_iter().filter(inside).collect();
    if sizes.is_empty() {
        sizes = vec![min, max];
    }
    sizes.extend(keep.filter(inside));
    sizes.sort_unstable();
    sizes.dedup();
    sizes
}

/// 保存した周波数やバッファ。同じ接続方式のものだけ使う。`None` は「自動」（エンジンが機器に合わせて決める）。
pub fn saved_value(
    saved: Option<&Saved>,
    host: &str,
    value: impl Fn(&Saved) -> Option<u32>,
) -> Option<u32> {
    saved.filter(|saved| saved.host == host).and_then(value)
}

/// 周波数やバッファの選択肢の行。0 行目は「自動」で、`values[n]` は n + 1 行目。候補に無い値は「自動」。
pub fn row_of(values: &[u32], value: Option<u32>) -> usize {
    value
        .and_then(|value| values.iter().position(|&v| v == value))
        .map_or(0, |row| row + 1)
}

/// `row_of` の逆。「自動」の行は `None`。
pub fn value_at(values: &[u32], row: usize) -> Option<u32> {
    values.get(row.checked_sub(1)?).copied()
}

/// バッファ1つ分の長さ（ms、小数1桁）。機器の申告から計算した値で、実測の往復の遅延ではない。
/// 周波数かバッファが「自動」なら `None`。
pub fn buffer_ms(rate: Option<u32>, buffer: Option<u32>) -> Option<String> {
    let (rate, buffer) = (rate.filter(|&r| r > 0)?, buffer?);
    Some(format!(
        "{:.1}",
        f64::from(buffer) * 1000.0 / f64::from(rate)
    ))
}

/// ASIO で入力に選んだドライバーと同じ名前の出力。
pub fn shared_output<'a>(outputs: &[&'a Device], input: &Device) -> Option<&'a Device> {
    outputs
        .iter()
        .copied()
        .find(|output| output.name == input.name)
}

/// 選んだ機器での開始。周波数とバッファは `None` なら自動（エンジンが機器に合わせて決める）。
#[derive(Debug, Clone, PartialEq)]
pub struct StartWith {
    /// マイク・仮想ケーブルか、アプリの音声。
    pub input: Input,
    pub purpose: Purpose,
    pub output: Device,
    pub sample_rate: Option<u32>,
    pub buffer_size: Option<u32>,
    /// チャンネルの割り当て。ASIO 以外は `SYSTEM_ROUTING`。
    pub routing: Routing,
}

impl StartWith {
    /// 音楽の WASAPI 機器入力で、同じ仮想ケーブルに音を戻す組か。
    pub fn cable_loop(&self) -> bool {
        self.purpose == Purpose::Music
            && matches!(&self.input, Input::Device(input)
                if input.host.eq_ignore_ascii_case("WASAPI")
                    && crate::music::cable_loops(&input.name, &self.output.name))
    }
}

/// 保存した機器（id があれば id、無ければ名前）と同じ機器か。
fn is_saved_device(id: Option<&str>, name: Option<&str>, device: &Device) -> bool {
    match (id, device.id.as_deref()) {
        (Some(saved), Some(id)) => saved == id,
        _ => name == Some(device.name.as_str()),
    }
}

/// 選んだ開始が、保存した接続（最後に始めた＝動いている接続）と同じか。
pub fn same_as_saved(start: &StartWith, saved: &Saved) -> bool {
    same_connection(start, saved)
        && start.sample_rate == saved.sample_rate
        && start.buffer_size == saved.buffer_size
}

/// 選んだ開始が、保存した接続と同じ機器・割り当て・使い道か。周波数とバッファは比べない。
/// アプリの候補 id は一覧を読み直すと変わるので、アプリはキーと出力先で比べる。
/// 保存に無い値（ASIO の割り当てが無い、など）は違うものとして扱い、始め直しを止めない。
pub fn same_connection(start: &StartWith, saved: &Saved) -> bool {
    let input = match &start.input {
        Input::Device(input) => {
            saved.app.is_none()
                && is_saved_device(saved.input_id.as_deref(), saved.input.as_deref(), input)
        }
        Input::App { source, .. } => saved
            .app
            .as_ref()
            .is_some_and(|app| app.key == source.key && app.route == source.route),
    };
    let routing = if shares_device(&saved.host) {
        saved.routing == Some(start.routing)
    } else {
        true
    };
    input
        && routing
        && start.output.host == saved.host
        && start.purpose == saved.purpose
        && is_saved_device(
            saved.output_id.as_deref(),
            saved.output.as_deref(),
            &start.output,
        )
}

/// 詳細設定で、始める前に選ぶ欄。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    /// 接続方式。ほかの欄の候補は方式で決まる。
    Method,
    /// 入力と出力を兼ねる機器（ASIO）。
    Device,
    InputPair,
    Source,
    App,
    /// アプリの原音の出力先。
    AppRaw,
    Output,
}

/// 詳細設定に出ている欄の組と、欄ごとに選び終えているか。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fields {
    /// 接続方式をまだ選んでいない。
    Method,
    /// 入力と出力が同じ機器（ASIO）。
    Shared {
        device: bool,
        pair: bool,
    },
    App {
        app: bool,
        raw: bool,
        output: bool,
    },
    Devices {
        source: bool,
        output: bool,
    },
}

impl Fields {
    /// 選び終えていない欄。画面に並ぶ順。
    pub fn missing(self) -> Vec<Field> {
        let missing = match self {
            Fields::Method => vec![(Field::Method, false)],
            // 入力のチャンネルの候補は機器で決まるので、機器を先に伝える。
            Fields::Shared { device: false, .. } => vec![(Field::Device, false)],
            Fields::Shared { pair, .. } => vec![(Field::InputPair, pair)],
            Fields::App { app, raw, output } => vec![
                (Field::App, app),
                (Field::AppRaw, raw),
                (Field::Output, output),
            ],
            Fields::Devices { source, output } => {
                vec![(Field::Source, source), (Field::Output, output)]
            }
        };
        missing
            .into_iter()
            .filter_map(|(field, chosen)| (!chosen).then_some(field))
            .collect()
    }
}

/// 動いている接続を始め直せない理由。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestartBlocker {
    Unchanged,
    Locked,
}

/// 始め直せない最初の理由。変えていなければ、ロックより先にそれを伝える。
pub fn restart_blocker(unchanged: bool, locked: bool) -> Option<RestartBlocker> {
    if unchanged {
        Some(RestartBlocker::Unchanged)
    } else if locked {
        Some(RestartBlocker::Locked)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_a_microphone_sent_to_a_known_cable_names_the_receiver_input() {
        let cable = "CABLE Input (VB-Audio Virtual Cable)";
        let input = |purpose, app, host, output| receiver_input(purpose, app, host, output);
        assert_eq!(
            input(Purpose::Voice, false, WASAPI, cable).as_deref(),
            Some("CABLE Output")
        );
        assert_eq!(input(Purpose::Music, false, WASAPI, cable), None);
        assert_eq!(input(Purpose::Voice, true, WASAPI, cable), None);
        assert_eq!(input(Purpose::Voice, false, ASIO, cable), None);
        assert_eq!(input(Purpose::Voice, false, WASAPI, "Speakers"), None);
    }

    #[test]
    fn only_the_fields_left_to_choose_are_named() {
        let app = |app, raw, output| Fields::App { app, raw, output }.missing();
        assert_eq!(
            app(false, false, false),
            [Field::App, Field::AppRaw, Field::Output]
        );
        assert_eq!(app(true, false, true), [Field::AppRaw]);
        assert_eq!(app(true, true, true), []);

        let devices = |source, output| Fields::Devices { source, output }.missing();
        assert_eq!(devices(false, false), [Field::Source, Field::Output]);
        assert_eq!(devices(true, false), [Field::Output]);

        let shared = |device, pair| Fields::Shared { device, pair }.missing();
        assert_eq!(Fields::Method.missing(), [Field::Method]);
        assert_eq!(shared(false, false), [Field::Device]);
        assert_eq!(shared(false, true), [Field::Device]);
        assert_eq!(shared(true, false), [Field::InputPair]);
        assert_eq!(shared(true, true), []);
    }

    #[test]
    fn buffer_ms_needs_both_values() {
        assert_eq!(
            super::buffer_ms(Some(48_000), Some(256)).as_deref(),
            Some("5.3")
        );
        assert_eq!(
            super::buffer_ms(Some(96_000), Some(512)).as_deref(),
            Some("5.3")
        );
        assert_eq!(
            super::buffer_ms(Some(44_100), Some(1024)).as_deref(),
            Some("23.2")
        );
        assert_eq!(super::buffer_ms(None, Some(256)), None);
        assert_eq!(super::buffer_ms(Some(48_000), None), None);
        assert_eq!(super::buffer_ms(Some(0), Some(256)), None);
    }

    use super::*;

    #[test]
    fn running_asio_pair_defaults_to_the_first_pair() {
        assert_eq!(running_asio_pair("ASIO", false, Some([6, 7])), Some([6, 7]));
        assert_eq!(running_asio_pair("Asio", false, None), Some([0, 1]));
        assert_eq!(running_asio_pair("ASIO", true, Some([6, 7])), None);
        assert_eq!(running_asio_pair("Wasapi", false, None), None);
    }

    #[test]
    fn setup_purpose_follows_the_link_before_and_after_the_list_arrives() {
        // 一覧が先に届いて「声」が入っている。リンクで移ると音楽になり、読み直しても、ASIO に替えても保つ。
        let mut handoff = Handoff::default();
        assert_eq!(handoff.purpose(None, None), Purpose::Voice);
        handoff.pick(Purpose::Music);
        assert_eq!(handoff.follow_link(), Some(Purpose::Music));
        for _ in 0..2 {
            assert_eq!(handoff.purpose(Some(Purpose::Music), None), Purpose::Music);
        }
        // 一覧より先にリンクで移った。
        let mut early = Handoff::default();
        early.pick(Purpose::Music);
        early.follow_link();
        assert_eq!(early.purpose(None, None), Purpose::Music);
        // 戻って声の使い道を選び直し、もう一度リンクで移った。
        early.pick(Purpose::Voice);
        assert_eq!(early.follow_link(), Some(Purpose::Voice));
        assert_eq!(early.purpose(Some(Purpose::Voice), None), Purpose::Voice);
    }

    #[test]
    fn setup_purpose_stays_out_of_ordinary_navigation() {
        let mut handoff = Handoff::default();
        handoff.pick(Purpose::Music);
        assert_eq!(handoff.purpose(None, None), Purpose::Voice);
        assert_eq!(handoff.purpose(Some(Purpose::Voice), None), Purpose::Voice);
        // 使い道を選ばずにリンクで移っても、接続の画面で選んだ音楽を声へ戻さない。
        let mut unpicked = Handoff::default();
        assert_eq!(unpicked.follow_link(), None);
        assert_eq!(unpicked.purpose(Some(Purpose::Music), None), Purpose::Music);
    }

    #[test]
    fn a_manual_purpose_wins_over_the_setup_purpose() {
        // 引き継いだあとに手で選び直した。一覧の読み直しでも、もう一度リンクで移っても戻さない。
        let mut handoff = Handoff::default();
        handoff.pick(Purpose::Music);
        handoff.follow_link();
        handoff.clear();
        assert_eq!(handoff.purpose(Some(Purpose::Voice), None), Purpose::Voice);
        assert_eq!(handoff.follow_link(), None);
        // リンクで移る前に、接続の画面で手で選んだ。
        handoff.pick(Purpose::Voice);
        handoff.clear();
        assert_eq!(handoff.follow_link(), None);
        assert_eq!(handoff.purpose(Some(Purpose::Music), None), Purpose::Music);
    }

    #[test]
    fn a_saved_connection_ends_the_handoff() {
        let saved = Saved {
            host: "WASAPI".into(),
            ..Saved::default()
        };
        let mut handoff = Handoff::default();
        handoff.pick(Purpose::Music);
        handoff.follow_link();
        assert_eq!(
            handoff.purpose(Some(Purpose::Music), Some(&saved)),
            Purpose::Voice
        );
        // そのあと手で選んだ使い道は、引き継ぎにも保存した接続にも戻されない。
        assert_eq!(
            handoff.purpose(Some(Purpose::Music), Some(&saved)),
            Purpose::Music
        );
    }

    #[test]
    fn host_names_from_the_engine_are_unified() {
        assert_eq!(canonical_host("Wasapi"), "WASAPI");
        assert_eq!(canonical_host("WASAPI"), "WASAPI");
        assert_eq!(canonical_host("asio"), "ASIO");
        assert_eq!(canonical_host("JACK"), "JACK");
    }

    fn device(host: &str, name: &str, is_input: bool, is_default: bool) -> Device {
        Device {
            host: host.into(),
            name: name.into(),
            label: None,
            id: Some(format!("{host}:{name}")),
            is_input,
            is_default,
            channels: 2,
            rates: None,
            buffers: None,
        }
    }

    fn list() -> Vec<Device> {
        vec![
            device("ASIO", "Interface", true, false),
            device("ASIO", "Interface", false, false),
            device("WASAPI", "Mic A", true, false),
            device("WASAPI", "Mic B", true, true),
            device("WASAPI", "Speaker", false, true),
            device("WASAPI", "Cable", false, false),
        ]
    }

    #[test]
    fn a_direct_first_start_is_adopted_once_it_is_saved() {
        let saved = Saved {
            host: "WASAPI".into(),
            purpose: Purpose::Music,
            ..Saved::default()
        };
        let mut handoff = Handoff::default();
        handoff.pick(Purpose::Music);
        handoff.start_from_setup();
        // 始める前に頼んだ一覧（保存した接続はまだ無い）が先に届いても、待ち続ける。
        assert_eq!(handoff.arrive(None), Arrival::Refresh);
        assert_eq!(handoff.arrive(Some(&saved)), Arrival::Adopt);
        // 画面は入力元と使い道を入れ直すので、今の選択（声）は渡らない。
        assert_eq!(handoff.purpose(None, Some(&saved)), Purpose::Music);
        // 採用は1回だけ。そのあとの手の変更は、次の一覧で戻さない。
        handoff.clear();
        assert_eq!(handoff.arrive(Some(&saved)), Arrival::Refresh);
        assert_eq!(
            handoff.purpose(Some(Purpose::Voice), Some(&saved)),
            Purpose::Voice
        );
    }

    #[test]
    fn editing_during_start_survives_all_queued_device_lists() {
        let saved = Saved {
            purpose: Purpose::Music,
            ..Saved::default()
        };
        let mut handoff = Handoff::default();
        handoff.start_from_setup();
        handoff.edited();
        for response in [None, Some(&saved), Some(&saved)] {
            handoff.arrive(response);
            assert!(handoff.keeps_draft());
        }
        handoff.start_from_setup();
        assert!(!handoff.keeps_draft());
        assert_eq!(handoff.arrive(Some(&saved)), Arrival::Adopt);
    }

    #[test]
    fn a_draft_from_the_recommendation_survives_lists_until_it_is_started() {
        let saved = Saved::default();
        let mut handoff = Handoff::default();
        handoff.drafted();
        for _ in 0..2 {
            assert_eq!(handoff.arrive(Some(&saved)), Arrival::Refresh);
            assert!(handoff.keeps_draft());
        }
        // 「はじめての設定」の開始を待つ間に引き継いでも、届いた接続で上書きしない。
        let mut handoff = Handoff::default();
        handoff.start_from_setup();
        handoff.drafted();
        assert_eq!(handoff.arrive(Some(&saved)), Arrival::Keep);
        assert!(handoff.keeps_draft());
    }

    #[test]
    fn a_failed_start_or_a_later_edit_is_not_overwritten() {
        let saved = Saved {
            host: "WASAPI".into(),
            purpose: Purpose::Music,
            ..Saved::default()
        };
        // 失敗した開始は採用しない。選んだ使い道は、リンクでまだ引き継げる。
        let mut failed = Handoff::default();
        failed.pick(Purpose::Music);
        failed.start_from_setup();
        failed.start_failed();
        assert_eq!(failed.arrive(Some(&saved)), Arrival::Refresh);
        assert_eq!(failed.follow_link(), Some(Purpose::Music));
        // 始めたあとに使い道・ほかの選択を手で変えた。
        for edit in [Handoff::clear, Handoff::edited] {
            let mut handoff = Handoff::default();
            handoff.start_from_setup();
            edit(&mut handoff);
            assert_eq!(handoff.arrive(Some(&saved)), Arrival::Keep);
            assert_eq!(
                handoff.purpose(Some(Purpose::Voice), Some(&saved)),
                Purpose::Voice
            );
            assert_eq!(handoff.arrive(Some(&saved)), Arrival::Refresh);
        }
        // 始めていなければ、手で変えても普段の読み直しのまま。
        let mut idle = Handoff::default();
        idle.edited();
        idle.clear();
        assert_eq!(idle.arrive(Some(&saved)), Arrival::Refresh);
    }

    const MUSIC: Purpose = Purpose::Music;

    #[test]
    fn unsaved_music_never_starts_on_the_default_microphone() {
        let devices = list();
        // 一覧より先にリンクで移った。出力先は既定のまま、入力は選ばせる。
        let mut early = Picks::default();
        assert_eq!(
            early.refresh(true, &devices, "WASAPI", MUSIC, None),
            (None, Some(0))
        );
        // 声で既定のマイクが入ったあとに、音楽へ替わった。声へ戻せば既定のマイクに戻る。
        let mut picks = Picks::default();
        assert_eq!(
            picks.refresh(false, &devices, "WASAPI", Purpose::Voice, None),
            (Some(1), Some(0))
        );
        assert_eq!(
            picks.purpose_changed(&devices, "WASAPI", MUSIC, true),
            Some(None)
        );
        assert_eq!(
            picks.purpose_changed(&devices, "WASAPI", Purpose::Voice, false),
            Some(Some(1))
        );
        // 手で選んだ入力は、マイクでも残す。
        picks.input_picked();
        assert_eq!(picks.purpose_changed(&devices, "WASAPI", MUSIC, true), None);
    }

    #[test]
    fn unsaved_music_keeps_asio_and_its_driver_across_refreshes() {
        let devices = list();
        let mut picks = Picks::default();
        picks.refresh(true, &devices, "WASAPI", MUSIC, None);
        // ASIO へ替えるとドライバーが入り、使い道の引き継ぎでも外れない。
        assert_eq!(
            picks.refresh(true, &devices, "ASIO", MUSIC, None),
            (Some(0), Some(0))
        );
        assert_eq!(picks.purpose_changed(&devices, "ASIO", MUSIC, true), None);
        // 並びが変わっても、同じ方式とドライバーを選ぶ。
        picks.sync(&devices, Some("Interface"), Some("Interface"));
        let mut more = vec![
            device("ASIO", "Another", true, true),
            device("ASIO", "Another", false, true),
        ];
        more.extend(list());
        assert_eq!(picks.host_row(&hosts(&more), None), Some(0));
        assert_eq!(
            picks.refresh(true, &more, "ASIO", MUSIC, None),
            (Some(1), Some(1))
        );
        // ドライバーが消えても、別のドライバーに替えない。
        picks.sync(&more, Some("Interface"), Some("Interface"));
        assert_eq!(
            picks.refresh(true, &more[..2], "ASIO", MUSIC, None),
            (None, None)
        );
    }

    #[test]
    fn a_first_voice_setup_prefers_a_dedicated_asio_driver() {
        let list = |names: &[&str]| -> Vec<Device> {
            names
                .iter()
                .map(|name| device("ASIO", name, true, false))
                .collect()
        };
        let pick = |names: &[&str], purpose, saved: Option<&Saved>| {
            let devices = list(names);
            first_input(&of_host(&devices, "ASIO", true), "ASIO", purpose, saved)
        };
        let mixed = ["ASIO4ALL v2", "Realtek ASIO", "Roland Rubix ASIO", "Yamaha"];
        assert_eq!(pick(&mixed, Purpose::Voice, None), Some(2));
        // 汎用しか無ければ、これまでどおり先頭を選ぶ。
        assert_eq!(pick(&mixed[..2], Purpose::Voice, None), Some(0));
        assert_eq!(pick(&mixed, MUSIC, None), Some(0));
        // 覚えた接続の汎用ドライバーは、そのまま使う。
        let saved = Saved {
            host: "ASIO".into(),
            input: Some("Realtek ASIO".into()),
            ..Saved::default()
        };
        assert_eq!(pick(&mixed, Purpose::Voice, Some(&saved)), Some(1));
        // ほかの方式だけを覚えているときも、ASIO は初めてなので専用のものを選ぶ。
        let wasapi = Saved {
            host: "WASAPI".into(),
            ..Saved::default()
        };
        assert_eq!(pick(&mixed, Purpose::Voice, Some(&wasapi)), Some(2));
        // 一覧の先頭に付く既定の印には従わない。
        let mut devices = list(&mixed);
        devices[0].is_default = true;
        let inputs = of_host(&devices, "ASIO", true);
        assert_eq!(first_input(&inputs, "ASIO", Purpose::Voice, None), Some(2));
    }

    #[test]
    fn generic_asio_drivers_are_told_by_name() {
        for name in [
            "Realtek ASIO",
            "realtek asio",
            "ASIO4ALL v2",
            "FlexASIO",
            "Generic Low Latency ASIO Driver",
            "ASIO2WASAPI",
            "Voicemeeter Insert Virtual ASIO",
        ] {
            assert!(is_generic_asio(name), "{name}");
        }
        for name in [
            "Roland Rubix ASIO",
            "Focusrite USB ASIO",
            "Yamaha Steinberg USB ASIO",
            "Creative Sound Blaster ASIO",
        ] {
            assert!(!is_generic_asio(name), "{name}");
        }
    }

    #[test]
    fn a_missing_host_is_not_replaced_by_wasapi() {
        let devices = list();
        let mut picks = Picks::default();
        picks.refresh(true, &devices, "ASIO", MUSIC, None);
        picks.sync(&devices, Some("Interface"), Some("Interface"));
        let wasapi = &devices[2..];
        assert_eq!(picks.host_row(&hosts(wasapi), None), None);
        assert_eq!(picks.refresh(true, wasapi, "", MUSIC, None), (None, None));
        // 方式が戻れば選び直すが、機器は手で選んでもらう。
        picks.sync(wasapi, None, None);
        assert_eq!(picks.host_row(&hosts(&devices), None), Some(0));
        assert_eq!(
            picks.refresh(true, &devices, "ASIO", MUSIC, None),
            (None, None)
        );
        // まだ何も選んでいなければ、いつもの最初の方式。
        assert_eq!(Picks::default().host_row(&hosts(&devices), None), Some(1));
    }

    #[test]
    fn a_missing_wasapi_choice_is_left_empty() {
        let devices = list();
        let mut picks = Picks::default();
        picks.refresh(true, &devices, "WASAPI", MUSIC, None);
        picks.input_picked();
        picks.sync(&devices, Some("Mic A"), Some("Cable"));
        assert_eq!(
            picks.refresh(true, &devices, "WASAPI", MUSIC, None),
            (Some(0), Some(1))
        );
        picks.sync(&devices, Some("Mic A"), Some("Cable"));
        let gone = [devices[3].clone(), devices[4].clone()];
        assert_eq!(
            picks.refresh(true, &gone, "WASAPI", MUSIC, None),
            (None, None)
        );
    }

    #[test]
    fn saved_connections_and_unsaved_voice_are_chosen_as_before() {
        let devices = list();
        let saved = Saved {
            host: "WASAPI".into(),
            input: Some("Mic A".into()),
            output: Some("Cable".into()),
            purpose: MUSIC,
            ..Saved::default()
        };
        assert!(keeps_unsaved(MUSIC, None));
        assert!(!keeps_unsaved(MUSIC, Some(&saved)));
        assert!(!keeps_unsaved(Purpose::Voice, None));
        let mut picks = Picks::default();
        assert_eq!(
            picks.refresh(false, &devices, "WASAPI", MUSIC, Some(&saved)),
            (Some(0), Some(1))
        );
        assert_eq!(
            picks.refresh(false, &devices, "WASAPI", Purpose::Voice, None),
            (Some(1), Some(0))
        );
    }

    #[test]
    fn hand_picked_unsaved_voice_survives_a_refresh() {
        // 既定が無いマイクを手で選び、始める前に一覧を読み直した。
        let devices = [
            device("WASAPI", "Mic", true, false),
            device("WASAPI", "Speaker", false, true),
        ];
        let voice = Purpose::Voice;
        let mut picks = Picks::default();
        assert!(!picks.keeps(voice, None, false));
        assert_eq!(
            picks.refresh(false, &devices, "WASAPI", voice, None),
            (None, Some(0))
        );
        picks.edited(voice);
        picks.input_picked();
        for _ in 0..2 {
            picks.sync(&devices, Some("Mic"), Some("Speaker"));
            assert!(picks.keeps(voice, None, false));
            assert_eq!(
                picks.refresh(true, &devices, "WASAPI", voice, None),
                (Some(0), Some(0))
            );
        }
        // 消えたら、別の機器に替えない。
        picks.sync(&devices, Some("Mic"), Some("Speaker"));
        let other = [device("WASAPI", "Other", true, true), devices[1].clone()];
        assert_eq!(
            picks.refresh(true, &other, "WASAPI", voice, None),
            (None, Some(0))
        );
        // 手で替えた方式も保つ。
        picks.refresh(true, &list(), "ASIO", voice, None);
        assert!(picks.keeps(voice, None, false));
        assert_eq!(picks.host_row(&hosts(&list()), None), Some(0));
        // 音楽で選んだものは声へ持ち込まない。始めた接続があれば、それを入れ直す。
        assert!(!picks.keeps(voice, Some(&Saved::default()), false));
        picks.edited(MUSIC);
        assert!(!picks.keeps(voice, None, false));
        picks.edited(voice);
        picks.refresh(false, &devices, "WASAPI", voice, None);
        assert!(!picks.keeps(voice, None, false));
    }

    #[test]
    fn edits_to_a_carried_over_connection_survive_lists_until_it_starts() {
        let devices = [
            device("WASAPI", "Cable", true, false),
            device("WASAPI", "Speaker", false, true),
            device("WASAPI", "Headphones", false, false),
        ];
        let draft = Saved {
            host: "WASAPI".into(),
            input: Some("Cable".into()),
            output: Some("Speaker".into()),
            sample_rate: Some(48_000),
            purpose: MUSIC,
            ..Saved::default()
        };
        let mut picks = Picks::default();
        // 切り替えた先で最初に届いた一覧は、引き継いだ接続を欄へ入れる。
        assert!(!picks.keeps(MUSIC, Some(&draft), true));
        assert_eq!(
            picks.refresh(false, &devices, "WASAPI", MUSIC, Some(&draft)),
            (Some(0), Some(0))
        );
        // 出力先と周波数を直した。開始に失敗して読み直しても、直した内容を保つ。
        picks.edited(MUSIC);
        for _ in 0..2 {
            picks.sync(&devices, Some("Cable"), Some("Headphones"));
            let keep = picks.keeps(MUSIC, Some(&draft), true);
            assert!(keep);
            assert_eq!(
                picks.values(keep, "WASAPI", (Some(44_100), None), Some(&draft)),
                (Some(44_100), None)
            );
            assert_eq!(
                picks.refresh(keep, &devices, "WASAPI", MUSIC, Some(&draft)),
                (Some(0), Some(1))
            );
        }
        // 始まったあとは、始めた接続を入れ直す。
        assert!(!picks.keeps(MUSIC, Some(&draft), false));
    }

    #[test]
    fn a_guided_start_is_adopted_only_after_it_starts() {
        let old = Saved::default();
        let new = Saved {
            purpose: MUSIC,
            ..Saved::default()
        };
        let mut handoff = Handoff::default();
        handoff.drafted();
        handoff.start_from_guided();
        assert!(!handoff.keeps_draft());
        // 始まる前に届いた一覧は、前の接続なので採用しない。
        assert_eq!(handoff.arrive(Some(&old)), Arrival::Refresh);
        handoff.started();
        assert_eq!(handoff.arrive(Some(&new)), Arrival::Adopt);
        assert_eq!(handoff.arrive(Some(&new)), Arrival::Refresh);
        // 失敗したら採用しない。
        handoff.start_from_guided();
        handoff.start_failed();
        handoff.started();
        assert_eq!(handoff.arrive(Some(&old)), Arrival::Refresh);
        // 待つ間・始まったあとに手で変えたら、変えた内容を保つ。
        for started_first in [false, true] {
            let mut handoff = Handoff::default();
            handoff.start_from_guided();
            if started_first {
                handoff.started();
            }
            handoff.edited();
            handoff.started();
            assert_eq!(handoff.arrive(Some(&new)), Arrival::Keep);
            assert!(handoff.keeps_draft());
        }
        // 待つ間に手で変えたら、開始に失敗しても、変えた内容を保つ。
        let mut edited = Handoff::default();
        edited.start_from_guided();
        edited.edited();
        edited.start_failed();
        for _ in 0..2 {
            edited.arrive(Some(&old));
            assert!(edited.keeps_draft());
        }
        // 読めない VST で断られて送り直しても、始まったら採用する。断られたあとに変えた内容は保つ。
        let mut retried = Handoff::default();
        retried.start_from_guided();
        retried.start_failed();
        retried.retry_from_guided();
        retried.started();
        assert_eq!(retried.arrive(Some(&new)), Arrival::Adopt);
        edited.retry_from_guided();
        edited.started();
        edited.arrive(Some(&new));
        assert!(edited.keeps_draft());
        // ほかの開始は採用に変えない。
        let mut idle = Handoff::default();
        idle.started();
        assert_eq!(idle.arrive(Some(&new)), Arrival::Refresh);
    }

    #[test]
    fn hosts_keep_first_seen_order_without_duplicates() {
        assert_eq!(hosts(&list()), ["ASIO", "WASAPI"]);
    }

    #[test]
    fn restored_route_never_substitutes_another_host_or_a_duplicate_name() {
        let mut devices = list();
        let mut saved = Saved {
            host: "WASAPI".into(),
            input: Some("Mic A".into()),
            output: Some("Cable".into()),
            ..Saved::default()
        };
        assert!(can_resume(&devices, &saved));
        let mut other = device("WASAPI", "Mic A", true, true);
        other.id = Some("other".into());
        devices.push(other);
        assert!(!can_resume(&devices, &saved));
        saved.input_id = Some("WASAPI:Mic A".into());
        assert!(can_resume(&devices, &saved));
        saved.input_id = Some("gone".into());
        assert!(!can_resume(&devices, &saved));
        let mut picks = Picks::default();
        assert_eq!(
            picks
                .refresh(false, &devices, "WASAPI", MUSIC, Some(&saved))
                .0,
            None
        );
        saved.host = "missing".into();
        assert_eq!(initial_host(&hosts(&devices), Some(&saved)), None);
        assert!(!can_resume(&devices, &saved));
    }

    #[test]
    fn host_prefers_saved_then_wasapi() {
        let hosts = hosts(&list());
        let saved = Saved {
            host: "ASIO".into(),
            ..Saved::default()
        };
        assert_eq!(initial_host(&hosts, Some(&saved)), Some(0));
        assert_eq!(initial_host(&hosts, None), Some(1));
        assert_eq!(initial_host(&[], None), None);
    }

    #[test]
    fn device_prefers_saved_id_then_name_then_default() {
        let devices = list();
        let inputs = of_host(&devices, "WASAPI", true);
        let by_id = Saved {
            host: "WASAPI".into(),
            input: Some("Mic B".into()),
            input_id: Some("WASAPI:Mic A".into()),
            ..Saved::default()
        };
        assert_eq!(initial_device(&inputs, Some(&by_id), true), Some(0));
        let by_name = Saved {
            input_id: Some("gone".into()),
            ..by_id.clone()
        };
        assert_eq!(initial_device(&inputs, Some(&by_name), true), Some(1));
        assert_eq!(initial_device(&inputs, None, true), Some(1));
    }

    #[test]
    fn unsaved_devices_follow_only_a_clear_system_default() {
        let pick = |devices: &[Device], is_input| {
            initial_device(&devices.iter().collect::<Vec<_>>(), None, is_input)
        };
        for is_input in [true, false] {
            let row = |name, is_default| device("WASAPI", name, is_input, is_default);
            assert_eq!(pick(&[row("A", false), row("B", true)], is_input), Some(1));
            // 既定が無い・1つに決まらないときは、先頭で補わない。
            assert_eq!(pick(&[row("A", false)], is_input), None);
            assert_eq!(pick(&[row("A", true), row("B", true)], is_input), None);
            assert_eq!(pick(&[], is_input), None);
            // ASIO には OS の既定が無いので、先頭のドライバーを選ぶ。
            assert_eq!(
                pick(&[device("ASIO", "A", is_input, false)], is_input),
                Some(0)
            );
        }
        // 既定の入力が再生音の取り込みなら選ばず、ほかのマイクでも補わない。
        let mic = device("WASAPI", "Mic", true, false);
        for name in ["ステレオ ミキサー", "Stereo Mix", "CABLE Output"] {
            let playback = device("WASAPI", name, true, true);
            assert_eq!(pick(&[mic.clone(), playback], true), None, "{name}");
        }
    }

    #[test]
    fn saved_devices_of_another_host_are_ignored() {
        let devices = list();
        let outputs = of_host(&devices, "WASAPI", false);
        let saved = Saved {
            host: "ASIO".into(),
            output: Some("Cable".into()),
            ..Saved::default()
        };
        assert_eq!(initial_device(&outputs, Some(&saved), false), Some(0));
    }

    #[test]
    fn same_names_get_numbers_so_each_choice_is_unique() {
        let a = device("WASAPI", "USB Mic", true, false);
        let b = device("WASAPI", "USB Mic", true, false);
        let c = device("WASAPI", "USB Mic (2)", true, false);
        let d = device("WASAPI", "Line", true, true);
        assert_eq!(
            labels(&[&a, &b, &c, &d]),
            ["USB Mic", "USB Mic (2)", "USB Mic (2) (2)", "Line"]
        );
    }

    #[test]
    fn asio_output_follows_the_input_driver() {
        let devices = list();
        let outputs = of_host(&devices, "ASIO", false);
        let input = &of_host(&devices, "ASIO", true)[0];
        assert!(shares_device("ASIO"));
        assert_eq!(
            shared_output(&outputs, input).map(|d| d.name.as_str()),
            Some("Interface")
        );
    }

    #[test]
    fn rates_follow_the_output_range_or_both_for_asio() {
        let mut input = device("ASIO", "Interface", true, false);
        let mut output = device("ASIO", "Interface", false, false);
        assert_eq!(rates(&input, &output, false, None), COMMON_RATES);
        output.rates = Some(vec![(44_100, 48_000)]);
        assert_eq!(rates(&input, &output, false, None), [44_100, 48_000]);
        input.rates = Some(vec![(48_000, 48_000)]);
        assert_eq!(rates(&input, &output, true, None), [48_000]);
        output.rates = Some(vec![(32_000, 32_000)]);
        assert_eq!(rates(&input, &output, false, None), [32_000]);
    }

    #[test]
    fn buffers_stay_inside_the_device_range() {
        let mut d = device("ASIO", "Interface", true, false);
        assert_eq!(buffers(&d, None), COMMON_BUFFERS);
        d.buffers = Some((100, 600));
        assert_eq!(buffers(&d, None), [128, 256, 512]);
        d.buffers = Some((100, 120));
        assert_eq!(buffers(&d, None), [100, 120]);
        d.buffers = Some((96, 96));
        assert_eq!(buffers(&d, None), [96]);
    }

    #[test]
    fn saved_values_inside_the_range_stay_offered() {
        let mut d = device("ASIO", "Interface", true, false);
        assert_eq!(
            buffers(&d, Some(480)),
            [64, 128, 256, 480, 512, 1024, 2048, 4096]
        );
        d.buffers = Some((100, 600));
        assert_eq!(buffers(&d, Some(700)), [128, 256, 512]);
        d.rates = Some(vec![(8_000, 48_000)]);
        assert_eq!(
            rates(&d, &d, false, Some(32_000)),
            [8_000, 32_000, 44_100, 48_000]
        );
        assert_eq!(rates(&d, &d, false, Some(96_000)), [8_000, 44_100, 48_000]);
    }

    #[test]
    fn saved_value_is_used_only_for_the_same_host() {
        let saved = Saved {
            host: "WASAPI".into(),
            sample_rate: Some(48_000),
            ..Saved::default()
        };
        let rate = |s: &Saved| s.sample_rate;
        assert_eq!(saved_value(Some(&saved), "WASAPI", rate), Some(48_000));
        assert_eq!(saved_value(Some(&saved), "ASIO", rate), None);
        assert_eq!(saved_value(None, "WASAPI", rate), None);
    }

    #[test]
    fn rows_put_auto_first() {
        let values = [256, 512];
        assert_eq!(row_of(&values, None), 0);
        assert_eq!(row_of(&values, Some(512)), 2);
        assert_eq!(row_of(&values, Some(480)), 0);
        assert_eq!(value_at(&values, 0), None);
        assert_eq!(value_at(&values, 2), Some(512));
        assert_eq!(value_at(&values, 3), None);
        assert!(uses_system_rate("WASAPI") && !uses_system_rate("ASIO"));
    }

    #[test]
    fn output_rows_round_trip_and_same_names_are_told_apart() {
        for output in [Output::Independent([2, 3]), Output::Insert, Output::Legacy] {
            assert_eq!(Output::from_row(Some(output.row()), Some([2, 3])), output);
        }
        assert_eq!(Output::from_row(Some(0), None), Output::Independent([0, 1]));
        let twins = [
            device("WASAPI", "Mic", true, false),
            Device {
                id: Some("second".into()),
                ..device("WASAPI", "Mic", true, false)
            },
        ];
        let labels = labels(&of_host(&twins, "WASAPI", true));
        let second = by_label(&twins, "WASAPI", true, &labels[1]).unwrap();
        assert_eq!(second.id.as_deref(), Some("second"));
        assert!(by_label(&twins, "WASAPI", false, &labels[1]).is_none());
    }

    #[test]
    fn labels_show_the_full_name_and_still_find_the_device() {
        let named = |name: &str, label: &str, id: &str| Device {
            label: Some(label.into()),
            id: Some(id.into()),
            ..device("WASAPI", name, true, false)
        };
        let devices = [
            named("マイク [48kHz]", "マイク (Realtek(R) Audio)", "a"),
            named("マイク (2) [48kHz]", "マイク (USB Audio)", "b"),
            device("WASAPI", "Line", true, false),
        ];
        let labels = labels(&of_host(&devices, "WASAPI", true));
        assert_eq!(
            labels,
            ["マイク (Realtek(R) Audio)", "マイク (USB Audio)", "Line"]
        );
        let usb = by_label(&devices, "WASAPI", true, "マイク (USB Audio)").unwrap();
        assert_eq!(usb.id.as_deref(), Some("b"));
    }

    #[test]
    fn app_audio_is_offered_only_on_wasapi_and_restored_on_the_same_host() {
        assert!(allows_app("WASAPI") && !allows_app("ASIO"));
        let saved = Saved {
            host: "WASAPI".into(),
            app: Some(AppSource {
                key: "k".into(),
                name: "player.exe".into(),
                route: "r".into(),
            }),
            ..Saved::default()
        };
        assert!(starts_with_app(Some(&saved), "WASAPI"));
        assert!(!starts_with_app(Some(&saved), "ASIO"));
        let device = Saved { app: None, ..saved };
        assert!(!starts_with_app(Some(&device), "WASAPI"));
        assert!(!starts_with_app(None, "WASAPI"));
    }

    #[test]
    fn pairs_end_with_a_mono_pair_and_keep_the_saved_one() {
        assert_eq!(pairs(4, None), [[0, 1], [2, 3]]);
        assert_eq!(pairs(3, None), [[0, 1], [2, 2]]);
        assert_eq!(pairs(0, Some([4, 5])), [[4, 5]]);
        assert_eq!(pairs(2, Some([0, 1])), [[0, 1]]);
    }

    #[test]
    fn routing_is_taken_only_from_the_same_driver() {
        let interface = device("ASIO", "Interface", true, false);
        let routing = Routing {
            input: Some([2, 3]),
            output: Output::Independent([4, 5]),
        };
        let saved = Saved {
            host: "ASIO".into(),
            input: Some("Interface".into()),
            routing: Some(routing),
            ..Saved::default()
        };
        assert_eq!(initial_routing(Some(&saved), &interface), routing);
        let other = device("ASIO", "Other", true, false);
        let fresh = |pair| Routing {
            input: Some(pair),
            output: Output::Independent(pair),
        };
        assert_eq!(initial_routing(Some(&saved), &other), fresh([0, 1]));
        let mono = Device {
            channels: 1,
            ..device("ASIO", "Mono", true, false)
        };
        assert_eq!(initial_routing(None, &mono), fresh([0, 0]));
        let unrouted = Saved {
            routing: None,
            ..saved
        };
        assert_eq!(
            initial_routing(Some(&unrouted), &interface).output,
            Output::Legacy
        );
    }

    fn insert_driver(channels: u16) -> Device {
        Device {
            channels,
            ..device("ASIO", "Voicemeeter Insert Virtual ASIO", true, false)
        }
    }

    #[test]
    fn music_insert_offers_vaio_without_selecting_it() {
        let driver = insert_driver(0);
        assert!(offers_vaio(MUSIC, &driver, &driver));
        assert!(offers_vaio(MUSIC, &insert_driver(22), &insert_driver(22)));
        assert!(!offers_vaio(MUSIC, &insert_driver(6), &driver));
        assert!(!offers_vaio(MUSIC, &driver, &insert_driver(6)));
        assert!(!offers_vaio(Purpose::Voice, &driver, &driver));
        let routing = routing_for(MUSIC, None, &driver);
        assert_eq!(
            routing,
            Routing {
                input: Some([0, 1]),
                output: Output::Insert,
            }
        );
        assert_eq!(
            offered_pairs(MUSIC, &driver, routing.input),
            [[0, 1], [6, 7]]
        );
        // 7/8 を選んでから入れ直しても、1/2 は消えない。
        assert_eq!(
            offered_pairs(MUSIC, &driver, Some([6, 7])),
            [[0, 1], [6, 7]]
        );
        assert_eq!(offered_pairs(MUSIC, &insert_driver(2), None), [[0, 1]]);
        assert_eq!(offered_pairs(MUSIC, &insert_driver(8), None).len(), 4);
    }

    #[test]
    fn only_a_music_insert_driver_needs_a_chosen_input_pair() {
        let driver = insert_driver(0);
        let routing = |input| Routing {
            input,
            output: Output::Insert,
        };
        assert!(needs_input_pair(MUSIC, &driver, routing(None)));
        assert!(!needs_input_pair(MUSIC, &driver, routing(Some([6, 7]))));
        assert!(!needs_input_pair(Purpose::Voice, &driver, routing(None)));
        let other = device("ASIO", "Voicemeeter Virtual ASIO", true, false);
        assert!(!needs_input_pair(MUSIC, &other, routing(None)));
    }

    #[test]
    fn voice_and_other_asio_drivers_keep_their_defaults() {
        let other = Device {
            channels: 0,
            ..device("ASIO", "Voicemeeter Virtual ASIO", true, false)
        };
        for (purpose, driver) in [(Purpose::Voice, insert_driver(0)), (MUSIC, other)] {
            assert_eq!(
                routing_for(purpose, None, &driver),
                initial_routing(None, &driver)
            );
            assert_eq!(offered_pairs(purpose, &driver, None), pairs(0, None));
        }
    }

    #[test]
    fn music_insert_keeps_saved_and_chosen_routing() {
        let driver = insert_driver(0);
        let routing = Routing {
            input: Some([6, 7]),
            output: Output::Independent([0, 1]),
        };
        let saved = Saved {
            host: "ASIO".into(),
            input: Some(driver.name.clone()),
            routing: Some(routing),
            ..Saved::default()
        };
        assert_eq!(routing_for(MUSIC, Some(&saved), &driver), routing);
        let voice = initial_routing(None, &driver);
        let music = repurposed_routing(Purpose::Voice, MUSIC, None, &driver, voice);
        assert_eq!(music.output, Output::Insert);
        assert_eq!(
            repurposed_routing(MUSIC, Purpose::Voice, None, &driver, music),
            voice
        );
        let chosen = Routing {
            output: Output::Legacy,
            ..voice
        };
        assert_eq!(
            repurposed_routing(Purpose::Voice, MUSIC, None, &driver, chosen),
            chosen
        );
    }

    #[test]
    fn restart_needs_a_change_and_no_lock() {
        assert_eq!(restart_blocker(true, true), Some(RestartBlocker::Unchanged));
        assert_eq!(restart_blocker(false, true), Some(RestartBlocker::Locked));
        assert_eq!(restart_blocker(false, false), None);
    }

    #[test]
    fn music_draft_allows_a_different_output_after_a_cable_loop() {
        let (mut draft, _) = running();
        draft.input = Input::Device(device("WASAPI", "CABLE Output", true, false));
        draft.output = device("WASAPI", "CABLE In 16ch", false, true);
        assert!(!draft.cable_loop());
        draft.purpose = Purpose::Music;
        assert!(draft.cable_loop());
        draft.output = device("WASAPI", "Speakers", false, false);
        assert!(!draft.cable_loop());
    }

    fn running() -> (StartWith, Saved) {
        let start = StartWith {
            input: Input::Device(device("WASAPI", "Mic A", true, false)),
            purpose: Purpose::Voice,
            output: device("WASAPI", "Speaker", false, true),
            sample_rate: Some(48_000),
            buffer_size: None,
            routing: SYSTEM_ROUTING,
        };
        let saved = Saved {
            host: "WASAPI".into(),
            input: Some("Mic A".into()),
            input_id: Some("WASAPI:Mic A".into()),
            output: Some("Speaker".into()),
            output_id: Some("WASAPI:Speaker".into()),
            sample_rate: Some(48_000),
            ..Saved::default()
        };
        (start, saved)
    }

    #[test]
    fn unchanged_only_when_every_choice_matches_the_saved_connection() {
        let (start, saved) = running();
        assert!(same_as_saved(&start, &saved));
        // 使い道だけ変えた。
        let music = StartWith {
            purpose: Purpose::Music,
            ..start.clone()
        };
        assert!(!same_as_saved(&music, &saved));
        // 保存した出力が無く、既定の出力に落ちて選ばれた（利用者がそこへ替えたいなら押せる）。
        let fallback = StartWith {
            output: device("WASAPI", "Cable", false, false),
            ..start.clone()
        };
        assert!(!same_as_saved(&fallback, &saved));
        // 保存した周波数が候補に無く「自動」になった。
        let auto = StartWith {
            sample_rate: None,
            ..start.clone()
        };
        assert!(!same_as_saved(&auto, &saved));
    }

    #[test]
    fn a_draft_keeps_its_values_within_the_same_host() {
        let saved = Saved {
            host: "WASAPI".into(),
            sample_rate: Some(48_000),
            buffer_size: Some(480),
            ..Saved::default()
        };
        let mut picks = Picks::default();
        let shown = (None, Some(1024));
        let from_saved = (Some(48_000), Some(480));
        // まだ欄に何も入れていない。
        assert_eq!(
            picks.values(true, "WASAPI", shown, Some(&saved)),
            from_saved
        );
        picks.refresh(false, &[], "WASAPI", Purpose::Music, Some(&saved));
        assert_eq!(picks.values(true, "WASAPI", shown, Some(&saved)), shown);
        assert_eq!(
            picks.values(false, "WASAPI", shown, Some(&saved)),
            from_saved
        );
        assert_eq!(
            picks.values(true, "ASIO", shown, Some(&saved)),
            (None, None)
        );
    }

    #[test]
    fn a_draft_never_fills_an_unselected_app_from_the_saved_one() {
        let source = |key: &str| AppSource {
            key: key.into(),
            name: key.into(),
            route: "Speaker".into(),
        };
        let (saved, picked) = (source("a"), ("1".to_owned(), source("b")));
        let mut handoff = Handoff::default();
        assert_eq!(
            handoff.app_to_keep(None, Some(&saved)),
            Some((None, &saved))
        );
        handoff.drafted();
        // 出力先など、アプリに関わらない欄を直しても下書きのまま。
        handoff.edited();
        assert_eq!(handoff.app_to_keep(None, Some(&saved)), None);
        assert_eq!(
            handoff.app_to_keep(Some(&picked), Some(&saved)),
            Some((Some("1"), &picked.1))
        );
    }

    #[test]
    fn apps_compare_by_key_not_candidate_id() {
        let (start, saved) = running();
        let source = AppSource {
            key: "game.exe".into(),
            name: "Game".into(),
            route: "Speaker".into(),
        };
        let app = |candidate_id: &str| StartWith {
            input: Input::App {
                candidate_id: candidate_id.into(),
                source: source.clone(),
            },
            ..start.clone()
        };
        let saved = Saved {
            app: Some(source.clone()),
            ..saved
        };
        assert!(same_as_saved(&app("1"), &saved));
        assert!(same_as_saved(&app("2"), &saved));
        // アプリからマイクへ替えた。
        assert!(!same_as_saved(&start, &saved));
    }

    #[test]
    fn asio_without_saved_routing_counts_as_changed() {
        let interface = device("ASIO", "Interface", true, false);
        let start = StartWith {
            input: Input::Device(interface.clone()),
            purpose: Purpose::Voice,
            output: Device {
                is_input: false,
                ..interface
            },
            sample_rate: None,
            buffer_size: None,
            routing: Routing::default(),
        };
        let saved = Saved {
            host: "ASIO".into(),
            input: Some("Interface".into()),
            input_id: Some("ASIO:Interface".into()),
            output: Some("Interface".into()),
            output_id: Some("ASIO:Interface".into()),
            ..Saved::default()
        };
        assert!(!same_as_saved(&start, &saved));
        let routed = Saved {
            routing: Some(Routing::default()),
            ..saved
        };
        assert!(same_as_saved(&start, &routed));
    }

    #[test]
    fn band_waits_for_the_device_list_only_while_stopped() {
        use BandAction as B;
        use DevicesState as D;
        for (phase, devices, can_resume, draft, expected) in [
            (Phase::Stopped, D::Loading, false, false, B::CheckingDevices),
            (Phase::Stopped, D::Loading, true, false, B::CheckingDevices),
            (Phase::Stopped, D::Ready, true, false, B::StartSaved),
            (Phase::Stopped, D::Ready, false, false, B::NeedDevices),
            (Phase::Stopped, D::Failed, false, false, B::StartSaved),
            (Phase::Stopped, D::Failed, true, false, B::StartSaved),
            (Phase::Unconfigured, D::Loading, false, false, B::StartSaved),
            (Phase::Unconfigured, D::Ready, false, false, B::StartSaved),
            (Phase::Stopped, D::Loading, false, true, B::CheckSwitch),
            (Phase::Stopped, D::Ready, false, true, B::CheckSwitch),
            (Phase::Unconfigured, D::Ready, false, true, B::CheckSwitch),
            (Phase::Running, D::Loading, false, false, B::Stop),
            (Phase::Running, D::Ready, false, true, B::Stop),
            (Phase::Starting, D::Ready, true, false, B::Busy),
            (Phase::Stopping, D::Ready, true, true, B::Busy),
        ] {
            assert_eq!(
                band_action(phase, devices, can_resume, draft),
                expected,
                "{phase:?} {devices:?} {can_resume} {draft}"
            );
        }
    }

    #[test]
    fn switching_screens_never_unmute_while_waiting_or_run_hidden_actions() {
        let others = [
            Action::BypassToggle,
            Action::BypassOn,
            Action::BypassOff,
            Action::GainUp,
            Action::GainDown,
            Action::NoiseToggle,
            Action::Preset("A".into()),
        ];
        let confirm = Switch::Confirm(None);
        let waiting = Switch::Waiting(None);
        for muted in [false, true] {
            for action in others.iter().chain([&Action::MuteOff]) {
                assert!(switch_allows(&Switch::Idle, action, muted), "{action:?}");
                assert!(!switch_allows(&confirm, action, muted), "{action:?}");
                assert!(!switch_allows(&waiting, action, muted), "{action:?}");
            }
            for action in [Action::MuteOn, Action::MuteToggle] {
                assert!(switch_allows(&Switch::Idle, &action, muted));
                assert!(switch_allows(&confirm, &action, muted));
            }
            assert!(switch_allows(&waiting, &Action::MuteOn, muted));
        }
        assert!(switch_allows(&waiting, &Action::MuteToggle, false));
        assert!(!switch_allows(&waiting, &Action::MuteToggle, true));
    }
}

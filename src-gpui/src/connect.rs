//! 接続の画面：接続方式・マイク・出力先を選び、その機器で開始する。
//! 周波数とバッファは、選んだ機器が受け付ける値と「自動」から選ぶ。
//! 最初に選んでおく項目は `auralyn-ui-model` の `connect` で決める。ASIO では入力のペアと出力の返し方も選ぶ。
//! ASIO で動いている間は、どの入力に音が来ているかを出し、選んでいるペアが無音なら音が来ているペアへの切り替えを勧める。

use auralyn_ui_model::channel_signal;
use auralyn_ui_model::connect::{
    self, AppSource, Arrival, Device, DevicesState, Field, Fields, Handoff, Input, Output, Picks,
    PrimaryStart, Purpose, RestartBlocker, Routing, Saved,
};
use auralyn_ui_model::guided_connect::{ManualStart, PendingApp};
use auralyn_ui_model::mix;
use auralyn_ui_model::session::Phase;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::select::{SearchableVec, SelectDelegate, SelectState};
use gpui_kit::component::{Disableable as _, Icon, IndexPath, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::color;
use crate::control::{Button, Select};
use crate::engine::StartWith;
use crate::i18n::{core, core_with, keys, Lang};
use crate::part::{failed, note, shift, told, with_hint, Fold, Unfold};

type Choices = SelectState<Vec<SharedString>>;
/// 機器の選択欄。機器の多い環境でも探せるよう、名前で絞り込める（#990）。値は名前で引くので、絞り込んでも選んだ機器はずれない。
pub type Devices = SelectState<SearchableVec<SharedString>>;

/// 名前で絞り込める、空の機器の選択欄。
pub fn devices<V: 'static>(window: &mut Window, cx: &mut Context<V>) -> Entity<Devices> {
    cx.new(|cx| SelectState::new(SearchableVec::new(Vec::new()), None, window, cx).searchable(true))
}

pub struct ConnectPage {
    devices: Vec<Device>,
    /// 機器の一覧を読めたか（帯のボタンが、保存した機器の有無を判断できるか）。
    devices_state: DevicesState,
    saved: Option<Saved>,
    /// `saved` が、使い道の切り替えで引き継いだ、まだ始めていない接続か。
    unstarted: bool,
    lang: Lang,
    /// 選んでいる方式と機器の覚え書き。まだ始めていない音楽では、一覧を読み直しても選択を替えない。
    pub picks: Picks,
    /// 接続方式。選び直したら `fill` で機器を選び直す（`MainView` が購読する）。
    pub host: Entity<Choices>,
    /// マイクと出力先。選び直したら `fill_values` で周波数とバッファの候補を作り直す（`MainView` が購読する）。
    pub input: Entity<Devices>,
    pub output: Entity<Devices>,
    rate: Entity<Choices>,
    buffer: Entity<Choices>,
    /// 周波数とバッファの選択肢の値。選択肢の先頭は「自動」で、ここには入れない。
    rates: Vec<u32>,
    buffers: Vec<u32>,
    /// ASIO の入力のペア・出力の返し方・出力のペア。返し方を選び直したら描き直す（`MainView` が購読する）。
    input_pair: Entity<Choices>,
    output_mode: Entity<Choices>,
    output_pair: Entity<Choices>,
    input_pairs: Vec<[usize; 2]>,
    output_pairs: Vec<[usize; 2]>,
    /// 選んでいる入力・出力のチャンネル数。0 は分からない（保存したペアだけが候補に出る）。
    channels: [u16; 2],
    /// 割り当ての選択肢を入れたときの使い道。
    routing_purpose: Purpose,
    /// 入力元（マイク・仮想ケーブルか、アプリの音声か）。選び直したら描き直す（`MainView` が購読する）。
    pub source: Entity<Choices>,
    /// 入力の使い道。選び直したら `handoff` を終え、`purpose_changed` を呼ぶ（`MainView` が購読する）。
    pub purpose: Entity<Choices>,
    /// 「はじめての設定」で選んだ使い道の引き継ぎ。
    pub handoff: Handoff,
    /// 「かんたん」から頼み、結果を待っている開始。
    guided: Option<StartWith>,
    /// 入力にするアプリと、その原音の出力先。アプリを選び直したら出力先を入れ直す（`MainView` が購読する）。
    pub app: Entity<Choices>,
    pub route: Entity<Choices>,
    /// 最後に読んだ起動中のアプリ（配信ミックスのオケと同じ一覧）。
    apps: Vec<mix::App>,
    apps_failed: Option<String>,
    /// おすすめのつなぎ方から引き継ぎ、一覧を待っているアプリ。
    pending_app: PendingApp,
    /// 使い道ごとに、最後に始めた接続。
    pub remembered: Vec<Saved>,
    /// 周波数・バッファの欄を開いているか。
    advanced: Fold,
    /// 最後に始めた接続（動いている間は動いている接続）。選択がこれと同じなら始め直せない。
    /// `saved` は使い道を切り替えると別の接続になるので、分けて持つ。
    pub running: Option<Saved>,
}

/// 出力の返し方の札と説明。並びは `Output::row`。
const OUTPUT_MODES: [(&str, &str); 3] = [
    (keys::ROUTING_INDEPENDENT, keys::ROUTING_INDEPENDENT_HINT),
    (keys::ROUTING_INSERT, keys::ROUTING_INSERT_HINT),
    (keys::ROUTING_LEGACY, keys::ROUTING_LEGACY_HINT),
];

impl ConnectPage {
    pub fn new<V: 'static>(lang: Lang, window: &mut Window, cx: &mut Context<V>) -> Self {
        let (input, output) = (devices(window, cx), devices(window, cx));
        let mut choices =
            |cx: &mut Context<V>| cx.new(|cx| SelectState::new(Vec::new(), None, window, cx));
        Self {
            devices: Vec::new(),
            devices_state: DevicesState::default(),
            saved: None,
            unstarted: false,
            lang,
            picks: Picks::default(),
            host: choices(cx),
            input,
            output,
            rate: choices(cx),
            buffer: choices(cx),
            rates: Vec::new(),
            buffers: Vec::new(),
            input_pair: choices(cx),
            output_mode: choices(cx),
            output_pair: choices(cx),
            input_pairs: Vec::new(),
            output_pairs: Vec::new(),
            channels: [0, 0],
            routing_purpose: Purpose::default(),
            source: choices(cx),
            purpose: choices(cx),
            handoff: Handoff::default(),
            guided: None,
            app: choices(cx),
            route: choices(cx),
            apps: Vec::new(),
            apps_failed: None,
            pending_app: PendingApp::default(),
            remembered: Vec::new(),
            advanced: Fold::default(),
            running: None,
        }
    }

    /// 手動の変更を見守る欄。方式や機器と違い、ほかの候補の作り直しは要らない。
    pub fn detail_choices(&self) -> [&Entity<Choices>; 5] {
        [
            &self.rate,
            &self.buffer,
            &self.input_pair,
            &self.output_mode,
            &self.output_pair,
        ]
    }

    /// 使い道のほかの欄を手で変えた。
    pub fn edited(&mut self, cx: &App) {
        self.handoff.edited();
        self.picks.edited(self.chosen_purpose(cx));
    }

    /// 接続方式・入力元・アプリ・原音の出力先を手で変えた。引き継いで待っていたアプリは、もう入れない。
    pub fn app_edited(&mut self, cx: &App) {
        self.edited(cx);
        self.pending_app.forget();
    }

    /// 「かんたん」で始めた。引き継いだ下書きを捨て、始まったあとに届く一覧で、始めた接続を欄に入れ直す。
    pub fn start_from_guided(&mut self, start: &StartWith) {
        self.handoff.start_from_guided();
        self.guided = Some(start.clone());
        self.pending_app.forget();
    }

    /// 「かんたん」から頼んだ開始の結果を待っているか。
    pub fn awaits_guided(&self) -> bool {
        self.guided.is_some()
    }

    /// 読めない VST を除いて、「かんたん」の開始を送り直した。
    pub fn retry_from_guided(&mut self, start: &StartWith) {
        self.handoff.retry_from_guided();
        self.guided = Some(start.clone());
    }

    /// 接続 `running` で始まった。「かんたん」で頼んだ接続と違えば、始め直しに失敗して元へ戻ったもの。
    pub fn started(&mut self, running: Option<&Saved>) {
        let Some(start) = self.guided.take() else {
            return;
        };
        if running.is_some_and(|running| connect::same_connection(&start, running)) {
            self.handoff.started();
        } else {
            self.handoff.start_failed();
        }
    }

    /// 開始に失敗した。
    pub fn start_failed(&mut self) {
        self.guided = None;
        self.handoff.start_failed();
    }

    /// かんたんで選んだつなぎ方を引き継ぐ。決まっている項目だけを入れ、決まらない項目は選ばずに残す。
    /// 次に選んでもらう欄を返す（全部決まっていれば `None`）。
    pub fn continue_manually(
        &mut self,
        start: &ManualStart,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<FocusHandle> {
        let (input, output) = match start {
            ManualStart::Devices { input, output, .. } => (Some(input), Some(output)),
            ManualStart::App { output, .. } => (None, Some(output)),
            ManualStart::Insert { driver } => (Some(driver), None),
        };
        self.handoff.drafted();
        // 候補の id は一覧を読み直すまでしか使えないので、前の一覧からは選ばない。
        self.apps.clear();
        match start {
            ManualStart::App { key, .. } => self.pending_app.wait(key.clone()),
            ManualStart::Devices { .. } | ManualStart::Insert { .. } => self.pending_app.forget(),
        }
        let host = input.or(output).map(|device| device.host.clone());
        let row = connect::hosts(&self.devices)
            .iter()
            .position(|listed| Some(listed) == host.as_ref());
        select(&self.host, row, window, cx);
        let (rate, buffer) = self.shown_values(true, &self.host_name(cx), cx);
        self.refill(self.chosen_purpose(cx), false, window, cx);
        select(&self.source, Some(usize::from(input.is_none())), window, cx);
        for (state, device) in [(&self.input, input), (&self.output, output)] {
            if let Some(device) = device {
                let row = connect::of_host(&self.devices, &device.host, device.is_input)
                    .iter()
                    .position(|listed| *listed == device);
                select(state, row, window, cx);
            }
        }
        self.fill_values(rate, buffer, window, cx);
        self.fill_routing(None, window, cx);
        let (routing, undecided) = match start {
            ManualStart::Devices { routing, .. } => (*routing, None),
            ManualStart::App { .. } => return Some(self.app.focus_handle(cx)),
            ManualStart::Insert { .. } => (
                Routing {
                    input: None,
                    output: Output::Insert,
                },
                Some(self.input_pair.focus_handle(cx)),
            ),
        };
        self.fill_routing(Some(routing), window, cx);
        undecided
    }

    pub fn devices_state(&self) -> DevicesState {
        self.devices_state
    }

    pub fn primary_start(&self, phase: Phase) -> Option<PrimaryStart> {
        let unsaved = self.devices_state == DevicesState::Ready && self.running.is_none();
        connect::primary_start(phase, unsaved)
    }

    /// 最後に取得した機器一覧（目的別接続の推奨候補を実機 `StartWith` へ変換するのに使う）。
    pub fn devices_slice(&self) -> &[Device] {
        &self.devices
    }

    /// 機器の一覧を読めなかった。前に届いた一覧と選択はそのまま残す。
    pub fn devices_failed(&mut self) {
        self.devices_state = DevicesState::Failed;
    }

    /// 保存した接続（保存した入出力での開始が使う）の入力がアプリの音声か。
    pub fn saved_uses_app(&self) -> bool {
        self.running
            .as_ref()
            .is_some_and(|route| route.app.is_some())
    }

    pub fn can_resume(&self) -> bool {
        self.running
            .as_ref()
            .is_some_and(|route| connect::can_resume(&self.devices, route))
    }

    /// `unstarted` は、`saved` が使い道の切り替えで引き継いだ、まだ始めていない接続か。
    pub fn set_devices(
        &mut self,
        devices: Vec<Device>,
        saved: Option<Saved>,
        unstarted: bool,
        lang: Lang,
        window: &mut Window,
        cx: &mut App,
    ) {
        let arrival = self.handoff.arrive(saved.as_ref());
        if arrival == Arrival::Adopt {
            self.forget_source(window, cx);
        }
        let purpose = self.next_purpose(saved.as_ref(), cx);
        let keep =
            self.handoff.keeps_draft() || self.picks.keeps(purpose, saved.as_ref(), unstarted);
        let hosts = connect::hosts(&devices);
        let selected = if keep {
            self.sync_picks(cx);
            self.picks.host_row(&hosts, saved.as_ref())
        } else {
            connect::initial_host(&hosts, saved.as_ref())
        };
        self.devices = devices;
        self.devices_state = DevicesState::Ready;
        self.saved = saved;
        self.unstarted = unstarted;
        self.lang = lang;
        let names = hosts.into_iter().map(SharedString::from).collect();
        set(&self.host, names, selected, window, cx);
        self.refill(purpose, keep, window, cx);
    }

    /// 接続方式を選び直した。その方式の機器を選択肢に入れる。
    pub fn fill(&mut self, window: &mut Window, cx: &mut App) {
        let saved = self.saved.clone();
        let purpose = self.next_purpose(saved.as_ref(), cx);
        let keep = self.picks.keeps(purpose, saved.as_ref(), self.unstarted);
        // 方式を替えたら前の方式の機器は要らない。同じ方式を選び直したときだけ、今の選択を取り込む。
        if keep && self.picks.same_host(&self.host_name(cx)) {
            self.sync_picks(cx);
        }
        self.refill(purpose, keep, window, cx);
    }

    /// 選択肢を入れ直すときの使い道。一度入れたあとは、選んでいた使い道を保つ。
    fn next_purpose(&mut self, saved: Option<&Saved>, cx: &App) -> Purpose {
        let filled = self.source.read(cx).selected_index(cx).is_some();
        let current = filled.then(|| self.chosen_purpose(cx));
        self.handoff.purpose(current, saved)
    }

    /// 欄で今選んでいる機器を覚える。一覧を入れ替える前に呼ぶ。
    fn sync_picks(&mut self, cx: &App) {
        let input = self.input.read(cx).selected_value();
        let output = self.output.read(cx).selected_value();
        self.picks.sync(
            &self.devices,
            input.map(|v| v.as_ref()),
            output.map(|v| v.as_ref()),
        );
    }

    /// 選んでいた入力元とアプリを外す。次に入れるときに、保存した接続から選び直す。
    fn forget_source(&mut self, window: &mut Window, cx: &mut App) {
        for state in [&self.source, &self.app] {
            state.update(cx, |state, cx| state.set_selected_index(None, window, cx));
        }
    }

    /// 方式 `host` の欄に入れる周波数とバッファ（`Picks::values`）。
    fn shown_values(&self, keep: bool, host: &str, cx: &App) -> (Option<u32>, Option<u32>) {
        self.picks
            .values(keep, host, self.values(cx), self.saved.as_ref())
    }

    /// 選んでいる接続方式の機器を、マイクと出力先の選択肢に入れる。
    /// `keep` なら今の選択を保つ。そうでなければ、機器・周波数・バッファを保存した値から選び直す。
    fn refill(&mut self, purpose: Purpose, keep: bool, window: &mut Window, cx: &mut App) {
        let host = self.host_name(cx);
        let same = keep && self.picks.same_host(&host);
        let (rate, buffer) = self.shown_values(keep, &host, cx);
        let routing = (same && !self.input_pairs.is_empty()).then(|| self.routing(cx));
        let saved = self.saved.as_ref();
        let rows = self
            .picks
            .refresh(keep, &self.devices, &host, purpose, saved);
        for (state, is_input, selected) in
            [(&self.input, true, rows.0), (&self.output, false, rows.1)]
        {
            let choices = connect::of_host(&self.devices, &host, is_input);
            let names = connect::labels(&choices)
                .into_iter()
                .map(SharedString::from)
                .collect();
            set(state, names, selected, window, cx);
        }
        // 一度入れたあと（機器の一覧の読み直し・接続方式の選び直し）は、選んでいた入力元を保つ。
        let app = if self.source.read(cx).selected_index(cx).is_none() {
            connect::starts_with_app(saved, &host)
        } else {
            self.uses_app(cx)
        };
        self.fill_source(app, purpose, window, cx);
        self.fill_values(rate, buffer, window, cx);
        self.fill_routing(routing, window, cx);
    }

    /// 使い道が変わった。まだ始めていなければ、自動で選んだマイクを音楽へ持ち込まない。手で選んだ入力は残す。
    pub fn purpose_changed(&mut self, window: &mut Window, cx: &mut App) {
        self.repurpose_routing(window, cx);
        if self.saved.is_some() {
            return;
        }
        let change = self.picks.purpose_changed(
            &self.devices,
            &self.host_name(cx),
            self.chosen_purpose(cx),
            self.input.read(cx).selected_value().is_some(),
        );
        if let Some(row) = change {
            self.input.update(cx, |state, cx| {
                state.set_selected_index(row.map(IndexPath::new), window, cx);
            });
            self.devices_changed(window, cx);
        }
    }

    /// 使い道で割り当ての候補と最初の返し方が変わるドライバーは、選択肢を入れ直す。
    fn repurpose_routing(&mut self, window: &mut Window, cx: &mut App) {
        let (from, to) = (self.routing_purpose, self.chosen_purpose(cx));
        let Some((input, _)) = self.chosen(cx) else {
            return;
        };
        if from == to || !(connect::music_insert(from, &input) || connect::music_insert(to, &input))
        {
            return;
        }
        let routing =
            connect::repurposed_routing(from, to, self.saved.as_ref(), &input, self.routing(cx));
        self.fill_routing(Some(routing), window, cx);
    }

    /// 入力元と使い道の選択肢を入れる。アプリの音声は WASAPI のときだけ選べる。
    fn fill_source(&mut self, app: bool, purpose: Purpose, window: &mut Window, cx: &mut App) {
        let lang = self.lang;
        let mut sources = vec![SharedString::from(core(lang, keys::SOURCE_DEVICE))];
        if connect::allows_app(&self.host_name(cx)) {
            sources.push(core(lang, keys::SOURCE_APP).into());
        }
        let row = usize::from(app && sources.len() > 1);
        set(&self.source, sources, Some(row), window, cx);
        let purposes = Purpose::ALL
            .iter()
            .map(|p| SharedString::from(core(lang, purpose_label(*p))))
            .collect();
        let row = Purpose::ALL.iter().position(|p| *p == purpose);
        set(&self.purpose, purposes, row, window, cx);
        let current = self.app_source(cx);
        self.fill_apps(current, window, cx);
    }

    /// 「はじめての設定」のリンクで移ってきた。選んだ使い道を選択に入れる。手で選んだ方式と機器は変えない。
    /// 一覧がまだ届いていなければ、届いたときに `fill` が入れる。
    pub fn follow_setup_link(&mut self, window: &mut Window, cx: &mut App) {
        let Some(purpose) = self.handoff.follow_link() else {
            return;
        };
        if self.purpose.read(cx).selected_index(cx).is_some() {
            let row = Purpose::ALL.iter().position(|p| *p == purpose);
            self.purpose.update(cx, |state, cx| {
                state.set_selected_index(row.map(IndexPath::new), window, cx);
            });
            self.purpose_changed(window, cx);
        }
    }

    /// もう一方の使い道で最後に始めた接続。
    fn other_usage(&self, cx: &App) -> Option<&Saved> {
        let target = self.chosen_purpose(cx).other();
        self.remembered.iter().find(|s| s.purpose == target)
    }

    /// もう一方の使い道で最後に始めた接続を、選択に入れる。音は変えない（開始で反映する）。
    pub fn switch_purpose(&mut self, window: &mut Window, cx: &mut App) {
        let Some(saved) = self.other_usage(cx).cloned() else {
            return;
        };
        self.handoff = Handoff::default();
        // 選んでいた入力元・アプリを外し、残した接続から選び直す。
        self.forget_source(window, cx);
        self.set_devices(
            self.devices.clone(),
            Some(saved),
            false,
            self.lang,
            window,
            cx,
        );
    }

    /// 入力にアプリの音声を選んでいるか。
    pub fn uses_app(&self, cx: &App) -> bool {
        self.source.read(cx).selected_index(cx).map(|i| i.row) == Some(1)
    }

    pub fn chosen_purpose(&self, cx: &App) -> Purpose {
        self.purpose
            .read(cx)
            .selected_index(cx)
            .and_then(|i| Purpose::ALL.get(i.row).copied())
            .unwrap_or_default()
    }

    /// 起動中のアプリを読んだ。前に選んでいたアプリ（無ければ保存したアプリ）を選び直す。
    pub fn set_apps(
        &mut self,
        result: Result<Vec<mix::App>, String>,
        window: &mut Window,
        cx: &mut App,
    ) {
        // 選んでいたアプリは、一覧を差し替える前に読む（行の番号は新しい一覧では別のアプリを指す）。
        let current = self.app_source(cx);
        match result {
            Ok(apps) => {
                self.apps = apps;
                self.apps_failed = None;
            }
            Err(message) => self.apps_failed = Some(message),
        }
        self.fill_apps(current, window, cx);
    }

    /// アプリの選択肢を入れる。`current`（選んでいたアプリ）などがまだあれば選ぶ（`Handoff::app_to_keep`）。
    fn fill_apps(
        &mut self,
        current: Option<(String, AppSource)>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let handed = self.pending_app.resolve(&self.apps);
        let saved = self.saved.as_ref().and_then(|s| s.app.clone());
        let keep = self
            .handoff
            .app_to_keep(current.as_ref(), saved.as_ref())
            .filter(|_| handed.is_none());
        let row = match handed {
            Some((app, _)) => app,
            None => keep.and_then(|(id, s)| mix::find_app(&self.apps, id, &s.key, Some(&s.route))),
        };
        let lang = self.lang;
        let names = self
            .apps
            .iter()
            .enumerate()
            .map(|(i, app)| {
                let twins = self.apps.iter().filter(|a| a.name == app.name).count();
                SharedString::from(if twins > 1 {
                    format!(
                        "{}{}",
                        app.name,
                        core_with(lang, keys::APP_CANDIDATE, &[("number", &(i + 1))])
                    )
                } else {
                    app.name.clone()
                })
            })
            .collect();
        set(&self.app, names, row, window, cx);
        let route = keep.map(|(_, s)| s.route.clone());
        self.fill_route(route, window, cx);
        if let Some((_, route)) = handed {
            select(&self.route, route, window, cx);
        }
    }

    /// 選んだアプリの原音の出力先を入れる。`keep` があれば選び、無ければ先頭。
    fn fill_route(&mut self, keep: Option<String>, window: &mut Window, cx: &mut App) {
        let lang = self.lang;
        let routes = self
            .chosen_app(cx)
            .map(|a| a.routes.clone())
            .unwrap_or_default();
        let names = routes
            .iter()
            .map(|r| {
                let state = if r.muted {
                    keys::APP_MUTED
                } else {
                    keys::APP_MUTE_NEEDED
                };
                SharedString::from(format!("{}（{}）", r.name, core(lang, state)))
            })
            .collect();
        let row = keep
            .and_then(|k| routes.iter().position(|r| r.id == k))
            .or((!routes.is_empty()).then_some(0));
        set(&self.route, names, row, window, cx);
    }

    /// アプリを選び直したとき。
    pub fn app_changed(&mut self, window: &mut Window, cx: &mut App) {
        self.fill_route(None, window, cx);
    }

    fn chosen_app(&self, cx: &App) -> Option<&mix::App> {
        self.apps.get(self.app.read(cx).selected_index(cx)?.row)
    }

    /// 選んでいるアプリの候補と、入力にする音の元。
    fn app_source(&self, cx: &App) -> Option<(String, AppSource)> {
        let app = self.chosen_app(cx)?;
        let route = app
            .routes
            .get(self.route.read(cx).selected_index(cx)?.row)?;
        Some((
            app.id.clone(),
            AppSource {
                key: app.key.clone(),
                name: app.name.clone(),
                route: route.id.clone(),
            },
        ))
    }

    /// 開始に使う入力・使い道・出力先。選び終わっていなければ `None`。
    fn start_choice(&self, cx: &App) -> Option<(Input, Purpose, Device)> {
        let purpose = self.chosen_purpose(cx);
        if self.uses_app(cx) {
            let (candidate_id, source) = self.app_source(cx)?;
            let output = self.chosen_output(cx)?;
            return Some((
                Input::App {
                    candidate_id,
                    source,
                },
                purpose,
                output,
            ));
        }
        let (input, output) = self.chosen(cx)?;
        Some((Input::Device(input), purpose, output))
    }

    /// 選んでいる出力先（アプリの音声のときに使う。WASAPI だけ）。
    fn chosen_output(&self, cx: &App) -> Option<Device> {
        self.picked(&self.output, false, cx).cloned()
    }

    fn picked(&self, state: &Entity<Devices>, is_input: bool, cx: &App) -> Option<&Device> {
        let label = state.read(cx).selected_value()?;
        connect::by_label(&self.devices, &self.host_name(cx), is_input, label)
    }

    /// 選んでいる機器が受け付ける周波数とバッファを選択肢に入れる。`rate`・`buffer` が候補にあれば選び、無ければ「自動」。
    fn fill_values(
        &mut self,
        rate: Option<u32>,
        buffer: Option<u32>,
        window: &mut Window,
        cx: &mut App,
    ) {
        // アプリの音声のときは、出力先が受け付ける値から選ぶ。
        let devices = if self.uses_app(cx) {
            self.chosen_output(cx).map(|o| (o.clone(), o))
        } else {
            self.chosen(cx)
        };
        let (rates, buffers) = match devices {
            Some((input, output)) => {
                let asio = connect::shares_device(&input.host);
                (
                    connect::rates(&input, &output, asio, rate),
                    connect::buffers(&input, buffer),
                )
            }
            None => (Vec::new(), Vec::new()),
        };
        let lang = self.lang;
        let samples = core(lang, keys::SAMPLES).trim();
        set_values(&self.rate, &rates, rate, lang, khz, window, cx);
        set_values(
            &self.buffer,
            &buffers,
            buffer,
            lang,
            |size| format!("{size} {samples}"),
            window,
            cx,
        );
        self.rates = rates;
        self.buffers = buffers;
    }

    /// マイクか出力先を選び直したとき。選んでいた周波数とバッファは、新しい機器でも候補にあれば残す。
    pub fn devices_changed(&mut self, window: &mut Window, cx: &mut App) {
        let (rate, buffer) = self.values(cx);
        self.fill_values(rate, buffer, window, cx);
        self.fill_routing(None, window, cx);
    }

    /// 表示言語を替えた。選んでいる値は保ったまま、札を作り直す。
    pub fn set_lang(&mut self, lang: Lang, window: &mut Window, cx: &mut App) {
        self.lang = lang;
        let routing = self.routing(cx);
        let (rate, buffer) = self.values(cx);
        let (app, purpose) = (self.uses_app(cx), self.chosen_purpose(cx));
        self.fill_source(app, purpose, window, cx);
        self.fill_values(rate, buffer, window, cx);
        self.fill_routing(Some(routing), window, cx);
    }

    /// ASIO の割り当ての選択肢を入れる。`keep` が無ければ、保存した同じドライバーの割り当てか既定から選ぶ。
    fn fill_routing(&mut self, keep: Option<Routing>, window: &mut Window, cx: &mut App) {
        let Some((input, output)) = self
            .chosen(cx)
            .filter(|(input, _)| connect::shares_device(&input.host))
        else {
            self.input_pairs.clear();
            self.output_pairs.clear();
            self.channels = [0, 0];
            return;
        };
        let purpose = self.chosen_purpose(cx);
        self.routing_purpose = purpose;
        let routing =
            keep.unwrap_or_else(|| connect::routing_for(purpose, self.saved.as_ref(), &input));
        let independent = match routing.output {
            Output::Independent(pair) => Some(pair),
            _ => None,
        };
        self.channels = [input.channels, output.channels];
        self.input_pairs = connect::offered_pairs(purpose, &input, routing.input);
        self.output_pairs = connect::offered_pairs(purpose, &output, independent);
        let lang = self.lang;
        let pair_names = |pairs: &[[usize; 2]], key| {
            pairs
                .iter()
                .map(|[left, right]| {
                    SharedString::from(core_with(
                        lang,
                        key,
                        &[("left", &(left + 1)), ("right", &(right + 1))],
                    ))
                })
                .collect()
        };
        let input_row = routing
            .input
            .and_then(|pair| self.input_pairs.iter().position(|p| *p == pair));
        set(
            &self.input_pair,
            pair_names(&self.input_pairs, keys::CHANNEL_INPUT),
            input_row,
            window,
            cx,
        );
        let modes = OUTPUT_MODES
            .iter()
            .map(|(key, _)| SharedString::from(core(lang, key)))
            .collect();
        set(
            &self.output_mode,
            modes,
            Some(routing.output.row()),
            window,
            cx,
        );
        let output_row = independent
            .and_then(|pair| self.output_pairs.iter().position(|p| *p == pair))
            .or((!self.output_pairs.is_empty()).then_some(0));
        set(
            &self.output_pair,
            pair_names(&self.output_pairs, keys::ROUTING_PAIR),
            output_row,
            window,
            cx,
        );
    }

    /// 選んでいる割り当て。ASIO 以外は決まった割り当て（前に ASIO で選んだ番号を持ち越さない）。
    pub fn routing(&self, cx: &App) -> Routing {
        if !connect::shares_device(&self.host_name(cx)) {
            return connect::SYSTEM_ROUTING;
        }
        let row = |state: &Entity<Choices>| Some(state.read(cx).selected_index(cx)?.row);
        let pick = |state, pairs: &[[usize; 2]]| row(state).and_then(|r| pairs.get(r).copied());
        Routing {
            input: pick(&self.input_pair, &self.input_pairs),
            output: Output::from_row(
                row(&self.output_mode),
                pick(&self.output_pair, &self.output_pairs),
            ),
        }
    }

    /// 選んでいる周波数とバッファ。`None` は「自動」。
    pub fn values(&self, cx: &App) -> (Option<u32>, Option<u32>) {
        let value = |state: &Entity<Choices>, values: &[u32]| {
            connect::value_at(values, state.read(cx).selected_index(cx)?.row)
        };
        (
            value(&self.rate, &self.rates),
            value(&self.buffer, &self.buffers),
        )
    }

    fn host_name(&self, cx: &App) -> String {
        self.host
            .read(cx)
            .selected_value()
            .map(|v| v.to_string())
            .unwrap_or_default()
    }

    /// 選んでいるマイクと出力先。ASIO では、出力はマイクと同じドライバー。
    pub fn chosen(&self, cx: &App) -> Option<(Device, Device)> {
        let host = self.host_name(cx);
        let input = self.picked(&self.input, true, cx)?;
        let output = if connect::shares_device(&host) {
            connect::shared_output(&connect::of_host(&self.devices, &host, false), input)?
        } else {
            self.picked(&self.output, false, cx)?
        };
        Some((input.clone(), output.clone()))
    }

    /// 選んだ機器・周波数・バッファ。選び終わっていないか、音が回り続ける組なら `None`。
    pub fn start_with(&self, cx: &App) -> Option<StartWith> {
        self.draft(cx).filter(|start| !start.cable_loop())
    }

    fn needs_input_pair(&self, cx: &App) -> bool {
        self.chosen(cx).is_some_and(|(input, _)| {
            connect::needs_input_pair(self.chosen_purpose(cx), &input, self.routing(cx))
        })
    }

    /// 機器はあるのに、接続方式を選んでいないか（保存した方式が一覧から消えたとき）。
    fn lacks_method(&self, cx: &App) -> bool {
        self.host_name(cx).is_empty() && !self.devices.is_empty()
    }

    fn missing_fields(&self, cx: &App) -> Vec<Field> {
        let output = self.chosen_output(cx).is_some();
        if self.lacks_method(cx) {
            Fields::Method
        } else if self.uses_app(cx) {
            Fields::App {
                app: self.chosen_app(cx).is_some(),
                raw: self.app_source(cx).is_some(),
                output,
            }
        } else if connect::shares_device(&self.host_name(cx)) {
            Fields::Shared {
                device: self.chosen(cx).is_some(),
                pair: !self.needs_input_pair(cx),
            }
        } else {
            Fields::Devices {
                source: self.picked(&self.input, true, cx).is_some(),
                output,
            }
        }
        .missing()
    }

    /// 画面で開始できない理由を示すため、選択内容は検査前にまとめて読む。
    fn draft(&self, cx: &App) -> Option<StartWith> {
        if self.needs_input_pair(cx) {
            return None;
        }
        let (input, purpose, output) = self.start_choice(cx)?;
        let (sample_rate, buffer_size) = self.values(cx);
        Some(StartWith {
            input,
            purpose,
            output,
            sample_rate,
            buffer_size,
            routing: self.routing(cx),
        })
    }

    /// 停止中は開始、実行中は選んだ接続での再開を案内する。
    /// `signal` は動いている ASIO の入力の信号を見ている間だけ渡す。
    pub fn render(
        &self,
        screen: Screen,
        signal: Option<InputSignal>,
        cx: &App,
        actions: Actions,
    ) -> impl IntoElement {
        let Screen {
            phase,
            locked,
            lang,
            music,
            trial_active,
        } = screen;
        let Actions {
            on_start,
            on_apps,
            on_switch,
            on_use_pair,
        } = actions;
        let host = self.host_name(cx);
        let shared = connect::shares_device(&host);
        let app = self.uses_app(cx);
        let stopped = phase.can_start();
        let running = phase == Phase::Running;
        let chosen = self.draft(cx);
        let looped = chosen.as_ref().is_some_and(StartWith::cable_loop);
        let unchosen = chosen.is_none();
        let blocker = chosen.filter(|_| running).and_then(|chosen| {
            let unchanged = self
                .running
                .as_ref()
                .is_some_and(|saved| connect::same_as_saved(&chosen, saved));
            connect::restart_blocker(unchanged, locked)
        });
        let empty = crate::setup::device_placeholder(lang, &self.devices);
        let undecided = if self.pending_app.waiting() {
            Some(app_hint(lang))
        } else {
            self.needs_input_pair(cx).then(|| channel_hint(lang))
        };
        let restart = music.then(|| RestartNote::new(lang, phase, locked, trial_active));
        // 見出しは、声ではページの題名（接続）、音楽では上の切り替えにあるので、区画はカードの面だけにする。
        crate::part::panel()
            .children(undecided.map(note))
            .when(!music, |this| {
                this.child(field(core(lang, keys::PURPOSE), Select::new(&self.purpose)))
            })
            // もう一方の使い道の読み込みも使い道を替える操作なので、欄と一緒に隠す。
            .when_some(self.other_usage(cx).filter(|_| !music), |this, other| {
                let input = other
                    .app
                    .as_ref()
                    .map(|app| app.name.clone())
                    .or_else(|| other.input.clone())
                    .unwrap_or_default();
                let output = other.output.clone().unwrap_or_default();
                let name = core(lang, purpose_label(other.purpose));
                this.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(div().flex_1().min_w(color::width("flex-min")).child(note(
                            core_with(
                                lang,
                                keys::USAGE_SWITCH_DEVICES,
                                &[("input", &input), ("output", &output), ("name", &name)],
                            ),
                        )))
                        .child(
                            Button::new("connect-switch-purpose")
                                .label(core(lang, keys::USAGE_LOAD))
                                .outline()
                                .small()
                                .on_click(move |_, window, cx| on_switch(window, cx)),
                        ),
                )
            })
            .child(field_hint(
                lang,
                core(lang, keys::CONNECTION_METHOD),
                Some(keys::CONNECTION_METHOD_HINT),
                Select::new(&self.host).placeholder(empty),
            ))
            .map(|this| {
                if shared {
                    let key = if self.chosen_purpose(cx) == Purpose::Music {
                        keys::MUSIC_ASIO
                    } else {
                        keys::SOURCE_ASIO
                    };
                    this.child(note(core(lang, key)))
                } else {
                    this.child(field(core(lang, keys::SOURCE), Select::new(&self.source)))
                }
            })
            .child(shift(
                ElementId::NamedInteger(
                    "connect-input".into(),
                    u64::from(app) * 2 + u64::from(shared),
                ),
                div().map(|this| {
                    if app {
                        this.child(self.render_app(lang, on_apps))
                    } else {
                        this.child(if shared {
                            field_hint(
                                lang,
                                core(lang, keys::DEVICE),
                                Some(keys::ASIO_SHARED),
                                Select::new(&self.input).placeholder(empty),
                            )
                        } else {
                            field(
                                core(lang, input_label(self.chosen_purpose(cx))),
                                Select::new(&self.input).placeholder(empty),
                            )
                        })
                    }
                }),
            ))
            .when(!shared, |this| {
                // 声を VB-CABLE へ送るときは、受け側のアプリで選ぶ名前を出す（対の分かる機器だけ）。
                let receiver = self.chosen_output(cx).and_then(|output| {
                    connect::receiver_input(self.chosen_purpose(cx), app, &host, &output.name)
                });
                this.child(field(
                    core(lang, keys::OUTPUT),
                    Select::new(&self.output).placeholder(empty),
                ))
                .children(receiver.map(|name| {
                    told(
                        "connect-receiver",
                        core_with(lang, keys::CABLE_RECEIVER, &[("name", &name)]),
                    )
                }))
            })
            .when(shared, |this| {
                this.child(shift(
                    "connect-routing".into(),
                    div().child(self.render_routing(
                        lang,
                        signal,
                        restart.clone(),
                        on_use_pair,
                        cx,
                    )),
                ))
            })
            .child(self.render_advanced(lang, cx, |this| {
                this.child(field_hint(
                    lang,
                    core(lang, keys::SAMPLE_RATE),
                    connect::uses_system_rate(&host).then_some(keys::WASAPI_RATE),
                    Select::new(&self.rate),
                ))
                .child(field(
                    core(lang, keys::BUFFER_SIZE),
                    Select::new(&self.buffer),
                ))
                // 試行の区画は、音声が動いている間だけ下に出ている。
                .when(music && running, |this| {
                    this.child(note(core_with(
                        lang,
                        keys::MUSIC_TRIAL_POINTER,
                        &[("trial", &core(lang, keys::MUSIC_TRIAL_TITLE))],
                    )))
                })
            }))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .child(
                        if music {
                            music_start(
                                "connect-start",
                                lang,
                                phase,
                                self.primary_start(phase) == Some(PrimaryStart::Page),
                            )
                        } else {
                            Button::new("connect-start")
                                .label(core(
                                    lang,
                                    if running {
                                        keys::APPLY_RESTART
                                    } else {
                                        keys::START
                                    },
                                ))
                                .icon(if running {
                                    IconName::RefreshCw
                                } else {
                                    IconName::Play
                                })
                                .primary()
                        }
                        .disabled(
                            !(stopped || running)
                                || unchosen
                                || looped
                                || trial_active
                                || blocker.is_some(),
                        )
                        .on_click(move |_, window, cx| on_start(window, cx)),
                    )
                    .children(
                        if looped {
                            Some(core(lang, keys::REASON_CABLE_LOOP).to_owned())
                        } else if unchosen && running && locked {
                            Some(core(lang, keys::REASON_LOCKED).to_owned())
                        } else if unchosen && (music || running || self.lacks_method(cx)) {
                            Some(missing_text(
                                lang,
                                self.chosen_purpose(cx),
                                &self.missing_fields(cx),
                                running,
                            ))
                        } else if unchosen {
                            Some(core(lang, keys::FIRST_START_HINT).to_owned())
                        } else if blocker == Some(RestartBlocker::Unchanged) && !trial_active {
                            Some(core(lang, keys::REASON_UNCHANGED).to_owned())
                        } else if let Some(restart) =
                            restart.filter(|restart| running || restart.blocked)
                        {
                            Some(restart.text)
                        } else if running {
                            let key = match blocker {
                                Some(_) => keys::REASON_LOCKED,
                                None => keys::RESTART_NOTE,
                            };
                            Some(core(lang, key).to_owned())
                        } else {
                            None
                        }
                        .map(note),
                    ),
            )
    }
}

/// 音楽鑑賞の接続のページの開始ボタン（かんたんと詳細設定で同じ）。
/// 主ボタンにするかは [`ConnectPage::primary_start`] で決める。
pub fn music_start(id: &'static str, lang: Lang, phase: Phase, primary: bool) -> Button {
    let (label, icon) = if phase.can_start() {
        (keys::MUSIC_CONNECT_START, IconName::Play)
    } else {
        (keys::MUSIC_CONNECT_SWITCH, IconName::RefreshCw)
    };
    let button = Button::new(id).label(core(lang, label)).icon(icon);
    if primary {
        button.primary()
    } else {
        button.outline()
    }
}

/// 動いている音声を始め直すボタンの添え書き（音楽鑑賞）。押せない理由か、押すと音が途切れること。
#[derive(Clone)]
pub struct RestartNote {
    pub blocked: bool,
    pub text: String,
}

impl RestartNote {
    pub fn new(lang: Lang, phase: Phase, locked: bool, trial_active: bool) -> Self {
        let reason = if phase.busy() {
            Some(core(lang, keys::MUSIC_REASON_BUSY).to_owned())
        } else if trial_active {
            Some(trial_hint(lang))
        } else if locked && phase == Phase::Running {
            Some(core(lang, keys::REASON_LOCKED).to_owned())
        } else {
            None
        };
        Self {
            blocked: reason.is_some(),
            text: reason.unwrap_or_else(|| core(lang, keys::MUSIC_CUTS_OUT).to_owned()),
        }
    }
}

/// バッファを試している間は始められないことと、終わらせ方。
pub fn trial_hint(lang: Lang) -> String {
    core_with(
        lang,
        keys::MUSIC_ASSIST_TRIAL_ACTIVE,
        &[("trial", &core(lang, keys::MUSIC_TRIAL_TITLE))],
    )
}

impl ConnectPage {
    /// 毎回は触らない設定（周波数・バッファ）を畳んだ欄。見出しに今の値を出す。
    fn render_advanced(
        &self,
        lang: Lang,
        cx: &App,
        body: impl FnOnce(Div) -> Div,
    ) -> impl IntoElement {
        let open = self.advanced.is_open();
        let value = |label: &'static str, state: &Entity<Choices>| {
            state
                .read(cx)
                .selected_value()
                .map(|value| format!("{} {value}", core(lang, label)))
        };
        let (rate, buffer) = self.values(cx);
        let summary = [
            value(keys::SAMPLE_RATE, &self.rate),
            value(keys::BUFFER_SIZE, &self.buffer),
            connect::buffer_ms(rate, buffer)
                .map(|ms| core_with(lang, keys::BUFFER_MS, &[("ms", &ms)])),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
        div()
            .flex()
            .flex_col()
            .child(
                crate::part::disclosure(
                    "connect-advanced",
                    &self.advanced,
                    open,
                    core(lang, keys::CONNECT_ADVANCED),
                    div()
                        .flex()
                        .flex_col()
                        .min_w_0()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .child(core(lang, keys::CONNECT_ADVANCED)),
                        )
                        .child(
                            div()
                                .text_sm()
                                .text_color(color::muted())
                                .truncate()
                                .child(summary.clone()),
                        ),
                    cx,
                )
                .aria_description(summary),
            )
            // 開閉の行との間（1rem）は `Unfold` が中身の上に持つ。
            .child(Unfold::new(
                "connect-advanced-body",
                &self.advanced,
                open,
                rems(1.),
                body(div().flex().flex_col().gap_4()),
            ))
    }

    /// アプリの音声：アプリと原音の出力先を選ぶ。一覧は「更新」で読む（音を出しているアプリだけが出る）。
    fn render_app(
        &self,
        lang: Lang,
        on_apps: impl Fn(&mut Window, &mut App) + 'static,
    ) -> impl IntoElement {
        let saved = self.saved.as_ref().and_then(|s| s.app.as_ref());
        let placeholder = match saved {
            Some(app) => core_with(lang, keys::APP_RESELECT, &[("name", &app.name)]),
            None => core(lang, keys::APP_CHOOSE).to_owned(),
        };
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(field_hint(
                lang,
                core(lang, keys::APP),
                Some(keys::APP_ROUTE_HELP),
                Select::new(&self.app).placeholder(placeholder),
            ))
            .child(with_hint(
                "connect-apps-hint",
                lang,
                core(lang, keys::APP_REFRESH_HELP),
                Button::new("connect-apps")
                    .label(core(lang, keys::APP_REFRESH))
                    .icon(IconName::RefreshCw)
                    .outline()
                    .small()
                    .on_click(move |_, window, cx| on_apps(window, cx)),
            ))
            .when_some(self.apps_failed.as_deref(), |this, raw| {
                this.child(failed(
                    "connect-apps-failed",
                    lang,
                    core(lang, keys::FAILED_APPS),
                    Some(raw),
                ))
            })
            .child(field(
                core(lang, keys::APP_RAW),
                Select::new(&self.route).placeholder(core(lang, keys::APP_CHOOSE_RAW)),
            ))
    }

    /// ASIO の入力のペアと、出力の返し方。チャンネル数が未確認でも選べる候補はモデルが決める。
    fn render_routing(
        &self,
        lang: Lang,
        signal: Option<InputSignal>,
        restart: Option<RestartNote>,
        on_use_pair: OnPair,
        cx: &App,
    ) -> impl IntoElement {
        let mode = self.output_mode.read(cx).selected_index(cx).map(|i| i.row);
        let hint = OUTPUT_MODES[mode.unwrap_or(Output::Legacy.row())].1;
        let purpose = self.chosen_purpose(cx);
        let insert = self
            .chosen(cx)
            .is_some_and(|(input, output)| connect::offers_vaio(purpose, &input, &output));
        div()
            .flex()
            .flex_col()
            .gap_4()
            .when(insert, |this| {
                this.child(note(core(lang, keys::MUSIC_VOICEMEETER_INSERT)))
            })
            .when(self.channels[0] == 0, |this| {
                this.child(note(core(lang, keys::CHANNEL_UNVERIFIED)))
            })
            .when(!self.input_pairs.is_empty(), |this| {
                this.child(field(
                    core(lang, keys::CHANNEL_TITLE),
                    Select::new(&self.input_pair),
                ))
            })
            .when_some(signal, |this, signal| {
                this.child(render_signal(lang, signal, restart, on_use_pair))
            })
            .child(field(
                core(lang, keys::ROUTING_MODE),
                Select::new(&self.output_mode),
            ))
            .child(note(core(lang, hint)))
            .when(mode == Some(0), |this| {
                this.child(field(
                    core(lang, keys::ROUTING_CHANNELS),
                    Select::new(&self.output_pair),
                ))
            })
            .when(self.channels[1] == 0 && mode == Some(0), |this| {
                this.child(note(core(lang, keys::ROUTING_UNVERIFIED)))
            })
    }
}

/// 入力の機器を選ぶ欄の名前。
fn input_label(purpose: Purpose) -> &'static str {
    match purpose {
        Purpose::Music => keys::SOURCE_HEADING,
        Purpose::Voice => keys::MICROPHONE,
    }
}

/// 選ぶ欄の名前と、選ぶとできること。
fn missing_text(lang: Lang, purpose: Purpose, missing: &[Field], running: bool) -> String {
    let names: Vec<&str> = missing
        .iter()
        .map(|field| {
            core(
                lang,
                match field {
                    Field::Method => keys::CONNECTION_METHOD,
                    Field::Device => keys::DEVICE,
                    Field::InputPair => keys::CHANNEL_TITLE,
                    Field::Source => input_label(purpose),
                    Field::App => keys::APP,
                    Field::AppRaw => keys::APP_RAW,
                    Field::Output => keys::OUTPUT,
                },
            )
        })
        .collect();
    core_with(
        lang,
        if running {
            keys::MUSIC_CONNECT_MISSING_SWITCH
        } else {
            keys::MUSIC_CONNECT_MISSING_START
        },
        &[("fields", &names.join(" / "))],
    )
}

/// アプリの音声を引き継いだときに選ぶもの。
pub fn app_hint(lang: Lang) -> String {
    core_with(
        lang,
        keys::MUSIC_ASSIST_MANUAL_APP,
        &[
            ("manual", &core(lang, keys::MUSIC_CONNECT_MANUAL)),
            ("app", &core(lang, keys::APP)),
            ("raw", &core(lang, keys::APP_RAW)),
            ("refresh", &core(lang, keys::APP_REFRESH)),
        ],
    )
}

/// 入力のチャンネルが決まらない Voicemeeter を引き継いだときに選ぶもの。
pub fn channel_hint(lang: Lang) -> String {
    core_with(
        lang,
        keys::MUSIC_ASSIST_MANUAL_CHANNELS,
        &[
            ("manual", &core(lang, keys::MUSIC_CONNECT_MANUAL)),
            ("channel", &core(lang, keys::CHANNEL_TITLE)),
        ],
    )
}

/// 接続の欄を出す場面。
pub struct Screen {
    pub phase: Phase,
    /// 操作ロック中。
    pub locked: bool,
    pub lang: Lang,
    /// 音楽鑑賞の設定の「詳細設定」に出す。使い道は「システム」で替えるので、欄を出さない。
    pub music: bool,
    /// バッファを試している間（音楽鑑賞だけ）。
    pub trial_active: bool,
}

/// 画面の操作。`MainView` がエンジンへの命令にする。
pub struct Actions {
    pub on_start: OnClick,
    pub on_apps: OnClick,
    pub on_switch: OnClick,
    /// 動いている ASIO の入力のペアを替えて始め直す。
    pub on_use_pair: OnPair,
}

pub type OnClick = Box<dyn Fn(&mut Window, &mut App)>;
pub type OnPair = std::rc::Rc<dyn Fn([usize; 2], &mut Window, &mut App)>;

/// 動いている ASIO の入力の信号。
pub struct InputSignal<'a> {
    /// 動いている接続の入力のペア。
    pub current: [usize; 2],
    /// いま音が来ているチャンネル。`None` はまだ一度も届いていない。
    pub heard: Option<&'a [usize]>,
}

/// 動いている ASIO の入力のどこに音が来ているか。選んでいるペアが無音で、ほかに音が来ていれば切り替えを勧める。
/// `restart` は切り替えのボタンの添え書き（音楽鑑賞だけ）。
fn render_signal(
    lang: Lang,
    signal: InputSignal,
    restart: Option<RestartNote>,
    on_use_pair: OnPair,
) -> impl IntoElement {
    let InputSignal { current, heard } = signal;
    let pairs = channel_signal::heard_pairs(heard.unwrap_or_default());
    let status = if heard.is_none() {
        core(lang, keys::CHANNEL_WAITING).to_owned()
    } else if pairs.is_empty() {
        core(lang, keys::CHANNEL_SILENT).to_owned()
    } else {
        let names = pairs
            .iter()
            .map(|&pair| mix::pair_label(pair))
            .collect::<Vec<_>>()
            .join(", ");
        core_with(lang, keys::CHANNEL_HEARD, &[("pairs", &names)])
    };
    let suggestion = heard.and_then(|heard| channel_signal::suggestion(heard, current));
    let use_pair = |pair| core_with(lang, keys::CHANNEL_USE, &[("pair", &mix::pair_label(pair))]);
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .text_sm()
                .text_color(if pairs.is_empty() {
                    color::muted()
                } else {
                    color::success()
                })
                .child(Icon::new(IconName::AudioLines))
                .child(status),
        )
        .when_some(suggestion, |this, pair| {
            this.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .text_color(color::warning())
                            .child(core_with(
                                lang,
                                keys::CHANNEL_SUGGEST,
                                &[("current", &mix::pair_label(current))],
                            )),
                    )
                    .child(
                        Button::new("connect-use-pair")
                            .label(use_pair(pair))
                            // Tab で移っただけでも、音声を始め直すことが聞こえるようにする（部品に説明を付ける口が無い）。
                            .accessibility_label(format!(
                                "{} · {}",
                                use_pair(pair),
                                core(lang, keys::CHANNEL_USE_HINT)
                            ))
                            .icon(IconName::RefreshCw)
                            .small()
                            .disabled(restart.as_ref().is_some_and(|restart| restart.blocked))
                            .on_click(move |_, window, cx| on_use_pair(pair, window, cx)),
                    )
                    .children(restart.map(|restart| note(restart.text))),
            )
            // 押すと音声を始め直すことは、ⓘ に入れず文で出す。長いので、幅いっぱいで折り返せるよう行を分ける。
            .child(told(
                "connect-use-pair-note",
                core(lang, keys::CHANNEL_USE_HINT),
            ))
        })
}

fn set<D: SelectDelegate + From<Vec<SharedString>> + 'static>(
    state: &Entity<SelectState<D>>,
    names: Vec<SharedString>,
    selected: Option<usize>,
    window: &mut Window,
    cx: &mut App,
) {
    state.update(cx, |state, cx| {
        state.set_items(names.into(), window, cx);
        state.set_selected_index(selected.map(IndexPath::new), window, cx);
    });
}

fn select<D: SelectDelegate + 'static>(
    state: &Entity<SelectState<D>>,
    row: Option<usize>,
    window: &mut Window,
    cx: &mut App,
) {
    state.update(cx, |state, cx| {
        state.set_selected_index(row.map(IndexPath::new), window, cx);
    });
}

/// 先頭に「自動」を置き、`value` が候補にあればそれを、無ければ「自動」を選ぶ。
fn set_values(
    state: &Entity<Choices>,
    values: &[u32],
    value: Option<u32>,
    lang: Lang,
    label: impl Fn(u32) -> String,
    window: &mut Window,
    cx: &mut App,
) {
    let names = std::iter::once(SharedString::from(core(lang, keys::AUTO)))
        .chain(values.iter().map(|&v| SharedString::from(label(v))))
        .collect();
    let row = connect::row_of(values, value);
    set(state, names, Some(row), window, cx);
}

/// 48000 → "48 kHz"、44100 → "44.1 kHz"。
fn khz(rate: u32) -> String {
    let text = format!("{:.3}", f64::from(rate) / 1000.0);
    format!("{} kHz", text.trim_end_matches('0').trim_end_matches('.'))
}

fn purpose_label(purpose: Purpose) -> &'static str {
    match purpose {
        Purpose::Voice => keys::PURPOSE_VOICE,
        Purpose::Music => keys::PURPOSE_MUSIC,
    }
}

fn field<D: SelectDelegate + 'static>(label: &'static str, select: Select<D>) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_1p5()
        .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(label))
        .child(select.accessibility_label(label))
}

/// 項目名の後ろに ⓘ（`hint` が無ければ [`field`] と同じ）。
fn field_hint<D: SelectDelegate + 'static>(
    lang: Lang,
    label: &'static str,
    hint: Option<&'static str>,
    select: Select<D>,
) -> Div {
    let Some(hint) = hint else {
        return field(label, select);
    };
    div()
        .flex()
        .flex_col()
        .gap_1p5()
        .child(
            with_hint(
                format!("{label}-hint"),
                lang,
                core(lang, hint),
                div().font_weight(FontWeight::MEDIUM).child(label),
            )
            .text_sm(),
        )
        .child(select.accessibility_label(label))
}

//! ホームの「はじめての設定」：まだ一度も開始していないときだけ出す。使い道を選ぶと、入力（マイク、音楽なら再生の音）と出力先を勧めて、そのまま開始できる。
//! 勧め方は `auralyn-ui-model` の `setup`。ここでは WASAPI だけを扱い、ASIO などは接続の画面へ案内する。

use std::rc::Rc;
use std::time::Instant;

use auralyn_ui_model::connect::{self, Device};
use auralyn_ui_model::setup::{self, Choice, Goal, MusicGuide, MusicLost, StartNeed};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::select::SearchableVec;
use gpui_kit::component::{Disableable as _, IndexPath};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::connect::{devices, Devices};
use crate::control::{Button, Select};
use crate::i18n::{core, core_with, keys, Lang};
use crate::mic_check::MicPanel;
use crate::part::{card, note};

/// カードの操作。
#[derive(Clone, Copy, Debug)]
pub enum Action {
    Goal(Goal),
    CheckMic,
    Start,
    /// 接続の画面を開く。
    Connect,
}

pub struct SetupPanel {
    goal: Goal,
    /// 最後に届いた機器の一覧（使い道を選び直したら、入力の候補をここから作り直す）。
    devices: Vec<Device>,
    inputs: Vec<Device>,
    outputs: Vec<Device>,
    /// 選んだ機器を、一覧を読み直した後も見分けるための状態。
    input_choice: Choice,
    output_choice: Choice,
    /// 選び直したら開始のボタンを描き直す（`MainView` が購読する）。
    pub input: Entity<Devices>,
    pub output: Entity<Devices>,
    mic: MicPanel,
}

impl SetupPanel {
    pub fn new<V: 'static>(window: &mut Window, cx: &mut Context<V>) -> Self {
        Self {
            goal: Goal::Obs,
            devices: Vec::new(),
            inputs: Vec::new(),
            outputs: Vec::new(),
            input_choice: Choice::default(),
            output_choice: Choice::default(),
            input: devices(window, cx),
            output: devices(window, cx),
            mic: MicPanel::default(),
        }
    }

    /// 機器の一覧が届いた（ホームや接続の画面を開くたび）。選んでいた機器が残っていれば保ち、消えていれば選択を外す。まだ選べていなければ勧めるものを選ぶ。
    pub fn set_devices(&mut self, devices: &[Device], window: &mut Window, cx: &mut App) {
        self.sync(cx);
        self.devices = devices.to_vec();
        self.fill_inputs(window, cx);
        self.fill_outputs(window, cx);
    }

    /// 欄で今選んでいる機器を取り込む。一覧や使い道を変える前に呼ぶ。
    fn sync(&mut self, cx: &App) {
        self.input_choice.sync(
            selected_row(&self.input, &self.inputs, cx),
            &self.inputs.iter().collect::<Vec<_>>(),
        );
        self.output_choice.sync(
            selected_row(&self.output, &self.outputs, cx),
            &self.outputs.iter().collect::<Vec<_>>(),
        );
    }

    /// 使い道に合う出力先を候補に入れる（音楽なら仮想ケーブルを外す）。
    fn fill_outputs(&mut self, window: &mut Window, cx: &mut App) {
        let outputs = setup::outputs(self.goal, &self.devices);
        let recommended = setup::recommend_output(self.goal, &outputs);
        let row = self.output_choice.refresh(&outputs, recommended);
        fill(&self.output, &outputs, row, window, cx);
        self.outputs = outputs.into_iter().cloned().collect();
    }

    /// 使い道に合う入力を候補に入れる（音楽なら再生の音、ほかはマイク）。
    fn fill_inputs(&mut self, window: &mut Window, cx: &mut App) {
        let inputs = setup::inputs(self.goal, &self.devices);
        let recommended = setup::recommend_input(self.goal, &inputs);
        let row = self.input_choice.refresh(&inputs, recommended);
        fill(&self.input, &inputs, row, window, cx);
        self.inputs = inputs.into_iter().cloned().collect();
    }

    pub fn goal(&self) -> Goal {
        self.goal
    }

    /// 使い道を選んだ。出力先は勧め直す（勧められなければ選択を外す）。入力は候補の種類が変わるときだけ勧め直す。
    pub fn set_goal(&mut self, goal: Goal, window: &mut Window, cx: &mut App) {
        if goal == self.goal {
            return;
        }
        self.sync(cx);
        setup::change_goal(
            self.goal,
            goal,
            &mut self.input_choice,
            &mut self.output_choice,
        );
        self.goal = goal;
        self.fill_inputs(window, cx);
        self.fill_outputs(window, cx);
    }

    /// 選んでいる入力と出力先。
    pub fn chosen(&self, cx: &App) -> Option<(Device, Device)> {
        let pick = |state: &Entity<Devices>, devices: &[Device]| {
            devices.get(selected_row(state, devices, cx)?).cloned()
        };
        Some((
            pick(&self.input, &self.inputs)?,
            pick(&self.output, &self.outputs)?,
        ))
    }

    /// 確かめられるマイク（音楽の入力はマイクではないので `None`）。
    fn microphone(&self, cx: &App) -> Option<&Device> {
        if self.goal == Goal::Music {
            return None;
        }
        self.inputs
            .get(selected_row(&self.input, &self.inputs, cx)?)
    }

    pub fn press_mic_check(&mut self, cx: &App) {
        let microphone = self.microphone(cx).cloned();
        self.mic.press(microphone, Instant::now());
    }

    pub fn close_mic(&mut self) {
        self.mic.close();
    }

    /// 描画の周期ごとに呼ぶ。`shown` はセットアップが見えていて、開始もしていない間。描き直すなら `true`。
    pub fn tick_mic(&mut self, shown: bool, cx: &App) -> bool {
        if !self.mic.active() {
            return false;
        }
        if !shown {
            self.mic.close();
            return true;
        }
        let microphone = self.microphone(cx).cloned();
        self.mic.tick(microphone.as_ref(), Instant::now())
    }

    /// 音楽を聴くとき、開始の前に伝える音のつなぎ方。消えた機器があれば、その案内を先に出す。
    fn music_note(&self, lang: Lang, cx: &App) -> String {
        let selected =
            selected_row(&self.input, &self.inputs, cx).and_then(|row| self.inputs.get(row));
        let output_selected = selected_row(&self.output, &self.outputs, cx).is_some();
        if let Some(lost) = setup::music_lost(
            &self.input_choice,
            selected.is_some(),
            &self.output_choice,
            output_selected,
        ) {
            let key = match lost {
                MusicLost::Source => keys::SETUP_MUSIC_LOST,
                MusicLost::Output => keys::SETUP_MUSIC_OUTPUT_LOST,
                MusicLost::Both => keys::SETUP_MUSIC_BOTH_LOST,
            };
            return core(lang, key).to_string();
        }
        let key = match setup::music_guide(&self.input_choice, selected, !self.inputs.is_empty()) {
            MusicGuide::Cable(name) => {
                return core_with(lang, keys::SETUP_MUSIC_CABLE, &[("name", &name)])
            }
            MusicGuide::Unverified => keys::SETUP_MUSIC_UNVERIFIED,
            MusicGuide::Pick => keys::SETUP_MUSIC_HINT,
            MusicGuide::NoSource => keys::SETUP_MUSIC_NO_SOURCE,
            MusicGuide::Lost => keys::SETUP_MUSIC_LOST,
        };
        core(lang, key).to_string()
    }

    /// `stopped` は開始できる状態か。操作は `on_action` へ渡す。
    pub fn render(
        &self,
        lang: Lang,
        stopped: bool,
        cx: &App,
        on_action: impl Fn(Action, &mut Window, &mut App) + 'static,
    ) -> impl IntoElement {
        let on_action = Rc::new(on_action);
        let act = |action| {
            let on_action = on_action.clone();
            move |window: &mut Window, cx: &mut App| on_action(action, window, cx)
        };
        let on_goal = {
            let on_action = on_action.clone();
            move |goal, window: &mut Window, cx: &mut App| on_action(Action::Goal(goal), window, cx)
        };
        let (on_start, on_connect) = (act(Action::Start), act(Action::Connect));
        let goal = self.goal;
        let ready = stopped && self.chosen(cx).is_some();
        card(
            core(lang, keys::SETUP_TITLE),
            div(),
            div()
                .flex()
                .flex_col()
                .gap_3()
                .child(field(
                    lang,
                    keys::SETUP_GOAL,
                    crate::part::choices(
                        "setup-goal",
                        lang,
                        // 音楽を聴くを先頭に出す。
                        &[Goal::Music, Goal::Obs, Goal::Chat, Goal::Listen]
                            .map(|choice| (choice, goal_label(choice))),
                        Some(goal),
                        on_goal,
                    ),
                ))
                .child(field(
                    lang,
                    if goal == Goal::Music {
                        keys::SETUP_PLAYBACK
                    } else {
                        keys::SETUP_MICROPHONE
                    },
                    Select::new(&self.input).placeholder(device_placeholder(lang, &self.inputs)),
                ))
                .when(goal != Goal::Music, |this| {
                    let ready = stopped && self.microphone(cx).is_some();
                    this.child(self.mic.render(lang, ready, act(Action::CheckMic)))
                })
                .child(field(
                    lang,
                    keys::SETUP_OUTPUT,
                    Select::new(&self.output).placeholder(device_placeholder(lang, &self.outputs)),
                ))
                .map(|this| {
                    if goal == Goal::Music {
                        this.child(note(self.music_note(lang, cx)))
                    } else if goal.sends_to_cable() {
                        this.child(note(format!(
                            "{}{}{}",
                            core(lang, keys::SETUP_CABLE_BEFORE),
                            core(lang, keys::SETUP_CABLE),
                            core(lang, keys::SETUP_CABLE_AFTER)
                        )))
                    } else {
                        this.child(note(core(lang, keys::SETUP_LISTEN_HINT)))
                    }
                })
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            Button::new("setup-start")
                                .label(core(lang, keys::SETUP_START))
                                .primary()
                                .disabled(!ready)
                                .on_click(move |_, window, cx| on_start(window, cx)),
                        )
                        .child(
                            Button::new("setup-connect")
                                .label(core(lang, keys::SETUP_OTHER))
                                .outline()
                                .on_click(move |_, window, cx| on_connect(window, cx)),
                        ),
                )
                // 狭い窓でも、英語の長いボタンの横で理由が「…」だけにならないようにする。
                .when(stopped && !ready, |this| {
                    let key = match setup::start_need(goal) {
                        StartNeed::Microphone => keys::REASON_SETUP_PICK,
                        StartNeed::Playback => keys::REASON_SETUP_PICK_MUSIC,
                    };
                    this.child(note(core(lang, key)))
                }),
        )
        .icon(IconName::Sparkles)
        .hint(lang, core(lang, keys::SETUP_LEAD))
    }
}

fn goal_label(goal: Goal) -> &'static str {
    match goal {
        Goal::Obs => keys::SETUP_GOAL_OBS,
        Goal::Chat => keys::SETUP_GOAL_CHAT,
        Goal::Listen => keys::SETUP_GOAL_LISTEN,
        Goal::Music => keys::SETUP_GOAL_MUSIC,
    }
}

fn field(lang: Lang, label: &'static str, control: impl IntoElement) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(div().text_sm().child(core(lang, label)))
        .child(control)
}

/// 欄で今選んでいる行。`devices` は欄に入れてある一覧（欄の値は、その一覧の中で重ならない名前）。
fn selected_row(state: &Entity<Devices>, devices: &[Device], cx: &App) -> Option<usize> {
    let label = state.read(cx).selected_value()?;
    let choices: Vec<&Device> = devices.iter().collect();
    connect::labels(&choices)
        .iter()
        .position(|l| l.as_str() == label.as_ref())
}

/// 一覧を入れ直し、`row` の行を選ぶ（`None` なら選択を外す）。
fn fill(
    state: &Entity<Devices>,
    devices: &[&Device],
    row: Option<usize>,
    window: &mut Window,
    cx: &mut App,
) {
    let names: Vec<SharedString> = connect::labels(devices)
        .into_iter()
        .map(SharedString::from)
        .collect();
    state.update(cx, |state, cx| {
        state.set_items(SearchableVec::new(names), window, cx);
        state.set_selected_index(row.map(IndexPath::new), window, cx);
    });
}

/// 選ぶ前の欄の語。候補があれば「選ぶ」、本当に無いときだけ「対応デバイスなし」。
pub fn device_placeholder<T>(lang: Lang, choices: &[T]) -> &'static str {
    core(
        lang,
        if choices.is_empty() {
            keys::NO_DEVICES
        } else {
            keys::DEVICE_CHOOSE
        },
    )
}

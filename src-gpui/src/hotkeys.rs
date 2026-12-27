//! 設定＞ホットキー：グローバルショートカットを画面で替える（#986）。
//! 「変更」を押すと、その行がキーを待つ。待つ間は登録を外し、押したキーが窓に届くようにする。
//! 押したキーは `shortcuts::shortcut` と `shortcuts::assign` で確かめ、通れば保存して登録し直す。Esc とフォーカスが外れたら取り消す。

use std::rc::Rc;

use auralyn_ui_model::shortcuts::{self, Action, Pressed, Refusal};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::select::{SearchableVec, SelectItem, SelectState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Disableable as _, Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::color;
use crate::control::{Button, Select};
use crate::desktop::Desktop;
use crate::i18n::{core, core_with, keys, Lang};
use crate::part::{card, Fold};

pub enum Edit {
    Capture(Action),
    Cancel,
    Pressed(Keystroke),
    Clear(Action),
    /// 一覧で選んだ組を割り当てる。
    Pick,
}

/// 一覧の1行。値は並びの中の位置（操作は `Hotkeys::actions`、修飾キーは `LIST_MODIFIERS`、キーは `LIST_KEYS`）。
#[derive(Clone)]
pub struct Pick {
    title: SharedString,
    index: usize,
}

impl SelectItem for Pick {
    type Value = usize;

    fn title(&self) -> SharedString {
        self.title.clone()
    }

    fn value(&self) -> &usize {
        &self.index
    }
}

fn picks(titles: impl IntoIterator<Item = String>) -> Vec<Pick> {
    titles
        .into_iter()
        .enumerate()
        .map(|(index, title)| Pick {
            title: title.into(),
            index,
        })
        .collect()
}

fn action_picks(lang: Lang, actions: &[Action]) -> Vec<Pick> {
    picks(actions.iter().map(|action| action_label(action, lang)))
}

pub type OnEdit = Rc<dyn Fn(Edit, &mut Window, &mut App)>;

/// 結果の1行。`warning` は断った・登録できなかったとき。
struct Message {
    text: String,
    /// 失敗の原文（ⓘ に置く）。
    raw: Option<String>,
    warning: bool,
    /// 一覧から選んで出た結果（一覧のカードに出す）。
    list: bool,
}

pub struct Hotkeys {
    /// 並べる操作（プリセットごとの切り替えを含む。`shortcuts::rows`）。
    actions: Vec<Action>,
    /// キーを待っている操作。
    capturing: Option<Action>,
    /// キーを受ける場所（カード全体）。待つ間はここへフォーカスを移す。
    pub focus: FocusHandle,
    message: Option<Message>,
    /// 一覧から選ぶ（押して取れないキーの代わり）。普段は畳む。
    pub list: Fold,
    pick_action: Entity<SelectState<Vec<Pick>>>,
    pick_modifiers: Entity<SelectState<Vec<Pick>>>,
    pick_key: Entity<SelectState<SearchableVec<Pick>>>,
}

impl Hotkeys {
    pub fn new<V: 'static>(lang: Lang, window: &mut Window, cx: &mut Context<V>) -> Self {
        let at = |row| Some(gpui_kit::component::IndexPath::new(row));
        let modifiers = picks(
            shortcuts::LIST_MODIFIERS
                .iter()
                .map(|&m| shortcuts::modifiers_label(m)),
        );
        let keys_list = picks(
            shortcuts::LIST_KEYS
                .iter()
                .map(|key| shortcuts::key_label(key)),
        );
        // 初めは「緊急ミュート（切替）・Ctrl + Alt・M」を選んでおき、割り当てるボタンを常に押せるようにする。
        let key_m = shortcuts::LIST_KEYS.iter().position(|&k| k == "m");
        let actions = shortcuts::rows(&[]);
        Self {
            pick_action: cx
                .new(|cx| SelectState::new(action_picks(lang, &actions), at(0), window, cx)),
            actions,
            capturing: None,
            focus: cx.focus_handle(),
            message: None,
            list: Fold::default(),
            pick_modifiers: cx.new(|cx| SelectState::new(modifiers, at(2), window, cx)),
            pick_key: cx.new(|cx| {
                SelectState::new(
                    SearchableVec::new(keys_list),
                    key_m.and_then(at),
                    window,
                    cx,
                )
                .searchable(true)
            }),
        }
    }

    /// 言語を替えたら、操作の名前を入れ直す（選んでいるものは位置で保つ）。
    pub fn set_lang(&self, lang: Lang, window: &mut Window, cx: &mut App) {
        let picks = action_picks(lang, &self.actions);
        self.pick_action
            .update(cx, |state, cx| state.set_items(picks, window, cx));
    }

    /// プリセットの一覧が変わったら、プリセットごとの行を入れ直す。
    pub fn set_presets(
        &mut self,
        presets: &[String],
        lang: Lang,
        window: &mut Window,
        cx: &mut App,
    ) {
        let actions = shortcuts::rows(presets);
        if actions == self.actions {
            return;
        }
        self.actions = actions;
        self.set_lang(lang, window, cx);
    }

    pub fn capturing(&self) -> bool {
        self.capturing.is_some()
    }

    /// 待つのをやめて登録を戻す（Esc・フォーカスが外れた）。
    pub fn cancel(&mut self, desktop: &mut Desktop) {
        if self.capturing.take().is_some() {
            desktop.set_paused(false);
        }
    }

    pub fn edit(
        &mut self,
        edit: Edit,
        desktop: &mut Desktop,
        lang: Lang,
        window: &mut Window,
        cx: &mut App,
    ) {
        match edit {
            Edit::Capture(action) => {
                desktop.set_paused(true);
                self.capturing = Some(action);
                self.message = None;
                window.focus(&self.focus, cx);
            }
            Edit::Cancel => self.cancel(desktop),
            Edit::Pressed(keystroke) => {
                let Some(action) = self.capturing.clone() else {
                    return;
                };
                let m = keystroke.modifiers;
                if keystroke.key == "escape" && !m.modified() {
                    self.cancel(desktop);
                    return;
                }
                let pressed = Pressed {
                    control: m.control,
                    alt: m.alt,
                    shift: m.shift,
                    windows: m.platform,
                    key: &keystroke.key,
                };
                match shortcuts::shortcut(pressed).and_then(|shortcut| {
                    shortcuts::assign(&desktop.bindings(), &action, Some(shortcut))
                }) {
                    Ok(bindings) => {
                        // 先に止めを解く。止めたままだと登録の結果が分からない。
                        self.capturing = None;
                        desktop.set_paused(false);
                        self.apply(desktop, bindings, action, lang, false);
                    }
                    // 修飾キーだけのあいだは、案内のまま待つ。
                    Err(Refusal::Incomplete) => {}
                    Err(refusal) => {
                        self.message = Some(Message {
                            text: refusal_text(lang, refusal),
                            raw: None,
                            warning: true,
                            list: false,
                        })
                    }
                }
            }
            Edit::Clear(action) => {
                self.cancel(desktop);
                if let Ok(bindings) = shortcuts::assign(&desktop.bindings(), &action, None) {
                    self.apply(desktop, bindings, action, lang, false);
                }
            }
            Edit::Pick => {
                self.cancel(desktop);
                let picked = |state: &Entity<SelectState<Vec<Pick>>>| {
                    state.read(cx).selected_value().copied()
                };
                let (Some(a), Some(m), Some(k)) = (
                    picked(&self.pick_action),
                    picked(&self.pick_modifiers),
                    self.pick_key.read(cx).selected_value().copied(),
                ) else {
                    return;
                };
                let Some(action) = self.actions.get(a).cloned() else {
                    return;
                };
                let pressed = Pressed {
                    key: shortcuts::LIST_KEYS[k],
                    ..shortcuts::LIST_MODIFIERS[m]
                };
                match shortcuts::shortcut(pressed).and_then(|shortcut| {
                    shortcuts::assign(&desktop.bindings(), &action, Some(shortcut))
                }) {
                    Ok(bindings) => self.apply(desktop, bindings, action, lang, true),
                    Err(refusal) => {
                        self.message = Some(Message {
                            text: refusal_text(lang, refusal),
                            raw: None,
                            warning: true,
                            list: true,
                        })
                    }
                }
            }
        }
    }

    /// 保存して登録し直し、結果を1行にする。
    fn apply(
        &mut self,
        desktop: &mut Desktop,
        bindings: Vec<shortcuts::Binding>,
        action: Action,
        lang: Lang,
        list: bool,
    ) {
        let name = action_label(&action, lang);
        self.message = Some(match desktop.apply(bindings) {
            Err(error) => Message {
                text: core(lang, keys::HOTKEY_SAVE_FAILED).to_owned(),
                raw: Some(error),
                warning: true,
                list,
            },
            Ok(()) => match desktop
                .shortcuts
                .iter()
                .find(|s| s.binding.action == action)
            {
                None => Message {
                    text: core_with(lang, keys::HOTKEY_REMOVED, &[("action", &name)]),
                    raw: None,
                    warning: false,
                    list,
                },
                Some(saved) => {
                    let keys_label = shortcuts::label(&saved.binding.shortcut);
                    match &saved.error {
                        Some(error) => Message {
                            text: format!("{keys_label}: {}", core(lang, keys::UNAVAILABLE)),
                            raw: Some(error.clone()),
                            warning: true,
                            list,
                        },
                        None => Message {
                            text: core_with(
                                lang,
                                keys::HOTKEY_SET,
                                &[("action", &name), ("keys", &keys_label)],
                            ),
                            raw: None,
                            warning: false,
                            list,
                        },
                    }
                }
            },
        });
    }

    /// 操作ごとに1行（名前・いまのキー・変更・外す）。結果と、キーを待っている間の案内は見出しの下に出す。
    /// `error` は保存を読めなかった理由（このときは1つも登録していない）。
    pub fn render(&self, lang: Lang, desktop: &Desktop, on: OnEdit) -> impl IntoElement {
        let error = desktop.shortcuts_error.as_deref();
        let status = match (self.message.as_ref().filter(|m| !m.list), &self.capturing) {
            (Some(message), _) => {
                Some((message.text.clone(), message.warning, message.raw.clone()))
            }
            (None, Some(_)) => Some((core(lang, keys::HOTKEY_HINT).to_owned(), false, None)),
            (None, None) => None,
        };
        let body = div()
            .id("hotkeys")
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .gap_1()
            .when(self.capturing.is_some(), |this| {
                let on = on.clone();
                this.on_key_down(move |event: &KeyDownEvent, window, cx| {
                    on(Edit::Pressed(event.keystroke.clone()), window, cx);
                    cx.stop_propagation();
                })
            })
            .when_some(error, |this, error| {
                this.child(crate::part::failed(
                    "shortcuts-unreadable",
                    lang,
                    core(lang, keys::SHORTCUTS_UNREADABLE),
                    Some(error),
                ))
            })
            .children(self.actions.iter().map(|action| {
                let saved = desktop
                    .shortcuts
                    .iter()
                    .find(|s| s.binding.action == *action);
                self.row(lang, action.clone(), saved, on.clone())
            }));
        card(core(lang, keys::SETTINGS_SHORTCUTS), div(), body)
            .icon(IconName::Keyboard)
            .when_some(status, |this, (text, warning, raw)| {
                this.result(text, warning)
                    .when_some(raw, |this, raw| this.result_raw(lang, raw))
            })
    }

    /// 一覧から選ぶ（操作・修飾キー・キー）。押して取れないキーの代わり。普段は畳む。
    pub fn render_list(&self, lang: Lang, on: OnEdit) -> impl IntoElement {
        let status = self.message.as_ref().filter(|m| m.list);
        let body = div().flex().flex_col().gap_2().child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(
                    div().w(px(220.)).child(
                        Select::new(&self.pick_action)
                            .small()
                            .accessibility_label(core(lang, keys::HOTKEY_LIST_ACTION)),
                    ),
                )
                .child(
                    div().w(px(170.)).child(
                        Select::new(&self.pick_modifiers)
                            .small()
                            .accessibility_label(core(lang, keys::HOTKEY_LIST_MODIFIERS)),
                    ),
                )
                .child(
                    div().w(px(110.)).child(
                        Select::new(&self.pick_key)
                            .small()
                            .accessibility_label(core(lang, keys::HOTKEY_LIST_KEY)),
                    ),
                )
                .child(
                    Button::new("hotkey-pick")
                        .small()
                        .outline()
                        .label(core(lang, keys::HOTKEY_ASSIGN))
                        .on_click(move |_, window, cx| on(Edit::Pick, window, cx)),
                ),
        );
        card(core(lang, keys::HOTKEY_LIST), div(), body)
            .icon(IconName::Keyboard)
            .hint(lang, core(lang, keys::HOTKEY_LIST_HINT))
            .fold(&self.list, false)
            .when_some(status, |this, message| {
                this.result(message.text.clone(), message.warning)
                    .when_some(message.raw.clone(), |this, raw| this.result_raw(lang, raw))
            })
    }

    fn row(
        &self,
        lang: Lang,
        action: Action,
        saved: Option<&crate::desktop::Registered>,
        on: OnEdit,
    ) -> impl IntoElement {
        let name = action_label(&action, lang);
        let waiting = self.capturing.as_ref() == Some(&action);
        let failed = saved.and_then(|s| s.error.clone());
        let controls = div()
            .flex()
            .flex_none()
            .ml_auto()
            .items_center()
            .gap_2()
            // 登録できなかった印。出ないときも場所は取る。
            .child(
                div()
                    .id(SharedString::from(format!(
                        "hotkey-failed-{}",
                        action.name()
                    )))
                    .flex_none()
                    .w(px(16.))
                    .text_color(color::warning())
                    .when_some(failed, |this, failed| {
                        let text = format!(
                            "{}\n{}",
                            core(lang, keys::UNAVAILABLE),
                            crate::obs_text::original(lang, &failed)
                        );
                        this.child(Icon::new(IconName::TriangleAlert).small())
                            .tooltip(move |window, cx| Tooltip::new(text.clone()).build(window, cx))
                    }),
            )
            .child(div().flex_none().w(px(150.)).text_right().map(|this| {
                match saved {
                    Some(saved) => this.child(shortcuts::label(&saved.binding.shortcut)),
                    None => this
                        .text_color(color::muted())
                        .child(core(lang, keys::SHORTCUTS_EMPTY)),
                }
            }))
            .child(
                div().flex_none().w(px(112.)).flex().justify_end().child(
                    Button::new(SharedString::from(format!(
                        "hotkey-change-{}",
                        action.name()
                    )))
                    .small()
                    .label(core(
                        lang,
                        if waiting {
                            keys::HOTKEY_WAITING
                        } else {
                            keys::HOTKEY_CHANGE
                        },
                    ))
                    .accessibility_label(core_with(
                        lang,
                        keys::HOTKEY_CHANGE_NAMED,
                        &[("action", &name)],
                    ))
                    .map(|button| {
                        if waiting {
                            button.primary()
                        } else {
                            button.outline()
                        }
                    })
                    .on_click({
                        let on = on.clone();
                        let action = action.clone();
                        move |_, window, cx| {
                            on(
                                if waiting {
                                    Edit::Cancel
                                } else {
                                    Edit::Capture(action.clone())
                                },
                                window,
                                cx,
                            )
                        }
                    }),
                ),
            )
            .child({
                let label = core_with(lang, keys::HOTKEY_CLEAR_NAMED, &[("action", &name)]);
                Button::new(SharedString::from(format!(
                    "hotkey-clear-{}",
                    action.name()
                )))
                .icon(IconName::Close)
                .ghost()
                .small()
                .disabled(saved.is_none())
                .tooltip(label.clone())
                .accessibility_label(label)
                .on_click(move |_, window, cx| on(Edit::Clear(action.clone()), window, cx))
            });
        // 名前は短い欄の幅（`width.field`）より縮めない。右の組が並ばない幅では、組ごと次の行の右へ回す。
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x_2()
            .gap_y_1()
            .min_h(px(32.))
            .text_sm()
            .child(div().flex_1().min_w(color::width("field")).child(name))
            .child(controls)
    }
}

fn refusal_text(lang: Lang, refusal: Refusal) -> String {
    match refusal {
        Refusal::Incomplete | Refusal::NeedsModifier => {
            core(lang, keys::HOTKEY_NEEDS_MODIFIER).to_owned()
        }
        Refusal::Unsupported => core(lang, keys::HOTKEY_UNSUPPORTED).to_owned(),
        Refusal::Reserved => core(lang, keys::HOTKEY_RESERVED).to_owned(),
        Refusal::AppKey => core(lang, keys::HOTKEY_APP_KEY).to_owned(),
        Refusal::TooMany => core(lang, keys::HOTKEY_TOO_MANY).to_owned(),
        Refusal::Taken(other) => core_with(
            lang,
            keys::HOTKEY_TAKEN,
            &[("action", &action_label(&other, lang))],
        ),
    }
}

/// 操作の名前。プリセットへの切り替えは、その名前を入れる。
pub fn action_label(action: &Action, lang: Lang) -> String {
    let key = match action {
        Action::MuteToggle => keys::SHORTCUT_MUTE_TOGGLE,
        Action::MuteOn => keys::SHORTCUT_MUTE_ON,
        Action::MuteOff => keys::SHORTCUT_MUTE_OFF,
        Action::BypassToggle => keys::SHORTCUT_BYPASS_TOGGLE,
        Action::BypassOn => keys::SHORTCUT_BYPASS_ON,
        Action::BypassOff => keys::SHORTCUT_BYPASS_OFF,
        Action::GainUp => keys::SHORTCUT_GAIN_UP,
        Action::GainDown => keys::SHORTCUT_GAIN_DOWN,
        Action::NoiseToggle => keys::SHORTCUT_NOISE,
        Action::Preset(name) => {
            return core_with(lang, keys::SHORTCUT_PRESET, &[("name", name)]);
        }
    };
    core(lang, key).to_owned()
}

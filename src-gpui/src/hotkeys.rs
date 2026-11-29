//! 設定＞ホットキー：グローバルショートカットを画面で替える（#986）。
//! 「変更」を押すと、その行がキーを待つ。待つ間は登録を外し、押したキーが窓に届くようにする。
//! 押したキーは `shortcuts::shortcut` と `shortcuts::assign` で確かめ、通れば保存して登録し直す。Esc とフォーカスが外れたら取り消す。

use std::rc::Rc;

use auralyn_ui_model::shortcuts::{self, Action, Pressed, Refusal};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Disableable as _, Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::color;
use crate::desktop::Desktop;
use crate::i18n::{core, core_with, keys, Lang};
use crate::part::card;

pub enum Edit {
    Capture(Action),
    Cancel,
    Pressed(Keystroke),
    Clear(Action),
}

pub type OnEdit = Rc<dyn Fn(Edit, &mut Window, &mut App)>;

/// 結果の1行。`warning` は断った・登録できなかったとき。
struct Message {
    text: String,
    warning: bool,
}

pub struct Hotkeys {
    /// キーを待っている操作。
    capturing: Option<Action>,
    /// キーを受ける場所（カード全体）。待つ間はここへフォーカスを移す。
    pub focus: FocusHandle,
    message: Option<Message>,
}

impl Hotkeys {
    pub fn new(focus: FocusHandle) -> Self {
        Self {
            capturing: None,
            focus,
            message: None,
        }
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
                let Some(action) = self.capturing else {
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
                    shortcuts::assign(&desktop.bindings(), action, Some(shortcut))
                }) {
                    Ok(bindings) => {
                        // 先に止めを解く。止めたままだと登録の結果が分からない。
                        self.capturing = None;
                        desktop.set_paused(false);
                        self.apply(desktop, bindings, action, lang);
                    }
                    // 修飾キーだけのあいだは、案内のまま待つ。
                    Err(Refusal::Incomplete) => {}
                    Err(refusal) => {
                        self.message = Some(Message {
                            text: refusal_text(lang, refusal),
                            warning: true,
                        })
                    }
                }
            }
            Edit::Clear(action) => {
                self.cancel(desktop);
                if let Ok(bindings) = shortcuts::assign(&desktop.bindings(), action, None) {
                    self.apply(desktop, bindings, action, lang);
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
    ) {
        let name = core(lang, action_label(action));
        self.message = Some(match desktop.apply(bindings) {
            Err(error) => Message {
                text: format!("{}: {error}", core(lang, keys::HOTKEY_SAVE_FAILED)),
                warning: true,
            },
            Ok(()) => match desktop
                .shortcuts
                .iter()
                .find(|s| s.binding.action == action)
            {
                None => Message {
                    text: core_with(lang, keys::HOTKEY_REMOVED, &[("action", &name)]),
                    warning: false,
                },
                Some(saved) => {
                    let keys_label = shortcuts::label(&saved.binding.shortcut);
                    match &saved.error {
                        Some(error) => Message {
                            text: format!(
                                "{keys_label}: {}: {error}",
                                core(lang, keys::UNAVAILABLE)
                            ),
                            warning: true,
                        },
                        None => Message {
                            text: core_with(
                                lang,
                                keys::HOTKEY_SET,
                                &[("action", &name), ("keys", &keys_label)],
                            ),
                            warning: false,
                        },
                    }
                }
            },
        });
    }

    /// 操作ごとに1行（名前・いまのキー・変更・外す）と、結果の1行（場所は常に取る）。
    /// `error` は保存を読めなかった理由（このときは1つも登録していない）。
    pub fn render(&self, lang: Lang, desktop: &Desktop, on: OnEdit) -> impl IntoElement {
        let error = desktop.shortcuts_error.as_deref();
        let status = match (&self.message, self.capturing) {
            (Some(message), _) => Some((message.text.clone(), message.warning)),
            (None, Some(_)) => Some((core(lang, keys::HOTKEY_HINT).to_owned(), false)),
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
                this.child(div().text_sm().text_color(color::warning()).child(format!(
                    "{}: {error}",
                    core(lang, keys::SHORTCUTS_UNREADABLE)
                )))
            })
            .children(Action::ALL.into_iter().map(|action| {
                let saved = desktop
                    .shortcuts
                    .iter()
                    .find(|s| s.binding.action == action);
                self.row(lang, action, saved, on.clone())
            }))
            .child(div().h(px(20.)).truncate().text_sm().when_some(
                status,
                |this, (text, warning)| {
                    this.text_color(if warning {
                        color::warning()
                    } else {
                        color::muted()
                    })
                    .child(text)
                },
            ));
        card(core(lang, keys::SETTINGS_SHORTCUTS), div(), body).icon(IconName::Keyboard)
    }

    fn row(
        &self,
        lang: Lang,
        action: Action,
        saved: Option<&crate::desktop::Registered>,
        on: OnEdit,
    ) -> impl IntoElement {
        let name = core(lang, action_label(action));
        let waiting = self.capturing == Some(action);
        let failed = saved.and_then(|s| s.error.clone());
        div()
            .flex()
            .items_center()
            .gap_2()
            .min_h(px(32.))
            .text_sm()
            .child(div().flex_1().min_w_0().child(name))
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
                        let text = format!("{}: {failed}", core(lang, keys::UNAVAILABLE));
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
                        move |_, window, cx| {
                            on(
                                if waiting {
                                    Edit::Cancel
                                } else {
                                    Edit::Capture(action)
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
                .on_click(move |_, window, cx| on(Edit::Clear(action), window, cx))
            })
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
            &[("action", &core(lang, action_label(other)))],
        ),
    }
}

pub fn action_label(action: Action) -> &'static str {
    match action {
        Action::MuteToggle => keys::SHORTCUT_MUTE_TOGGLE,
        Action::MuteOn => keys::SHORTCUT_MUTE_ON,
        Action::MuteOff => keys::SHORTCUT_MUTE_OFF,
        Action::BypassToggle => keys::SHORTCUT_BYPASS_TOGGLE,
        Action::BypassOn => keys::SHORTCUT_BYPASS_ON,
        Action::BypassOff => keys::SHORTCUT_BYPASS_OFF,
        Action::GainUp => keys::SHORTCUT_GAIN_UP,
        Action::GainDown => keys::SHORTCUT_GAIN_DOWN,
        Action::SingingOn => keys::SHORTCUT_SINGING,
        Action::TalkOn => keys::SHORTCUT_TALK,
        Action::NoiseToggle => keys::SHORTCUT_NOISE,
    }
}

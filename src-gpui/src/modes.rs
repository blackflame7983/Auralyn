//! プリセットの切り替えの様子（切り替え中・失敗・復旧）と、操作ロック、上の帯の札。
//! 歌・雑談は役目を持つプリセット。プリセットの一覧と操作は `presets.rs`。判断の規則は `auralyn-ui-model` の `live_modes`。

use auralyn_ui_model::live_modes::{self, LiveModes};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::Button;
use gpui_kit::component::{Disableable as _, Selectable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::color;
use crate::engine::{Command, ModeAction};
use crate::i18n::{core, core_with, keys, Lang};
use crate::part::{note, OnCommand};

#[derive(Default)]
pub struct ModesPanel {
    /// 最後に読めた状態。読めなかったときも消さない（上の帯の札やロックの表示が点滅しないように）。
    state: Option<LiveModes>,
    /// 最後の読み込みが失敗した理由。次に読めたら消す。
    read_error: Option<String>,
    /// 直前の操作が断られた理由。
    failed: Option<String>,
}

impl ModesPanel {
    /// 状態を入れ替える。`true` なら音づくりを読み直す（`live_modes::reload_after`）。
    pub fn set(&mut self, state: Result<LiveModes, String>) -> bool {
        let state = match state {
            Ok(state) => state,
            Err(error) => {
                self.read_error = Some(error);
                return false;
            }
        };
        self.read_error = None;
        let reload = live_modes::reload_after(self.state.as_ref(), &state);
        self.state = Some(state);
        reload
    }

    /// 定期的に読み直すか。まだ読めていなければ読めるまで。
    pub fn polls(&self) -> bool {
        self.state.as_ref().is_none_or(LiveModes::polls)
    }

    /// 操作ロック中（最後に読んだ状態で）。
    pub fn armed(&self) -> bool {
        self.state.as_ref().is_some_and(|m| m.armed)
    }

    /// かかっているプリセット（かけ終わったときだけ）。
    pub fn current(&self) -> Option<&str> {
        self.state.as_ref().and_then(LiveModes::current_preset)
    }

    /// 上の帯に出す札：かかっている（切り替え中なら切り替え先の）プリセットと、操作ロック中か。停止中もロックは出す。
    pub fn badges(&self, lang: Lang) -> Vec<SharedString> {
        let Some(modes) = self.state.as_ref() else {
            return Vec::new();
        };
        let preset = modes.preset.clone().and_then(|name| {
            if modes.switching() {
                Some(core_with(lang, keys::MODES_SWITCHING, &[("mode", &name)]))
            } else {
                modes.current_preset().map(str::to_owned)
            }
        });
        let lock = modes
            .armed
            .then(|| core(lang, keys::MODES_PROTECTING).to_string());
        preset
            .into_iter()
            .chain(lock)
            .map(SharedString::from)
            .collect()
    }

    /// 変える操作の結果。
    pub fn done(&mut self, result: Result<(), String>) {
        self.failed = result.err();
    }

    /// プリセットの区画の上に出す、切り替えの様子・失敗・復旧。何も無ければ高さを取らない。
    pub fn render_status(&self, lang: Lang, send: OnCommand) -> Div {
        let body = div().flex().flex_col().gap_2();
        let body = match &self.read_error {
            Some(error) => body
                .child(warning(format!(
                    "{} {error}",
                    core(lang, keys::MODES_STATE_FAILED)
                )))
                .child(refresh(lang, send.clone())),
            None => body,
        };
        let Some(modes) = &self.state else {
            return body;
        };
        let status = if modes.switching() {
            modes
                .preset
                .as_ref()
                .map(|name| core_with(lang, keys::MODES_SWITCHING, &[("mode", name)]))
        } else if modes.phase == "partial" {
            Some(core(lang, keys::MODES_PARTIAL).to_owned())
        } else {
            None
        };
        body.when_some(status, |this, status| this.child(note(status)))
            .when_some(modes.transaction.as_ref(), |this, transaction| {
                this.child(warning(core(
                    lang,
                    if transaction.busy() {
                        keys::MODES_TRANSACTION_RUNNING
                    } else {
                        keys::MODES_TRANSACTION_FAILED
                    },
                )))
                .when_some(transaction.error.clone(), |this, error| {
                    this.child(note(error))
                })
            })
            .when(modes.recoverable(), |this| {
                let send = send.clone();
                this.child(
                    div().child(
                        Button::new("mode-recover")
                            .label(core(lang, keys::MODES_RECOVER))
                            .outline()
                            .on_click(move |_, _, cx| {
                                send(Command::Modes(ModeAction::Recover), cx)
                            }),
                    ),
                )
            })
            .when_some(modes.error.clone(), |this, error| {
                this.child(warning(error))
            })
            .when_some(self.failed.clone(), |this, error| {
                this.child(warning(format!(
                    "{} {error}",
                    core(lang, keys::MODES_FAILED)
                )))
                .child(refresh(lang, send.clone()))
            })
    }

    /// 右の列に置く操作ロック。どの画面からでも1手でロック・解除できる。状態をまだ読めていなければ出さない。
    pub fn render_lock(&self, lang: Lang, send: OnCommand) -> Option<impl IntoElement> {
        self.state.as_ref().map(|modes| protect(modes, lang, send))
    }
}

/// 操作ロック。ロック中は機器や VST の構成を変えられない（停止・緊急ミュートは使える）。説明はツールチップに出す。
fn protect(modes: &LiveModes, lang: Lang, send: OnCommand) -> impl IntoElement {
    let armed = modes.armed;
    let hint = core(
        lang,
        if armed {
            keys::MODES_UNLOCK_HINT
        } else if modes.running {
            keys::MODES_PROTECT_HINT
        } else {
            keys::MODES_PROTECT_NEEDS_AUDIO
        },
    );
    let usable = modes.can_protect();
    let button = Button::new("mode-protect")
        .label(core(
            lang,
            if armed {
                keys::MODES_PROTECTING
            } else {
                keys::MODES_PROTECT
            },
        ))
        .icon(if armed {
            IconName::Lock
        } else {
            IconName::LockOpen
        })
        .outline()
        .w_full()
        .selected(armed)
        .disabled(!usable)
        .tooltip(hint)
        .on_click(move |_, _, cx| send(Command::Modes(ModeAction::Protect(!armed)), cx));
    // 押せないときはフォーカスが届かずツールチップも読めないので、理由を文で残す。
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(button)
        .when(!usable, |this| {
            this.child(div().text_xs().text_color(color::muted()).child(hint))
        })
}

fn refresh(lang: Lang, send: OnCommand) -> impl IntoElement {
    div().child(
        Button::new("mode-refresh")
            .label(core(lang, keys::MODES_REFRESH))
            .outline()
            .small()
            .on_click(move |_, _, cx| send(Command::Modes(ModeAction::Read), cx)),
    )
}

fn warning(text: impl Into<SharedString>) -> impl IntoElement {
    div()
        .text_sm()
        .text_color(color::warning())
        .child(text.into())
}

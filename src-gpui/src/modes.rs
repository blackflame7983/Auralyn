//! プリセットの切り替えの様子（切り替え中・失敗・復旧）と、操作ロック、上の帯の札。
//! 歌・雑談は役目を持つプリセット。プリセットの一覧と操作は `presets.rs`。判断の規則は `auralyn-ui-model` の `live_modes`。

use auralyn_ui_model::live_modes::{self, LiveModes};
use gpui_kit::assets::IconName;
use gpui_kit::component::{Disableable as _, Selectable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::color;
use crate::control::Button;
use crate::engine::{Command, ModeAction};
use crate::i18n::{core, core_with, keys, Lang};
use crate::part::{failed, note, OnCommand};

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

    /// 最後に読めた状態（上の帯のプリセットの札に使う）。
    pub fn state(&self) -> Option<&LiveModes> {
        self.state.as_ref()
    }

    /// 上の帯に出す札：操作ロック中か。停止中もロックは出す（プリセットの札は `shell::PresetChip`）。
    pub fn badges(&self, lang: Lang) -> Vec<SharedString> {
        self.state
            .as_ref()
            .filter(|modes| modes.armed)
            .map(|_| SharedString::from(core(lang, keys::MODES_PROTECTING)))
            .into_iter()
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
                .child(failed(
                    "modes-read-failed",
                    lang,
                    core(lang, keys::MODES_STATE_FAILED),
                    Some(error),
                ))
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
                .map(|name| switching_label(lang, name))
        } else if modes.phase == "partial" {
            Some(core(lang, keys::MODES_PARTIAL).to_owned())
        } else {
            None
        };
        body.when_some(status, |this, status| this.child(note(status)))
            .when_some(modes.transaction.as_ref(), |this, transaction| {
                let key = if transaction.busy() {
                    keys::MODES_TRANSACTION_RUNNING
                } else {
                    keys::MODES_TRANSACTION_FAILED
                };
                this.child(failed(
                    "modes-transaction",
                    lang,
                    core(lang, key),
                    transaction.error.as_deref(),
                ))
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
            .when_some(modes.error.as_deref(), |this, raw| {
                this.child(failed(
                    "modes-saved-failed",
                    lang,
                    core(lang, keys::MODES_STATE_FAILED),
                    Some(raw),
                ))
            })
            .when_some(self.failed.as_deref(), |this, raw| {
                this.child(failed(
                    "modes-failed",
                    lang,
                    core(lang, keys::MODES_FAILED),
                    Some(raw),
                ))
                .child(refresh(lang, send.clone()))
            })
    }

    /// 右の列に置く操作ロック。どの画面からでも1手でロック・解除できる。状態をまだ読めていなければ出さない。
    pub fn render_lock(&self, lang: Lang, send: OnCommand) -> Option<impl IntoElement> {
        self.state.as_ref().map(|modes| protect(modes, lang, send))
    }
}

/// 切り替え中の文言。「直前に戻す」の退避は内部の名前なので、名前の代わりに戻していることを伝える。
pub fn switching_label(lang: Lang, name: &str) -> String {
    if name == auralyn_ui_model::profile::BACKUP_NAME {
        return core(lang, keys::MUSIC_PRESET_RESTORING).to_owned();
    }
    core_with(lang, keys::MODES_SWITCHING, &[("mode", &name)])
}

/// 操作ロックの下の文の1行の高さ。
const NOTE_LINE: f32 = 16.;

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
        // 名前は固定し、状態は選択の見た目・錠の絵・読み上げ・下の行で示す（DESIGN 3.1）。
        .label(core(lang, keys::MODES_PROTECT))
        .icon(if armed {
            IconName::Lock
        } else {
            IconName::LockOpen
        })
        .outline()
        .w_full()
        .selected(armed)
        .toggled(armed)
        .disabled(!usable)
        .tooltip(hint)
        .on_click(move |_, _, cx| send(Command::Modes(ModeAction::Protect(!armed)), cx));
    // 押せないときはフォーカスが届かずツールチップも読めないので、理由を文で残す。
    let below = if armed {
        Some(core(lang, keys::MODES_PROTECTING))
    } else {
        (!usable).then_some(hint)
    };
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(button)
        // 文が無いときも1行ぶん空けておき、ロックのたびに下のボタンを動かさない（DESIGN 2.7）。
        .child(
            div()
                .min_h(px(NOTE_LINE))
                .line_height(px(NOTE_LINE))
                .text_xs()
                .text_color(color::muted())
                .children(below),
        )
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

//! ホームの「配信音を仕上げる VST」：声とオケを混ぜた後の配信音だけに掛ける、声用とは別の並び。
//! 規則は `auralyn-ui-model` の `post_mix`、エンジン側は `engine/post_mix.rs`。並びの部品は VST の画面（`vst.rs`）と同じ。
//! 追加・削除・並べ替え・有効の切り替えは音声を止めてから。ON/OFF・ミュート・音量・編集は動かしたままできる。
//! 並びと VST の中の設定は「保存」で保存する（起動し直したあとは「保存した VST を復元」で読み込む）。
//! 保存が読めないときは「保存設定を復旧する」で、今の保存を脇へ保管して無効にする。

use auralyn_ui_model::post_mix::PostMix;
use auralyn_ui_model::rack::Candidate;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{ButtonVariant, ButtonVariants as _};
use gpui_kit::component::{Disableable as _, Sizable as _, WindowExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::color;
use crate::control::{Button, Switch};
use crate::engine::{Command, PostAction, Slot, Witness};
use crate::i18n::{core, keys, Lang};
use crate::part::{card, note, unread, Card, Fold, OnCommand};
use crate::vst::{self, Catalog, Gains, Look, Ops};

const OPS: Ops = Ops {
    prefix: "post",
    enable: |id, enabled| Command::PostMix(PostAction::Enabled { id, enabled }, None),
    place: |id, to| Command::PostMix(PostAction::Move { id, to }, None),
    edit: |id| Command::PostMix(PostAction::Editor(id), None),
    remove: |id| Command::PostMix(PostAction::Remove(id), None),
    mute: |id, muted| Command::PostMix(PostAction::Muted { id, muted }, None),
    gain: |id, gain| Command::PostMix(PostAction::Gain { id, gain }, None),
    preview_gain: |id, gain| Command::PostMix(PostAction::PreviewGain { id, gain }, None),
};

pub struct PostMixPanel {
    /// 最後に読めた状態。`None` はまだ読めていない。
    post: Option<PostMix>,
    rack: Vec<Slot>,
    /// 最後に読めなかった理由（次に読めたら消す）。
    read_failed: Option<String>,
    /// 最後の操作が断られた理由（次の操作が通るまで残す）。
    failed: Option<String>,
    gains: Gains,
    catalog: Catalog,
    /// 普段は畳んでおき、配信 VST を有効にしたら開く。
    fold: Fold,
    /// 「状態を更新」のフォーカス。読めるとボタンが消えるので、見出しへ移す。
    reread_focus: FocusHandle,
}

impl PostMixPanel {
    pub fn new<V: 'static>(window: &mut Window, cx: &mut Context<V>) -> Self {
        Self {
            post: None,
            rack: Vec::new(),
            read_failed: None,
            failed: None,
            gains: Gains::default(),
            catalog: Catalog::new(window, cx),
            fold: Fold::default(),
            reread_focus: cx.focus_handle(),
        }
    }

    /// 読めた状態・読めなかった理由。`send` は音量のスライダーを離したときの送り先。
    pub fn set<V: 'static>(
        &mut self,
        result: Result<(PostMix, Vec<Slot>), String>,
        window: &mut Window,
        cx: &mut Context<V>,
        send: fn(&mut V, Command),
    ) {
        match result {
            Ok((post, rack)) => {
                self.read_failed = None;
                if self.reread_focus.is_focused(window) {
                    self.fold.focus_head(window, cx);
                }
                self.gains.sync(&rack, OPS, window, cx, send);
                if post.enabled && !self.post.as_ref().is_some_and(|p| p.enabled) {
                    self.fold.set(true);
                }
                self.post = Some(post);
                self.rack = rack;
            }
            Err(message) => self.read_failed = Some(message),
        }
    }

    /// 最後に読んだ世代（変える操作に付ける）。まだ読めていなければ `None`。
    pub fn seen(&self) -> Option<Witness> {
        self.post.as_ref().map(|post| post.seen.clone())
    }

    /// 配信音に掛けていて、音を消している VST がある。
    pub fn silenced(&self) -> bool {
        self.post.as_ref().is_some_and(|post| post.enabled) && self.rack.iter().any(Slot::silenced)
    }

    /// 畳んでいたカードを開く（帯の「VSTミュート中」から来たとき）。
    pub fn unfold(&self) {
        self.fold.set(true);
    }

    /// 変える操作の結果。
    pub fn done(&mut self, result: Result<(), String>) {
        self.failed = result.err();
    }

    pub fn set_catalog(
        &mut self,
        candidates: &[Candidate],
        favorites: &[String],
        window: &mut Window,
        cx: &mut App,
    ) {
        self.catalog.fill(candidates, favorites, window, cx);
    }

    /// `mix_active` はオケを適用中（`None` は確かめられていない。理由は配信ミックスに出ている）、`audio_running` は音声が止まっていない、`scanning` は VST の候補を探している。
    pub fn render(
        &self,
        lang: Lang,
        mix_active: Option<bool>,
        audio_running: bool,
        scanning: bool,
        cx: &App,
        send: OnCommand,
    ) -> impl IntoElement {
        let warnings = [
            ("post-read-failed", keys::FAILED_READ, &self.read_failed),
            ("post-failed", keys::ACTION_FAILED, &self.failed),
        ]
        .into_iter()
        .filter_map(|(id, key, raw)| {
            let raw = raw.as_deref()?;
            Some(crate::part::failed(id, lang, core(lang, key), Some(raw)))
        });
        let Some(post) = self.post.as_ref() else {
            let retry = Button::new("post-reread")
                .label(core(lang, keys::MODES_REFRESH))
                .outline()
                .track_focus(&self.reread_focus)
                .on_click(move |_, _, cx| send(Command::PostMix(PostAction::Read, None), cx));
            return card(
                core(lang, keys::POST_TITLE),
                div(),
                unread("post-unread", lang, self.read_failed.clone(), retry),
            )
            .icon(IconName::SlidersHorizontal)
            .hint(lang, core(lang, keys::POST_SCOPE))
            .into_any_element();
        };
        let block = post.enable_block(mix_active == Some(true), audio_running);
        // 保存・読み直し・復元は並び全体を扱うので、動かしている途中のつまみを先に離したことにする（`part::finish_moving`）。
        // その確定は `Release` の購読が送り、購読は今の処理のあとで呼ばれるので、こちらも `defer` でその後ろに並べる
        // （保存が確定より先に届くと、離していない値を保存し、そのあとに確定が来る）。
        let action = |id: &'static str, label: &'static str, action: PostAction, disabled: bool| {
            let send = send.clone();
            Button::new(id)
                .label(core(lang, label))
                .outline()
                .small()
                .disabled(disabled)
                .on_click(move |_, window, cx| {
                    crate::part::finish_moving(window, cx);
                    let (send, action) = (send.clone(), action.clone());
                    cx.defer(move |cx| send(Command::PostMix(action, None), cx));
                })
        };
        let chosen = self.catalog.chosen(cx);
        let saved = if post.saved.is_empty() {
            core(lang, keys::POST_NONE).to_owned()
        } else {
            post.saved.join(", ")
        };
        Card::new(
            core(lang, keys::POST_TITLE),
            div()
                .flex()
                .flex_col()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .gap_3()
                        .text_sm()
                        .child(
                            div()
                                .text_color(color::muted())
                                .child(core(lang, keys::POST_SAVED)),
                        )
                        .child(div().min_w_0().child(saved)),
                )
                .children(warnings)
                .when(post.failed || post.error.is_some(), |this| {
                    this.child(crate::part::failed(
                        "post-error",
                        lang,
                        core(lang, keys::POST_ERROR),
                        post.error.as_deref(),
                    ))
                })
                // 保存が読めないと、読み直しも保存もできない。今の保存を脇へ保管して無効にする。
                .when(post.error.is_some(), |this| {
                    let send = send.clone();
                    this.child(
                        div().child(
                            Button::new("post-reset")
                                .label(core(lang, keys::POST_RECOVERY))
                                .danger()
                                .small()
                                .disabled(audio_running)
                                .on_click(move |_, window, cx| {
                                    confirm_reset(lang, send.clone(), window, cx)
                                }),
                        ),
                    )
                })
                .when(!post.restored, |this| {
                    this.child(note(core(lang, keys::POST_RESTORE_NEEDED)))
                        .child(div().child(action(
                            "post-restore",
                            keys::POST_RESTORE,
                            PostAction::Restore,
                            audio_running,
                        )))
                })
                .when(audio_running, |this| {
                    this.child(note(core(lang, keys::POST_STOP)))
                })
                .child({
                    let send = send.clone();
                    let enabled = post.enabled;
                    Switch::new("post-enabled")
                        .checked(enabled)
                        .label(core(lang, keys::POST_ENABLED))
                        .disabled(audio_running || (!enabled && block.is_some()))
                        .on_click(move |checked, _, cx| {
                            send(Command::PostMix(PostAction::Enable(*checked), None), cx)
                        })
                })
                .when(mix_active == Some(false) && !post.enabled, |this| {
                    this.child(note(core(lang, keys::POST_NEEDS_MIX)))
                })
                .child(
                    self.catalog
                        .row()
                        .child(self.catalog.picker(
                            core(lang, keys::POST_CHOOSE),
                            core(lang, keys::POST_CHOOSE),
                            scanning || audio_running,
                        ))
                        .child({
                            let send = send.clone();
                            Button::new("post-add")
                                .label(core(lang, keys::POST_ADD))
                                .primary()
                                .small()
                                .disabled(scanning || audio_running || chosen.is_none())
                                .on_click(self.catalog.on_add(move |candidate, cx| {
                                    send(Command::PostMix(PostAction::Add(candidate), None), cx)
                                }))
                        })
                        .child({
                            let send = send.clone();
                            Button::new("post-scan")
                                .label(core(lang, keys::POST_SCAN))
                                .outline()
                                .small()
                                .loading(scanning)
                                .disabled(scanning || audio_running)
                                .on_click(move |_, _, cx| send(Command::ScanPlugins, cx))
                        }),
                )
                .when(!self.rack.is_empty(), |this| {
                    let look = Look {
                        ops: OPS,
                        locked: audio_running,
                        lang,
                        favoriting: None,
                    };
                    this.child(vst::list(&self.rack, &self.gains, look, send.clone()))
                })
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(action(
                            "post-save",
                            keys::POST_SAVE,
                            PostAction::Save,
                            !post.restored || post.error.is_some(),
                        ))
                        .child(action(
                            "post-reload",
                            keys::POST_RELOAD,
                            PostAction::Reload,
                            audio_running,
                        )),
                ),
        )
        .icon(IconName::SlidersHorizontal)
        .hint(lang, core(lang, keys::POST_SCOPE))
        // 畳んでいても、掛けているかは見出しの横で分かる。
        .summary(core(
            lang,
            if post.enabled {
                keys::POST_ON
            } else {
                keys::POST_OFF
            },
        ))
        // 失敗の間は畳まない（見えないと気づけない）。
        .fold(
            &self.fold,
            self.read_failed.is_some()
                || self.failed.is_some()
                || post.failed
                || post.error.is_some(),
        )
        .into_any_element()
    }
}

/// 復旧の前に確かめる（今の保存は脇へ保管されるが、配信 VST は無効になる）。
fn confirm_reset(lang: Lang, send: OnCommand, window: &mut Window, cx: &mut App) {
    window.open_alert_dialog(cx, move |alert, _, _| {
        let send = send.clone();
        alert
            .title(core(lang, keys::POST_RECOVERY))
            .description(core(lang, keys::POST_RECOVERY_HELP))
            .ok_text(core(lang, keys::POST_RESET))
            .ok_variant(ButtonVariant::Danger)
            .cancel_text(core(lang, keys::CANCEL))
            .show_cancel(true)
            .on_ok(move |_, _, cx| {
                send(Command::PostMix(PostAction::Reset, None), cx);
                true
            })
    });
}

//! 起動の外側の画面。使い道（音楽・声）が分かればそのまま開き、旧版の設定の行き先が分からないとき・開けないときは選んでもらう。

use std::path::PathBuf;

use auralyn_ui_model::connect::Purpose;
use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::control::Button;
use crate::i18n::{core, keys, Lang};
use crate::{color, desktop, engine, view, window_file, workspace};

pub struct Launch {
    root: PathBuf,
    lang: Lang,
    view: Option<Entity<view::MainView>>,
    /// 旧版の設定をどちらへ引き継ぐかを尋ねる。
    ask: bool,
    error: Option<String>,
    /// 開くのに失敗した使い道。再試行で使う。
    failed: Option<Purpose>,
}

impl Launch {
    pub fn new(lang: Lang, root: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        desktop::set_dark_title(window, color::theme() != auralyn_core::design::Theme::Light);
        let mut this = Self {
            root,
            lang,
            view: None,
            ask: false,
            error: None,
            failed: None,
        };
        // 窓の置き方は動くたびに控え、終わり方によらず終了の直前に書く（窓はそのとき先に閉じていることがある）。
        let place = window_file::Tracker::default();
        let (moved, dir) = (place.clone(), this.root.clone());
        cx.observe_window_bounds(window, move |_, window, cx| moved.note(window, cx))
            .detach();
        // 別の画面へ移ったことは、位置の知らせより後に届く。画面が決まってからもう一度控える。
        let changed = place.clone();
        cx.observe_window_display(window, move |_, window, cx| changed.note(window, cx))
            .detach();
        this.auto(window, cx);
        // 終了の知らせは登録した順に呼ばれる。VST などの設定の保存（`open`）を待たせないよう、窓の置き方は後に書く。
        App::on_app_quit(cx, move |_| {
            place.save(&dir);
            async {}
        })
        .detach();
        this
    }

    fn auto(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match workspace::initial(&self.root) {
            Ok(Some(purpose)) => self.open(purpose, window, cx),
            Ok(None) => {
                self.ask = true;
                self.error = None;
            }
            Err(error) => self.fail(None, &error),
        }
    }

    fn open(&mut self, purpose: Purpose, window: &mut Window, cx: &mut Context<Self>) {
        let engine = match engine::Engine::start(self.root.clone(), purpose) {
            Ok(engine) => engine,
            Err(error) => return self.fail(Some(purpose), &error),
        };
        let (lang, root) = (self.lang, self.root.clone());
        let view = cx.new(|cx| view::MainView::new(engine, lang, root, window, cx));
        view::MainView::handle_keys(&view, cx);
        // 保存は終わり方（トレイの「Auralyn を終了」・窓を閉じる・Windows のサインアウトやシャットダウン）によらず、終了の直前に1回だけ行う。
        // 窓を閉じるとこの画面は先に破棄されるので、アプリ側が画面を持つ。
        let saved = view.clone();
        App::on_app_quit(cx, move |cx| {
            saved.read(cx).save_before_quit();
            async {}
        })
        .detach();
        self.view = Some(view);
    }

    fn retry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.failed {
            Some(purpose) => self.open(purpose, window, cx),
            None => self.auto(window, cx),
        }
    }

    /// 壊れた保存だけを `.bad` へ退けて、もう一度開く。利用者がボタンを押したときだけ呼ぶ。
    /// 音量の保存を退けたときは、既定の 100%・ミュート解除で始まらないようミュート状態で開く。
    fn quarantine(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match engine::Workspace::quarantine_broken(&self.root, self.failed) {
            Ok(moved) => {
                if let Err(error) =
                    engine::Workspace::mute_after_levels_quarantine(&self.root, self.failed, &moved)
                {
                    return self.fail(self.failed, &error);
                }
                for path in moved {
                    log::warn!("壊れた保存を退けました: {}", path.display());
                }
                self.retry(window, cx);
            }
            Err(error) => self.fail(self.failed, &error),
        }
    }

    fn fail(&mut self, purpose: Option<Purpose>, error: &anyhow::Error) {
        log::error!("設定を開けません: {error:#}");
        self.error = Some(format!("{error:#}"));
        self.failed = purpose;
    }

    fn choice(
        &self,
        id: &'static str,
        label: &'static str,
        purpose: Purpose,
        cx: &mut Context<Self>,
    ) -> Button {
        Button::new(id)
            .label(core(self.lang, label))
            .primary()
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open(purpose, window, cx);
                cx.notify();
            }))
    }
}

impl Render for Launch {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(view) = &self.view {
            return view.clone().into_any_element();
        }
        let lang = self.lang;
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_4()
            .p_8()
            .bg(color::background())
            .text_color(color::foreground())
            .when(self.ask, |this| {
                this.child(core(lang, keys::WORKSPACE_IMPORT))
            })
            .when_some(self.error.clone(), |this, error| {
                this.child(crate::part::failed(
                    "launch-failed",
                    lang,
                    core(lang, keys::WORKSPACE_ERROR),
                    Some(&error),
                ))
            })
            .child(
                div()
                    .flex()
                    .gap_3()
                    .child(self.choice("launch-music", keys::PURPOSE_MUSIC, Purpose::Music, cx))
                    .child(self.choice("launch-voice", keys::PURPOSE_VOICE, Purpose::Voice, cx)),
            )
            .when(self.error.is_some(), |this| {
                this.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .justify_center()
                        .gap_3()
                        .child(
                            Button::new("launch-retry")
                                .label(core(lang, keys::WORKSPACE_RETRY))
                                .outline()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.retry(window, cx);
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("launch-quarantine")
                                .label(core(lang, keys::WORKSPACE_QUARANTINE))
                                .outline()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.quarantine(window, cx);
                                    cx.notify();
                                })),
                        ),
                )
            })
            .into_any_element()
    }
}

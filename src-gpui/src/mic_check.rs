//! セットアップの「マイクを確認」（#351）。判定は `auralyn-ui-model` の `mic_check`、マイクを開くのは `vst_host_lib::mic_check`。

use std::time::Instant;

use auralyn_ui_model::connect::Device;
use auralyn_ui_model::meter::{self, Meter};
use auralyn_ui_model::mic_check::{Check, Outcome, Stage};
use gpui_kit::component::Disableable as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use vst_host_lib::mic_check::{MicCheck, Reading};

use crate::color;
use crate::control::Button;
use crate::i18n::{core, keys, Lang};
use crate::part::{failed, note};

struct Session {
    device: Device,
    /// 終わったら `None`（マイクは閉じている）。
    open: Option<MicCheck>,
    check: Check,
    stage: Stage,
    meter: Meter,
    error: String,
}

impl Session {
    fn start(device: Device, now: Instant) -> Self {
        let mut check = Check::new(now);
        let (open, error) = match MicCheck::start(&device.name, device.id.as_deref()) {
            Ok(open) => (Some(open), String::new()),
            Err(error) => {
                check.fail();
                (None, error.to_string())
            }
        };
        let stage = check.stage(now);
        let mut meter = Meter::stopped(now);
        meter.start();
        Self {
            device,
            open,
            check,
            stage,
            meter,
            error,
        }
    }

    fn tick(&mut self, now: Instant) -> bool {
        let Some(open) = &mut self.open else {
            return false;
        };
        for reading in open.poll() {
            match reading {
                Reading::Level { peak, rms } => {
                    self.check.level(rms, now);
                    self.meter.receive([peak; 2], now);
                }
                Reading::Failed(error) => {
                    log::warn!("マイクを確認できません: {error}");
                    self.error = error;
                    self.check.fail();
                }
            }
        }
        let moved = self.meter.tick(now);
        let stage = self.check.stage(now);
        if matches!(stage, Stage::Done(_)) {
            self.open = None;
        }
        std::mem::replace(&mut self.stage, stage) != stage || moved
    }
}

/// 同じマイクか。一覧を読み直すと変わりうる項目（既定の印・周波数など）は見ない。
fn same(a: &Device, b: &Device) -> bool {
    match (&a.id, &b.id) {
        (Some(a), Some(b)) => a == b,
        _ => a.name == b.name,
    }
}

#[derive(Default)]
pub struct MicPanel(Option<Session>);

impl MicPanel {
    /// ボタン：動いていれば止め、止まっていれば選んでいるマイクで始める。
    pub fn press(&mut self, selected: Option<Device>, now: Instant) {
        let running = self.0.take().is_some_and(|session| session.open.is_some());
        if !running {
            self.0 = selected.map(|device| Session::start(device, now));
        }
    }

    /// マイクを閉じ、結果も消す。閉じるのは短い時間だけ待つ（音声を始める前にも呼ぶ）。
    pub fn close(&mut self) {
        if let Some(open) = self.0.take().and_then(|session| session.open) {
            open.close();
        }
    }

    /// 描画の周期ごとに進める。確認している間にマイクを替えたら、替えたマイクで始め直す。
    /// 終わったあとに替えたら、前のマイクの結果を消す。変わったら `true`。
    pub fn tick(&mut self, selected: Option<&Device>, now: Instant) -> bool {
        let Some(session) = &mut self.0 else {
            return false;
        };
        if selected.is_some_and(|device| same(device, &session.device)) {
            return session.tick(now);
        }
        let running = session.open.is_some();
        // 次のマイクは、前のマイクが閉じてから開く（`MicCheck` が順番を守る）。
        self.0 = None;
        if running {
            self.0 = selected.map(|device| Session::start(device.clone(), now));
        }
        true
    }

    pub fn active(&self) -> bool {
        self.0.is_some()
    }

    pub fn render(
        &self,
        lang: Lang,
        ready: bool,
        on_press: impl Fn(&mut Window, &mut App) + 'static,
    ) -> impl IntoElement {
        let stage = self.0.as_ref().map(|session| session.stage);
        let running = matches!(stage, Some(Stage::Opening | Stage::Listening { .. }));
        let label = match stage {
            None => keys::MIC_CHECK_START,
            Some(Stage::Done(_)) => keys::MIC_CHECK_AGAIN,
            Some(_) => keys::MIC_CHECK_STOP,
        };
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("setup-mic-check")
                            .label(core(lang, label))
                            .outline()
                            .disabled(!ready)
                            .on_click(move |_, window, cx| on_press(window, cx)),
                    )
                    .map(|this| match &self.0 {
                        Some(session) if running => this.child(bar(&session.meter, lang)),
                        None => this.child(note(core(lang, keys::MIC_CHECK_LEAD))),
                        Some(_) => this,
                    }),
            )
            .when_some(self.0.as_ref(), |this, session| {
                this.child(result(session, lang))
            })
    }
}

fn result(session: &Session, lang: Lang) -> AnyElement {
    let key = match session.stage {
        Stage::Opening => keys::MIC_CHECK_OPENING,
        Stage::Listening { heard: false } => keys::MIC_CHECK_SPEAK,
        Stage::Listening { heard: true } | Stage::Done(Outcome::Heard) => keys::MIC_CHECK_HEARD,
        Stage::Done(Outcome::Weak) => keys::MIC_CHECK_WEAK,
        Stage::Done(Outcome::Silent) => keys::MIC_CHECK_SILENT,
        Stage::Done(Outcome::Failed) => keys::MIC_CHECK_FAILED,
    };
    let text = core(lang, key);
    let tint = match session.stage {
        Stage::Listening { heard: true } | Stage::Done(Outcome::Heard) => color::success(),
        Stage::Opening | Stage::Listening { .. } => color::muted(),
        Stage::Done(_) => {
            return failed("setup-mic-result", lang, text, Some(&session.error)).into_any_element()
        }
    };
    div()
        .id("setup-mic-result-text")
        .role(Role::Status)
        .aria_label(text)
        .text_sm()
        .text_color(tint)
        .child(text)
        .into_any_element()
}

/// 音量のバー。目盛りは右の列のメーターと同じ（−60〜0 dBFS）。
fn bar(reading: &Meter, lang: Lang) -> impl IntoElement {
    let level = meter::position(reading.smoothed());
    div()
        .id("setup-mic-level")
        .role(Role::Meter)
        .aria_label(core(lang, keys::INPUT_LEVEL))
        .aria_min_numeric_value(0.0)
        .aria_max_numeric_value(1.0)
        .aria_numeric_value(level as f64)
        .flex_1()
        .min_w(px(120.))
        .h(px(8.))
        .rounded(px(color::radius("xs")))
        .overflow_hidden()
        .bg(color::well())
        .child(div().h_full().w(relative(level)).bg(color::aurora_fill(1.)))
}

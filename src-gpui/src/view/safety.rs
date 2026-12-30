//! 右の列：緊急ミュート・入力・出力・聴き比べのメーターと操作。

use super::*;
use auralyn_ui_model::meter::OutputRestore;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::Selectable as _;

impl MainView {
    pub(super) fn render_mute(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let lang = self.lang;
        let muted = self.mute.shown();
        // 使い道の切り替え中は解除できない。
        let held = muted && matches!(self.change, Switch::Waiting(_));
        let muted_ring = muted.then(|| BoxShadow {
            color: color::destructive_text(),
            offset: point(px(0.), px(0.)),
            blur_radius: px(0.),
            spread_radius: px(2.),
            inset: false,
        });
        // ミュート中は赤い影が中まで塗り、本文の色の字も主色の枠も埋もれる（#1094）。どちらも地の色で抜く。
        let (text, focus) = if muted {
            (color::emergency_ink(), color::emergency_ink())
        } else {
            (color::foreground(), color::primary())
        };
        crate::control::revealed(div().id("emergency-mute"))
            .role(Role::Button)
            .aria_label(core(lang, keys::EMERGENCY))
            .aria_toggled(if muted { Toggled::True } else { Toggled::False })
            .when(muted, |this| {
                this.aria_description(core(lang, keys::MUTE_ON))
            })
            .focusable()
            .tab_stop(true)
            .flex()
            .flex_col()
            .items_center()
            .gap_0p5()
            .w_full()
            .px_3()
            .py_1p5()
            .rounded_full()
            .border_1()
            .border_color(color::destructive_text())
            .text_sm()
            .font_weight(FontWeight::MEDIUM)
            .text_color(text)
            .when(!held, |this| this.cursor_pointer())
            .map(|this| {
                if muted {
                    this.bg(color::destructive_soft())
                        .shadow(muted_ring.iter().cloned().collect())
                } else {
                    this.bg(color::background())
                        .hover(|style| style.bg(color::destructive_soft()))
                }
            })
            .focus_visible(|style| crate::part::focus_ring(style, focus, muted_ring))
            .on_click(cx.listener(|this, _, _, cx| {
                this.press_emergency();
                cx.notify();
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    // 声はマイクを、音楽は再生音を止める。
                    .child(
                        Icon::new(if self.music {
                            IconName::VolumeX
                        } else {
                            IconName::MicOff
                        })
                        .small(),
                    )
                    .child(core(lang, keys::EMERGENCY)),
            )
            .when(muted, |this| {
                this.child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(core(lang, keys::MUTED_SHORT)),
                )
            })
    }

    fn render_input(&self, cx: &App) -> impl IntoElement {
        let lang = self.lang;
        // 初回はまだ動いている接続がないので、今選んでいる用途に見出しを合わせる。
        let music = if !self.first_run {
            self.music
        } else if self.showing_connect() {
            self.connect.chosen_purpose(cx) == Purpose::Music
        } else {
            self.setup.goal().purpose() == Purpose::Music
        };
        let gain_label = core(
            lang,
            if music {
                keys::SOURCE_VOLUME
            } else {
                keys::MIC_VOLUME
            },
        );
        section()
            .child(heading(core(
                lang,
                if music {
                    keys::SOURCE_HEADING
                } else {
                    keys::MIC
                },
            )))
            .when_some(self.input_name.clone(), |this, name| {
                this.child(device(name))
            })
            .child(meter_bar("input-meter", &self.input, lang))
            .map(|this| {
                if !music {
                    return this.child(volume(&self.input_gain, gain_label, lang));
                }
                // 音楽鑑賞では主に「出力音量」を操作するため、VST 前の入力音量は 100% のあいだ畳み、
                // 100% 以外の値または利用者が開いたときだけスライダーを出す。
                let open = self.input_gain_fold.is_open() || self.input_gain.value(cx) != 100.0;
                this.child(
                    div()
                        .flex()
                        .flex_col()
                        .child(crate::part::disclosure(
                            "source-gain-fold",
                            &self.input_gain_fold,
                            open,
                            gain_label,
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .text_xs()
                                .text_color(color::muted())
                                .child(gain_label)
                                .child(crate::part::percent(self.input_gain.value(cx))),
                            cx,
                        ))
                        .child(crate::part::Unfold::new(
                            "source-gain-body",
                            &self.input_gain_fold,
                            open,
                            rems(0.25),
                            volume(&self.input_gain, gain_label, lang),
                        )),
                )
            })
    }

    /// 出力音量が 0% か（反映できていない 0% は含めない）。
    pub(super) fn output_is_zero(&self, cx: &App) -> bool {
        self.unapplied
            .output_is_zero(self.output_gain.value(cx) <= 0.0)
    }

    /// 「大きすぎ」を、「大きな音を抑える」を開く札にするか。状態の読み直しに失敗している間は、前に読めた OFF で決めない。
    fn offers_peak(&self, cx: &App) -> bool {
        let tag = meter::output_tag(self.mute.shown(), self.output_is_zero(cx), &self.output);
        meter::offers_peak_control(tag, self.sound.peak_reading())
    }

    /// 音が下がって札が消えるとき、札にあったフォーカスを、すぐ下の出力音量へ渡す（次の Tab が先頭から始まらないように）。
    pub(super) fn keep_output_focus(&self, window: &mut Window, cx: &mut App) {
        if self.too_loud_focus.is_focused(window) && !self.offers_peak(cx) {
            self.output_gain.focus_value(window, cx);
        }
    }

    fn render_output(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let lang = self.lang;
        let stopped = self.output.state() == MeterState::Stopped;
        let volume_zero = self.output_is_zero(cx);
        let tag = meter::output_tag(self.mute.shown(), volume_zero, &self.output);
        let offers_peak = self.offers_peak(cx);
        // 札の字と、ツールチップ・読み上げの文。札の字は読み上げの文に含める。
        let restore = meter::output_restore(self.mute.shown(), volume_zero).map(|restore| {
            let (label, hint) = match restore {
                // 反映できていない音量は、解除したときにどの大きさで鳴るか分からない。
                OutputRestore::Unmute if self.unapplied.output() => {
                    (keys::UNMUTE, keys::UNMUTE_UNAPPLIED)
                }
                OutputRestore::Unmute => (keys::UNMUTE, keys::UNMUTE),
                OutputRestore::UnmuteKeepingZero => (keys::UNMUTE, keys::UNMUTE_KEEPS_ZERO),
                OutputRestore::ResetVolume => (keys::RESET_FROM_ZERO, keys::RESET_FROM_ZERO),
            };
            (restore, core(lang, label), core(lang, hint))
        });
        section()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x_2()
                    // 押せる札（`alert_pill`）の高さ。音の大きさで札と一言が替わっても、下の行を動かさない。
                    .min_h(px(26.))
                    .child(heading(core(lang, keys::OUTPUT_HEADING)))
                    .map(|this| match tag {
                        // 押すと音を戻す入口。1回で変えるのはミュートか音量の片方だけ。
                        Some(OutputTag::Muted) => {
                            this.when_some(restore, |this, (restore, label, hint)| {
                                this.child(
                                    crate::part::alert_pill(
                                        if restore == OutputRestore::ResetVolume {
                                            "output-reset-volume"
                                        } else {
                                            "output-muted"
                                        },
                                        label,
                                    )
                                    .aria_label(hint)
                                    .tooltip(move |window, cx| Tooltip::new(hint).build(window, cx))
                                    .on_click(cx.listener(
                                        move |this, event: &ClickEvent, window, cx| {
                                            // 解除の直後に同じ場所の札が音量の操作へ替わるので、2回目以降の連打は受けない。
                                            if event.click_count() > 1 {
                                                return;
                                            }
                                            match restore {
                                                OutputRestore::Unmute
                                                | OutputRestore::UnmuteKeepingZero => {
                                                    this.engine.send(Command::SetMute(false))
                                                }
                                                OutputRestore::ResetVolume => {
                                                    this.output_gain.reset(window, cx)
                                                }
                                            }
                                            cx.notify();
                                        },
                                    ))
                                    .ml_auto(),
                                )
                            })
                        }
                        // 押すと「大きな音を抑える」を開く。札の字が見出しの一言を兼ね、行の並びは変えない。
                        Some(OutputTag::Verdict(_)) if offers_peak => {
                            let hint = core_with(
                                lang,
                                keys::LEVEL_HIGH_FIX,
                                &[
                                    ("volume", &core(lang, keys::OUTPUT_VOLUME)),
                                    ("peak", &core(lang, keys::PEAK_TITLE)),
                                ],
                            );
                            this.child(
                                crate::part::alert_pill(
                                    "output-too-loud",
                                    core(lang, keys::LEVEL_HIGH),
                                )
                                .track_focus(&self.too_loud_focus)
                                .aria_label(hint.clone())
                                .tooltip(move |window, cx| {
                                    Tooltip::new(hint.clone()).build(window, cx)
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.open_sound_part(Part::Peak);
                                    cx.notify();
                                }))
                                .ml_auto(),
                            )
                        }
                        Some(OutputTag::Verdict(verdict)) => {
                            let (text, dot) = match verdict {
                                Verdict::High => (core(lang, keys::LEVEL_HIGH), color::warning()),
                                Verdict::Low => (core(lang, keys::LEVEL_LOW), color::muted()),
                                Verdict::Ok => (core(lang, keys::LEVEL_OK), color::success()),
                            };
                            this.child(
                                div()
                                    .ml_auto()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(div().w(px(16.)).h(px(8.)).rounded_full().bg(dot))
                                    .child(text),
                            )
                        }
                        None => this,
                    }),
            )
            .when_some(self.output_name.clone(), |this, name| {
                this.child(device(name))
            })
            .child(
                div()
                    .id("output-peak")
                    .role(Role::Label)
                    .aria_label(if stopped {
                        core(lang, keys::OUTPUT_PEAK_STOPPED).to_string()
                    } else {
                        format!(
                            "{} {} dBFS",
                            core(lang, keys::OUTPUT_PEAK),
                            meter::format_peak(self.output.peak())
                        )
                    })
                    .flex()
                    .justify_end()
                    .items_baseline()
                    .gap_1p5()
                    .text_xs()
                    .text_color(color::muted())
                    .child(core(lang, keys::PEAK))
                    .child(div().child(if stopped {
                        "—".to_string()
                    } else {
                        format!("{} dBFS", meter::format_peak(self.output.peak()))
                    })),
            )
            .child(volume(
                &self.output_gain,
                core(lang, keys::OUTPUT_VOLUME),
                lang,
            ))
    }

    fn render_compare(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let lang = self.lang;
        let bypassed = self.bypassed;
        let blocker = self
            .compare_unavailable(!bypassed)
            .map(|blocker| match blocker {
                CompareBlocker::Stopped => keys::REASON_START_AUDIO,
                CompareBlocker::Locked => keys::REASON_LOCKED,
                CompareBlocker::NoVst => keys::REASON_NO_VST,
            });
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                Button::new("compare")
                    .label(core(lang, keys::COMPARE))
                    .icon(IconName::Headphones)
                    .outline()
                    .selected(bypassed)
                    .toggled(bypassed)
                    .disabled(blocker.is_some())
                    .w_full()
                    .when(bypassed, |this| this.border_color(color::warning()))
                    .on_click(cx.listener(move |this, _, _, _| {
                        this.engine.send(Command::SetBypass(!bypassed));
                    })),
            )
            .map(|this| {
                // 比較中の文だけ、音楽を聴くときは音楽向けにする（ボタン名は DESIGN 2.5 に従い固定）。
                let text = match (bypassed, self.music) {
                    (true, true) => Some(keys::MUSIC_COMPARE_ON),
                    (true, false) => Some(keys::COMPARE_ON),
                    (false, _) => blocker,
                };
                // 折り返して全文を出す。文が無いときも同じ行数を空けておき、下のロックを動かさない。
                this.child(
                    div()
                        .min_h(px(COMPARE_NOTE_LINE * COMPARE_NOTE_LINES))
                        .line_height(px(COMPARE_NOTE_LINE))
                        .text_xs()
                        .text_color(color::muted())
                        .children(text.map(|key| core(lang, key))),
                )
            })
    }

    pub(super) fn render_safety_column(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let lang = self.lang;
        let column = div()
            .flex()
            .flex_col()
            .gap_3()
            .p_3()
            .child(self.render_mute(cx))
            .child(self.render_input(cx))
            .child(self.render_output(cx))
            // 初回の設定を終えるまでは、比べるものが無い。
            .when(!self.first_run || self.bypassed, |this| {
                this.child(self.render_compare(cx))
            })
            // 「操作をロック」（本番保護）は配信・通話向けのため、音楽鑑賞ではロック中でない限り出さない。
            .when(!self.music || self.modes.armed(), |this| {
                this.children(self.modes.render_lock(lang, {
                    let entity = cx.entity();
                    Rc::new(move |command, cx| {
                        entity.update(cx, |this, cx| {
                            this.send(command);
                            cx.notify();
                        })
                    })
                }))
            })
            // 診断（設定の「システム」）への入口。初回の設定を終えるまでは、見るものが無いので出さない。
            .when(!self.first_run, |this| {
                this.child(
                    Button::new("processing-details")
                        .label(core(lang, keys::PROCESSING_DETAILS))
                        .ghost()
                        .small()
                        .w_full()
                        .on_click(cx.listener(|this, _, _, cx| {
                            // 見たいのは診断情報なので、畳んでいても開いて見せる。
                            this.diag_fold.set(true);
                            this.open_settings(Section::System);
                            cx.notify();
                        })),
                )
            });
        crate::part::scroll_y(
            &self.safety_scroll,
            div()
                .id("safety-column")
                .role(Role::Complementary)
                .aria_label(core(lang, keys::SAFETY_COLUMN))
                .child(column),
            color::card(),
        )
        .w(px(SAFETY_COLUMN_WIDTH))
        .flex_none()
        .h_full()
        .border_l_1()
        .border_color(color::border())
        .bg(color::card())
    }
}

fn section() -> Div {
    div().flex().flex_col().gap_1p5()
}

fn heading(text: &'static str) -> impl IntoElement {
    div()
        .id(SharedString::new_static(text))
        .role(Role::Heading)
        .aria_level(3)
        .aria_label(text)
        .text_sm()
        .font_weight(FontWeight::MEDIUM)
        .child(text)
}

/// 周波数の札（「 [44/48/96kHz]」）は欄に収まらず機器名が切れるので外す（上の帯と同じ）。
fn device(name: String) -> impl IntoElement {
    div()
        .text_xs()
        .text_color(color::muted())
        .truncate()
        .child(auralyn_ui_model::music::without_rate(&name).to_owned())
}

fn state_text(state: MeterState, lang: Lang) -> &'static str {
    match state {
        MeterState::Stopped => core(lang, keys::STATE_STOPPED),
        MeterState::Waiting | MeterState::Stale => core(lang, keys::STATE_WAITING),
        MeterState::Silent => core(lang, keys::STATE_SILENT),
        MeterState::Live => core(lang, keys::STATE_ACTIVE),
    }
}

/// 横メーター。オーロラの正常域、−6 dBFS からの黄色、クリップの赤。状態は文字でも出す（色だけで伝えない）。
fn meter_bar(id: &'static str, reading: &Meter, lang: Lang) -> impl IntoElement {
    let level = meter::position(reading.smoothed());
    let peak = meter::position(reading.peak());
    let warn = meter::warning_position();
    let state = reading.state();
    let normal = level.min(warn);
    let hot = (level - warn).max(0.0);
    div()
        .id(id)
        .role(Role::Meter)
        .aria_label(core(lang, keys::INPUT_LEVEL))
        .aria_value(state_text(state, lang))
        .aria_min_numeric_value(0.0)
        .aria_max_numeric_value(1.0)
        .aria_numeric_value(level as f64)
        .relative()
        .w_full()
        .h(px(16.))
        .rounded(px(color::radius("xs")))
        .overflow_hidden()
        // 計器の溝は地より沈める（DESIGN 5.1）。
        .bg(color::well())
        .child(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left_0()
                .w(relative(normal))
                .bg(color::aurora_fill(1.)),
        )
        .when(hot > 0.0, |this| {
            this.child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(relative(warn))
                    .w(relative(hot))
                    .bg(if reading.peak() >= 1.0 {
                        color::meter_danger()
                    } else {
                        color::meter_warning()
                    }),
            )
        })
        .when(peak > 0.0, |this| {
            this.child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(relative(peak))
                    .w(px(2.))
                    .bg(color::foreground().opacity(color::opacity("press"))),
            )
        })
        .when(!matches!(state, MeterState::Live), |this| {
            this.child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_xs()
                    .text_color(color::muted())
                    .child(state_text(state, lang)),
            )
        })
}

/// 音量の行（右の列の形）。上の行に名前・100% に戻す ↶・値（押すと数を入れる）、下の行にスライダー。
/// ダブルクリックでも 100% に戻す。動かしている間も離したときも送る（`MainView::new` の購読）。
fn volume(level: &crate::part::Level, label: &'static str, lang: Lang) -> impl IntoElement {
    level
        .row(lang, label, crate::part::percent)
        .label(label)
        .stacked()
}

/// 比較のボタンの下の文（`text_xs`）の1行の高さと、いつも空けておく行数。
const COMPARE_NOTE_LINE: f32 = 16.;
const COMPARE_NOTE_LINES: f32 = 2.;

#[cfg(test)]
mod tests {
    use super::{keys, COMPARE_NOTE_LINES};
    use crate::i18n::{core, Lang};
    use crate::{typeface, view};
    use gpui_kit::FontWeight;

    /// 折り返した文が空けておいた行数を超えると、比較を入れるたびに下のロックが動く（#1070）。
    #[test]
    fn the_compare_notes_fit_the_lines_kept_for_them() {
        /// `text_xs`（12px）と、右の列の左右の余白（`p_3`）・枠線。
        const TEXT: f32 = 12.;
        const EDGES: f32 = 2. * 12. + 1.;
        let line = view::SAFETY_COLUMN_WIDTH - EDGES;
        let width = |text: &str| typeface::width(text, TEXT, FontWeight::NORMAL);
        for lang in [Lang::Ja, Lang::En] {
            for key in [
                keys::MUSIC_COMPARE_ON,
                keys::COMPARE_ON,
                keys::REASON_START_AUDIO,
                keys::REASON_LOCKED,
                keys::REASON_NO_VST,
            ] {
                let text = core(lang, key);
                // 行の終わりには、次の行へ送った語（日本語は、行頭に置けない字と送った2字まで）の空きが残りうる。
                let longest_word = match lang {
                    Lang::Ja => 2. * TEXT,
                    Lang::En => text.split(' ').map(width).fold(0., f32::max),
                };
                let room = line + (COMPARE_NOTE_LINES - 1.) * (line - longest_word);
                assert!(
                    width(text) <= room,
                    "{lang:?} の「{text}」は {:.0}px で、空けた行の {room:.0}px に収まりません",
                    width(text)
                );
            }
        }
    }
}

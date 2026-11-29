//! 音づくりの画面の2つの制限：「大きな音を抑える」（ピーク保護）と「配信用 true-peak 制限」。
//! どちらも ON/OFF・天井・復帰時間で、値の範囲と注記の決め方は `auralyn-ui-model` の `peak`。読めない（止まっている）間は操作させない。

use auralyn_ui_model::peak::{self, Limit, Peak};
use gpui_kit::assets::IconName;
use gpui_kit::component::slider::SliderState;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::Disableable as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::engine::Command;
use crate::i18n::{core, core_with, keys, Lang};
use crate::part::{card, note, paragraphs, OnCommand};
use crate::sound::{range, slider_row, unknown, Row};

pub struct LimiterPanel {
    limit: Limit,
    /// 天井（dBFS）と復帰時間（ms）。動かしている間も送り、離したら読み直す（`MainView` が購読する）。
    pub ceiling: Entity<SliderState>,
    pub release: Entity<SliderState>,
    /// `None` は読めていない。
    peak: Option<Peak>,
    /// つまみを動かしている間（離すまで）。この間の読み直しではつまみを動かさない。
    dragging: bool,
    /// 最後に読めた ON/OFF。止まっていて読めない間も、スイッチはこれを示す（次の開始で付け直される）。
    enabled: bool,
}

impl LimiterPanel {
    pub fn new<V: 'static>(limit: Limit, cx: &mut Context<V>) -> Self {
        Self {
            limit,
            ceiling: range(cx, peak::CEILING_DB),
            release: range(cx, peak::RELEASE_MS),
            peak: None,
            dragging: false,
            enabled: false,
        }
    }

    /// `answered` は変えた命令への返事（`peak::moves_sliders`）。
    pub fn set(&mut self, peak: Option<Peak>, answered: bool, window: &mut Window, cx: &mut App) {
        let before = self.peak;
        if let Some(peak) =
            peak.filter(|&peak| peak::moves_sliders(before, peak, answered, self.dragging))
        {
            self.ceiling
                .update(cx, |state, cx| state.set_value(peak.ceiling_db, window, cx));
            self.release
                .update(cx, |state, cx| state.set_value(peak.release_ms, window, cx));
        }
        if let Some(peak) = peak {
            self.enabled = peak.enabled;
        }
        self.peak = peak;
    }

    /// 離したときに送る天井と復帰時間（スライダーの値を刻みにそろえる）。
    pub fn limits(&mut self, cx: &App) -> Command {
        self.dragging = false;
        let (ceiling_db, release_ms) = self.chosen(cx);
        Command::SetPeakLimits {
            limit: self.limit,
            ceiling_db,
            release_ms,
        }
    }

    /// 動かしている間に送る値（送るだけ）。
    pub fn preview(&mut self, cx: &App) -> Command {
        self.dragging = true;
        let (ceiling_db, release_ms) = self.chosen(cx);
        Command::PreviewPeakLimits {
            limit: self.limit,
            ceiling_db,
            release_ms,
        }
    }

    fn chosen(&self, cx: &App) -> (f32, f32) {
        (
            peak::snap(peak::CEILING_DB, self.ceiling.read(cx).value().end()),
            peak::snap(peak::RELEASE_MS, self.release.read(cx).value().end()),
        )
    }

    /// 最後に読めた ON/OFF。
    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// 見ている間 500ms ごとに読み直すか（`peak::polls`）。
    pub fn polls(&self) -> bool {
        peak::polls(self.peak)
    }

    /// `locked` は操作ロック中。エンジンが断るので、先に操作を止めて理由を出す。
    pub fn render(&self, lang: Lang, locked: bool, cx: &App, send: OnCommand) -> impl IntoElement {
        let limit = self.limit;
        let true_peak = limit == Limit::TruePeak;
        let unread = self.peak.is_none();
        let disabled = unread || locked;
        let title = if true_peak {
            keys::TRUE_PEAK_TITLE
        } else {
            keys::PEAK_TITLE
        };
        let notes = peak::notes(self.peak);
        let notes: Vec<&str> = notes
            .into_iter()
            .map(|note| {
                core(
                    lang,
                    match note {
                        peak::Note::Unknown => keys::PEAK_UNKNOWN,
                        peak::Note::Pending => keys::PEAK_PENDING,
                        peak::Note::Stopped => keys::PEAK_STOPPED,
                        peak::Note::NotApplied => keys::TRUE_PEAK_NOT_APPLIED,
                    },
                )
            })
            .collect();
        let lookahead = self.peak.and_then(|peak| peak.lookahead);
        card(
            core(lang, title),
            Switch::new(if true_peak { "true-peak-on" } else { "peak-on" })
                .checked(self.enabled)
                .disabled(disabled)
                .accessibility_label(core(lang, title))
                .on_click(move |on, _, cx| send(Command::SetPeak(limit, *on), cx)),
            div()
                .flex()
                .flex_col()
                .gap_2()
                .when(locked, |this| {
                    this.child(note(core(lang, keys::PEAK_LOCKED)))
                })
                .when(!notes.is_empty(), |this| {
                    this.child(div().text_sm().child(notes.join(" · ")))
                })
                .when_some(lookahead, |this, lookahead| {
                    this.child(div().text_sm().child(core_with(
                        lang,
                        keys::TRUE_PEAK_LATENCY,
                        &[("samples", &lookahead.samples)],
                    )))
                    .child(div().text_sm().child(core_with(
                        lang,
                        keys::TRUE_PEAK_REDUCTION,
                        &[("db", &format!("{:.1}", lookahead.reduction_db))],
                    )))
                })
                .child(
                    div()
                        .pt_2()
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .child(core(lang, keys::PEAK_DETAILS)),
                )
                .child(slider_row(
                    lang,
                    Row {
                        label: keys::PEAK_CEILING,
                        named: format!("{} {}", core(lang, title), core(lang, keys::PEAK_CEILING))
                            .into(),
                        state: &self.ceiling,
                        default: peak::DEFAULT_CEILING_DB,
                        show: if unread {
                            unknown
                        } else {
                            |v| format!("{v:.1}")
                        },
                        disabled,
                    },
                    cx,
                ))
                .child(slider_row(
                    lang,
                    Row {
                        label: keys::PEAK_RELEASE,
                        named: format!("{} {}", core(lang, title), core(lang, keys::PEAK_RELEASE))
                            .into(),
                        state: &self.release,
                        default: peak::DEFAULT_RELEASE_MS,
                        show: if unread {
                            unknown
                        } else {
                            |v| format!("{v:.0}")
                        },
                        disabled,
                    },
                    cx,
                )),
        )
        .icon(if true_peak {
            IconName::ShieldCheck
        } else {
            IconName::Shield
        })
        .hint(
            lang,
            paragraphs(
                lang,
                if true_peak {
                    &[
                        keys::TRUE_PEAK_LEAD,
                        keys::TRUE_PEAK_SCOPE,
                        keys::TRUE_PEAK_LIMITS,
                    ]
                } else {
                    &[keys::PEAK_LEAD, keys::PEAK_SCOPE, keys::PEAK_RESETS]
                },
            ),
        )
    }
}

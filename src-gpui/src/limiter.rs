//! 音づくりの画面の2つの制限：「大きな音を抑える」（ピーク保護）と「配信用 true-peak 制限」。
//! どちらも ON/OFF・天井・復帰時間で、値の範囲と注記の決め方は `auralyn-ui-model` の `peak`。読めない（止まっている）間は操作させない。

use auralyn_ui_model::peak::{self, Limit, Peak};
use gpui_kit::assets::IconName;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::Disableable as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::engine::Command;
use crate::i18n::{core, core_with, keys, Lang};
use crate::part::{card, note, paragraphs, tenth, whole, Level, OnCommand};

pub struct LimiterPanel {
    limit: Limit,
    /// 天井（dBFS）と復帰時間（ms）。動かしている間も送り、離したら読み直す（`MainView` が購読する）。
    /// 動かしている間の読み直しでは、つまみを動かさない（`Level::sync`）。
    pub ceiling: Level,
    pub release: Level,
    /// `None` は読めていない。
    peak: Option<Peak>,
    /// 最後に読めた ON/OFF。止まっていて読めない間も、スイッチはこれを示す（次の開始で付け直される）。
    /// 一度も読めていない間は `None`（OFF と見せない）。
    enabled: Option<bool>,
}

impl LimiterPanel {
    pub fn new<V: 'static>(limit: Limit, cx: &mut Context<V>) -> Self {
        Self {
            limit,
            ceiling: Level::new(cx, peak::CEILING_DB, peak::DEFAULT_CEILING_DB),
            release: Level::new(cx, peak::RELEASE_MS, peak::DEFAULT_RELEASE_MS),
            peak: None,
            enabled: None,
        }
    }

    /// `answered` は変えた命令への返事（`peak::moves_sliders`）。
    pub fn set(&mut self, peak: Option<Peak>, answered: bool, window: &mut Window, cx: &mut App) {
        let before = self.peak;
        let dragging = self.ceiling.held(cx) || self.release.held(cx);
        if let Some(peak) =
            peak.filter(|&peak| peak::moves_sliders(before, peak, answered, dragging))
        {
            self.ceiling.sync(peak.ceiling_db, window, cx);
            self.release.sync(peak.release_ms, window, cx);
        }
        if let Some(peak) = peak {
            self.enabled = Some(peak.enabled);
        }
        self.peak = peak;
    }

    /// 離したときに送る天井と復帰時間（スライダーの値を刻みにそろえる）。
    pub fn limits(&self, cx: &App) -> Command {
        let (ceiling_db, release_ms) = self.chosen(cx);
        Command::SetPeakLimits {
            limit: self.limit,
            ceiling_db,
            release_ms,
        }
    }

    /// 動かしている間に送る値（送るだけ）。
    pub fn preview(&self, cx: &App) -> Command {
        let (ceiling_db, release_ms) = self.chosen(cx);
        Command::PreviewPeakLimits {
            limit: self.limit,
            ceiling_db,
            release_ms,
        }
    }

    fn chosen(&self, cx: &App) -> (f32, f32) {
        (
            peak::snap(peak::CEILING_DB, self.ceiling.value(cx)),
            peak::snap(peak::RELEASE_MS, self.release.value(cx)),
        )
    }

    /// 最後に読めた ON/OFF。一度も読めていなければ `None`。
    pub fn enabled(&self) -> Option<bool> {
        self.enabled
    }

    /// 読めた状態。`None` は読めていない。
    pub fn reading(&self) -> Option<Peak> {
        self.peak
    }

    /// 見ている間 500ms ごとに読み直すか（`peak::polls`）。
    pub fn polls(&self) -> bool {
        peak::polls(self.peak)
    }

    /// `music` は音楽鑑賞（配信用の出力が無いので、適用先の説明を変える）。
    /// `locked` は操作ロック中。エンジンが断るので、先に操作を止めて理由を出す。
    /// `reduction` は画面が1回だけ決めた「いま抑えている量」の出し先（`peak::reduction`）。カードに出すのは
    /// `Card` のときだけで、「いまの効き」の列が出している間（`Effect`）は出さない。
    /// `inline_meter` は音楽鑑賞で独立の「いまの効き」カードを出さず、このカード内に1本の抑制量バーを統合する値。
    pub fn render(
        &self,
        lang: Lang,
        music: bool,
        locked: bool,
        reduction: Option<peak::Reduction>,
        inline_meter: Option<(SharedString, f32)>,
        send: OnCommand,
    ) -> impl IntoElement {
        let limit = self.limit;
        let true_peak = limit == Limit::TruePeak;
        let unread = self.peak.is_none();
        let disabled = unread || locked;
        let off = self.enabled() != Some(true);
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
        let reduction = match reduction {
            Some(peak::Reduction::Card(db)) => Some(db),
            _ => None,
        };
        card(
            core(lang, title),
            Switch::new(if true_peak { "true-peak-on" } else { "peak-on" })
                .checked(self.enabled == Some(true))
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
                })
                .when_some(reduction, |this, db| {
                    this.child(div().text_sm().child(core_with(
                        lang,
                        keys::TRUE_PEAK_REDUCTION,
                        &[("db", &tenth(db))],
                    )))
                })
                .when_some(inline_meter, |this, (shown, db)| {
                    this.child(
                        div()
                            .id("peak-inline-effect")
                            .role(Role::Meter)
                            .aria_label(core(lang, keys::EFFECT_TITLE))
                            .aria_value(shown.clone())
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_3()
                                    .text_sm()
                                    .child(
                                        div()
                                            .text_color(crate::color::muted())
                                            .child(core(lang, keys::EFFECT_TITLE)),
                                    )
                                    .child(
                                        div()
                                            .flex_none()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(shown),
                                    ),
                            )
                            .child(crate::part::gauge(Some(db))),
                    )
                })
                .child(
                    div()
                        .pt_2()
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .child(core(lang, keys::PEAK_DETAILS)),
                )
                .child(
                    self.ceiling
                        .row(
                            lang,
                            format!("{} {}", core(lang, title), core(lang, keys::PEAK_CEILING)),
                            if unread { unknown } else { tenth },
                        )
                        .label(core(lang, keys::PEAK_CEILING))
                        .disabled(disabled)
                        .held(off),
                )
                .child(
                    self.release
                        .row(
                            lang,
                            format!("{} {}", core(lang, title), core(lang, keys::PEAK_RELEASE)),
                            if unread { unknown } else { whole },
                        )
                        .label(core(lang, keys::PEAK_RELEASE))
                        .disabled(disabled)
                        .held(off),
                ),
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
                } else if music {
                    &[
                        keys::PEAK_LEAD_MUSIC,
                        keys::PEAK_SCOPE_MUSIC,
                        keys::PEAK_RESETS,
                    ]
                } else {
                    &[keys::PEAK_LEAD, keys::PEAK_SCOPE, keys::PEAK_RESETS]
                },
            ),
        )
    }
}

/// まだ読めていない値（スライダーは既定の値のまま）。
fn unknown(_: f32) -> String {
    "—".into()
}

//! ホームの区画（DESIGN.md 10.5）。音の流れの帯と、声の通り道。

use std::rc::Rc;

use auralyn_ui_model::chain::Shown;
use auralyn_ui_model::flow::{Flow, Mode, Sample};
use auralyn_ui_model::meter;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::color;
use crate::i18n::{core, core_with, keys, Lang};
use crate::sound::Part;

/// 帯の波形の段の高さ。凡例の段（20px）と合わせて 72px。
const WAVE_HEIGHT: f32 = 52.;
/// 加工前の包絡線の太さと不透明度。凡例の線と揃える（#582）。
const BEFORE_LINE_WIDTH: f32 = 1.5;
const BEFORE_LINE_ALPHA: f32 = 0.7;
/// 加工後の塗りの不透明度。
const AFTER_ALPHA: f32 = 0.95;
/// 話し声のちょうど良い大きさの帯の不透明度。波形より目立たせない。
const BAND_ALPHA: f32 = 0.12;
/// 波形の片側の高さの上限（段の半分に対する割合）。
const WAVE_SPAN: f32 = 0.92;
/// 声の通り道の段の高さ。値の1行と、名前の2行分。
const STAGE_HEIGHT: f32 = 60.;
/// 段の名前の高さ（12px の2行、行の高さ 1.5）。名前は省かず、狭い段では2行に折り返す。
/// 1行の名前も同じ高さを取り、段ごとに値の行の位置をずらさない。
const STAGE_NAME_HEIGHT: f32 = 36.;

/// 音の流れの帯。停止中と、まだ値が届いていないあいだは区画ごと出さない。
/// `music` のときは声と呼ばず、話し声の大きさの帯も敷かない（音楽の大きさの目安ではない）。
pub fn sound_flow(flow: &Flow, music: bool, lang: Lang) -> Option<impl IntoElement> {
    let mode = flow.mode();
    if mode == Mode::Hidden {
        return None;
    }
    let samples: Vec<Sample> = flow.samples().collect();
    let title = core(
        lang,
        if music {
            keys::FLOW_MUSIC
        } else {
            keys::FLOW_VOICE
        },
    );
    Some(
        crate::part::panel()
            .id("sound-flow")
            .role(Role::Region)
            .aria_label(title)
            .gap_1()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x_2()
                    .child(Icon::new(IconName::AudioWaveform).text_color(color::muted()))
                    .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(title)),
            )
            .child(
                div()
                    .id("sound-flow-graph")
                    .role(Role::Image)
                    .aria_label(core(lang, keys::FLOW_GRAPH))
                    .w_full()
                    .h(px(WAVE_HEIGHT))
                    // 計器は地より沈める（DESIGN 5.1）。
                    .rounded(px(color::radius("xs")))
                    .bg(color::well())
                    .child(
                        canvas(
                            |_, _, _| {},
                            move |bounds, _, window, _| {
                                paint_wave(bounds, &samples, mode, !music, window)
                            },
                        )
                        .size_full(),
                    ),
            )
            .child(legend(lang, !music)),
    )
}

fn legend(lang: Lang, band: bool) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap_3()
        .h(px(20.))
        .text_xs()
        .text_color(color::muted())
        .child(
            div()
                .flex()
                .items_center()
                .gap_1p5()
                .child(
                    div()
                        .w(px(16.))
                        .h(px(BEFORE_LINE_WIDTH))
                        .bg(color::foreground().opacity(BEFORE_LINE_ALPHA)),
                )
                .child(core(lang, keys::FLOW_BEFORE)),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap_1p5()
                .child(
                    div()
                        .w(px(16.))
                        .h(px(8.))
                        .rounded_full()
                        .bg(color::aurora_fill(AFTER_ALPHA)),
                )
                .child(core(lang, keys::FLOW_AFTER)),
        )
        .when(band, |this| {
            this.child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(
                        div()
                            .w(px(16.))
                            .h(px(8.))
                            .bg(color::primary().opacity(BAND_ALPHA)),
                    )
                    .child(core(lang, keys::FLOW_COMFORT)),
            )
        })
}

/// 加工後をオーロラ色で塗り、その上に加工前の上下の包絡を線で重ねる。
/// 塗りは横の緑→青緑（GPUI の `linear_gradient` は2色まで。docs/gpui/decisions.md）。
/// サンプルが1つのときは、加工後を長方形、加工前を横の直線2本にする。
fn paint_wave(
    bounds: Bounds<Pixels>,
    samples: &[Sample],
    mode: Mode,
    band: bool,
    window: &mut Window,
) {
    let Some(first) = samples.first() else {
        return;
    };
    let width = bounds.size.width;
    let mid = bounds.size.height / 2.;
    let center = bounds.origin.y + mid;
    let n = samples.len();
    let x_at = |i: usize| {
        let step = if n <= 1 {
            width
        } else {
            width / (n - 1) as f32
        };
        bounds.origin.x + step * i as f32
    };
    let y_at = |level: f32, sign: f32| center + mid * (sign * meter::position(level) * WAVE_SPAN);
    let points = |pick: fn(&Sample) -> f32, sign: f32| -> Vec<Point<Pixels>> {
        if n == 1 {
            let y = y_at(pick(first), sign);
            vec![point(bounds.origin.x, y), point(bounds.origin.x + width, y)]
        } else {
            samples
                .iter()
                .enumerate()
                .map(|(i, s)| point(x_at(i), y_at(pick(s), sign)))
                .collect()
        }
    };
    let after = |s: &Sample| s.after;
    let before = |s: &Sample| s.before;
    window.with_content_mask(Some(ContentMask { bounds }), |window| {
        if band {
            let (low, high) = meter::comfortable_band();
            for sign in [-1., 1.] {
                let edges = [low, high].map(|at| center + mid * (sign * at * WAVE_SPAN));
                let top = edges[0].min(edges[1]);
                window.paint_quad(fill(
                    Bounds::new(
                        point(bounds.origin.x, top),
                        size(width, (edges[0] - edges[1]).abs()),
                    ),
                    color::primary().opacity(BAND_ALPHA),
                ));
            }
        }
        let mut fill = PathBuilder::fill();
        let mut outline = points(after, -1.);
        outline.extend(points(after, 1.).into_iter().rev());
        fill.add_polygon(&outline, true);
        if let Ok(path) = fill.build() {
            window.paint_path(path, color::aurora_fill(AFTER_ALPHA));
        }
        for sign in [-1., 1.] {
            let mut line = PathBuilder::stroke(px(BEFORE_LINE_WIDTH));
            line.add_polygon(&points(before, sign), false);
            if let Ok(path) = line.build() {
                window.paint_path(path, color::foreground().opacity(BEFORE_LINE_ALPHA));
            }
        }
        if mode == Mode::Flowing {
            window.paint_quad(fill_quad(bounds));
        }
    });
}

/// 右端の今の位置の線。
fn fill_quad(bounds: Bounds<Pixels>) -> PaintQuad {
    fill(
        Bounds::new(
            point(
                bounds.origin.x + bounds.size.width - px(1.),
                bounds.origin.y,
            ),
            size(px(1.), bounds.size.height),
        ),
        color::foreground(),
    )
}

/// 声の通り道の段を押した先。
#[derive(Clone, Copy)]
pub enum Goto {
    Sound(Part),
    Vst,
}

/// 声の通り道の1段。`value` は ON/OFF・下げた量・通している VST の数。
pub struct Stage {
    pub id: &'static str,
    pub icon: IconName,
    pub name: &'static str,
    pub on: bool,
    pub value: SharedString,
    pub goto: Goto,
}

/// 段の値の文字。下げた量は数字の幅だけ変わる（数字は等幅、段の幅は固定）。
pub fn value(shown: Shown, lang: Lang) -> SharedString {
    match shown {
        Shown::Off => core(lang, keys::POST_OFF).into(),
        Shown::On => core(lang, keys::POST_ON).into(),
        Shown::Down(db) => format!("\u{2212}{db} dB").into(),
    }
}

/// 入力から出力まで、声が通る順に段を並べる。押すと段の画面へ（ON/OFF はここでは変えない）。
pub fn voice_path(
    stages: Vec<Stage>,
    lang: Lang,
    on_open: impl Fn(Goto, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let on_open = Rc::new(on_open);
    let arrow = || {
        Icon::new(IconName::ChevronRight)
            .xsmall()
            .text_color(color::muted())
            .flex_shrink_0()
    };
    crate::part::panel()
        .id("voice-path")
        .role(Role::Group)
        .aria_label(core(lang, keys::VOICE_PATH))
        .flex_row()
        .items_center()
        .gap_1()
        .child(
            Icon::new(IconName::MicVocal)
                .text_color(color::muted())
                .flex_shrink_0(),
        )
        .children(stages.into_iter().flat_map(|stage| {
            let on_open = on_open.clone();
            let label = core_with(
                lang,
                keys::VOICE_PATH_STAGE,
                &[("name", &stage.name), ("value", &stage.value)],
            );
            let tint = if stage.on {
                color::primary()
            } else {
                color::muted()
            };
            [
                arrow().into_any_element(),
                Button::new(stage.id)
                    .ghost()
                    .flex_1()
                    .min_w_0()
                    .h(px(STAGE_HEIGHT))
                    .tooltip(label.clone())
                    .accessibility_label(label)
                    .on_click(move |_, window, cx| on_open(stage.goto, window, cx))
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .items_center()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .child(Icon::new(stage.icon).small().text_color(tint))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(tint)
                                            .child(stage.value),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .h(px(STAGE_NAME_HEIGHT))
                                    .text_xs()
                                    .line_height(relative(1.5))
                                    .text_color(color::muted())
                                    .text_center()
                                    // Button の中は折り返さない（whitespace_nowrap）ので、名前だけ折り返す。
                                    .whitespace_normal()
                                    .line_clamp(2)
                                    .child(stage.name),
                            ),
                    )
                    .into_any_element(),
            ]
        }))
        .child(arrow())
        .child(
            Icon::new(IconName::Cast)
                .text_color(color::muted())
                .flex_shrink_0(),
        )
}

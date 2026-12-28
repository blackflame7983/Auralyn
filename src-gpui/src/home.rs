//! ホームの区画（DESIGN.md 10.5）。音の流れの帯と声の通り道、音楽鑑賞のオーロラの舞台と音の通り道。
//! 波形の描き方はボイスチェックも使う。

use std::rc::Rc;

use auralyn_ui_model::chain::Shown;
use auralyn_ui_model::flow::{Flow, Mode, Sample};
use auralyn_ui_model::music::{AuroraState, AURORA_HISTORY};
use auralyn_ui_model::{meter, number};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::{Icon, Selectable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::color;
use crate::control::Button;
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
/// 加工後の上端に差す赤紫の線（BRANDING：オーロラの先端にだけ淡い赤紫）。
const TIP_LINE_WIDTH: f32 = 1.;
const TIP_ALPHA: f32 = 0.9;
/// 目盛りの数字の欄の幅と、数字の行の高さ（12px の字を目盛りの線の高さに中央でそろえる）。
const SCALE_WIDTH: f32 = 24.;
const SCALE_LINE: f32 = 12.;
/// 数字を付ける目盛り（dBFS）。間の −6・−30 は、数字が縦に詰まって読めないので（#1076）、
/// 線と適正の帯の上下の端で示す。
const LABELED_DB: [f32; 2] = [0., -60.];
/// 適正の帯の上下の端の線の不透明度。数字の代わりに範囲を示すので、塗りより濃くする。
const BAND_EDGE_ALPHA: f32 = 0.5;
/// 波形の片側の高さの上限（段の半分に対する割合）。
const WAVE_SPAN: f32 = 0.92;
/// 声の通り道の段の高さ。値の1行と、下げた量の細いゲージと、名前の2行分。
const STAGE_HEIGHT: f32 = 64.;
/// 段の細いゲージの幅。段の幅いっぱいにすると区切りの線に見えるので、値の下に短く置く。
const STAGE_GAUGE_WIDTH: f32 = 40.;
/// 段の名前の高さ（12px の2行、行の高さ 1.5）。名前は省かず、空白のある名前（英語）は狭い段では語の切れ目で2行に折り返す。
/// 空白の無い名前（日本語）は字の間のどこでも切れてしまうので1行に保ち、その段は名前の幅より縮めない。
/// 1行の名前も同じ高さを取り、段ごとに値の行の位置をずらさない。
const STAGE_NAME_HEIGHT: f32 = 36.;
/// 声の通り道の並び（マイク・矢印・段・送り先）の間。
const PATH_GAP: f32 = 4.;

/// 声の通り道の段の名前のキー。入力から出力へ、声が通る順。
pub const STAGE_KEYS: [&str; 4] = [keys::NOISE, keys::EFFECTS, keys::RAIL_VST, keys::PEAK_TITLE];

/// 音楽の通り道の段の名前のキー。音が通る順。
pub const MUSIC_STAGE_KEYS: [&str; 2] = [keys::RAIL_VST, keys::PEAK_TITLE];

/// オーロラの舞台の高さ。静かなときと波形を描くときで同じにし、切り替わっても下の段を動かさない。
const AURORA_HEIGHT: f32 = 96.;
/// 奥の幕と手前の幕が立ち上がる高さの上限（舞台の高さに対する割合）。
const BACK_SPAN: f32 = 0.95;
const FRONT_SPAN: f32 = 0.8;
/// 音が小さくても残す、地平線の帯の高さ。
const HORIZON_BAND: f32 = 4.;
/// 起伏をならすとき、前後に見る点の数。
const SMOOTHING: usize = 2;
/// 奥の幕・手前の幕・稜線の不透明度（余韻を掛ける）と、稜線の太さ。
const BACK_ALPHA: f32 = 0.22;
const FRONT_ALPHA: f32 = 0.45;
const CREST_ALPHA: f32 = 0.8;
const CREST_WIDTH: f32 = 1.5;
/// 舞台の地の緑→青緑の不透明度。静かなときの値と、音の大きさで足す分。
const BACKDROP_ALPHA: f32 = 0.08;
const BACKDROP_GLOW: f32 = 0.14;
/// 下端（地平線）から立ち上がる緑の光の不透明度と、消える高さ（舞台の高さに対する割合）。
const HORIZON_ALPHA: f32 = 0.16;
const HORIZON_REACH: f32 = 0.7;
/// 上端の赤紫のゆらめきの不透明度（静かなときと足す分）と、消える高さ。
const SHIMMER_ALPHA: f32 = 0.06;
const SHIMMER_GLOW: f32 = 0.1;
const SHIMMER_REACH: f32 = 0.55;

/// 名前を語の切れ目で折り返すか。空白の無い名前（日本語）は折り返さない（STAGE_NAME_HEIGHT）。
fn wraps(name: &str) -> bool {
    name.contains(' ')
}

/// 声の流れの帯。停止中と、まだ値が届いていないあいだは区画ごと出さない。音楽鑑賞は [`music_stage`] が受け持つ。
pub fn sound_flow(flow: &Flow, lang: Lang) -> Option<impl IntoElement> {
    let mode = flow.mode();
    if mode == Mode::Hidden {
        return None;
    }
    let samples: Vec<Sample> = flow.samples().collect();
    let title = core(lang, keys::FLOW_VOICE);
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
            .child(wave(
                "sound-flow-graph",
                core(lang, keys::FLOW_GRAPH),
                samples,
                (mode == Mode::Flowing).then_some(1.),
                true,
            ))
            .child(legend(lang, true)),
    )
}

/// 加工前と加工後の波形と、左の dB の数字。音の流れの帯とボイスチェックの録った音が同じ描き方を使う。
/// `cursor` は縦の位置の線（0〜1、音の流れは右端の今、ボイスチェックは再生位置）。`band` は話し声の適正の帯。
pub fn wave(
    id: &'static str,
    label: &'static str,
    samples: Vec<Sample>,
    cursor: Option<f32>,
    band: bool,
) -> impl IntoElement {
    div().flex().gap_1().child(scale()).child(
        div()
            .id(id)
            .role(Role::Image)
            .aria_label(label)
            .flex_1()
            .min_w_0()
            .h(px(WAVE_HEIGHT))
            // 計器は地より沈める（DESIGN 5.1）。
            .rounded(px(color::radius("xs")))
            .bg(color::well())
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, _| paint_wave(bounds, &samples, cursor, band, window),
                )
                .size_full(),
            ),
    )
}

/// 波形の左の dB の数字。上半分の目盛りの線の高さに置く（下半分は同じ目盛りの鏡）。
fn scale() -> impl IntoElement {
    let mid = WAVE_HEIGHT / 2.;
    div()
        .flex_none()
        .relative()
        .w(px(SCALE_WIDTH))
        .h(px(WAVE_HEIGHT))
        .text_xs()
        .line_height(px(SCALE_LINE))
        .text_color(color::muted())
        .children(LABELED_DB.map(|db| {
            let y = mid - mid * meter::db_position(db) * WAVE_SPAN;
            div()
                .absolute()
                .right_0()
                // 線の高さに中央でそろえる。0 の数字は上へ少しはみ出す（切らない）。
                .top(px(y - SCALE_LINE / 2.))
                .child(number::fixed(db, 0))
        }))
}

/// 波形の凡例（加工前の線・加工後の塗り・声では適正の帯）。
pub fn legend(lang: Lang, band: bool) -> impl IntoElement {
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
                            .bg(color::aurora_green().opacity(BAND_ALPHA)),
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
    cursor: Option<f32>,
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
        // dB の目盛りの線（メーターと同じ目盛り）。上下は同じ目盛りの鏡、下端の −60 は中央の1本。
        for db in meter::SCALE_DB {
            let at = meter::db_position(db) * WAVE_SPAN;
            for sign in [-1., 1.] {
                window.paint_quad(fill(
                    Bounds::new(
                        point(bounds.origin.x, center + mid * (sign * at)),
                        size(width, px(1.)),
                    ),
                    color::border(),
                ));
            }
        }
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
                    // 主色ではなくオーロラの緑の薄い塗り（ゲーミングで蛍光の赤紫にしない）。
                    color::aurora_green().opacity(BAND_ALPHA),
                ));
                for edge in edges {
                    window.paint_quad(fill(
                        Bounds::new(point(bounds.origin.x, edge), size(width, px(1.))),
                        color::aurora_green().opacity(BAND_EDGE_ALPHA),
                    ));
                }
            }
        }
        let mut fill = PathBuilder::fill();
        let mut outline = points(after, -1.);
        outline.extend(points(after, 1.).into_iter().rev());
        fill.add_polygon(&outline, true);
        if let Ok(path) = fill.build() {
            window.paint_path(path, color::aurora_fill(AFTER_ALPHA));
        }
        // 加工後の上端（先端）にだけ、淡い赤紫を細く差す。
        let mut tip = PathBuilder::stroke(px(TIP_LINE_WIDTH));
        tip.add_polygon(&points(after, -1.), false);
        if let Ok(path) = tip.build() {
            window.paint_path(path, color::aurora_rose().opacity(TIP_ALPHA));
        }
        for sign in [-1., 1.] {
            let mut line = PathBuilder::stroke(px(BEFORE_LINE_WIDTH));
            line.add_polygon(&points(before, sign), false);
            if let Ok(path) = line.build() {
                window.paint_path(path, color::foreground().opacity(BEFORE_LINE_ALPHA));
            }
        }
        if let Some(at) = cursor {
            window.paint_quad(cursor_quad(bounds, at));
        }
    });
}

/// 縦の位置の線（1px）。`at` が 1 なら右端に収める。
fn cursor_quad(bounds: Bounds<Pixels>, at: f32) -> PaintQuad {
    fill(
        Bounds::new(
            point(
                bounds.origin.x + (bounds.size.width - px(1.)) * at.clamp(0., 1.),
                bounds.origin.y,
            ),
            size(px(1.), bounds.size.height),
        ),
        color::foreground(),
    )
}

/// 音楽鑑賞の舞台に渡す値。文言は呼ぶ側が選んで渡す。
/// 通常の実行状態と経路は上の帯と重複するためここには重ねず、比較中・無音・未接続などの注意だけを `notice` で出す。
pub struct MusicStage {
    /// 利用者の演出の設定。
    pub visuals_enabled: bool,
    pub reduce_motion: bool,
    /// この描画の時点のオーロラ。
    pub aurora: AuroraState,
    /// 比較中・無音・経路の未設定など、上の帯とは別に伝えたい短い札。通常時は `None`。
    pub notice: Option<SharedString>,
    /// VST を外して原音と比べている。
    pub bypassed: bool,
    pub connect_label: SharedString,
    pub visuals_label: SharedString,
    pub lang: Lang,
}

/// 音楽鑑賞のホームの主役の区画。見出しの右にアイコンの操作（接続設定・演出ON/OFF）を置き、
/// 演出 ON のときだけ多層のオーロラを出す（OFF のときは見出しの1行だけに畳む）。
pub fn music_stage(
    stage: MusicStage,
    on_connect: impl Fn(&mut Window, &mut App) + 'static,
    on_visuals: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let MusicStage {
        visuals_enabled,
        reduce_motion,
        aurora,
        notice,
        bypassed,
        connect_label,
        visuals_label,
        lang,
    } = stage;
    let badge = if bypassed {
        color::warning()
    } else {
        color::border()
    };
    let header = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_2()
        .child(
            Icon::new(IconName::Music)
                .text_color(color::muted())
                .flex_shrink_0(),
        )
        .when_some(notice, |this, text| {
            this.child(
                div()
                    .flex_none()
                    .px_2()
                    .rounded_full()
                    .border_1()
                    .border_color(badge)
                    .text_xs()
                    .text_color(color::foreground())
                    .child(text),
            )
        })
        .child(div().flex_1())
        .child(
            Button::new("music-stage-connect")
                .outline()
                .small()
                .icon(IconName::Cable)
                .tooltip(connect_label.clone())
                .accessibility_label(connect_label)
                .on_click(move |_, window, cx| on_connect(window, cx)),
        )
        .child(
            Button::new("music-stage-visuals")
                .outline()
                .small()
                .icon(IconName::Sparkles)
                .tooltip(visuals_label.clone())
                .accessibility_label(visuals_label)
                .selected(visuals_enabled)
                .toggled(visuals_enabled)
                .on_click(move |_, window, cx| on_visuals(window, cx)),
        );
    let panel = crate::part::panel()
        .id("music-stage")
        .role(Role::Region)
        .aria_label(core(lang, keys::FLOW_MUSIC))
        .child(header);
    if !visuals_enabled {
        return panel;
    }
    let has_wave = aurora.has_wave();
    let graph = canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            paint_aurora(bounds, aurora.glow(), window);
            if aurora.has_wave() {
                let crest = if bypassed {
                    color::warning()
                } else {
                    color::aurora_rose()
                };
                if reduce_motion {
                    paint_horizon(bounds, &aurora, crest, window);
                } else {
                    paint_curtains(bounds, &aurora, crest, window);
                }
            }
        },
    )
    .size_full();
    // 静かなときも波があるときも同じ高さにし、停止中・無音時は静かなオーロラの地平だけを見せる。
    let area = div()
        .id("music-stage-graph")
        .relative()
        .w_full()
        .h(px(AURORA_HEIGHT))
        .child(graph);
    panel.child(if has_wave {
        area.role(Role::Image)
            .aria_label(core(lang, keys::FLOW_GRAPH))
    } else {
        area
    })
}

/// 地平線（下端）から `level`（0〜1）だけ立ち上がる高さの y。音が小さくても、地平の帯は残す。
fn rise_y(bounds: Bounds<Pixels>, level: f32, span: f32) -> Pixels {
    let room = bounds.size.height - px(HORIZON_BAND);
    bounds.origin.y + bounds.size.height - px(HORIZON_BAND) - room * (level.clamp(0., 1.) * span)
}

/// 起伏の列を、舞台の横幅いっぱいの長さ（[`AURORA_HISTORY`]）に並べ、指定幅の移動平均でならす。
/// 足りない古い側は地平（0）で埋め、右端（いまの音）から左へ流れるように見せる。
fn smoothed_history(aurora: &AuroraState, radius: usize) -> Vec<f32> {
    let samples = aurora.samples();
    let mut full = vec![0.; AURORA_HISTORY.saturating_sub(samples.len())];
    full.extend(samples);
    (0..full.len())
        .map(|i| {
            let around = &full[i.saturating_sub(radius)..(i + radius + 1).min(full.len())];
            around.iter().sum::<f32>() / around.len() as f32
        })
        .collect()
}

/// 点を、隣り合う点の中点を通る曲線でつなぐ。
fn trace(path: &mut PathBuilder, points: &[Point<Pixels>]) {
    let (Some(&first), Some(&last)) = (points.first(), points.last()) else {
        return;
    };
    path.move_to(first);
    for pair in points[1..].windows(2) {
        let middle = point((pair[0].x + pair[1].x) * 0.5, (pair[0].y + pair[1].y) * 0.5);
        path.curve_to(middle, pair[0]);
    }
    path.line_to(last);
}

/// 3層のオーロラ：奥の広いフレーズ幕・手前のリズム幕・稜線。
/// 人工的なサイン波は掛けず、実際の音の強弱（右端がいま、左が直前）をそのまま2つの時間幅で描く。
fn paint_curtains(bounds: Bounds<Pixels>, aurora: &AuroraState, crest: Hsla, window: &mut Window) {
    let front_samples = smoothed_history(aurora, SMOOTHING);
    let back_samples = smoothed_history(aurora, SMOOTHING * 3);
    let afterglow = aurora.afterglow();
    let last = front_samples.len().saturating_sub(1).max(1) as f32;
    let curtain = |samples: &[f32], span: f32| -> Vec<Point<Pixels>> {
        samples
            .iter()
            .enumerate()
            .map(|(i, &sample)| {
                let at = i as f32 / last;
                let level = sample * afterglow;
                point(
                    bounds.origin.x + bounds.size.width * at,
                    rise_y(bounds, level, span),
                )
            })
            .collect()
    };
    let back = curtain(&back_samples, BACK_SPAN);
    let front = curtain(&front_samples, FRONT_SPAN);
    let bottom = bounds.origin.y + bounds.size.height;
    window.with_content_mask(Some(ContentMask { bounds }), |window| {
        for (points, paint) in [
            (
                &back,
                Background::from(color::aurora_green().opacity(BACK_ALPHA * afterglow)),
            ),
            (&front, color::aurora_fill(FRONT_ALPHA * afterglow)),
        ] {
            let mut area = PathBuilder::fill();
            trace(&mut area, points);
            area.line_to(point(bounds.origin.x + bounds.size.width, bottom));
            area.line_to(point(bounds.origin.x, bottom));
            area.close();
            if let Ok(path) = area.build() {
                window.paint_path(path, paint);
            }
        }
        let mut line = PathBuilder::stroke(px(CREST_WIDTH));
        trace(&mut line, &front);
        if let Ok(path) = line.build() {
            window.paint_path(path, crest.opacity(CREST_ALPHA * afterglow));
        }
    });
}

/// 動きを減らす設定の絵：いまの音の高さの静かな帯だけを、流さず揺らさずに出す。
fn paint_horizon(bounds: Bounds<Pixels>, aurora: &AuroraState, crest: Hsla, window: &mut Window) {
    let Some(level) = aurora.samples().last() else {
        return;
    };
    let afterglow = aurora.afterglow();
    let top = rise_y(bounds, level, FRONT_SPAN);
    let width = bounds.size.width;
    window.paint_quad(fill(
        Bounds::new(
            point(bounds.origin.x, top),
            size(width, bounds.origin.y + bounds.size.height - top),
        ),
        color::aurora_fill(FRONT_ALPHA * afterglow),
    ));
    window.paint_quad(fill(
        Bounds::new(point(bounds.origin.x, top), size(width, px(CREST_WIDTH))),
        crest.opacity(CREST_ALPHA * afterglow),
    ));
}

/// オーロラの地。計器の溝の上に、緑→青緑の面・下端の緑の光・上端の赤紫を重ねる。`energy` が大きいほど明るい。
/// 時間で動かさない（描く値が変わったときだけ明るさが変わる）。
fn paint_aurora(bounds: Bounds<Pixels>, energy: f32, window: &mut Window) {
    let energy = energy.clamp(0., 1.);
    let rise = |angle: f32, tint: Hsla, alpha: f32, reach: f32| {
        linear_gradient(
            angle,
            linear_color_stop(tint.opacity(alpha), 0.),
            linear_color_stop(tint.opacity(0.), reach),
        )
    };
    let radius = px(color::radius("control"));
    for layer in [
        Background::from(color::well()),
        color::aurora_fill(BACKDROP_ALPHA + BACKDROP_GLOW * energy),
        // 角度は CSS と同じで、0 は下から上、180 は上から下。
        rise(0., color::aurora_green(), HORIZON_ALPHA, HORIZON_REACH),
        rise(
            180.,
            color::aurora_rose(),
            SHIMMER_ALPHA + SHIMMER_GLOW * energy,
            SHIMMER_REACH,
        ),
    ] {
        window.paint_quad(fill(bounds, layer).corner_radii(radius));
    }
}

/// 声の通り道の段を押した先。
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Goto {
    Sound(Part),
    Vst,
}

/// 音楽のエフェクト画面の上部バーの行き先（音の通り道の各段＋右端のプリセット）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MusicGoto {
    Vst,
    Peak,
    Presets,
}

/// 音楽のエフェクト画面の上部バー右端に置くプリセットのタブ。
pub struct MusicPresetsTab {
    pub label: &'static str,
    pub count: usize,
    pub active: bool,
}

/// 音楽の通り道の1段。
pub type MusicStageItem = Stage<MusicGoto>;

/// 声と音楽の通り道の1段。`value` は ON/OFF・下げた量・通している VST の数で、`None` は読めていない段（[`unread_or`]）。
/// `gauge` はゲージに描く下げた量（dB）。測る段が ON で音声が流れている間だけ。
pub struct Stage<G = Goto> {
    pub id: &'static str,
    pub icon: IconName,
    pub name: &'static str,
    pub on: bool,
    pub value: Option<SharedString>,
    pub gauge: Option<f32>,
    pub goto: G,
}

/// 段の値の文字。下げた量は数字の幅だけ変わる（数字は等幅、段の幅は固定）。
pub fn value(shown: Shown, lang: Lang) -> SharedString {
    shown
        .text(core(lang, keys::POST_OFF), core(lang, keys::POST_ON))
        .into()
}

/// 段の値の、見せる文字と読み上げる文字。`None`（読めていない段）は「—」と見せ、記号は読ませずに
/// 大きな音を抑えるのカードと同じ「状態を確認できていません」と読む。声の通り道と音づくりの「いまの効き」が使う。
pub fn unread_or(value: Option<SharedString>, lang: Lang) -> (SharedString, SharedString) {
    match value {
        Some(value) => (value.clone(), value),
        None => ("\u{2014}".into(), core(lang, keys::PEAK_UNKNOWN).into()),
    }
}

/// 入力から出力まで、声が通る順に段を並べる。押すと段の画面へ（ON/OFF はここでは変えない）。
pub fn voice_path(
    stages: Vec<Stage>,
    lang: Lang,
    on_open: impl Fn(Goto, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    signal_path(
        PathBar {
            id: "voice-path",
            label: core(lang, keys::VOICE_PATH),
            ends: [IconName::MicVocal, IconName::Cast],
            stages,
            active: None,
            trailing: None,
            lang,
        },
        on_open,
    )
}

/// 再生元から聴く先まで、音楽が通る順に段を並べ、右端にプリセットへの切り替えを統合する。
/// 左サブ一覧との二重ナビを無くし、今開いている項目（`active`）を選択状態で示す。
pub fn music_path(
    stages: Vec<MusicStageItem>,
    active: MusicGoto,
    presets: MusicPresetsTab,
    lang: Lang,
    label: &'static str,
    on_open: impl Fn(MusicGoto, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let on_open = Rc::new(on_open);
    let on_presets = on_open.clone();
    let presets_tint = if presets.active {
        color::primary()
    } else {
        color::muted()
    };
    let presets_count = presets.count.to_string();
    let presets_spoken = core_with(
        lang,
        keys::VOICE_PATH_STAGE,
        &[("name", &presets.label), ("value", &presets_count.as_str())],
    );
    let presets_tab = div()
        .flex()
        .items_center()
        .gap(px(PATH_GAP))
        .pl_1()
        .child(
            div()
                .w(px(1.))
                .h(px(28.))
                .bg(color::border())
                .flex_shrink_0(),
        )
        .child(
            Button::new("path-presets")
                .ghost()
                .selected(presets.active)
                .h(px(STAGE_HEIGHT))
                .tooltip(presets_spoken.clone())
                .accessibility_label(presets_spoken)
                .on_click(move |_, window, cx| on_presets(MusicGoto::Presets, window, cx))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(
                                    Icon::new(IconName::ListMusic)
                                        .small()
                                        .text_color(presets_tint),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(presets_tint)
                                        .child(presets_count),
                                ),
                        )
                        .child(div().w(px(STAGE_GAUGE_WIDTH)).my_0p5().h(px(2.)))
                        .child(
                            div()
                                .h(px(STAGE_NAME_HEIGHT))
                                .text_xs()
                                .line_height(relative(1.5))
                                .when(presets.active, |this| {
                                    this.font_weight(FontWeight::SEMIBOLD)
                                        .text_color(color::foreground())
                                })
                                .when(!presets.active, |this| this.text_color(color::muted()))
                                .child(presets.label),
                        ),
                ),
        )
        .into_any_element();
    signal_path(
        PathBar {
            id: "music-path",
            label,
            ends: [IconName::Music, IconName::Headphones],
            stages,
            active: Some(active),
            trailing: Some(presets_tab),
            lang,
        },
        move |goto, window, cx| on_open(goto, window, cx),
    )
}

/// `signal_path` の表示内容。
struct PathBar<G> {
    id: &'static str,
    label: &'static str,
    ends: [IconName; 2],
    stages: Vec<Stage<G>>,
    active: Option<G>,
    trailing: Option<AnyElement>,
    lang: Lang,
}

/// 通り道の帯。両端のアイコン（入り口と送り先）の間に、矢印で段をつなぐ。
fn signal_path<G: Copy + PartialEq + 'static>(
    bar: PathBar<G>,
    on_open: impl Fn(G, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let PathBar {
        id,
        label,
        ends: [from, to],
        stages,
        active,
        trailing,
        lang,
    } = bar;
    let on_open = Rc::new(on_open);
    let arrow = || {
        Icon::new(IconName::ChevronRight)
            .xsmall()
            .text_color(color::muted())
            .flex_shrink_0()
    };
    crate::part::panel()
        .id(id)
        .role(Role::Group)
        .aria_label(label)
        .flex_row()
        .items_center()
        .gap(px(PATH_GAP))
        .child(Icon::new(from).text_color(color::muted()).flex_shrink_0())
        .children(stages.into_iter().flat_map(|stage| {
            let on_open = on_open.clone();
            let chosen = active == Some(stage.goto);
            let (value, spoken) = unread_or(stage.value, lang);
            let label = core_with(
                lang,
                keys::VOICE_PATH_STAGE,
                &[("name", &stage.name), ("value", &spoken)],
            );
            let tint = if stage.on || chosen {
                color::primary()
            } else {
                color::muted()
            };
            let wraps = wraps(stage.name);
            [
                arrow().into_any_element(),
                Button::new(stage.id)
                    .ghost()
                    .selected(chosen)
                    .flex_1()
                    .when(wraps, |this| this.min_w_0())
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
                                            .child(value),
                                    ),
                            )
                            // ゲージの無い段も同じ高さを取り、名前の位置をそろえる。
                            .child(
                                div()
                                    .w(px(STAGE_GAUGE_WIDTH))
                                    .my_0p5()
                                    .h(px(2.))
                                    .children(stage.gauge.map(crate::part::mini_gauge)),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .h(px(STAGE_NAME_HEIGHT))
                                    .text_xs()
                                    .line_height(relative(1.5))
                                    .when(chosen, |this| {
                                        this.font_weight(FontWeight::SEMIBOLD)
                                            .text_color(color::foreground())
                                    })
                                    .when(!chosen, |this| this.text_color(color::muted()))
                                    .text_center()
                                    // Button の中は折り返さない（whitespace_nowrap）ので、空白のある名前だけ折り返す。
                                    .when(wraps, |this| this.whitespace_normal().line_clamp(2))
                                    .child(stage.name),
                            ),
                    )
                    .into_any_element(),
            ]
        }))
        .child(arrow())
        .child(Icon::new(to).text_color(color::muted()).flex_shrink_0())
        .children(trailing)
}

#[cfg(test)]
mod tests {
    // `super::*` は `gpui_kit::*` の `test` 属性まで持ち込み、標準の `#[test]` を隠すので、使う物だけを入れる。
    use super::{unread_or, wraps, MUSIC_STAGE_KEYS, PATH_GAP, STAGE_GAUGE_WIDTH, STAGE_KEYS};
    use crate::i18n::{core, keys, Lang};
    use crate::{color, part, shell, typeface, view};
    use gpui_kit::{px, FontWeight};

    /// 読めていない段は記号を読ませず、大きな音を抑えるのカードと同じ文言で読む（「確認中」と言い続けない）。
    #[test]
    fn an_unread_stage_shows_a_dash_and_reads_as_not_confirmed() {
        for lang in [Lang::Ja, Lang::En] {
            let (shown, spoken) = unread_or(None, lang);
            assert_eq!(shown, "\u{2014}");
            assert_eq!(spoken, core(lang, keys::PEAK_UNKNOWN));
            let (shown, spoken) = unread_or(Some("ON".into()), lang);
            assert_eq!((shown.as_ref(), spoken.as_ref()), ("ON", "ON"));
        }
    }

    /// 最小の窓で、ホームのページの領域に残る幅：左のレールと右の列を除く。
    const HOME_PAGE_AT_MIN_WINDOW: f32 =
        crate::MIN_WINDOW_WIDTH - shell::RAIL_WIDTH - view::SAFETY_COLUMN_WIDTH;
    /// 区画（`part::panel`）の枠線。
    const PANEL_BORDER: f32 = 1.;
    /// 並びの両端のアイコン（マイク・送り先）。大きさを指定しないので字の大きさ（rem の 16px）になる。
    const END_ICON: f32 = 16.;
    /// 段の間の矢印（`Icon::xsmall` は gpui-component の `size_3`）。
    const ARROW_ICON: f32 = 12.;
    /// 段のボタン（ghost・既定の大きさ）の左右の余白（gpui-component の `px_2p5`）。
    const STAGE_BUTTON_PADDING_X: f32 = 10.;
    /// 名前の字の大きさ（`text_xs` は 0.75rem）。
    const TEXT_XS: f32 = 12.;

    /// 通り道の区画の中の幅：ページの外周と、区画の余白・枠線を除く。
    fn path_row_width(page: f32) -> f32 {
        let page = px(page);
        let panel_edge = color::space("inset") + px(PANEL_BORDER);
        (page - part::page_inset(page) * 2. - panel_edge * 2.).as_f32()
    }

    /// 段が縮められる下限。空白の無い名前の段は名前の幅より縮まない。どの段もゲージの幅は取る。
    fn stage_floor(name: &str) -> f32 {
        let content = if wraps(name) {
            STAGE_GAUGE_WIDTH
        } else {
            typeface::width(name, TEXT_XS, FontWeight::NORMAL).max(STAGE_GAUGE_WIDTH)
        };
        content + 2. * STAGE_BUTTON_PADDING_X
    }

    /// 日本語の段の名前は1行に保つので、ほかの段を下限まで縮めて残る幅に収まらないと、並びが区画からはみ出す。
    #[test]
    fn unbroken_stage_names_fit_the_voice_path_row_at_the_min_window() {
        assert_stage_names_fit(&STAGE_KEYS, HOME_PAGE_AT_MIN_WINDOW);
    }

    /// 音楽の通り道はエフェクトの画面に置くので、ホームより子の列のぶん狭い。両端のアイコンと矢印の並びは同じ。
    #[test]
    fn unbroken_stage_names_fit_the_music_path_row_at_the_min_window() {
        assert_stage_names_fit(
            &MUSIC_STAGE_KEYS,
            HOME_PAGE_AT_MIN_WINDOW - shell::SUBNAV_WIDTH,
        );
    }

    /// 音楽のエフェクト画面は左サブ一覧を廃して上部バーに「VST → 大きな音を抑える ｜ プリセット」を統合した。
    /// 3つの項目が最小の窓幅（左レールと右の安全列を除く）に日英とも収まることを確認する。
    #[test]
    fn unified_music_effects_bar_fits_at_the_min_window() {
        let all = [MUSIC_STAGE_KEYS[0], MUSIC_STAGE_KEYS[1], keys::MODES_TITLE];
        assert_stage_names_fit(&all, HOME_PAGE_AT_MIN_WINDOW);
    }

    fn assert_stage_names_fit(stage_keys: &[&'static str], page: f32) {
        let stages = stage_keys.len() as f32;
        let icons_and_gaps =
            2. * END_ICON + (stages + 1.) * ARROW_ICON + (2. * stages + 2.) * PATH_GAP;
        let for_stages = path_row_width(page) - icons_and_gaps;
        for lang in [Lang::Ja, Lang::En] {
            let floors: Vec<_> = stage_keys
                .iter()
                .map(|&key| {
                    let name = core(lang, key);
                    (name, stage_floor(name))
                })
                .collect();
            let needed: f32 = floors.iter().map(|(_, floor)| floor).sum();
            assert!(
                needed <= for_stages,
                "{lang:?} の段は下限まで縮めても {needed:.1}px 要り、最小の窓の {for_stages:.1}px に収まりません: {floors:?}"
            );
        }
    }
}

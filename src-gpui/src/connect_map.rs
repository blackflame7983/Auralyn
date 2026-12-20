//! 音楽鑑賞の「接続マップ」GPUI 描画（Stage 4）。
//!
//! - エフェクト画面上部の既存バー「音の通り道」（VST・大きな音を抑える）とは役割も名称も分離する。
//! - 確度（確認済み / 推定 / 未確認）と状態（正常 / 要確認 / 異常）の 2 軸を、色だけでなくアイコンと文言で示す。
//! - 通常再生中・停止中・ミュート・一時停止時のホーム画面は `render_compact` で 1 行に留め、
//!   オーロラ舞台の圧迫やレイアウトの跳ねを防ぐ。
//! - 実配線・機器異常検出時（`HomeMapMode::Expanded`）および「設定 ＞ 接続」では `render_full` で全体を展開する。
//! - 独自のアニメーションは使わず、`reduce_motion` や演出 OFF でも同一の情報と操作性を保つ。

use auralyn_core::route_eval::{DiagnosticCode, RouteSegmentKind};
use auralyn_core::routing::{Confidence, HealthStatus};
use auralyn_ui_model::connect_map::{
    ConnectionMapModel, MapNode, MapNodeAction, MapNodeDetail, MapNodeLabel,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::color;
use crate::i18n::{core, core_with, keys, Lang};
use crate::part::card;

/// 狭い窓（900×600）でも 2 列へ自然に折り返し、広い窓では 4 列並ぶノード最小幅。
const NODE_MIN_WIDTH: f32 = 148.;

/// 接続マップの全体カードを描画する（「設定 ＞ 接続」およびホーム実配線異常時の展開表示）。
/// `show_open_connect` が真のとき（ホーム異常時）、右上に「接続マップを開く」導線ボタンを出す。
pub fn render_full(
    model: &ConnectionMapModel,
    lang: Lang,
    show_open_connect: bool,
    on_action: impl Fn(MapNodeAction, &mut Window, &mut App) + Clone + 'static,
) -> impl IntoElement {
    let summary_text = core_with(
        lang,
        keys::MUSIC_MAP_COMPACT_SUMMARY,
        &[
            ("health", &health_label(lang, model.summary.overall_health)),
            (
                "confidence",
                &confidence_label(lang, model.summary.overall_confidence),
            ),
        ],
    );

    let trailing = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_1p5()
        .child(
            Button::new("music-map-refresh")
                .label(core(lang, keys::MUSIC_MAP_ACTION_REFRESH))
                .icon(IconName::RefreshCw)
                .ghost()
                .xsmall()
                .on_click({
                    let on_action = on_action.clone();
                    move |_, window, cx| on_action(MapNodeAction::RefreshEnvironment, window, cx)
                }),
        )
        .when(show_open_connect, |this| {
            let on_action = on_action.clone();
            this.child(
                Button::new("music-map-open-settings")
                    .label(core(lang, keys::MUSIC_MAP_OPEN))
                    .icon(IconName::ChevronRight)
                    .outline()
                    .xsmall()
                    .on_click(move |_, window, cx| {
                        on_action(MapNodeAction::OpenConnect, window, cx)
                    }),
            )
        });

    let total = model.nodes.len();
    let mut row = div().flex().flex_wrap().items_stretch().gap_2();
    for (idx, node) in model.nodes.iter().enumerate() {
        row = row.child(render_node(idx, total, node, lang, on_action.clone()));
    }

    let body = div()
        .id("music-connection-map")
        .role(Role::Region)
        .aria_label(summary_text)
        .flex()
        .flex_col()
        .gap_2()
        .child(row);

    card(core(lang, keys::MUSIC_MAP_TITLE), trailing, body)
        .icon(health_icon(model.summary.overall_health))
}

/// 通常再生中・停止中のホーム画面に置く 1 行の簡潔な状態バッジと導線（オーロラ舞台を圧迫しない）。
pub fn render_compact(
    model: &ConnectionMapModel,
    lang: Lang,
    on_open: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let health = model.summary.overall_health;
    let conf = model.summary.overall_confidence;
    let summary = core_with(
        lang,
        keys::MUSIC_MAP_COMPACT_SUMMARY,
        &[
            ("health", &health_label(lang, health)),
            ("confidence", &confidence_label(lang, conf)),
        ],
    );
    let accent = health_color(health);

    div()
        .id("music-map-compact")
        .role(Role::Region)
        .aria_label(summary.clone())
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_2()
        .px_3()
        .py_1p5()
        .rounded(px(color::radius("control")))
        .border_1()
        .border_color(if health == HealthStatus::Problem {
            color::warning()
        } else {
            color::border()
        })
        .bg(color::card())
        .child(
            div()
                .flex()
                .items_center()
                .gap_1p5()
                .min_w_0()
                .child(Icon::new(health_icon(health)).small().text_color(accent))
                .child(
                    div()
                        .text_xs()
                        .text_color(color::foreground())
                        .child(summary),
                ),
        )
        .child(
            Button::new("music-map-compact-open")
                .label(core(lang, keys::MUSIC_MAP_OPEN))
                .icon(IconName::ChevronRight)
                .ghost()
                .xsmall()
                .on_click(move |_, window, cx| on_open(window, cx)),
        )
}

fn render_node(
    idx: usize,
    total: usize,
    node: &MapNode,
    lang: Lang,
    on_action: impl Fn(MapNodeAction, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let role_name = segment_role_label(lang, node.kind);
    let display_name = node_label_text(lang, &node.label);
    let detail_text = node_detail_text(lang, &node.detail);
    let health_text = health_label(lang, node.health);
    let conf_text = confidence_label(lang, node.confidence);
    let health_tint = health_color(node.health);

    let border = if node.is_first_blocker {
        color::warning()
    } else if node.is_signal_active {
        color::aurora_teal()
    } else {
        color::border()
    };

    let bg = if node.is_first_blocker {
        color::notice()
    } else {
        color::well()
    };

    let active_spoken = if node.is_signal_active {
        format!(", {}", core(lang, keys::MUSIC_MAP_DETAIL_SIGNAL))
    } else {
        String::new()
    };
    let spoken = if node.is_first_blocker {
        format!(
            "{role_name}: {display_name} ({health_text}, {conf_text}, {}) - {detail_text}",
            core(lang, keys::MUSIC_MAP_STOPPED_HERE)
        )
    } else {
        format!(
            "{role_name}: {display_name} ({health_text}, {conf_text}{active_spoken}) - {detail_text}"
        )
    };

    let mut card_el = div()
        .id(ElementId::NamedInteger("music-map-node".into(), idx as u64))
        .role(Role::Group)
        .aria_label(spoken)
        .flex_1()
        .min_w(px(NODE_MIN_WIDTH))
        .flex()
        .flex_col()
        .justify_between()
        .gap_1p5()
        .p_2p5()
        .rounded(px(color::radius("control")))
        .border_1()
        .border_color(border)
        .bg(bg)
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                // 上段：役割アイコン・役割名・活性波形アイコン・次ノードへの流れ印
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_1()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .min_w_0()
                                .child(Icon::new(segment_icon(node.kind)).xsmall().text_color(
                                    if node.is_signal_active {
                                        color::aurora_teal()
                                    } else {
                                        color::muted()
                                    },
                                ))
                                .child(div().text_xs().text_color(color::muted()).child(role_name))
                                // 色だけに頼らず波形アイコンでも活性状態を示す。
                                .when(node.is_signal_active, |this| {
                                    this.child(
                                        Icon::new(IconName::AudioWaveform)
                                            .xsmall()
                                            .text_color(color::aurora_green()),
                                    )
                                }),
                        )
                        .when(idx + 1 < total, |this| {
                            this.child(Icon::new(IconName::ChevronRight).xsmall().text_color(
                                if node.is_signal_active {
                                    color::aurora_teal()
                                } else {
                                    color::muted()
                                },
                            ))
                        }),
                )
                // 主名（機器名・アプリ名）
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(color::foreground())
                        .truncate()
                        .child(display_name),
                )
                // 2 軸バッジ（状態＋確度：色だけに頼らずアイコンと文言を併記）
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_1()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_0p5()
                                .px_1p5()
                                .rounded_full()
                                .border_1()
                                .border_color(health_tint)
                                .text_xs()
                                .text_color(color::foreground())
                                .child(
                                    Icon::new(health_icon(node.health))
                                        .xsmall()
                                        .text_color(health_tint),
                                )
                                .child(health_text),
                        )
                        .child(
                            div()
                                .px_1p5()
                                .rounded_full()
                                .border_1()
                                .border_color(color::border())
                                .text_xs()
                                .text_color(color::muted())
                                .child(conf_text),
                        ),
                )
                // 最初の途絶・異常箇所の明示バッジ
                .when(node.is_first_blocker, |this| {
                    this.child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(color::warning())
                            .child(core(lang, keys::MUSIC_MAP_STOPPED_HERE)),
                    )
                })
                // 補足説明
                .child(
                    div()
                        .text_xs()
                        .text_color(color::muted())
                        .child(detail_text),
                ),
        );

    if let Some(action) = node.action {
        let btn = Button::new(ElementId::NamedInteger(
            "music-map-node-act".into(),
            idx as u64,
        ))
        .label(action_label(lang, action))
        .xsmall();
        let emphasize = node.is_first_blocker
            || matches!(
                action,
                MapNodeAction::CancelPassThrough | MapNodeAction::CancelProbe
            );
        let btn = if emphasize {
            btn.primary()
        } else {
            btn.outline()
        };
        card_el = card_el.child(
            div()
                .pt_0p5()
                .child(btn.on_click(move |_, window, cx| on_action(action, window, cx))),
        );
    }

    card_el
}

fn segment_icon(kind: RouteSegmentKind) -> IconName {
    match kind {
        RouteSegmentKind::SourceApp => IconName::Music,
        RouteSegmentKind::VirtualBus | RouteSegmentKind::AuralynInput => IconName::Cable,
        RouteSegmentKind::AuralynEngine => IconName::SlidersHorizontal,
        RouteSegmentKind::OutputTarget => IconName::Headphones,
    }
}

fn segment_role_label(lang: Lang, kind: RouteSegmentKind) -> &'static str {
    match kind {
        RouteSegmentKind::SourceApp => core(lang, keys::MUSIC_MAP_NODE_SOURCE),
        RouteSegmentKind::VirtualBus => core(lang, keys::MUSIC_MAP_NODE_BUS),
        RouteSegmentKind::AuralynInput => core(lang, keys::MUSIC_MAP_NODE_INPUT),
        RouteSegmentKind::AuralynEngine => core(lang, keys::MUSIC_MAP_NODE_ENGINE),
        RouteSegmentKind::OutputTarget => core(lang, keys::MUSIC_MAP_NODE_OUTPUT),
    }
}

fn health_icon(health: HealthStatus) -> IconName {
    match health {
        HealthStatus::Ok => IconName::Check,
        HealthStatus::ActionNeeded => IconName::Info,
        HealthStatus::Problem => IconName::TriangleAlert,
    }
}

fn health_color(health: HealthStatus) -> Hsla {
    match health {
        HealthStatus::Ok => color::success(),
        HealthStatus::ActionNeeded => color::primary(),
        HealthStatus::Problem => color::warning(),
    }
}

fn health_label(lang: Lang, health: HealthStatus) -> &'static str {
    match health {
        HealthStatus::Ok => core(lang, keys::MUSIC_MAP_HEALTH_OK),
        HealthStatus::ActionNeeded => core(lang, keys::MUSIC_MAP_HEALTH_CHECK),
        HealthStatus::Problem => core(lang, keys::MUSIC_MAP_HEALTH_PROBLEM),
    }
}

fn confidence_label(lang: Lang, confidence: Confidence) -> &'static str {
    match confidence {
        Confidence::Verified => core(lang, keys::MUSIC_MAP_CONF_VERIFIED),
        Confidence::Inferred => core(lang, keys::MUSIC_MAP_CONF_INFERRED),
        Confidence::Unverified => core(lang, keys::MUSIC_MAP_CONF_UNVERIFIED),
    }
}

fn node_label_text(lang: Lang, label: &MapNodeLabel) -> String {
    match label {
        MapNodeLabel::Named(name) => name.clone(),
        MapNodeLabel::DefaultSourceApp => core(lang, keys::MUSIC_MAP_DEFAULT_SOURCE).to_string(),
        MapNodeLabel::Loading => core(lang, keys::MUSIC_MAP_LOADING).to_string(),
        MapNodeLabel::LoadFailed => core(lang, keys::MUSIC_MAP_LOAD_FAILED).to_string(),
        MapNodeLabel::Unselected => core(lang, keys::MUSIC_MAP_UNSELECTED).to_string(),
        MapNodeLabel::Auralyn => "Auralyn".to_string(),
    }
}

fn node_detail_text(lang: Lang, detail: &MapNodeDetail) -> String {
    match detail {
        MapNodeDetail::CheckingEnvironment => {
            core(lang, keys::MUSIC_MAP_DETAIL_CHECKING).to_string()
        }
        MapNodeDetail::ActiveSource { endpoint } => endpoint.clone(),
        MapNodeDetail::PlayingElsewhere => core(lang, keys::MUSIC_MAP_DETAIL_ELSEWHERE).to_string(),
        MapNodeDetail::NoPlaybackObserved => {
            core(lang, keys::MUSIC_MAP_DETAIL_NO_PLAYBACK).to_string()
        }
        MapNodeDetail::Stopped => core(lang, keys::MUSIC_MAP_DETAIL_STOPPED).to_string(),
        MapNodeDetail::InputSignalPresent => core(lang, keys::MUSIC_MAP_DETAIL_SIGNAL).to_string(),
        MapNodeDetail::InputSilent => core(lang, keys::MUSIC_MAP_DETAIL_SILENT).to_string(),
        MapNodeDetail::ChannelProbeRunning => {
            core(lang, keys::MUSIC_MAP_DETAIL_PROBING).to_string()
        }
        MapNodeDetail::CableLoop => core(lang, keys::MUSIC_MAP_DETAIL_LOOP).to_string(),
        MapNodeDetail::SampleRateMismatch => core(lang, keys::MUSIC_MAP_DETAIL_RATE).to_string(),
        MapNodeDetail::DeviceUnavailable(code) => match code {
            DiagnosticCode::DeviceUnplugged => {
                core(lang, keys::MUSIC_MAP_DETAIL_UNPLUGGED).to_string()
            }
            DiagnosticCode::DeviceDisabled => {
                core(lang, keys::MUSIC_MAP_DETAIL_DISABLED).to_string()
            }
            _ => core(lang, keys::MUSIC_MAP_DETAIL_NOT_PRESENT).to_string(),
        },
        MapNodeDetail::EngineMuted => core(lang, keys::MUSIC_MAP_DETAIL_MUTED).to_string(),
        MapNodeDetail::EngineGainZero => core(lang, keys::MUSIC_MAP_DETAIL_GAIN_ZERO).to_string(),
        MapNodeDetail::EngineBypassed => core(lang, keys::MUSIC_MAP_DETAIL_BYPASSED).to_string(),
        MapNodeDetail::EngineVstCount(count) => {
            core_with(lang, keys::MUSIC_MAP_DETAIL_VST_COUNT, &[("count", count)])
        }
        MapNodeDetail::PassThroughTesting => {
            core(lang, keys::MUSIC_MAP_DETAIL_PASS_TESTING).to_string()
        }
        MapNodeDetail::PassThroughVerified => {
            core(lang, keys::MUSIC_MAP_DETAIL_PASS_OK).to_string()
        }
        MapNodeDetail::DoublePlaybackSuspected => {
            core(lang, keys::MUSIC_MAP_DETAIL_PASS_DOUBLE).to_string()
        }
        MapNodeDetail::NotPassingThrough => {
            core(lang, keys::MUSIC_MAP_DETAIL_PASS_NONE).to_string()
        }
        MapNodeDetail::PassThroughReadyToTest => {
            core(lang, keys::MUSIC_MAP_DETAIL_PASS_READY).to_string()
        }
        MapNodeDetail::PassThroughUnverified => {
            core(lang, keys::MUSIC_MAP_DETAIL_PASS_UNVERIFIED).to_string()
        }
    }
}

fn action_label(lang: Lang, action: MapNodeAction) -> &'static str {
    match action {
        MapNodeAction::RefreshEnvironment => core(lang, keys::MUSIC_MAP_ACTION_REFRESH),
        MapNodeAction::OpenConnect => core(lang, keys::MUSIC_MAP_ACTION_CONNECT),
        MapNodeAction::RunChannelProbe => core(lang, keys::MUSIC_MAP_ACTION_PROBE),
        MapNodeAction::CancelProbe => core(lang, keys::MUSIC_MAP_ACTION_CANCEL_PROBE),
        MapNodeAction::RescanDevices => core(lang, keys::MUSIC_MAP_ACTION_RESCAN),
        MapNodeAction::DisableCompareBypass => core(lang, keys::MUSIC_MAP_ACTION_UNBYPASS),
        MapNodeAction::OpenEffects => core(lang, keys::MUSIC_MAP_ACTION_EFFECTS),
        MapNodeAction::RunPassThroughTest => core(lang, keys::MUSIC_MAP_ACTION_PASS),
        MapNodeAction::CancelPassThrough => core(lang, keys::MUSIC_MAP_ACTION_CANCEL_PASS),
    }
}

#[cfg(test)]
mod tests {
    // `super::*` は `gpui_kit::*` の `test` 属性を持ち込むため、必要な項目だけ明示輸入する。
    use super::{action_label, confidence_label, health_label, NODE_MIN_WIDTH};
    use crate::i18n::{core, keys, Lang};
    use crate::{color, part, shell, typeface, view};
    use auralyn_core::routing::{Confidence, HealthStatus};
    use auralyn_ui_model::connect_map::MapNodeAction;
    use gpui_kit::{px, FontWeight};

    /// 最小の窓（900×600）の「設定 ＞ 接続」およびホーム領域で 2 列折り返しがはみ出さないことを確認する。
    #[test]
    fn connection_map_two_columns_fit_connect_and_home_at_min_window() {
        for width in [
            crate::MIN_WINDOW_WIDTH
                - shell::RAIL_WIDTH
                - view::SAFETY_COLUMN_WIDTH
                - shell::SUBNAV_WIDTH,
            crate::MIN_WINDOW_WIDTH - shell::RAIL_WIDTH - view::SAFETY_COLUMN_WIDTH,
        ] {
            let page = px(width);
            let card_inner =
                (page - part::page_inset(page) * 2. - (color::space("inset") + px(1.)) * 2.)
                    .as_f32();
            let two_nodes_with_gap = NODE_MIN_WIDTH * 2. + 8.;
            assert!(
                two_nodes_with_gap <= card_inner,
                "最小窓幅 {card_inner:.1}px に 2 列のノード（{two_nodes_with_gap:.1}px）が収まりません"
            );
        }
    }

    /// 日英それぞれの 2 軸バッジ・途絶ラベル・操作ボタンがノード最小幅に収まることを確認する。
    #[test]
    fn node_badges_and_actions_fit_inside_node_min_width_in_ja_and_en() {
        let inner = NODE_MIN_WIDTH - 20.; // 左右 p_2p5 (10px * 2)
        for lang in [Lang::Ja, Lang::En] {
            let stopped = core(lang, keys::MUSIC_MAP_STOPPED_HERE);
            let stopped_w = typeface::width(stopped, 12., FontWeight::SEMIBOLD);
            assert!(
                stopped_w <= inner,
                "{lang:?} の途絶ラベル「{stopped}」({stopped_w:.1}px) がノード内幅 {inner:.1}px を超えます"
            );
            for h in [
                HealthStatus::Ok,
                HealthStatus::ActionNeeded,
                HealthStatus::Problem,
            ] {
                let w = typeface::width(health_label(lang, h), 12., FontWeight::NORMAL);
                assert!(w <= inner);
            }
            for c in [
                Confidence::Verified,
                Confidence::Inferred,
                Confidence::Unverified,
            ] {
                let w = typeface::width(confidence_label(lang, c), 12., FontWeight::NORMAL);
                assert!(w <= inner);
            }
            for act in [
                MapNodeAction::RefreshEnvironment,
                MapNodeAction::OpenConnect,
                MapNodeAction::RunChannelProbe,
                MapNodeAction::CancelProbe,
                MapNodeAction::RescanDevices,
                MapNodeAction::DisableCompareBypass,
                MapNodeAction::OpenEffects,
                MapNodeAction::RunPassThroughTest,
                MapNodeAction::CancelPassThrough,
            ] {
                let w = typeface::width(action_label(lang, act), 12., FontWeight::NORMAL);
                assert!(
                    w <= inner,
                    "{lang:?} のボタン「{}」({w:.1}px) がノード内幅 {inner:.1}px を超えます",
                    action_label(lang, act)
                );
            }
        }
    }
}

//! 音楽鑑賞の「接続マップ」GPUI 描画。
//!
//! - エフェクト画面上部の既存バー「音の通り道」（VST・大きな音を抑える）とは役割も名称も分離する。
//! - 正常時・停止中・ミュート・一時停止時のホーム画面は何も描画せず（`HomeMapMode::Hidden`）、
//!   オーロラ舞台のシンプルで洗練された見た目を保つ。
//! - 実配線・機器異常検出時（`HomeMapMode::Alert`）のみ、ホームに 1 行の最小警告帯を出す。
//! - 「設定 ＞ 接続」では、入れ子カードや多数のバッジを廃し、
//!   「1 本のスリムな流れバー」＋「次に手を付ける 1 ステップ案内（最大 1 ボタン）」だけで
//!   初心者が迷わず 1 手目を踏める構成にする。
//! - 状態（要確認 / 異常）は、正常でないときだけ見出しに出す。確度（確認済み / 推定 / 未確認）は
//!   見える所には出さず、案内文と読み上げ（`aria_label`）で伝える。
//! - 「再確認」はこのページにここの 1 つだけ。次の 1 手が再確認なら、見出し右のボタンは隠す。

use auralyn_core::route_eval::{DiagnosticCode, RouteSegmentKind};
use auralyn_core::routing::{Confidence, HealthStatus};
use auralyn_ui_model::connect_map::{
    ConnectionMapModel, MapNode, MapNodeAction, MapNodeDetail, MapNodeLabel, NextStepKind,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::color;
use crate::control::Button;
use crate::i18n::{core, core_with, keys, Lang};
use crate::part::Card;

/// 狭い窓（900×600）でも 2 列へ自然に折り返し、広い窓では 1 列 4 段で並ぶステップ最小幅。
/// 途絶ラベル（最大 120px）＋強調時の左右余白（px_2 * 2 = 16px）が 1 行で収まる値にする。
const STEP_MIN_WIDTH: f32 = 136.;

/// 「設定 ＞ 接続」で接続マップの全体カードを描画する。
/// 入れ子カードやノードごとのバッジ／ボタンを並べず、1 本の流れバーと「次の 1 ステップ」に絞る。
pub fn render_full(
    model: &ConnectionMapModel,
    lang: Lang,
    on_action: impl Fn(MapNodeAction, &mut Window, &mut App) + Clone + 'static,
) -> impl IntoElement {
    let next_kind = model.summary.next_step.kind;
    let aria_summary = core_with(
        lang,
        keys::MUSIC_MAP_COMPACT_SUMMARY,
        &[
            (
                "health",
                &summary_label(lang, model.summary.overall_health, next_kind),
            ),
            (
                "confidence",
                &confidence_label(lang, model.summary.overall_confidence),
            ),
        ],
    );

    let next_action = primary_connect_action(model.summary.next_step.action);
    let show_header_probe = model.summary.can_probe_asio
        && !matches!(
            next_action,
            Some(MapNodeAction::RunChannelProbe | MapNodeAction::CancelProbe)
        );
    let trailing = div()
        .flex()
        .items_center()
        .gap_1()
        .when(show_header_probe, |this| {
            let on_action = on_action.clone();
            this.child(
                Button::new("music-map-header-probe")
                    .label(core(lang, keys::MUSIC_MAP_ACTION_PROBE))
                    .icon(IconName::AudioLines)
                    .ghost()
                    .xsmall()
                    .on_click(move |_, window, cx| {
                        on_action(MapNodeAction::RunChannelProbe, window, cx)
                    }),
            )
        })
        .when(!is_refresh(next_action), |this| {
            let on_action = on_action.clone();
            this.child(
                Button::new("music-map-refresh")
                    .label(core(lang, keys::MUSIC_MAP_ACTION_REFRESH))
                    .icon(IconName::RefreshCw)
                    .ghost()
                    .xsmall()
                    .on_click(move |_, window, cx| {
                        on_action(MapNodeAction::RefreshEnvironment, window, cx)
                    }),
            )
        });

    let total = model.nodes.len();
    let mut flow_row = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_x_2()
        .gap_y_2()
        .px_3()
        .py_2p5()
        .rounded(px(color::radius("control")))
        .bg(color::well());

    for (idx, node) in model.nodes.iter().enumerate() {
        flow_row = flow_row.child(render_step(idx, node, lang));
        if idx + 1 < total {
            flow_row = flow_row.child(
                Icon::new(IconName::ChevronRight)
                    .xsmall()
                    .flex_shrink_0()
                    .text_color(if node.is_signal_active {
                        color::aurora_teal()
                    } else {
                        color::muted()
                    }),
            );
        }
    }

    let next_text = next_step_text(lang, next_kind);
    let next_tone = next_step_color(next_kind);
    let next_icon = next_step_icon(next_kind);

    let next_bar = div()
        .id("music-map-next-step")
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_2()
        .pt_1()
        .child(
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap_2()
                .child(
                    Icon::new(next_icon)
                        .small()
                        .flex_shrink_0()
                        .text_color(next_tone),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_sm()
                        .text_color(color::foreground())
                        .child(next_text),
                ),
        )
        .when_some(next_action, |this, action| {
            let btn = Button::new("music-map-next-action")
                .label(action_label(lang, action))
                .xsmall();
            let btn = if matches!(
                action,
                MapNodeAction::CancelPassThrough
                    | MapNodeAction::CancelProbe
                    | MapNodeAction::RescanDevices
                    | MapNodeAction::RunChannelProbe
                    | MapNodeAction::RunPassThroughTest
                    | MapNodeAction::DisableCompareBypass
            ) {
                btn.primary()
            } else {
                btn.outline()
            };
            this.child(btn.on_click(move |_, window, cx| on_action(action, window, cx)))
        });

    let body = div()
        .id("music-connection-map")
        .role(Role::Region)
        .aria_label(aria_summary)
        .flex()
        .flex_col()
        .gap_2p5()
        .child(flow_row)
        .child(next_bar);

    let card = Card::new(core(lang, keys::MUSIC_MAP_TITLE), body)
        .icon(health_icon(model.summary.overall_health))
        .trailing(trailing);
    match visible_health(lang, model.summary.overall_health, next_kind) {
        Some(health) => card.summary(health),
        None => card,
    }
}

/// 見出しに出す状態。正常なときは何も出さない。
fn visible_health(lang: Lang, health: HealthStatus, next: NextStepKind) -> Option<&'static str> {
    (health != HealthStatus::Ok).then(|| summary_label(lang, health, next))
}

/// 全体の状態の名前。曲を待っているだけのときは「要確認」と言わない。
fn summary_label(lang: Lang, health: HealthStatus, next: NextStepKind) -> &'static str {
    if next == NextStepKind::AwaitingPlayback {
        core(lang, keys::MUSIC_MAP_HEALTH_AWAITING)
    } else {
        health_label(lang, health)
    }
}

/// 「再確認」と名乗る操作か。
fn is_refresh(action: Option<MapNodeAction>) -> bool {
    matches!(
        action,
        Some(MapNodeAction::RescanDevices | MapNodeAction::RefreshEnvironment)
    )
}

/// 実配線・機器異常検出時（`HomeMapMode::Alert`）だけホーム画面に出す最小限の 1 行警告帯。
/// 正常時・停止中・ミュート・一時停止時は呼び出されない。
pub fn render_home_alert(
    model: &ConnectionMapModel,
    lang: Lang,
    on_action: impl Fn(MapNodeAction, &mut Window, &mut App) + Clone + 'static,
) -> impl IntoElement {
    let alert_kind = model
        .summary
        .structural_issue
        .unwrap_or(model.summary.next_step.kind);
    let text = next_step_text(lang, alert_kind);
    let primary = model
        .summary
        .next_step
        .action
        .filter(|act| *act != MapNodeAction::OpenConnect);

    div()
        .id("music-home-route-alert")
        .role(Role::Region)
        .aria_label(core(lang, keys::MUSIC_MAP_TITLE))
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_2()
        .px_3()
        .py_2()
        .rounded(px(color::radius("control")))
        .border_1()
        .border_color(color::warning())
        .bg(color::notice())
        .child(
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap_2()
                .child(
                    Icon::new(IconName::TriangleAlert)
                        .small()
                        .flex_shrink_0()
                        .text_color(color::warning()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_sm()
                        .text_color(color::foreground())
                        .child(text),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap_1p5()
                .when_some(primary, |this, action| {
                    let on_action = on_action.clone();
                    this.child(
                        Button::new("music-home-alert-primary")
                            .label(action_label(lang, action))
                            .primary()
                            .xsmall()
                            .on_click(move |_, window, cx| on_action(action, window, cx)),
                    )
                })
                .child(
                    Button::new("music-home-alert-connect")
                        .label(core(lang, keys::MUSIC_MAP_ACTION_CONNECT))
                        .icon(IconName::ChevronRight)
                        .ghost()
                        .xsmall()
                        .on_click(move |_, window, cx| {
                            on_action(MapNodeAction::OpenConnect, window, cx)
                        }),
                ),
        )
}

/// 「設定 ＞ 接続」上で出す主アクション。「接続設定を開く」はすでに同じ画面にいるため省く。
fn primary_connect_action(action: Option<MapNodeAction>) -> Option<MapNodeAction> {
    action.filter(|act| *act != MapNodeAction::OpenConnect)
}

fn render_step(idx: usize, node: &MapNode, lang: Lang) -> impl IntoElement {
    let role_name = segment_role_label(lang, node.kind);
    let detail_text = node_detail_text(lang, &node.detail);
    // Auralyn の段は役割名と名前が同じなので、名前の場所には今していることを出す。
    let (display_name, spoken_detail) = match &node.label {
        MapNodeLabel::Auralyn => (detail_text, String::new()),
        label => (node_label_text(lang, label), format!(" - {detail_text}")),
    };
    let health_text = health_label(lang, node.health);
    let conf_text = confidence_label(lang, node.confidence);

    let active_spoken = if node.is_signal_active {
        format!(", {}", core(lang, keys::MUSIC_MAP_DETAIL_SIGNAL))
    } else {
        String::new()
    };
    let spoken = if node.is_first_blocker {
        format!(
            "{role_name}: {display_name} ({health_text}, {conf_text}, {}){spoken_detail}",
            core(lang, keys::MUSIC_MAP_STOPPED_HERE)
        )
    } else {
        format!(
            "{role_name}: {display_name} ({health_text}, {conf_text}{active_spoken}){spoken_detail}"
        )
    };

    let icon_color = if node.is_first_blocker {
        color::warning()
    } else if node.is_signal_active {
        color::aurora_teal()
    } else {
        color::muted()
    };

    div()
        .id(ElementId::NamedInteger("music-map-node".into(), idx as u64))
        .role(Role::Group)
        .aria_label(spoken)
        .flex_1()
        .min_w(px(STEP_MIN_WIDTH))
        .flex()
        .flex_col()
        .gap_0p5()
        .when(node.is_first_blocker, |this| {
            this.px_2()
                .py_1()
                .rounded(px(color::radius("control")))
                .border_1()
                .border_color(color::warning())
                .bg(color::notice())
        })
        .child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .min_w_0()
                .child(
                    Icon::new(segment_icon(node.kind))
                        .xsmall()
                        .text_color(icon_color),
                )
                .child(div().text_xs().text_color(color::muted()).child(role_name))
                .when(node.is_signal_active && !node.is_first_blocker, |this| {
                    this.child(
                        Icon::new(IconName::AudioWaveform)
                            .xsmall()
                            .text_color(color::aurora_green()),
                    )
                }),
        )
        .child(
            div()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(color::foreground())
                .truncate()
                .child(display_name),
        )
        .when(node.is_first_blocker, |this| {
            this.child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(color::warning())
                    .child(core(lang, keys::MUSIC_MAP_STOPPED_HERE)),
            )
        })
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
        RouteSegmentKind::AuralynEngine => "Auralyn",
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

fn next_step_icon(kind: NextStepKind) -> IconName {
    match kind {
        NextStepKind::HealthyVerified => IconName::Check,
        NextStepKind::DeviceUnavailable(_)
        | NextStepKind::CableLoop
        | NextStepKind::SampleRateMismatch
        | NextStepKind::DoublePlaybackSuspected
        | NextStepKind::NotPassingThrough
        | NextStepKind::Muted
        | NextStepKind::OutputGainZero
        | NextStepKind::OutputUnapplied => IconName::TriangleAlert,
        NextStepKind::PassThroughTesting
        | NextStepKind::ChannelProbeRunning
        | NextStepKind::ChooseRoute
        | NextStepKind::StartAudio
        | NextStepKind::CompareBypassed
        | NextStepKind::InputSilentProbe
        | NextStepKind::InputSilent
        | NextStepKind::AppSilent
        | NextStepKind::AwaitingPlayback
        | NextStepKind::PassThroughReady
        | NextStepKind::PassThroughVerifiedSourceUnverified
        | NextStepKind::HealthyUnverified => IconName::Info,
    }
}

fn next_step_color(kind: NextStepKind) -> Hsla {
    match kind {
        NextStepKind::HealthyVerified => color::success(),
        NextStepKind::DeviceUnavailable(_)
        | NextStepKind::CableLoop
        | NextStepKind::SampleRateMismatch
        | NextStepKind::DoublePlaybackSuspected
        | NextStepKind::NotPassingThrough
        | NextStepKind::Muted
        | NextStepKind::OutputGainZero
        | NextStepKind::OutputUnapplied => color::warning(),
        NextStepKind::PassThroughTesting
        | NextStepKind::ChannelProbeRunning
        | NextStepKind::ChooseRoute
        | NextStepKind::StartAudio
        | NextStepKind::CompareBypassed
        | NextStepKind::InputSilentProbe
        | NextStepKind::InputSilent
        | NextStepKind::AppSilent
        | NextStepKind::AwaitingPlayback
        | NextStepKind::PassThroughReady
        | NextStepKind::PassThroughVerifiedSourceUnverified
        | NextStepKind::HealthyUnverified => color::primary(),
    }
}

fn next_step_text(lang: Lang, kind: NextStepKind) -> &'static str {
    match kind {
        NextStepKind::PassThroughTesting => core(lang, keys::MUSIC_MAP_NEXT_PASS_TESTING),
        NextStepKind::ChannelProbeRunning => core(lang, keys::MUSIC_MAP_NEXT_PROBING),
        NextStepKind::DeviceUnavailable(DiagnosticCode::DeviceUnplugged) => {
            core(lang, keys::MUSIC_MAP_NEXT_UNPLUGGED)
        }
        NextStepKind::DeviceUnavailable(DiagnosticCode::DeviceDisabled) => {
            core(lang, keys::MUSIC_MAP_NEXT_DISABLED)
        }
        NextStepKind::DeviceUnavailable(_) => core(lang, keys::MUSIC_MAP_NEXT_NOT_PRESENT),
        NextStepKind::CableLoop => core(lang, keys::MUSIC_MAP_NEXT_LOOP),
        NextStepKind::SampleRateMismatch => core(lang, keys::MUSIC_MAP_NEXT_RATE),
        NextStepKind::DoublePlaybackSuspected => core(lang, keys::MUSIC_MAP_NEXT_DOUBLE),
        NextStepKind::NotPassingThrough => core(lang, keys::MUSIC_MAP_NEXT_NOT_PASSING),
        NextStepKind::ChooseRoute => core(lang, keys::MUSIC_MAP_NEXT_CHOOSE_ROUTE),
        NextStepKind::StartAudio => core(lang, keys::MUSIC_MAP_NEXT_START_AUDIO),
        NextStepKind::Muted => core(lang, keys::MUSIC_MAP_NEXT_MUTED),
        NextStepKind::OutputGainZero => core(lang, keys::MUSIC_MAP_NEXT_GAIN_ZERO),
        NextStepKind::OutputUnapplied => core(lang, keys::MUSIC_MAP_NEXT_UNAPPLIED),
        NextStepKind::CompareBypassed => core(lang, keys::MUSIC_MAP_NEXT_BYPASSED),
        NextStepKind::InputSilentProbe => core(lang, keys::MUSIC_MAP_NEXT_SILENT_PROBE),
        NextStepKind::InputSilent => core(lang, keys::MUSIC_MAP_NEXT_SILENT),
        NextStepKind::AppSilent => core(lang, keys::MUSIC_MAP_NEXT_APP_SILENT),
        NextStepKind::AwaitingPlayback => core(lang, keys::MUSIC_MAP_NEXT_AWAITING),
        NextStepKind::PassThroughReady => core(lang, keys::MUSIC_MAP_NEXT_PASS_READY),
        NextStepKind::HealthyVerified => core(lang, keys::MUSIC_MAP_NEXT_VERIFIED),
        NextStepKind::PassThroughVerifiedSourceUnverified => {
            core(lang, keys::MUSIC_MAP_NEXT_VERIFIED_SOURCE_UNVERIFIED)
        }
        NextStepKind::HealthyUnverified => core(lang, keys::MUSIC_MAP_NEXT_UNVERIFIED),
    }
}

fn node_label_text(lang: Lang, label: &MapNodeLabel) -> String {
    match label {
        MapNodeLabel::Named(name) => name.clone(),
        MapNodeLabel::SystemAudio => core(lang, keys::MUSIC_MAP_SYSTEM_AUDIO).to_string(),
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
        MapNodeDetail::EngineVstLoading => core(lang, keys::VST_LOADING).to_string(),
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
        MapNodeAction::RefreshEnvironment | MapNodeAction::RescanDevices => {
            core(lang, keys::MUSIC_MAP_ACTION_REFRESH)
        }
        MapNodeAction::OpenConnect => core(lang, keys::MUSIC_MAP_ACTION_CONNECT),
        MapNodeAction::RunChannelProbe => core(lang, keys::MUSIC_MAP_ACTION_PROBE),
        MapNodeAction::CancelProbe => core(lang, keys::MUSIC_MAP_ACTION_CANCEL_PROBE),
        MapNodeAction::DisableCompareBypass => core(lang, keys::MUSIC_MAP_ACTION_UNBYPASS),
        MapNodeAction::OpenEffects => core(lang, keys::MUSIC_MAP_ACTION_EFFECTS),
        MapNodeAction::RunPassThroughTest => core(lang, keys::MUSIC_MAP_ACTION_PASS),
        MapNodeAction::CancelPassThrough => core(lang, keys::MUSIC_MAP_ACTION_CANCEL_PASS),
    }
}

#[cfg(test)]
mod tests {
    // `super::*` は `gpui_kit::*` の `test` 属性を持ち込むため、必要な項目だけ明示輸入する。
    use super::{
        action_label, is_refresh, next_step_text, primary_connect_action, visible_health,
        STEP_MIN_WIDTH,
    };
    use crate::i18n::{core, keys, Lang};
    use crate::{color, part, shell, typeface, view};
    use auralyn_core::route_eval::DiagnosticCode;
    use auralyn_core::routing::HealthStatus;
    use auralyn_ui_model::connect_map::{MapNodeAction, NextStepKind};
    use gpui_kit::{px, FontWeight};

    #[test]
    fn the_heading_names_the_health_only_when_something_is_wrong() {
        for lang in [Lang::Ja, Lang::En] {
            let next = NextStepKind::HealthyUnverified;
            assert_eq!(visible_health(lang, HealthStatus::Ok, next), None);
            for health in [HealthStatus::ActionNeeded, HealthStatus::Problem] {
                assert!(visible_health(lang, health, next).is_some_and(|text| !text.is_empty()));
            }
            assert_eq!(
                visible_health(
                    lang,
                    HealthStatus::ActionNeeded,
                    NextStepKind::AwaitingPlayback
                ),
                Some(core(lang, keys::MUSIC_MAP_HEALTH_AWAITING))
            );
        }
    }

    #[test]
    fn a_next_step_that_refreshes_replaces_the_refresh_button() {
        let refresh = core(Lang::Ja, keys::MUSIC_MAP_ACTION_REFRESH);
        for action in [
            MapNodeAction::RefreshEnvironment,
            MapNodeAction::RescanDevices,
        ] {
            assert!(is_refresh(Some(action)));
            assert_eq!(action_label(Lang::Ja, action), refresh);
        }
        assert!(!is_refresh(None));
        assert!(!is_refresh(Some(MapNodeAction::RunPassThroughTest)));
    }

    /// 最小の窓（900×600）の「設定 ＞ 接続」で 2 列のステップと区切り矢印がはみ出さないことを確認する。
    #[test]
    fn connection_map_slim_steps_fit_connect_at_min_window() {
        let width = crate::MIN_WINDOW_WIDTH
            - shell::RAIL_WIDTH
            - view::SAFETY_COLUMN_WIDTH
            - shell::SUBNAV_WIDTH;
        let page = px(width);
        let card_inner =
            (page - part::page_inset(page) * 2. - (color::space("inset") + px(1.)) * 2.).as_f32();
        let well_inner = card_inner - 24.; // px_3 * 2
        let two_steps_with_arrow = STEP_MIN_WIDTH * 2. + 12. + 16.;
        assert!(
            two_steps_with_arrow <= well_inner,
            "最小窓幅 {well_inner:.1}px に 2 列のステップ（{two_steps_with_arrow:.1}px）が収まりません"
        );
    }

    /// 日英それぞれの途絶ラベル・案内文・単一アクションボタンが欠落せず収まることを確認する。
    #[test]
    fn next_step_copy_and_stopped_label_are_present_and_fit_in_ja_and_en() {
        let all_steps = [
            NextStepKind::PassThroughTesting,
            NextStepKind::ChannelProbeRunning,
            NextStepKind::DeviceUnavailable(DiagnosticCode::DeviceNotPresent),
            NextStepKind::DeviceUnavailable(DiagnosticCode::DeviceUnplugged),
            NextStepKind::DeviceUnavailable(DiagnosticCode::DeviceDisabled),
            NextStepKind::CableLoop,
            NextStepKind::SampleRateMismatch,
            NextStepKind::DoublePlaybackSuspected,
            NextStepKind::NotPassingThrough,
            NextStepKind::ChooseRoute,
            NextStepKind::StartAudio,
            NextStepKind::Muted,
            NextStepKind::OutputGainZero,
            NextStepKind::OutputUnapplied,
            NextStepKind::CompareBypassed,
            NextStepKind::InputSilentProbe,
            NextStepKind::InputSilent,
            NextStepKind::AppSilent,
            NextStepKind::AwaitingPlayback,
            NextStepKind::PassThroughReady,
            NextStepKind::HealthyVerified,
            NextStepKind::PassThroughVerifiedSourceUnverified,
            NextStepKind::HealthyUnverified,
        ];
        let inner = STEP_MIN_WIDTH - 16.; // 途絶強調時の左右 px_2 (8px * 2)
        for lang in [Lang::Ja, Lang::En] {
            let stopped = core(lang, keys::MUSIC_MAP_STOPPED_HERE);
            let stopped_w = typeface::width(stopped, 12., FontWeight::SEMIBOLD);
            assert!(
                stopped_w <= inner,
                "{lang:?} の途絶ラベル「{stopped}」({stopped_w:.1}px) がステップ内幅 {inner:.1}px を超えます"
            );
            for kind in all_steps {
                assert!(
                    !next_step_text(lang, kind).trim().is_empty(),
                    "{lang:?} の NextStepKind::{kind:?} の文言が空です"
                );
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
                assert!(!action_label(lang, act).trim().is_empty());
            }
        }
        // 「設定 ＞ 接続」上では同じ画面を開く重複ボタンを出さない。
        assert_eq!(
            primary_connect_action(Some(MapNodeAction::OpenConnect)),
            None
        );
        assert_eq!(
            primary_connect_action(Some(MapNodeAction::RunPassThroughTest)),
            Some(MapNodeAction::RunPassThroughTest)
        );
    }
}

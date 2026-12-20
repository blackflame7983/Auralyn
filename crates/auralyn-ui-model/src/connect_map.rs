//! 音楽鑑賞の「接続マップ」表示モデル（GPUI 非依存・純粋関数）。
//!
//! `auralyn_core::route_eval::ActiveRouteEvaluation` の 2 軸評価（`Confidence` × `HealthStatus`）を、
//! 画面描画に必要な構造へ変換する。
//!
//! - 確度（確認済み / 推定 / 未確認）と状態（正常 / 要確認 / 異常）を混同せず保持する。
//! - 信号が途絶えた・異常が発生した最初の 1 区間だけを `is_first_blocker = true` として強調する。
//! - 通常再生中・停止中・ユーザー意図のミュート／音量 0%／一時停止時のホーム画面は
//!   `HomeMapMode::Compact` とし、オーロラ舞台の圧迫やレイアウト跳ねを防ぐ。
//! - 機器抜去・循環・周波数不一致・通過確認異常など実配線トラブル時は `HomeMapMode::Expanded` へ段階開示する。
//! - 各ノードのクリック操作は閉じた安全な `MapNodeAction` のみとし、自動ミュート解除や自由配線は行わない。

use crate::connect::DevicesState;
use auralyn_core::route_eval::{
    ActiveRouteEvaluation, DiagnosticCode, PassThroughAnswer, RouteSegmentKind,
};
use auralyn_core::routing::{without_rate, Confidence, HealthStatus};

/// 接続マップ構築時に画面側から渡す現在コンテキスト。
#[derive(Clone, Debug)]
pub struct MapContext {
    pub running: bool,
    pub has_snapshot: bool,
    pub devices_state: DevicesState,
    pub input_selected: bool,
    pub output_selected: bool,
    pub input_device_issue: Option<DiagnosticCode>,
    pub output_device_issue: Option<DiagnosticCode>,
    pub live_input_meter: bool,
    pub live_output_meter: bool,
    pub muted: bool,
    pub output_gain_zero: bool,
    pub compare_bypassed: bool,
    pub active_vst_count: usize,
    pub can_probe_asio: bool,
    pub can_start_pass_through: bool,
    pub pass_through_busy: bool,
    pub probe_busy: bool,
    pub pass_through_answer: Option<PassThroughAnswer>,
}

/// ノードの主表示名（日英ローカライズ漏れを防ぐため既定名は構造化 enum で持つ）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MapNodeLabel {
    /// 実測または選択済みの名前（周波数タグを除去済み）。
    Named(String),
    /// 再生アプリ未特定時の既定ラベル。
    DefaultSourceApp,
    /// 機器一覧・保存済み設定の読み込み中。
    Loading,
    /// 機器一覧の取得に失敗し経路を確認できない。
    LoadFailed,
    /// 入力または出力が未選択。
    Unselected,
    /// Auralyn 本体。
    Auralyn,
}

/// ノードの補足説明（英語画面に日本語が混入しないよう構造化コードで持つ）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MapNodeDetail {
    /// 環境スナップショット取得前。
    CheckingEnvironment,
    /// 再生中アプリが対になる端点へ出力中（端点名は言語中立）。
    ActiveSource { endpoint: String },
    /// 別の端点で再生中。
    PlayingElsewhere,
    /// 再生中ピーク未観測。
    NoPlaybackObserved,
    /// 停止中。
    Stopped,
    /// 入力信号あり。
    InputSignalPresent,
    /// 入力無音継続。
    InputSilent,
    /// チャンネル探索を実行中。
    ChannelProbeRunning,
    /// 同一仮想ケーブル循環。
    CableLoop,
    /// 共有モード周波数不一致。
    SampleRateMismatch,
    /// 機器が抜去・端子抜け・無効化されている。
    DeviceUnavailable(DiagnosticCode),
    /// 出力ミュート中。
    EngineMuted,
    /// 出力音量 0%。
    EngineGainZero,
    /// 比較モードで VST 一時オフ中。
    EngineBypassed,
    /// 有効な VST 数。
    EngineVstCount(usize),
    /// 通過確認テスト実行中（−24 dB 一時減衰中）。
    PassThroughTesting,
    /// 通過確認テストで通過確認済み。
    PassThroughVerified,
    /// 二重再生の疑い。
    DoublePlaybackSuspected,
    /// Auralyn を経由していない疑い。
    NotPassingThrough,
    /// 通過確認テスト前（押すと一時 −24 dB 減衰で確認できる）。
    PassThroughReadyToTest,
    /// 通過確認テスト前（外部出力先 / 停止中や条件未達）。
    PassThroughUnverified,
}

/// ノードをクリックしたときに実行できる安全な操作（自由配線・自動ミュート解除は含めない）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MapNodeAction {
    /// 環境スナップショットと機器一覧を再確認する。
    RefreshEnvironment,
    /// 接続設定（「設定 ＞ 接続」）を開く。
    OpenConnect,
    /// ASIO の音でチャンネル探索を開始する。
    RunChannelProbe,
    /// 進行中のチャンネル探索を中止する。
    CancelProbe,
    /// 機器一覧を再スキャンする。
    RescanDevices,
    /// 比較モード（VST 一時オフ）を解除して加工音へ戻す（ロック中でも戻せる）。
    DisableCompareBypass,
    /// エフェクト（VST）画面を開く。
    OpenEffects,
    /// 一時 −24 dB 通過確認テストを開始する。
    RunPassThroughTest,
    /// 進行中の通過確認テストを即座に元へ戻す。
    CancelPassThrough,
}

/// 接続マップの 1 ノード。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MapNode {
    pub kind: RouteSegmentKind,
    pub label: MapNodeLabel,
    pub confidence: Confidence,
    pub health: HealthStatus,
    pub detail: MapNodeDetail,
    /// 実際に信号が通過している区間として活性表示するか。
    pub is_signal_active: bool,
    /// 信号途絶・異常が最初に起きている区間（「ここで止まっています」強調対象）。
    pub is_first_blocker: bool,
    /// ノードクリック時の安全な操作（無ければ `None`）。
    pub action: Option<MapNodeAction>,
}

/// ホーム画面での段階開示モード。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HomeMapMode {
    /// 通常再生・停止・ミュート・一時停止時：オーロラ舞台を圧迫せずレイアウトを跳ねさせない 1 行表示。
    Compact,
    /// 実配線・機器異常検出時：全体マップをホームへ自動展開して途絶箇所を示す。
    Expanded,
}

/// 接続マップ全体の要約。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MapSummary {
    pub overall_health: HealthStatus,
    pub overall_confidence: Confidence,
    pub first_blocker: Option<RouteSegmentKind>,
    pub primary_issue: Option<DiagnosticCode>,
    pub home_mode: HomeMapMode,
}

/// 画面描画へ渡す接続マップ完成モデル。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectionMapModel {
    pub nodes: Vec<MapNode>,
    pub summary: MapSummary,
}

/// `ActiveRouteEvaluation` と現在コンテキストから、接続マップモデルを純粋に構築する。
pub fn build_connection_map(eval: &ActiveRouteEvaluation, ctx: &MapContext) -> ConnectionMapModel {
    let mut nodes = Vec::with_capacity(eval.segments.len());
    let mut first_blocker: Option<RouteSegmentKind> = None;

    let has_cable_loop = eval
        .issues
        .iter()
        .any(|i| i.code == DiagnosticCode::CableLoopBlocked);
    let has_rate_mismatch = eval
        .issues
        .iter()
        .any(|i| i.code == DiagnosticCode::SampleRateMismatch);
    let has_input_silent = eval
        .issues
        .iter()
        .any(|i| i.code == DiagnosticCode::InputSilent);
    let has_double_playback = eval
        .issues
        .iter()
        .any(|i| i.code == DiagnosticCode::PossibleDoublePlayback);
    let has_not_passing = eval
        .issues
        .iter()
        .any(|i| i.code == DiagnosticCode::PassThroughNotAffectingOutput);
    let fallback_device_issue = eval.issues.iter().find_map(|i| {
        matches!(
            i.code,
            DiagnosticCode::DeviceNotPresent
                | DiagnosticCode::DeviceUnplugged
                | DiagnosticCode::DeviceDisabled
        )
        .then_some(i.code)
    });

    for seg in &eval.segments {
        let mut health = seg.health;
        // 循環検出時は入口・出口の双方に異常が出ていることを分かりやすく示す。
        if has_cable_loop
            && matches!(
                seg.kind,
                RouteSegmentKind::AuralynInput | RouteSegmentKind::OutputTarget
            )
        {
            health = HealthStatus::Problem;
        }
        // サンプルレート不一致も入口の異常として強調する。
        if has_rate_mismatch && seg.kind == RouteSegmentKind::AuralynInput {
            health = HealthStatus::Problem;
        }
        // スナップショット取得前の再生元は未確認とする。
        let confidence = if !ctx.has_snapshot && seg.kind == RouteSegmentKind::SourceApp {
            Confidence::Unverified
        } else {
            seg.confidence
        };

        let is_first_blocker = if health == HealthStatus::Problem && first_blocker.is_none() {
            first_blocker = Some(seg.kind);
            true
        } else {
            false
        };

        let flags = DetailFlags {
            has_cable_loop,
            has_rate_mismatch,
            has_input_silent,
            has_double_playback,
            has_not_passing,
            fallback_device_issue,
        };
        let label = build_label(seg.kind, &seg.label, confidence, ctx);
        let detail = build_detail(seg.kind, &seg.detail, confidence, health, ctx, flags);
        let is_signal_active = is_node_signal_active(seg.kind, confidence, health, ctx);
        let action = choose_node_action(seg.kind, health, &detail, ctx);

        nodes.push(MapNode {
            kind: seg.kind,
            label,
            confidence,
            health,
            detail,
            is_signal_active,
            is_first_blocker,
            action,
        });
    }

    let overall_health = nodes
        .iter()
        .map(|n| n.health)
        .fold(HealthStatus::Ok, worst_health);

    let overall_confidence = if nodes.is_empty() {
        Confidence::Unverified
    } else if let Some(blocker_kind) = first_blocker {
        nodes
            .iter()
            .find(|n| n.kind == blocker_kind)
            .map(|n| n.confidence)
            .unwrap_or(Confidence::Unverified)
    } else {
        // 異常が無いときは全区間のうち最も低い確度を採用し、未確認を「確認済み」と偽らない。
        nodes
            .iter()
            .map(|n| n.confidence)
            .fold(Confidence::Verified, lowest_confidence)
    };

    let primary_issue = eval
        .issues
        .iter()
        .find(|i| i.health == HealthStatus::Problem)
        .or_else(|| eval.issues.first())
        .map(|i| i.code);

    // 緊急ミュート・音量 0%・一時停止（無音）だけでホーム画面を跳ねさせず、
    // 機器抜去・循環・周波数不一致・通過確認異常などの実配線トラブル時だけ自動展開する。
    let has_structural_problem = nodes.iter().any(|n| {
        matches!(
            n.detail,
            MapNodeDetail::DeviceUnavailable(_)
                | MapNodeDetail::CableLoop
                | MapNodeDetail::SampleRateMismatch
                | MapNodeDetail::DoublePlaybackSuspected
                | MapNodeDetail::NotPassingThrough
        )
    });
    let home_mode = if has_structural_problem {
        HomeMapMode::Expanded
    } else {
        HomeMapMode::Compact
    };

    ConnectionMapModel {
        nodes,
        summary: MapSummary {
            overall_health,
            overall_confidence,
            first_blocker,
            primary_issue,
            home_mode,
        },
    }
}

fn missing_device_label(devices_state: DevicesState) -> MapNodeLabel {
    match devices_state {
        DevicesState::Loading => MapNodeLabel::Loading,
        DevicesState::Failed => MapNodeLabel::LoadFailed,
        DevicesState::Ready => MapNodeLabel::Unselected,
    }
}

fn build_label(
    kind: RouteSegmentKind,
    raw_label: &str,
    confidence: Confidence,
    ctx: &MapContext,
) -> MapNodeLabel {
    match kind {
        RouteSegmentKind::SourceApp => {
            if confidence == Confidence::Unverified || raw_label.trim().is_empty() {
                MapNodeLabel::DefaultSourceApp
            } else {
                MapNodeLabel::Named(without_rate(raw_label).to_string())
            }
        }
        RouteSegmentKind::AuralynInput => {
            if !ctx.input_selected || raw_label.trim().is_empty() {
                missing_device_label(ctx.devices_state)
            } else {
                MapNodeLabel::Named(without_rate(raw_label).to_string())
            }
        }
        RouteSegmentKind::AuralynEngine => MapNodeLabel::Auralyn,
        RouteSegmentKind::OutputTarget => {
            if !ctx.output_selected || raw_label.trim().is_empty() {
                missing_device_label(ctx.devices_state)
            } else {
                MapNodeLabel::Named(without_rate(raw_label).to_string())
            }
        }
        RouteSegmentKind::VirtualBus => {
            if raw_label.trim().is_empty() {
                missing_device_label(ctx.devices_state)
            } else {
                MapNodeLabel::Named(without_rate(raw_label).to_string())
            }
        }
    }
}

#[derive(Clone, Copy)]
struct DetailFlags {
    has_cable_loop: bool,
    has_rate_mismatch: bool,
    has_input_silent: bool,
    has_double_playback: bool,
    has_not_passing: bool,
    fallback_device_issue: Option<DiagnosticCode>,
}

fn build_detail(
    kind: RouteSegmentKind,
    raw_detail: &str,
    confidence: Confidence,
    health: HealthStatus,
    ctx: &MapContext,
    flags: DetailFlags,
) -> MapNodeDetail {
    let DetailFlags {
        has_cable_loop,
        has_rate_mismatch,
        has_input_silent,
        has_double_playback,
        has_not_passing,
        fallback_device_issue,
    } = flags;
    match kind {
        RouteSegmentKind::SourceApp => {
            if !ctx.has_snapshot {
                MapNodeDetail::CheckingEnvironment
            } else if confidence == Confidence::Verified {
                MapNodeDetail::ActiveSource {
                    endpoint: without_rate(raw_detail).to_string(),
                }
            } else if confidence == Confidence::Inferred {
                MapNodeDetail::PlayingElsewhere
            } else {
                MapNodeDetail::NoPlaybackObserved
            }
        }
        RouteSegmentKind::VirtualBus => {
            if !ctx.running {
                MapNodeDetail::Stopped
            } else if ctx.live_input_meter {
                MapNodeDetail::InputSignalPresent
            } else {
                MapNodeDetail::NoPlaybackObserved
            }
        }
        RouteSegmentKind::AuralynInput => {
            if ctx.probe_busy {
                MapNodeDetail::ChannelProbeRunning
            } else if has_cable_loop {
                MapNodeDetail::CableLoop
            } else if has_rate_mismatch {
                MapNodeDetail::SampleRateMismatch
            } else if has_input_silent {
                MapNodeDetail::InputSilent
            } else if health == HealthStatus::Problem {
                ctx.input_device_issue
                    .or(fallback_device_issue)
                    .map(MapNodeDetail::DeviceUnavailable)
                    .unwrap_or(MapNodeDetail::InputSilent)
            } else if !ctx.running {
                MapNodeDetail::Stopped
            } else if ctx.live_input_meter {
                MapNodeDetail::InputSignalPresent
            } else {
                MapNodeDetail::NoPlaybackObserved
            }
        }
        RouteSegmentKind::AuralynEngine => {
            if ctx.muted {
                MapNodeDetail::EngineMuted
            } else if ctx.output_gain_zero {
                MapNodeDetail::EngineGainZero
            } else if ctx.compare_bypassed {
                MapNodeDetail::EngineBypassed
            } else {
                MapNodeDetail::EngineVstCount(ctx.active_vst_count)
            }
        }
        RouteSegmentKind::OutputTarget => {
            if ctx.pass_through_busy {
                MapNodeDetail::PassThroughTesting
            } else if has_cable_loop {
                MapNodeDetail::CableLoop
            } else if has_double_playback {
                MapNodeDetail::DoublePlaybackSuspected
            } else if has_not_passing {
                MapNodeDetail::NotPassingThrough
            } else if health == HealthStatus::Problem {
                ctx.output_device_issue
                    .or(fallback_device_issue)
                    .map(MapNodeDetail::DeviceUnavailable)
                    .unwrap_or(MapNodeDetail::PassThroughUnverified)
            } else if !ctx.running {
                MapNodeDetail::Stopped
            } else if ctx.pass_through_answer == Some(PassThroughAnswer::ClearlyQuieter) {
                MapNodeDetail::PassThroughVerified
            } else if ctx.can_start_pass_through && !ctx.probe_busy {
                MapNodeDetail::PassThroughReadyToTest
            } else {
                MapNodeDetail::PassThroughUnverified
            }
        }
    }
}

fn is_node_signal_active(
    kind: RouteSegmentKind,
    confidence: Confidence,
    health: HealthStatus,
    ctx: &MapContext,
) -> bool {
    if !ctx.running || health == HealthStatus::Problem {
        return false;
    }
    match kind {
        RouteSegmentKind::SourceApp => confidence == Confidence::Verified,
        RouteSegmentKind::VirtualBus | RouteSegmentKind::AuralynInput => ctx.live_input_meter,
        RouteSegmentKind::AuralynEngine => {
            (ctx.live_input_meter || ctx.live_output_meter) && !ctx.muted && !ctx.output_gain_zero
        }
        // 外部出力先は通過確認テストで Verified になるまで「通過確認済みの活性」とは見せない。
        RouteSegmentKind::OutputTarget => {
            ctx.live_output_meter
                && !ctx.muted
                && !ctx.output_gain_zero
                && confidence == Confidence::Verified
                && health == HealthStatus::Ok
        }
    }
}

fn choose_node_action(
    kind: RouteSegmentKind,
    health: HealthStatus,
    detail: &MapNodeDetail,
    ctx: &MapContext,
) -> Option<MapNodeAction> {
    match kind {
        RouteSegmentKind::SourceApp | RouteSegmentKind::VirtualBus => {
            Some(MapNodeAction::RefreshEnvironment)
        }
        RouteSegmentKind::AuralynInput => {
            if ctx.probe_busy {
                Some(MapNodeAction::CancelProbe)
            } else if matches!(detail, MapNodeDetail::DeviceUnavailable(_)) {
                Some(MapNodeAction::RescanDevices)
            } else if ctx.running && ctx.can_probe_asio && !ctx.pass_through_busy {
                Some(MapNodeAction::RunChannelProbe)
            } else {
                Some(MapNodeAction::OpenConnect)
            }
        }
        RouteSegmentKind::AuralynEngine => {
            // 緊急ミュートや音量 0% はノードクリックで勝手に解除・変更しない（安全原則 4）。
            if ctx.muted || ctx.output_gain_zero {
                None
            } else if ctx.running && ctx.compare_bypassed {
                // 比較モードの解除（加工音へ戻す向き）は操作ロック中でも安全に許可される（DESIGN 121）。
                Some(MapNodeAction::DisableCompareBypass)
            } else {
                Some(MapNodeAction::OpenEffects)
            }
        }
        RouteSegmentKind::OutputTarget => {
            if ctx.pass_through_busy {
                Some(MapNodeAction::CancelPassThrough)
            } else if matches!(
                detail,
                MapNodeDetail::DoublePlaybackSuspected | MapNodeDetail::NotPassingThrough
            ) {
                // 通過確認で異常が出たときは再減衰ではなく接続設定・対処案へ誘導する。
                Some(MapNodeAction::OpenConnect)
            } else if matches!(detail, MapNodeDetail::DeviceUnavailable(_))
                || (health == HealthStatus::Problem && !matches!(detail, MapNodeDetail::CableLoop))
            {
                Some(MapNodeAction::RescanDevices)
            } else if ctx.can_start_pass_through && !ctx.probe_busy {
                Some(MapNodeAction::RunPassThroughTest)
            } else {
                Some(MapNodeAction::OpenConnect)
            }
        }
    }
}

fn worst_health(a: HealthStatus, b: HealthStatus) -> HealthStatus {
    match (a, b) {
        (HealthStatus::Problem, _) | (_, HealthStatus::Problem) => HealthStatus::Problem,
        (HealthStatus::ActionNeeded, _) | (_, HealthStatus::ActionNeeded) => {
            HealthStatus::ActionNeeded
        }
        _ => HealthStatus::Ok,
    }
}

fn lowest_confidence(a: Confidence, b: Confidence) -> Confidence {
    match (a, b) {
        (Confidence::Unverified, _) | (_, Confidence::Unverified) => Confidence::Unverified,
        (Confidence::Inferred, _) | (_, Confidence::Inferred) => Confidence::Inferred,
        _ => Confidence::Verified,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use auralyn_core::route_eval::{evaluate_active_route, ActiveRouteInput};
    use auralyn_core::routing::{
        ActiveAppSession, DeviceKind, EndpointDirection, EndpointId, EndpointState,
        EnvironmentEndpoint, EnvironmentSnapshot, PeakReading, VoicemeeterStatus,
    };

    fn sample_snapshot() -> EnvironmentSnapshot {
        EnvironmentSnapshot {
            collected_at_unix_ms: 1_000,
            endpoints: vec![
                EnvironmentEndpoint {
                    id: EndpointId::from_raw_mmdevice_id("{0.0.1}.{in}"),
                    name: "CABLE Output (VB-Audio Virtual Cable)".into(),
                    direction: EndpointDirection::Capture,
                    state: EndpointState::Active,
                    kind: DeviceKind::VirtualCable,
                    mix_format_sample_rate_hz: Some(48_000),
                    is_default: false,
                    is_default_communications: false,
                    endpoint_muted: Some(false),
                    peak: PeakReading::Unverified,
                },
                EnvironmentEndpoint {
                    id: EndpointId::from_raw_mmdevice_id("{0.0.0}.{out}"),
                    name: "TOPPING USB Audio Device".into(),
                    direction: EndpointDirection::Render,
                    state: EndpointState::Active,
                    kind: DeviceKind::Physical,
                    mix_format_sample_rate_hz: Some(48_000),
                    is_default: false,
                    is_default_communications: false,
                    endpoint_muted: Some(false),
                    peak: PeakReading::Measured { peak: 0.25 },
                },
            ],
            sessions: vec![ActiveAppSession {
                app_key: "amazonmusic.exe".into(),
                name: "Amazon Music".into(),
                endpoint_id: EndpointId::from_raw_mmdevice_id("{0.0.0}.{cable}"),
                endpoint_name: "CABLE Input (VB-Audio Virtual Cable)".into(),
                endpoint_muted: Some(false),
                session_muted: Some(false),
                peak: PeakReading::Measured { peak: 0.3 },
            }],
            asio_drivers: vec!["Voicemeeter Insert Virtual ASIO".into()],
            voicemeeter: VoicemeeterStatus::default(),
            warnings: Vec::new(),
        }
    }

    fn base_active_input() -> ActiveRouteInput {
        ActiveRouteInput {
            host: "WASAPI".into(),
            input_id: Some(EndpointId::from_raw_mmdevice_id("{0.0.1}.{in}")),
            input_name: Some("CABLE Output (VB-Audio Virtual Cable) [48kHz]".into()),
            output_id: Some(EndpointId::from_raw_mmdevice_id("{0.0.0}.{out}")),
            output_name: Some("TOPPING USB Audio Device [48kHz]".into()),
            running: true,
            muted: false,
            output_gain_zero: false,
            compare_bypassed: false,
            active_vst_count: 1,
            input_signal_present: true,
            sample_rate_hz: Some(48_000),
            pass_through_answer: None,
        }
    }

    fn base_ctx() -> MapContext {
        MapContext {
            running: true,
            has_snapshot: true,
            devices_state: DevicesState::Ready,
            input_selected: true,
            output_selected: true,
            input_device_issue: None,
            output_device_issue: None,
            live_input_meter: true,
            live_output_meter: true,
            muted: false,
            output_gain_zero: false,
            compare_bypassed: false,
            active_vst_count: 1,
            can_probe_asio: false,
            can_start_pass_through: true,
            pass_through_busy: false,
            probe_busy: false,
            pass_through_answer: None,
        }
    }

    #[test]
    fn normal_playback_before_pass_through_stays_compact_and_keeps_output_unverified() {
        let snap = sample_snapshot();
        let eval = evaluate_active_route(&snap, &base_active_input());
        let map = build_connection_map(&eval, &base_ctx());

        assert_eq!(map.nodes.len(), 4);
        assert_eq!(map.summary.home_mode, HomeMapMode::Compact);
        assert_eq!(map.summary.overall_health, HealthStatus::ActionNeeded);
        assert_eq!(
            map.summary.overall_confidence,
            Confidence::Unverified,
            "未確認の出口がある間は全体を Verified に昇格させない"
        );
        assert!(map.nodes.iter().all(|n| !n.is_first_blocker));

        let output = &map.nodes[3];
        assert_eq!(output.kind, RouteSegmentKind::OutputTarget);
        assert_eq!(output.confidence, Confidence::Unverified);
        assert!(!output.is_signal_active);
        assert_eq!(output.detail, MapNodeDetail::PassThroughReadyToTest);
        assert_eq!(output.action, Some(MapNodeAction::RunPassThroughTest));
        assert_eq!(
            output.label,
            MapNodeLabel::Named("TOPPING USB Audio Device".into())
        );
    }

    #[test]
    fn verified_pass_through_marks_all_nodes_ok_verified_and_compact_on_home() {
        let snap = sample_snapshot();
        let mut active = base_active_input();
        active.pass_through_answer = Some(PassThroughAnswer::ClearlyQuieter);
        let mut ctx = base_ctx();
        ctx.pass_through_answer = Some(PassThroughAnswer::ClearlyQuieter);

        let eval = evaluate_active_route(&snap, &active);
        let map = build_connection_map(&eval, &ctx);

        assert_eq!(map.summary.overall_health, HealthStatus::Ok);
        assert_eq!(map.summary.overall_confidence, Confidence::Verified);
        assert_eq!(map.summary.home_mode, HomeMapMode::Compact);
        assert!(map.nodes.iter().all(|n| n.is_signal_active));
    }

    #[test]
    fn mute_and_silent_pause_stay_compact_on_home_while_marking_first_blocker() {
        let snap = sample_snapshot();
        let mut active = base_active_input();
        active.input_signal_present = false;
        active.muted = true;
        let mut ctx = base_ctx();
        ctx.live_input_meter = false;
        ctx.live_output_meter = false;
        ctx.muted = true;
        ctx.can_probe_asio = true;

        let eval = evaluate_active_route(&snap, &active);
        let map = build_connection_map(&eval, &ctx);

        assert_eq!(map.summary.overall_health, HealthStatus::Problem);
        assert_eq!(
            map.summary.home_mode,
            HomeMapMode::Compact,
            "ミュートや一時停止でホームを跳ねさせない"
        );
        assert_eq!(
            map.summary.first_blocker,
            Some(RouteSegmentKind::AuralynInput)
        );
        let blockers: Vec<_> = map
            .nodes
            .iter()
            .filter(|n| n.is_first_blocker)
            .map(|n| n.kind)
            .collect();
        assert_eq!(blockers, vec![RouteSegmentKind::AuralynInput]);
        assert_eq!(map.nodes[1].action, Some(MapNodeAction::RunChannelProbe));
        // ミュート中のエンジンノードは安全のためクリック自動解除アクションを持たない。
        assert_eq!(map.nodes[2].action, None);
    }

    #[test]
    fn engine_compare_bypass_offers_disable_action_even_under_lock() {
        let snap = sample_snapshot();
        let mut active = base_active_input();
        active.compare_bypassed = true;
        active.pass_through_answer = Some(PassThroughAnswer::ClearlyQuieter);
        let mut ctx = base_ctx();
        ctx.compare_bypassed = true;
        ctx.pass_through_answer = Some(PassThroughAnswer::ClearlyQuieter);

        let eval = evaluate_active_route(&snap, &active);
        let map = build_connection_map(&eval, &ctx);
        assert_eq!(map.nodes[2].detail, MapNodeDetail::EngineBypassed);
        assert_eq!(
            map.nodes[2].action,
            Some(MapNodeAction::DisableCompareBypass)
        );
    }

    #[test]
    fn pass_through_no_change_and_double_playback_expand_and_guide_to_connect() {
        let snap = sample_snapshot();
        for (ans, expected_detail) in [
            (
                PassThroughAnswer::NoChange,
                MapNodeDetail::NotPassingThrough,
            ),
            (
                PassThroughAnswer::SlightlyQuieter,
                MapNodeDetail::DoublePlaybackSuspected,
            ),
        ] {
            let mut active = base_active_input();
            active.pass_through_answer = Some(ans);
            let mut ctx = base_ctx();
            ctx.pass_through_answer = Some(ans);

            let eval = evaluate_active_route(&snap, &active);
            let map = build_connection_map(&eval, &ctx);

            assert_eq!(map.summary.home_mode, HomeMapMode::Expanded);
            assert_eq!(
                map.summary.first_blocker,
                Some(RouteSegmentKind::OutputTarget)
            );
            assert_eq!(map.nodes[3].detail, expected_detail);
            assert_eq!(map.nodes[3].action, Some(MapNodeAction::OpenConnect));
            assert!(map.nodes[3].is_first_blocker);
        }
    }

    #[test]
    fn pass_through_and_probe_busy_states_show_cancel_and_prevent_double_start() {
        let snap = sample_snapshot();
        let eval = evaluate_active_route(&snap, &base_active_input());

        // 通過確認の進行中
        let mut pass_ctx = base_ctx();
        pass_ctx.can_probe_asio = true;
        pass_ctx.pass_through_busy = true;
        let pass_map = build_connection_map(&eval, &pass_ctx);
        assert_eq!(pass_map.nodes[3].detail, MapNodeDetail::PassThroughTesting);
        assert_eq!(
            pass_map.nodes[3].action,
            Some(MapNodeAction::CancelPassThrough)
        );
        // 通過確認中はチャンネル探索ボタンを押させない（相互排他）。
        assert_eq!(pass_map.nodes[1].action, Some(MapNodeAction::OpenConnect));

        // チャンネル探索の進行中
        let mut probe_ctx = base_ctx();
        probe_ctx.can_probe_asio = true;
        probe_ctx.probe_busy = true;
        let probe_map = build_connection_map(&eval, &probe_ctx);
        assert_eq!(
            probe_map.nodes[1].detail,
            MapNodeDetail::ChannelProbeRunning
        );
        assert_eq!(probe_map.nodes[1].action, Some(MapNodeAction::CancelProbe));
        assert_eq!(probe_map.nodes[3].action, Some(MapNodeAction::OpenConnect));
    }

    #[test]
    fn loading_and_failed_devices_state_do_not_misreport_unselected() {
        let snap = EnvironmentSnapshot::default();
        let active = ActiveRouteInput {
            host: String::new(),
            input_id: None,
            input_name: None,
            output_id: None,
            output_name: None,
            running: false,
            muted: false,
            output_gain_zero: false,
            compare_bypassed: false,
            active_vst_count: 0,
            input_signal_present: false,
            sample_rate_hz: None,
            pass_through_answer: None,
        };
        let eval = evaluate_active_route(&snap, &active);

        let mut ctx = base_ctx();
        ctx.running = false;
        ctx.has_snapshot = false;
        ctx.input_selected = false;
        ctx.output_selected = false;
        ctx.devices_state = DevicesState::Loading;
        let loading = build_connection_map(&eval, &ctx);
        assert_eq!(loading.nodes[0].detail, MapNodeDetail::CheckingEnvironment);
        assert_eq!(loading.nodes[1].label, MapNodeLabel::Loading);
        assert_eq!(loading.nodes[3].label, MapNodeLabel::Loading);

        ctx.devices_state = DevicesState::Failed;
        let failed = build_connection_map(&eval, &ctx);
        assert_eq!(failed.nodes[1].label, MapNodeLabel::LoadFailed);
        assert_eq!(failed.nodes[3].label, MapNodeLabel::LoadFailed);
    }

    #[test]
    fn distinct_input_and_output_device_issues_and_structural_coexistence() {
        let mut snap = sample_snapshot();
        snap.endpoints[0].state = EndpointState::Disabled;
        snap.endpoints[1].state = EndpointState::Unplugged;
        let active = base_active_input();
        let mut ctx = base_ctx();
        ctx.input_device_issue = Some(DiagnosticCode::DeviceDisabled);
        ctx.output_device_issue = Some(DiagnosticCode::DeviceUnplugged);

        let eval = evaluate_active_route(&snap, &active);
        let map = build_connection_map(&eval, &ctx);

        assert_eq!(map.summary.home_mode, HomeMapMode::Expanded);
        assert_eq!(
            map.nodes[1].detail,
            MapNodeDetail::DeviceUnavailable(DiagnosticCode::DeviceDisabled)
        );
        assert_eq!(
            map.nodes[3].detail,
            MapNodeDetail::DeviceUnavailable(DiagnosticCode::DeviceUnplugged)
        );
        assert!(map.nodes[1].is_first_blocker);
        assert!(!map.nodes[3].is_first_blocker);
    }

    #[test]
    fn cable_loop_with_rate_mismatch_and_mute_with_bypass_behave_consistently() {
        // 循環 + 周波数不一致
        let mut snap = sample_snapshot();
        snap.endpoints[0].mix_format_sample_rate_hz = Some(44_100);
        let mut loop_active = base_active_input();
        loop_active.output_id = None;
        loop_active.output_name = Some("CABLE Input (VB-Audio Virtual Cable)".into());
        let eval = evaluate_active_route(&snap, &loop_active);
        let map = build_connection_map(&eval, &base_ctx());
        assert_eq!(map.summary.home_mode, HomeMapMode::Expanded);
        assert_eq!(map.nodes[1].detail, MapNodeDetail::CableLoop);
        assert_eq!(map.nodes[3].detail, MapNodeDetail::CableLoop);
        assert!(map.nodes[1].is_first_blocker);

        // ミュート + バイパス（ミュートが優先され、操作なし・Compact 維持）
        let mut mute_active = base_active_input();
        mute_active.muted = true;
        mute_active.compare_bypassed = true;
        let mut mute_ctx = base_ctx();
        mute_ctx.muted = true;
        mute_ctx.compare_bypassed = true;
        let eval2 = evaluate_active_route(&sample_snapshot(), &mute_active);
        let map2 = build_connection_map(&eval2, &mute_ctx);
        assert_eq!(map2.summary.home_mode, HomeMapMode::Compact);
        assert_eq!(map2.nodes[2].detail, MapNodeDetail::EngineMuted);
        assert_eq!(map2.nodes[2].action, None);

        // 出力音量 0%（操作なし・Compact 維持）
        let mut zero_active = base_active_input();
        zero_active.output_gain_zero = true;
        let mut zero_ctx = base_ctx();
        zero_ctx.output_gain_zero = true;
        let eval3 = evaluate_active_route(&sample_snapshot(), &zero_active);
        let map3 = build_connection_map(&eval3, &zero_ctx);
        assert_eq!(map3.summary.home_mode, HomeMapMode::Compact);
        assert_eq!(map3.nodes[2].detail, MapNodeDetail::EngineGainZero);
        assert_eq!(map3.nodes[2].action, None);
    }
}

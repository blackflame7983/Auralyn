//! 音楽鑑賞の「接続マップ」表示モデル（GPUI 非依存・純粋関数）。
//!
//! `auralyn_core::route_eval::ActiveRouteEvaluation` の 2 軸評価（`Confidence` × `HealthStatus`）を、
//! 画面描画に必要な構造へ変換する。
//!
//! - 確度（確認済み / 推定 / 未確認）と状態（正常 / 要確認 / 異常）を混同せず保持する。
//! - 信号が途絶えた・異常が発生した最初の 1 区間だけを `is_first_blocker = true` として強調する。
//! - 通常再生中・停止中・ユーザー意図のミュート／音量 0%／一時停止時のホーム画面は
//!   `HomeMapMode::Hidden` とし、ホームを静かでスタイリッシュなオーロラ舞台に保つ。
//! - 機器抜去・循環・周波数不一致・通過確認異常など実配線トラブル時のみ `HomeMapMode::Alert` で
//!   最小限の警告帯を表示する。
//! - 初心者が迷わないよう、全体で「次にやる 1 ステップ（`MapNextStep`）」を最大 1 アクションに絞る。
//! - 各ノードのクリック操作は閉じた安全な `MapNodeAction` のみとし、自動ミュート解除や自由配線は行わない。

use crate::connect::DevicesState;
use auralyn_core::route_eval::{
    ActiveRouteEvaluation, ActiveSource, DiagnosticCode, PassThroughAnswer, RouteSegmentKind,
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
    /// 出力音量を反映できていない。鳴っているとも、0% とも言えない。
    pub output_unapplied: bool,
    pub compare_bypassed: bool,
    /// 通している VST の数。並びをまだ読み終えていなければ `None`。
    pub active_vst_count: Option<usize>,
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
    /// 仮想ケーブルや Voicemeeter に集まる PC の再生音。
    SystemAudio,
    /// 再生元が分からない入力の既定ラベル。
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
    /// 動作中に入力が無音で、別の端点で再生中。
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
    EngineVstLoading,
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

/// ホーム画面での表示モード。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HomeMapMode {
    /// 通常再生・停止・ミュート・一時停止時：ホーム画面には何も表示せず、オーロラ舞台をすっきり保つ。
    Hidden,
    /// 実配線・機器異常検出時：最小限の 1 行警告帯で異常と 1 手目の対処だけを示す。
    Alert,
}

/// 初心者が最初に手を付けるべき「次の 1 ステップ」の種別。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NextStepKind {
    /// 通過確認テスト進行中（一時 −24 dB 減衰中）。
    PassThroughTesting,
    /// ASIO チャンネル探索進行中。
    ChannelProbeRunning,
    /// 機器が未接続・端子抜け・無効。
    DeviceUnavailable(DiagnosticCode),
    /// 同一仮想ケーブル循環。
    CableLoop,
    /// 共有モード周波数不一致。
    SampleRateMismatch,
    /// 二重再生の疑い。
    DoublePlaybackSuspected,
    /// Auralyn 未経由の疑い。
    NotPassingThrough,
    /// 停止中で入出力がまだ選ばれていない。
    ChooseRoute,
    /// 停止中で開始できる状態。
    StartAudio,
    /// 出力ミュート中（自動解除はしない）。
    Muted,
    /// 出力音量 0%（自動変更はしない）。
    OutputGainZero,
    /// 出力音量を反映できていない（自動で送り直さない）。
    OutputUnapplied,
    /// 比較モードで VST 一時オフ中。
    CompareBypassed,
    /// 入力無音（ASIO チャンネル探索で探せる）。
    InputSilentProbe,
    /// 入力無音（再生アプリや出力先を確認）。
    InputSilent,
    /// 選んだアプリから直接受けている音が無い。アプリの出力先は関係しない。
    AppSilent,
    /// 入力は無音だが、鳴っているアプリも無い。曲が始まるのを待つ。
    AwaitingPlayback,
    /// 音は届いているが通過確認がまだ。
    PassThroughReady,
    /// 通過確認済みで正常（再生元も含め全区間確認済み）。
    HealthyVerified,
    /// Auralyn の通過は確認済みだが、再生アプリ等が未確認。
    PassThroughVerifiedSourceUnverified,
    /// 音は流れているが出口は未確認。
    HealthyUnverified,
}

/// 接続マップ全体で 1 つだけ示す「次にやること」案内。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MapNextStep {
    pub kind: NextStepKind,
    /// 最初に押すべき 1 つだけの安全なアクション（操作不要・案内のみなら `None`）。
    pub action: Option<MapNodeAction>,
}

/// 接続マップ全体の要約。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MapSummary {
    pub overall_health: HealthStatus,
    pub overall_confidence: Confidence,
    pub first_blocker: Option<RouteSegmentKind>,
    pub primary_issue: Option<DiagnosticCode>,
    pub home_mode: HomeMapMode,
    pub next_step: MapNextStep,
    /// 実配線・機器の構造的異常がある場合の種別（ホーム警告帯が通過テスト中と重なっても異常文言を保つ）。
    pub structural_issue: Option<NextStepKind>,
    /// ASIO の音でチャンネル探索を起動できる状態か（見出し右の補助導線用）。
    pub can_probe_asio: bool,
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
        let confidence = seg.confidence;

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
            playing_elsewhere: eval.playing_elsewhere,
            fallback_device_issue,
        };
        let label = build_label(seg.kind, &seg.label, &eval.source, ctx);
        let detail = build_detail(seg.kind, health, ctx, flags);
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

    // 正常時・停止中・緊急ミュート・音量 0%・一時停止時はホームに何も出さず、
    // 機器抜去・循環・周波数不一致・通過確認異常などの実配線トラブル時だけ最小限の警告帯を出す。
    let structural_issue = detect_structural_issue(&nodes);
    let home_mode = if structural_issue.is_some() {
        HomeMapMode::Alert
    } else {
        HomeMapMode::Hidden
    };
    let next_step = choose_next_step(
        &nodes,
        ctx,
        has_input_silent.then_some(&eval.source),
        eval.awaiting_playback,
        overall_health,
        overall_confidence,
    );

    ConnectionMapModel {
        nodes,
        summary: MapSummary {
            overall_health,
            overall_confidence,
            first_blocker,
            primary_issue,
            home_mode,
            next_step,
            structural_issue,
            can_probe_asio: ctx.running && ctx.can_probe_asio && !ctx.pass_through_busy,
        },
    }
}

/// 実配線・機器の構造的異常だけを抽出する（ホーム警告帯が進行中テスト文言に上書きされないようにする）。
fn detect_structural_issue(nodes: &[MapNode]) -> Option<NextStepKind> {
    if let Some(code) = nodes.iter().find_map(|n| match n.detail {
        MapNodeDetail::DeviceUnavailable(code) => Some(code),
        _ => None,
    }) {
        return Some(NextStepKind::DeviceUnavailable(code));
    }
    if nodes
        .iter()
        .any(|n| matches!(n.detail, MapNodeDetail::CableLoop))
    {
        return Some(NextStepKind::CableLoop);
    }
    if nodes
        .iter()
        .any(|n| matches!(n.detail, MapNodeDetail::SampleRateMismatch))
    {
        return Some(NextStepKind::SampleRateMismatch);
    }
    if nodes
        .iter()
        .any(|n| matches!(n.detail, MapNodeDetail::DoublePlaybackSuspected))
    {
        return Some(NextStepKind::DoublePlaybackSuspected);
    }
    if nodes
        .iter()
        .any(|n| matches!(n.detail, MapNodeDetail::NotPassingThrough))
    {
        return Some(NextStepKind::NotPassingThrough);
    }
    None
}

/// 接続マップ全体から、初心者が最初に手を付けるべき 1 ステップだけを選ぶ。
fn choose_next_step(
    nodes: &[MapNode],
    ctx: &MapContext,
    silent_source: Option<&ActiveSource>,
    awaiting_playback: bool,
    overall_health: HealthStatus,
    overall_confidence: Confidence,
) -> MapNextStep {
    if ctx.pass_through_busy {
        return MapNextStep {
            kind: NextStepKind::PassThroughTesting,
            action: Some(MapNodeAction::CancelPassThrough),
        };
    }
    if ctx.probe_busy {
        return MapNextStep {
            kind: NextStepKind::ChannelProbeRunning,
            action: Some(MapNodeAction::CancelProbe),
        };
    }
    if let Some(structural) = detect_structural_issue(nodes) {
        let action = match structural {
            NextStepKind::DeviceUnavailable(_) => Some(MapNodeAction::RescanDevices),
            NextStepKind::SampleRateMismatch => Some(MapNodeAction::RefreshEnvironment),
            _ => Some(MapNodeAction::OpenConnect),
        };
        return MapNextStep {
            kind: structural,
            action,
        };
    }
    if !ctx.running {
        return if !ctx.input_selected || !ctx.output_selected {
            MapNextStep {
                kind: NextStepKind::ChooseRoute,
                action: None,
            }
        } else {
            MapNextStep {
                kind: NextStepKind::StartAudio,
                action: None,
            }
        };
    }
    // 緊急ミュートや音量 0% はボタン操作で自動解除させない（安全原則 4）。
    if ctx.muted {
        return MapNextStep {
            kind: NextStepKind::Muted,
            action: None,
        };
    }
    if ctx.output_unapplied {
        return MapNextStep {
            kind: NextStepKind::OutputUnapplied,
            // 画面の値が 0% でなければ通過確認は始められる。入口がここだけのときに消さない。
            action: ctx
                .can_start_pass_through
                .then_some(MapNodeAction::RunPassThroughTest),
        };
    }
    if ctx.output_gain_zero {
        return MapNextStep {
            kind: NextStepKind::OutputGainZero,
            action: None,
        };
    }
    if ctx.compare_bypassed {
        return MapNextStep {
            kind: NextStepKind::CompareBypassed,
            action: Some(MapNodeAction::DisableCompareBypass),
        };
    }
    // 曲間の一瞬の無音でボタンが入れ替わらないよう、5 秒継続の無音評価に揃える。
    if let Some(source) = silent_source {
        return if matches!(source, ActiveSource::App { .. }) {
            MapNextStep {
                kind: NextStepKind::AppSilent,
                action: None,
            }
        } else if ctx.can_probe_asio {
            MapNextStep {
                kind: NextStepKind::InputSilentProbe,
                action: Some(MapNodeAction::RunChannelProbe),
            }
        } else {
            MapNextStep {
                kind: NextStepKind::InputSilent,
                action: Some(MapNodeAction::RefreshEnvironment),
            }
        };
    }
    if awaiting_playback {
        return MapNextStep {
            kind: NextStepKind::AwaitingPlayback,
            action: None,
        };
    }
    if ctx.pass_through_answer == Some(PassThroughAnswer::ClearlyQuieter) {
        return if overall_health == HealthStatus::Ok && overall_confidence == Confidence::Verified {
            MapNextStep {
                kind: NextStepKind::HealthyVerified,
                action: None,
            }
        } else {
            MapNextStep {
                kind: NextStepKind::PassThroughVerifiedSourceUnverified,
                action: None,
            }
        };
    }
    if ctx.can_start_pass_through {
        return MapNextStep {
            kind: NextStepKind::PassThroughReady,
            action: Some(MapNodeAction::RunPassThroughTest),
        };
    }
    MapNextStep {
        kind: NextStepKind::HealthyUnverified,
        action: None,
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
    source: &ActiveSource,
    ctx: &MapContext,
) -> MapNodeLabel {
    match kind {
        RouteSegmentKind::SourceApp => match source {
            ActiveSource::App { name } => MapNodeLabel::Named(name.clone()),
            ActiveSource::SystemAudio => MapNodeLabel::SystemAudio,
            ActiveSource::Unknown => MapNodeLabel::DefaultSourceApp,
        },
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
    playing_elsewhere: bool,
    fallback_device_issue: Option<DiagnosticCode>,
}

fn build_detail(
    kind: RouteSegmentKind,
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
        playing_elsewhere,
        fallback_device_issue,
    } = flags;
    match kind {
        RouteSegmentKind::SourceApp => {
            // 曲間で替わらないよう、メーターではなく 5 秒継続の無音評価（`health`）で見る。
            if ctx.running && health == HealthStatus::Ok {
                MapNodeDetail::InputSignalPresent
            } else if !ctx.has_snapshot {
                MapNodeDetail::CheckingEnvironment
            } else if !ctx.running {
                MapNodeDetail::Stopped
            } else if playing_elsewhere {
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
                ctx.active_vst_count.map_or(
                    MapNodeDetail::EngineVstLoading,
                    MapNodeDetail::EngineVstCount,
                )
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
    use auralyn_core::route_eval::{evaluate_active_route, ActiveRouteInput, InputSignalState};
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
            app_input_name: None,
            app_input_key: None,
            output_id: Some(EndpointId::from_raw_mmdevice_id("{0.0.0}.{out}")),
            output_name: Some("TOPPING USB Audio Device [48kHz]".into()),
            running: true,
            muted: false,
            output_gain_zero: false,
            compare_bypassed: false,
            active_vst_count: Some(1),
            input_signal: InputSignalState::Present,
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
            output_unapplied: false,
            compare_bypassed: false,
            active_vst_count: Some(1),
            can_probe_asio: false,
            can_start_pass_through: true,
            pass_through_busy: false,
            probe_busy: false,
            pass_through_answer: None,
        }
    }

    #[test]
    fn normal_playback_before_pass_through_stays_hidden_on_home_and_keeps_output_unverified() {
        let snap = sample_snapshot();
        let eval = evaluate_active_route(&snap, &base_active_input());
        let map = build_connection_map(&eval, &base_ctx());

        assert_eq!(map.nodes.len(), 4);
        assert_eq!(map.summary.home_mode, HomeMapMode::Hidden);
        assert_eq!(map.summary.overall_health, HealthStatus::ActionNeeded);
        assert_eq!(
            map.summary.next_step,
            MapNextStep {
                kind: NextStepKind::PassThroughReady,
                action: Some(MapNodeAction::RunPassThroughTest),
            }
        );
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
    fn verified_pass_through_marks_all_nodes_ok_verified_and_hidden_on_home() {
        let snap = sample_snapshot();
        let mut active = base_active_input();
        active.pass_through_answer = Some(PassThroughAnswer::ClearlyQuieter);
        let mut ctx = base_ctx();
        ctx.pass_through_answer = Some(PassThroughAnswer::ClearlyQuieter);

        let eval = evaluate_active_route(&snap, &active);
        let map = build_connection_map(&eval, &ctx);

        assert_eq!(map.summary.overall_health, HealthStatus::Ok);
        assert_eq!(map.summary.overall_confidence, Confidence::Verified);
        assert_eq!(map.summary.home_mode, HomeMapMode::Hidden);
        assert_eq!(
            map.summary.next_step,
            MapNextStep {
                kind: NextStepKind::HealthyVerified,
                action: None,
            }
        );
        assert!(map.nodes.iter().all(|n| n.is_signal_active));
    }

    #[test]
    fn mute_and_silent_pause_stay_hidden_on_home_while_marking_first_blocker() {
        let snap = sample_snapshot();
        let mut active = base_active_input();
        active.input_signal = InputSignalState::Silent;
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
            HomeMapMode::Hidden,
            "ミュートや一時停止でホームに警告帯を出さない"
        );
        assert_eq!(
            map.summary.next_step,
            MapNextStep {
                kind: NextStepKind::Muted,
                action: None,
            }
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
    fn pass_through_no_change_and_double_playback_alert_on_home_and_guide_to_connect() {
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

            assert_eq!(map.summary.home_mode, HomeMapMode::Alert);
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
    fn a_rack_still_loading_is_not_counted_as_zero() {
        // 画面と同じく、診断と段の文に同じ数を渡す。
        let engine = |count| {
            let mut active = base_active_input();
            active.active_vst_count = count;
            let mut ctx = base_ctx();
            ctx.active_vst_count = count;
            let eval = evaluate_active_route(&sample_snapshot(), &active);
            build_connection_map(&eval, &ctx).nodes[2].clone()
        };
        let loading = engine(None);
        assert_eq!(loading.detail, MapNodeDetail::EngineVstLoading);
        assert_eq!(loading.health, HealthStatus::Ok);
        assert_eq!(loading.confidence, Confidence::Unverified);
        let empty = engine(Some(0));
        assert_eq!(empty.detail, MapNodeDetail::EngineVstCount(0));
        assert_eq!(empty.health, HealthStatus::ActionNeeded);
        assert_eq!(empty.confidence, Confidence::Verified);
    }

    #[test]
    fn loading_and_failed_devices_state_do_not_misreport_unselected() {
        let snap = EnvironmentSnapshot::default();
        let active = ActiveRouteInput {
            host: String::new(),
            input_id: None,
            input_name: None,
            app_input_name: None,
            app_input_key: None,
            output_id: None,
            output_name: None,
            running: false,
            muted: false,
            output_gain_zero: false,
            compare_bypassed: false,
            active_vst_count: Some(0),
            input_signal: InputSignalState::Silent,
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
    fn source_node_does_not_change_with_observed_sessions_or_track_gaps() {
        let base = sample_snapshot();
        let mut wallpaper = base.sessions[0].clone();
        wallpaper.app_key = "0".into();
        wallpaper.name = "wallpaper64.exe".into();
        let mut muted = base.sessions[0].clone();
        muted.session_muted = Some(true);
        let mut gap = base.sessions[0].clone();
        gap.peak = PeakReading::Measured { peak: 0.0 };
        let observations = [
            base.sessions.clone(),
            vec![wallpaper.clone(), base.sessions[0].clone()],
            vec![wallpaper],
            vec![muted],
            vec![gap],
            Vec::new(),
        ];
        let app_input = ActiveRouteInput {
            app_input_name: Some("Amazon Music.exe".into()),
            ..base_active_input()
        };
        for (active, label) in [
            (base_active_input(), MapNodeLabel::SystemAudio),
            (app_input, MapNodeLabel::Named("Amazon Music".into())),
        ] {
            for sessions in &observations {
                for live_input_meter in [true, false] {
                    let snapshot = EnvironmentSnapshot {
                        sessions: sessions.clone(),
                        ..base.clone()
                    };
                    let ctx = MapContext {
                        live_input_meter,
                        ..base_ctx()
                    };
                    let map =
                        build_connection_map(&evaluate_active_route(&snapshot, &active), &ctx);
                    let node = &map.nodes[0];
                    assert_eq!(node.label, label);
                    assert_eq!(node.confidence, Confidence::Verified);
                    assert_eq!(node.detail, MapNodeDetail::InputSignalPresent);
                }
            }
        }
    }

    #[test]
    fn source_detail_names_playback_elsewhere_only_while_running_silently() {
        let mut snap = sample_snapshot();
        snap.sessions[0].endpoint_id = snap.endpoints[1].id.clone();
        snap.sessions[0].endpoint_name = snap.endpoints[1].name.clone();
        let mut active = base_active_input();
        active.input_signal = InputSignalState::Silent;
        let detail = |snap: &EnvironmentSnapshot, active: &ActiveRouteInput| {
            let ctx = MapContext {
                running: active.running,
                ..base_ctx()
            };
            build_connection_map(&evaluate_active_route(snap, active), &ctx).nodes[0]
                .detail
                .clone()
        };
        assert_eq!(detail(&snap, &active), MapNodeDetail::PlayingElsewhere);
        active.running = false;
        assert_eq!(detail(&snap, &active), MapNodeDetail::Stopped);
        active.running = true;
        snap.sessions.clear();
        assert_eq!(detail(&snap, &active), MapNodeDetail::NoPlaybackObserved);
    }

    #[test]
    fn paused_playback_waits_without_a_blocker() {
        let mut snap = sample_snapshot();
        snap.sessions[0].peak = PeakReading::Measured { peak: 0.0 };
        let mut active = base_active_input();
        active.input_signal = InputSignalState::Silent;
        let ctx = MapContext {
            live_input_meter: false,
            can_probe_asio: true,
            ..base_ctx()
        };
        let map = build_connection_map(&evaluate_active_route(&snap, &active), &ctx);
        assert_eq!(map.summary.overall_health, HealthStatus::ActionNeeded);
        assert_eq!(map.summary.first_blocker, None);
        assert_eq!(
            map.summary.next_step,
            MapNextStep {
                kind: NextStepKind::AwaitingPlayback,
                action: None,
            }
        );
        // ASIO の再生は見えないので、チャンネルを探す導線は残す。
        assert!(map.summary.can_probe_asio);
        assert_eq!(map.summary.home_mode, HomeMapMode::Hidden);

        let muted = MapContext { muted: true, ..ctx };
        active.muted = true;
        let map = build_connection_map(&evaluate_active_route(&snap, &active), &muted);
        assert_eq!(map.summary.next_step.kind, NextStepKind::Muted);
    }

    #[test]
    fn app_silence_asks_for_playback_and_adds_nothing_to_home() {
        let mut active = base_active_input();
        active.input_id = None;
        active.input_name = Some("Spotify".into());
        active.app_input_name = Some("Spotify".into());
        active.input_signal = InputSignalState::Silent;
        // 同じアプリが別の端点で鳴っていても、出力先の変更は勧めない。
        let mut snap = sample_snapshot();
        snap.sessions[0].name = "Spotify.exe".into();
        active.app_input_key = Some(snap.sessions[0].app_key.clone());
        snap.sessions[0].endpoint_id = snap.endpoints[1].id.clone();
        snap.sessions[0].endpoint_name = snap.endpoints[1].name.clone();
        let ctx = MapContext {
            live_input_meter: false,
            ..base_ctx()
        };
        let map = build_connection_map(&evaluate_active_route(&snap, &active), &ctx);
        assert_eq!(map.nodes[0].detail, MapNodeDetail::NoPlaybackObserved);
        assert_eq!(
            map.summary.next_step,
            MapNextStep {
                kind: NextStepKind::AppSilent,
                action: None,
            }
        );
        assert_eq!(map.summary.home_mode, HomeMapMode::Hidden);

        // メーターの値が届かない間は、「信号あり」とも「音は届いています」とも言わない。
        active.input_signal = InputSignalState::Unmeasured;
        let map = build_connection_map(&evaluate_active_route(&snap, &active), &ctx);
        assert_eq!(map.nodes[0].detail, MapNodeDetail::NoPlaybackObserved);
        assert_eq!(map.summary.next_step.kind, NextStepKind::AwaitingPlayback);
        assert_eq!(map.summary.first_blocker, None);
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

        assert_eq!(map.summary.home_mode, HomeMapMode::Alert);
        assert_eq!(
            map.summary.next_step,
            MapNextStep {
                kind: NextStepKind::DeviceUnavailable(DiagnosticCode::DeviceDisabled),
                action: Some(MapNodeAction::RescanDevices),
            }
        );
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
        assert_eq!(map.summary.home_mode, HomeMapMode::Alert);
        assert_eq!(map.summary.next_step.kind, NextStepKind::CableLoop);
        assert_eq!(map.nodes[1].detail, MapNodeDetail::CableLoop);
        assert_eq!(map.nodes[3].detail, MapNodeDetail::CableLoop);
        assert!(map.nodes[1].is_first_blocker);

        // ミュート + バイパス（ミュートが優先され、操作なし・ホーム非表示を維持）
        let mut mute_active = base_active_input();
        mute_active.muted = true;
        mute_active.compare_bypassed = true;
        let mut mute_ctx = base_ctx();
        mute_ctx.muted = true;
        mute_ctx.compare_bypassed = true;
        let eval2 = evaluate_active_route(&sample_snapshot(), &mute_active);
        let map2 = build_connection_map(&eval2, &mute_ctx);
        assert_eq!(map2.summary.home_mode, HomeMapMode::Hidden);
        assert_eq!(map2.summary.next_step.kind, NextStepKind::Muted);
        assert_eq!(map2.summary.next_step.action, None);
        assert_eq!(map2.nodes[2].detail, MapNodeDetail::EngineMuted);
        assert_eq!(map2.nodes[2].action, None);

        // 出力音量 0%（操作なし・ホーム非表示を維持）
        let mut zero_active = base_active_input();
        zero_active.output_gain_zero = true;
        let mut zero_ctx = base_ctx();
        zero_ctx.output_gain_zero = true;
        let eval3 = evaluate_active_route(&sample_snapshot(), &zero_active);
        let map3 = build_connection_map(&eval3, &zero_ctx);
        assert_eq!(map3.summary.home_mode, HomeMapMode::Hidden);
        assert_eq!(map3.summary.next_step.kind, NextStepKind::OutputGainZero);
        assert_eq!(map3.summary.next_step.action, None);
        assert_eq!(map3.nodes[2].detail, MapNodeDetail::EngineGainZero);
        assert_eq!(map3.nodes[2].action, None);

        // 出力音量を反映できていない間は、「音は流れています」とも 0% とも言わない。ミュート中の案内は先に出す。
        let mut unapplied_ctx = base_ctx();
        unapplied_ctx.output_unapplied = true;
        unapplied_ctx.can_start_pass_through = false;
        let eval4 = evaluate_active_route(&sample_snapshot(), &base_active_input());
        let map4 = build_connection_map(&eval4, &unapplied_ctx);
        assert_eq!(map4.summary.home_mode, HomeMapMode::Hidden);
        assert_eq!(map4.summary.next_step.kind, NextStepKind::OutputUnapplied);
        assert_eq!(map4.summary.next_step.action, None);
        // 通過確認を始められるなら、その入口は残す。
        unapplied_ctx.can_start_pass_through = true;
        let map4 = build_connection_map(&eval4, &unapplied_ctx);
        assert_eq!(map4.summary.next_step.kind, NextStepKind::OutputUnapplied);
        assert_eq!(
            map4.summary.next_step.action,
            Some(MapNodeAction::RunPassThroughTest)
        );
        unapplied_ctx.muted = true;
        let map5 = build_connection_map(&eval2, &unapplied_ctx);
        assert_eq!(map5.summary.next_step.kind, NextStepKind::Muted);
    }

    #[test]
    fn stopped_and_silent_states_give_one_beginner_next_step_and_hide_home_banner() {
        let snap = sample_snapshot();

        // 停止中（未選択）→ まず聴きたい音と出力先を選ぶ案内、ホームは非表示
        let mut stopped = base_active_input();
        stopped.running = false;
        stopped.input_signal = InputSignalState::Silent;
        let mut unselected_ctx = base_ctx();
        unselected_ctx.running = false;
        unselected_ctx.input_selected = false;
        unselected_ctx.live_input_meter = false;
        unselected_ctx.live_output_meter = false;
        let map_unselected =
            build_connection_map(&evaluate_active_route(&snap, &stopped), &unselected_ctx);
        assert_eq!(map_unselected.summary.home_mode, HomeMapMode::Hidden);
        assert_eq!(
            map_unselected.summary.next_step,
            MapNextStep {
                kind: NextStepKind::ChooseRoute,
                action: None,
            }
        );

        // 停止中（選択済み）→ 音声を開始する案内、ホームは非表示
        let mut ready_ctx = unselected_ctx;
        ready_ctx.input_selected = true;
        let map_ready = build_connection_map(&evaluate_active_route(&snap, &stopped), &ready_ctx);
        assert_eq!(map_ready.summary.home_mode, HomeMapMode::Hidden);
        assert_eq!(
            map_ready.summary.next_step,
            MapNextStep {
                kind: NextStepKind::StartAudio,
                action: None,
            }
        );

        // 動作中・ASIO 入力無音 → チャンネル探索を 1 手目として提案、ホームは非表示
        let mut silent_active = base_active_input();
        silent_active.input_signal = InputSignalState::Silent;
        let mut silent_ctx = base_ctx();
        silent_ctx.live_input_meter = false;
        silent_ctx.can_probe_asio = true;
        let map_silent =
            build_connection_map(&evaluate_active_route(&snap, &silent_active), &silent_ctx);
        assert_eq!(map_silent.summary.home_mode, HomeMapMode::Hidden);
        assert_eq!(
            map_silent.summary.next_step,
            MapNextStep {
                kind: NextStepKind::InputSilentProbe,
                action: Some(MapNodeAction::RunChannelProbe),
            }
        );

        // M3: 曲間の一瞬の無音（live_input_meter=false だが 5 秒継続の InputSilent は未発火）では
        // 通過確認ボタンが消えて入れ替わらない。
        let active_brief_gap = base_active_input(); // input_signal = Present (5秒無音ではない)
        let mut gap_ctx = base_ctx();
        gap_ctx.live_input_meter = false;
        gap_ctx.can_probe_asio = true;
        let map_gap =
            build_connection_map(&evaluate_active_route(&snap, &active_brief_gap), &gap_ctx);
        assert_eq!(
            map_gap.summary.next_step,
            MapNextStep {
                kind: NextStepKind::PassThroughReady,
                action: Some(MapNodeAction::RunPassThroughTest),
            }
        );
        assert!(map_gap.summary.can_probe_asio);

        // 通過確認済みでも再生元が分からない入力なら「正常」と言い切らず要約と揃える。
        let mut verified_active = base_active_input();
        verified_active.input_id = None;
        verified_active.input_name = Some("USB Audio Line In".into());
        verified_active.pass_through_answer = Some(PassThroughAnswer::ClearlyQuieter);
        let mut verified_ctx = base_ctx();
        verified_ctx.pass_through_answer = Some(PassThroughAnswer::ClearlyQuieter);
        let map_partial = build_connection_map(
            &evaluate_active_route(&snap, &verified_active),
            &verified_ctx,
        );
        assert_eq!(
            map_partial.summary.next_step,
            MapNextStep {
                kind: NextStepKind::PassThroughVerifiedSourceUnverified,
                action: None,
            }
        );

        // L2: 構造的異常と通過テスト進行中が重なっても structural_issue が失われない。
        let mut overlap_snap = sample_snapshot();
        overlap_snap.endpoints[0].state = EndpointState::Unplugged;
        let mut overlap_ctx = base_ctx();
        overlap_ctx.input_device_issue = Some(DiagnosticCode::DeviceUnplugged);
        overlap_ctx.pass_through_busy = true;
        let map_overlap = build_connection_map(
            &evaluate_active_route(&overlap_snap, &base_active_input()),
            &overlap_ctx,
        );
        assert_eq!(map_overlap.summary.home_mode, HomeMapMode::Alert);
        assert_eq!(
            map_overlap.summary.structural_issue,
            Some(NextStepKind::DeviceUnavailable(
                DiagnosticCode::DeviceUnplugged
            ))
        );
    }
}

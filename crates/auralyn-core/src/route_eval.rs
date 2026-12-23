//! Listening 接続経路の評価・推奨エンジンと共通診断ルール（UI 非依存・JSON 契約）。
//!
//! - Voicemeeter Insert Virtual ASIO（物理 DAC 選択時の A1 橋渡し・エディション別チャンネル案内）
//! - VB-CABLE ＋ WASAPI（同一ケーブル循環除外・共有モード周波数不一致検出・複数ケーブル時のアプリ一致優先）
//! - 再生アプリ音声の直接取り込み（Process Loopback・空きミュート出力前提・OS ビルド要件注記）
//! - 0 候補時のフォールバック（マイクを絶対に勧めず、VB-CABLE 導入手順・詳細設定を案内）
//! - 動作中経路の 2 軸（`Confidence` × `HealthStatus`）評価
//!   ※ 12 症状のうち、本モジュールは接続状態・通過確認・バイパス/VST 0件・周波数不一致・循環・無音・ミュートを評価する。
//!   前回正常時差分（USB 挿し直し・既定出力変化）は Stage 3 の LKG 差分、音切れ・遅着は Stage 5 の統計診断で補完する。

use crate::routing::{
    app_label, cable_loops, cable_playback_name, classify_device_kind, is_ambient_app,
    is_asio_driver_voicemeeter, ActiveAppSession, Confidence, DeviceKind, EndpointDirection,
    EndpointId, EndpointState, EnvironmentEndpoint, EnvironmentSnapshot, HealthStatus, PeakReading,
};
use serde::{Deserialize, Serialize};

/// 再生中とみなす実測ピーク閾値（約 −46 dBFS）。
pub const ACTIVE_PEAK_THRESHOLD: f32 = 0.005;

/// アプリが鳴っているか。ミュートと確かめられたものを除く（ミュートを読めないものは残す）。
pub fn is_sounding(session: &ActiveAppSession) -> bool {
    session.peak.is_above(ACTIVE_PEAK_THRESHOLD) && !is_muted(session)
}

/// ミュートと確かめられたか。
pub fn is_muted(session: &ActiveAppSession) -> bool {
    session.session_muted == Some(true) || session.endpoint_muted == Some(true)
}

/// Step 1「何を聴きたいか」の利用者選択。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum SourceGoal {
    /// 特定の再生中アプリ（`app_key` で識別）。
    App { app_key: String, app_name: String },
    /// PC の音をまとめて（Voicemeeter / 仮想ケーブル経由）。
    SystemBus,
}

/// Step 2「どこから聴きたいか」の利用者選択。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum OutputGoal {
    /// 特定の物理出力または仮想機器を ID 指定。
    Endpoint { id: EndpointId, name: String },
    /// いま音が出ている機器（既定出力または再生中アプリの出力先）をそのまま使う。
    CurrentActiveOutput,
}

/// Step 1・Step 2 を合わせた利用者の接続目的。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RouteGoal {
    pub source: SourceGoal,
    pub output: OutputGoal,
    /// Auralyn が狙うサンプルレート（共有モード不一致の事前確認に使う）。
    pub target_sample_rate_hz: Option<u32>,
}

/// 提案される接続経路の種類。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum RouteKind {
    VoicemeeterInsertAsio,
    VbCableWasapi,
    /// 選んだアプリの音声だけを取り込む。
    ProcessLoopbackWasapi {
        app_key: String,
    },
}

/// 接続マップ上の各ノード種別。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RouteSegmentKind {
    SourceApp,
    VirtualBus,
    AuralynInput,
    AuralynEngine,
    OutputTarget,
}

/// 接続マップ上の 1 区間（確度と健全性を 2 軸で分離）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RouteSegment {
    pub kind: RouteSegmentKind,
    pub label: String,
    pub confidence: Confidence,
    pub health: HealthStatus,
    /// 根拠または確認すべき内容（簡潔な説明・コードと併用）。
    pub detail: String,
}

/// 機械可読な診断コード（経路評価・LKG 差分・動作中診断の共通コード）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DiagnosticCode {
    DeviceNotPresent,
    DeviceUnplugged,
    DeviceDisabled,
    DefaultOutputChanged,
    AppOutputNeedsRouting,
    SampleRateMismatch,
    CableLoopBlocked,
    VoicemeeterPatchInsertCheck,
    VoicemeeterA1OutputCheck,
    VoicemeeterNotRunning,
    BusWideProcessingNotice,
    ProcessLoopbackNeedsMutedSink,
    NoVirtualRouteAvailable,
    PossibleDoublePlayback,
    BypassedOrNoActiveVst,
    PassThroughNotConfirmed,
    PassThroughNotAffectingOutput,
    InputSilent,
    OutputMutedOrZero,
    ExclusiveOrExternalUnverified,
}

/// 構造化された推奨アクション（閉じた enum・将来 MCP / GPUI の共通契約）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "action",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum RecommendedAction {
    StartRecommendedRoute,
    RunChannelProbe,
    RunPassThroughTest,
    RescanDevices,
    OpenAdvancedConnect,
    GuideInstallVbCable,
    GuideStartVoicemeeter,
    GuideCheckVoicemeeterPatchInsert {
        /// Banana 等で既知の組が分かるときだけ提示（Potato や不明時は `None` で探索誘導）。
        channel_pair: Option<[u16; 2]>,
    },
    GuideCheckVoicemeeterA1 {
        target_output: String,
    },
    GuideRouteAppOutput {
        target_endpoint: String,
    },
    GuideMatchSampleRate {
        device_name: String,
        device_hz: u32,
        target_hz: u32,
    },
    GuideStopOriginalPlayback,
    DisableCompareBypass,
    UnmuteOrRaiseOutput,
}

/// 優先度つき診断項目。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticIssue {
    pub code: DiagnosticCode,
    pub confidence: Confidence,
    pub health: HealthStatus,
    pub recommended_action: Option<RecommendedAction>,
}

/// 1 つの成立経路候補。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RouteCandidate {
    pub kind: RouteKind,
    /// ホスト名（`"ASIO"` / `"WASAPI"`）。
    pub host: String,
    pub input_id: Option<EndpointId>,
    pub input_name: Option<String>,
    pub output_id: Option<EndpointId>,
    pub output_name: Option<String>,
    /// 推奨入力ステレオ対（1 始まりのチャンネル番号。Banana のみ `[7, 8]`、Potato/不明時は `None`）。
    pub suggested_channels: Option<[u16; 2]>,
    /// 選択したアプリだけでなく同じ仮想バスへ送る全アプリへ影響するか。
    pub affects_all_bus_apps: bool,
    pub confidence: Confidence,
    pub health: HealthStatus,
    pub segments: Vec<RouteSegment>,
    pub checklist: Vec<DiagnosticIssue>,
    pub actions: Vec<RecommendedAction>,
}

/// 候補が 0 件のときの明示フォールバック（マイク入力は絶対に勧めない）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FallbackGuidance {
    pub code: DiagnosticCode,
    pub actions: Vec<RecommendedAction>,
}

/// 経路提案の最終結果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoutePlan {
    pub recommended: Option<RouteCandidate>,
    pub alternatives: Vec<RouteCandidate>,
    pub fallback: Option<FallbackGuidance>,
}

/// 通過確認テストの利用者回答。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PassThroughAnswer {
    /// はっきり小さくなった（正常に Auralyn を経由している）。
    ClearlyQuieter,
    /// 少しだけ小さくなった（原音と加工音の二重再生の疑い）。
    SlightlyQuieter,
    /// 変化がない（PATCH INSERT OFF や別経路の疑い）。
    NoChange,
    /// 分からない。
    Unsure,
}

/// 入力の信号の様子。曲間で替わらないよう、呼び出し側が 5 秒以上（`SOURCE_HINT_AFTER`）の継続を確かめて渡す。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum InputSignalState {
    /// 届いている（一度届いてから、途切れても 5 秒たっていない）。
    Present,
    /// 無音が続いている。
    Silent,
    /// 始めてからまだ一度も届いていないか、値が届かず、鳴っているかも無音かも分からない。
    #[default]
    Unmeasured,
}

/// 動作中（または保存済み）接続の 2 軸評価に渡す現在状態。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveRouteInput {
    pub host: String,
    pub input_id: Option<EndpointId>,
    pub input_name: Option<String>,
    /// アプリの音声を取り込む接続のときの、そのアプリの名前。
    pub app_input_name: Option<String>,
    /// そのアプリのキー（`ActiveAppSession::app_key`）。同じ名前の別のアプリと取り違えないために使う。
    pub app_input_key: Option<String>,
    pub output_id: Option<EndpointId>,
    pub output_name: Option<String>,
    pub running: bool,
    pub muted: bool,
    pub output_gain_zero: bool,
    pub compare_bypassed: bool,
    /// 通している VST の数。並びをまだ読み終えていなければ `None`（0 件と診断しない）。
    pub active_vst_count: Option<usize>,
    pub input_signal: InputSignalState,
    pub sample_rate_hz: Option<u32>,
    pub pass_through_answer: Option<PassThroughAnswer>,
}

/// 入力の種類から分かる再生元。セッションの一覧からは推測しない（曲間や常駐アプリで替わるため）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ActiveSource {
    /// 選んだアプリの音声。
    App {
        name: String,
    },
    /// 仮想ケーブルや Voicemeeter に集まる PC の再生音。
    SystemAudio,
    Unknown,
}

impl ActiveSource {
    fn of(active: &ActiveRouteInput) -> Self {
        if let Some(name) = &active.app_input_name {
            return Self::App {
                name: app_label(name).to_string(),
            };
        }
        match active
            .input_name
            .as_deref()
            .map(|name| classify_device_kind(name, None))
        {
            Some(DeviceKind::VirtualCable | DeviceKind::Voicemeeter) => Self::SystemAudio,
            _ => Self::Unknown,
        }
    }
}

/// 動作中経路の接続マップ評価と診断結果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveRouteEvaluation {
    pub source: ActiveSource,
    /// 動作中に入力が無音で、別の出力先で鳴っているアプリがある。
    pub playing_elsewhere: bool,
    /// 動作中に入力が無音で、鳴っているアプリも見えない（曲を止めているだけ）。入力を測れていないときも含む。
    pub awaiting_playback: bool,
    pub segments: Vec<RouteSegment>,
    pub issues: Vec<DiagnosticIssue>,
}

/// 環境スナップショットと目的から、安全な Listening 接続候補を順位付けして返す。
pub fn evaluate_listening_routes(snapshot: &EnvironmentSnapshot, goal: &RouteGoal) -> RoutePlan {
    let selected_session = match &goal.source {
        SourceGoal::App { app_key, .. } => snapshot
            .sessions
            .iter()
            .filter(|s| s.app_key == *app_key)
            .max_by(|a, b| peak_score(a.peak).total_cmp(&peak_score(b.peak))),
        SourceGoal::SystemBus => None,
    };

    let target_output = resolve_output_endpoint(snapshot, &goal.output, selected_session);
    let mut candidates: Vec<(u8, RouteCandidate)> = Vec::new();

    if let Some((score, candidate)) =
        build_voicemeeter_candidate(snapshot, goal, selected_session, target_output)
    {
        candidates.push((score, candidate));
    }

    if let Some((score, candidate)) =
        build_vb_cable_candidate(snapshot, goal, selected_session, target_output)
    {
        candidates.push((score, candidate));
    }

    if let Some((score, candidate)) =
        build_process_loopback_candidate(snapshot, goal, selected_session, target_output)
    {
        candidates.push((score, candidate));
    }

    // 高スコア優先（同点は既存の列挙順を維持）。
    candidates.sort_by_key(|a| std::cmp::Reverse(a.0));
    let mut ordered: Vec<RouteCandidate> = candidates.into_iter().map(|(_, c)| c).collect();

    if ordered.is_empty() {
        return RoutePlan {
            recommended: None,
            alternatives: Vec::new(),
            fallback: Some(FallbackGuidance {
                code: DiagnosticCode::NoVirtualRouteAvailable,
                actions: vec![
                    RecommendedAction::GuideInstallVbCable,
                    RecommendedAction::OpenAdvancedConnect,
                ],
            }),
        };
    }

    let recommended = Some(ordered.remove(0));
    RoutePlan {
        recommended,
        alternatives: ordered,
        fallback: None,
    }
}

/// 現在選択・動作中の経路を 2 軸（確度×健全性）で評価し、接続マップと診断項目を返す。
pub fn evaluate_active_route(
    snapshot: &EnvironmentSnapshot,
    active: &ActiveRouteInput,
) -> ActiveRouteEvaluation {
    let mut issues = Vec::new();
    let mut segments = Vec::new();

    let is_asio = active.host.eq_ignore_ascii_case("asio");
    let is_voicemeeter_insert = is_asio
        && (active
            .input_name
            .as_deref()
            .is_some_and(is_voicemeeter_insert_driver)
            || active
                .output_name
                .as_deref()
                .is_some_and(is_voicemeeter_insert_driver));

    // 1. 循環チェック（WASAPI のみ）
    if !is_asio {
        if let (Some(in_name), Some(out_name)) =
            (active.input_name.as_deref(), active.output_name.as_deref())
        {
            if cable_loops(in_name, out_name) {
                issues.push(DiagnosticIssue {
                    code: DiagnosticCode::CableLoopBlocked,
                    confidence: Confidence::Verified,
                    health: HealthStatus::Problem,
                    recommended_action: Some(RecommendedAction::OpenAdvancedConnect),
                });
            }
        }
    }

    // 2. 入力・出力エンドポイントの OS 状態確認（WASAPI の場合）
    let input_ep = find_endpoint_by_id_or_name(
        snapshot,
        active.input_id.as_ref(),
        active.input_name.as_deref(),
        EndpointDirection::Capture,
    );
    let output_ep = find_endpoint_by_id_or_name(
        snapshot,
        active.output_id.as_ref(),
        active.output_name.as_deref(),
        EndpointDirection::Render,
    );

    if let Some(ep) = output_ep {
        push_endpoint_state_issue(ep, &mut issues);
    }
    if let Some(ep) = input_ep {
        push_endpoint_state_issue(ep, &mut issues);
        if let (Some(ep_hz), Some(engine_hz)) =
            (ep.mix_format_sample_rate_hz, active.sample_rate_hz)
        {
            if ep_hz != engine_hz {
                issues.push(DiagnosticIssue {
                    code: DiagnosticCode::SampleRateMismatch,
                    confidence: Confidence::Verified,
                    health: HealthStatus::Problem,
                    recommended_action: Some(RecommendedAction::GuideMatchSampleRate {
                        device_name: ep.name.clone(),
                        device_hz: ep_hz,
                        target_hz: engine_hz,
                    }),
                });
            }
        }
    }

    // 3. 再生元ノード
    let source = ActiveSource::of(active);
    let present = active.input_signal == InputSignalState::Present;
    let silent = active.running && active.input_signal == InputSignalState::Silent;
    let unmeasured = active.running && active.input_signal == InputSignalState::Unmeasured;
    let playing_elsewhere = silent
        && !matches!(source, ActiveSource::App { .. })
        && is_playing_elsewhere(snapshot, active.input_name.as_deref());
    // 曲を止めているだけの無音は異常にしない。音が出ているのに届かないときだけ、入口で止まっているとみなす。
    // 測れていないときは、届いているとも止まっているとも言わない。
    let awaiting_playback =
        unmeasured || (silent && !source_is_sounding(snapshot, active.app_input_key.as_deref()));
    segments.push(RouteSegment {
        kind: RouteSegmentKind::SourceApp,
        label: match &source {
            ActiveSource::App { name } => name.clone(),
            ActiveSource::SystemAudio | ActiveSource::Unknown => String::new(),
        },
        confidence: match source {
            ActiveSource::Unknown => Confidence::Unverified,
            _ if active.running && present => Confidence::Verified,
            _ => Confidence::Inferred,
        },
        health: if silent || unmeasured {
            HealthStatus::ActionNeeded
        } else {
            HealthStatus::Ok
        },
        detail: String::new(),
    });

    // 4. 入口ノード
    let input_label = match (&source, &active.input_name) {
        (ActiveSource::App { name }, _) => name.clone(),
        (_, Some(name)) => name.clone(),
        (_, None) => "未選択".to_string(),
    };
    let input_health = if input_ep.is_some_and(|e| e.state != EndpointState::Active) {
        HealthStatus::Problem
    } else if silent && !awaiting_playback {
        issues.push(DiagnosticIssue {
            code: DiagnosticCode::InputSilent,
            confidence: Confidence::Verified,
            health: HealthStatus::Problem,
            recommended_action: Some(if is_asio {
                RecommendedAction::RunChannelProbe
            } else {
                RecommendedAction::OpenAdvancedConnect
            }),
        });
        HealthStatus::Problem
    } else {
        HealthStatus::Ok
    };
    segments.push(RouteSegment {
        kind: RouteSegmentKind::AuralynInput,
        label: input_label,
        confidence: if active.running {
            Confidence::Verified
        } else {
            Confidence::Inferred
        },
        health: input_health,
        detail: if present {
            "入力信号あり".to_string()
        } else {
            "入力信号なし".to_string()
        },
    });

    // 5. Auralyn エンジンノード（ミュートとバイパス／VST 0 件を独立して診断する）
    let mut engine_health = HealthStatus::Ok;
    if active.muted || active.output_gain_zero {
        issues.push(DiagnosticIssue {
            code: DiagnosticCode::OutputMutedOrZero,
            confidence: Confidence::Verified,
            health: HealthStatus::Problem,
            recommended_action: Some(RecommendedAction::UnmuteOrRaiseOutput),
        });
        engine_health = HealthStatus::Problem;
    }
    if active.compare_bypassed {
        issues.push(DiagnosticIssue {
            code: DiagnosticCode::BypassedOrNoActiveVst,
            confidence: Confidence::Verified,
            health: HealthStatus::ActionNeeded,
            recommended_action: Some(RecommendedAction::DisableCompareBypass),
        });
        if engine_health == HealthStatus::Ok {
            engine_health = HealthStatus::ActionNeeded;
        }
    } else if active.active_vst_count == Some(0) {
        issues.push(DiagnosticIssue {
            code: DiagnosticCode::BypassedOrNoActiveVst,
            confidence: Confidence::Verified,
            health: HealthStatus::ActionNeeded,
            recommended_action: None,
        });
        if engine_health == HealthStatus::Ok {
            engine_health = HealthStatus::ActionNeeded;
        }
    }
    segments.push(RouteSegment {
        kind: RouteSegmentKind::AuralynEngine,
        label: "Auralyn".to_string(),
        // ほかに異常が無く、VST もまだ読み終えていなければ、正常とは確かめられていない。
        confidence: if active.active_vst_count.is_none() && engine_health == HealthStatus::Ok {
            Confidence::Unverified
        } else {
            Confidence::Verified
        },
        health: engine_health,
        detail: active
            .active_vst_count
            .map_or("VST を読み込み中".to_string(), |count| {
                format!("有効 VST: {count}")
            }),
    });

    // 6. 出口ノード（まず端点の状態を確認し、非 ACTIVE なら古い通過回答より優先して異常とする）
    let (out_conf, out_health, out_detail) =
        if output_ep.is_some_and(|e| e.state != EndpointState::Active) {
            (
                Confidence::Verified,
                HealthStatus::Problem,
                "出力機器が利用不可".to_string(),
            )
        } else {
            match active.pass_through_answer {
                Some(PassThroughAnswer::ClearlyQuieter) => (
                    Confidence::Verified,
                    HealthStatus::Ok,
                    "通過確認済み".to_string(),
                ),
                Some(PassThroughAnswer::SlightlyQuieter) => {
                    issues.push(DiagnosticIssue {
                        code: DiagnosticCode::PossibleDoublePlayback,
                        confidence: Confidence::Verified,
                        health: HealthStatus::Problem,
                        recommended_action: Some(RecommendedAction::GuideStopOriginalPlayback),
                    });
                    (
                        Confidence::Verified,
                        HealthStatus::Problem,
                        "二重再生の疑い".to_string(),
                    )
                }
                Some(PassThroughAnswer::NoChange) => {
                    let action = if is_voicemeeter_insert {
                        RecommendedAction::GuideCheckVoicemeeterPatchInsert {
                            channel_pair: voicemeeter_suggested_pair(
                                snapshot.voicemeeter.edition_hint.as_deref(),
                            ),
                        }
                    } else {
                        RecommendedAction::OpenAdvancedConnect
                    };
                    issues.push(DiagnosticIssue {
                        code: DiagnosticCode::PassThroughNotAffectingOutput,
                        confidence: Confidence::Verified,
                        health: HealthStatus::Problem,
                        recommended_action: Some(action),
                    });
                    (
                        Confidence::Verified,
                        HealthStatus::Problem,
                        "Auralyn を経由していない疑い".to_string(),
                    )
                }
                Some(PassThroughAnswer::Unsure) | None => {
                    if active.running && present && !active.muted {
                        issues.push(DiagnosticIssue {
                            code: DiagnosticCode::PassThroughNotConfirmed,
                            confidence: Confidence::Unverified,
                            health: HealthStatus::ActionNeeded,
                            recommended_action: Some(RecommendedAction::RunPassThroughTest),
                        });
                    }
                    (
                        Confidence::Unverified,
                        HealthStatus::ActionNeeded,
                        if is_asio || is_voicemeeter_insert {
                            "外部出力先（通過確認で確定可能）".to_string()
                        } else {
                            "耳での通過確認前".to_string()
                        },
                    )
                }
            }
        };
    segments.push(RouteSegment {
        kind: RouteSegmentKind::OutputTarget,
        label: active
            .output_name
            .clone()
            .unwrap_or_else(|| "未選択".to_string()),
        confidence: out_conf,
        health: out_health,
        detail: out_detail,
    });

    ActiveRouteEvaluation {
        source,
        playing_elsewhere,
        awaiting_playback,
        segments,
        issues,
    }
}

fn is_voicemeeter_insert_driver(name: &str) -> bool {
    let lower = name.to_lowercase();
    is_asio_driver_voicemeeter(name) && lower.contains("insert")
}

/// エディション既知（Banana のみ）の既定 VAIO Insert チャンネル対。Potato や不明時は決め打ちせず `None`。
fn voicemeeter_suggested_pair(edition_hint: Option<&str>) -> Option<[u16; 2]> {
    match edition_hint {
        Some(ed) if ed.eq_ignore_ascii_case("Banana") => Some([7, 8]),
        _ => None,
    }
}

/// アプリの音が、今の入力（仮想ケーブル・Voicemeeter）へ流れる出力先に出ているか。
pub fn session_feeds_input(
    snapshot: &EnvironmentSnapshot,
    input_name: &str,
    session: &ActiveAppSession,
) -> bool {
    if classify_device_kind(input_name, None) == DeviceKind::Voicemeeter {
        session_on_voicemeeter(snapshot, session)
    } else {
        cable_loops(input_name, &session.endpoint_name)
    }
}

fn session_on_voicemeeter(snapshot: &EnvironmentSnapshot, session: &ActiveAppSession) -> bool {
    snapshot
        .endpoints
        .iter()
        .any(|ep| ep.id == session.endpoint_id && ep.kind == DeviceKind::Voicemeeter)
        || session.endpoint_name.to_lowercase().contains("voicemeeter")
}

/// 入力へ届くはずの音が、Windows から見える範囲で鳴っているか。`app_key` はアプリの音声を取り込むときのキーで、そのアプリだけを見る。
/// アプリの取り込みでは、原音をミュートした出力先へ出してもらうので、ミュートは問わない。
/// ASIO や排他モードの再生は見えないので、`false` でも鳴っていることがある。
pub fn source_is_sounding(snapshot: &EnvironmentSnapshot, app_key: Option<&str>) -> bool {
    snapshot.sessions.iter().any(|session| match app_key {
        Some(key) => session.app_key == key && session.peak.is_above(ACTIVE_PEAK_THRESHOLD),
        None => is_sounding(session) && !is_ambient_app(&session.name),
    })
}

fn is_playing_elsewhere(snapshot: &EnvironmentSnapshot, input_name: Option<&str>) -> bool {
    let mut playing = snapshot
        .sessions
        .iter()
        .filter(|session| is_sounding(session) && !is_ambient_app(&session.name))
        .peekable();
    playing.peek().is_some()
        && !playing.any(|session| {
            input_name.is_some_and(|input| session_feeds_input(snapshot, input, session))
        })
}

fn peak_score(peak: PeakReading) -> f32 {
    match peak {
        PeakReading::Measured { peak } if peak.is_finite() => peak,
        _ => -1.0,
    }
}

fn resolve_output_endpoint<'a>(
    snapshot: &'a EnvironmentSnapshot,
    output: &OutputGoal,
    selected_session: Option<&ActiveAppSession>,
) -> Option<&'a EnvironmentEndpoint> {
    match output {
        OutputGoal::Endpoint { id, name } => find_endpoint_by_id_or_name(
            snapshot,
            Some(id),
            Some(name.as_str()),
            EndpointDirection::Render,
        ),
        OutputGoal::CurrentActiveOutput => {
            if let Some(session) = selected_session {
                if let Some(ep) = find_endpoint_by_id_or_name(
                    snapshot,
                    Some(&session.endpoint_id),
                    Some(&session.endpoint_name),
                    EndpointDirection::Render,
                ) {
                    return Some(ep);
                }
            }
            snapshot
                .endpoints
                .iter()
                .find(|ep| {
                    ep.direction == EndpointDirection::Render
                        && ep.state == EndpointState::Active
                        && ep.is_default
                })
                .or_else(|| {
                    snapshot.endpoints.iter().find(|ep| {
                        ep.direction == EndpointDirection::Render
                            && ep.state == EndpointState::Active
                            && ep.kind == DeviceKind::Physical
                    })
                })
        }
    }
}

fn find_endpoint_by_id_or_name<'a>(
    snapshot: &'a EnvironmentSnapshot,
    id: Option<&EndpointId>,
    name: Option<&str>,
    direction: EndpointDirection,
) -> Option<&'a EnvironmentEndpoint> {
    if let Some(target_id) = id {
        if let Some(ep) = snapshot
            .endpoints
            .iter()
            .find(|ep| ep.direction == direction && ep.id == *target_id)
        {
            return Some(ep);
        }
    }
    if let Some(target_name) = name {
        if let Some(ep) = snapshot
            .endpoints
            .iter()
            .find(|ep| ep.direction == direction && ep.name.eq_ignore_ascii_case(target_name))
        {
            return Some(ep);
        }
    }
    None
}

fn push_endpoint_state_issue(ep: &EnvironmentEndpoint, issues: &mut Vec<DiagnosticIssue>) {
    let code = match ep.state {
        EndpointState::Active => return,
        EndpointState::NotPresent => DiagnosticCode::DeviceNotPresent,
        EndpointState::Unplugged => DiagnosticCode::DeviceUnplugged,
        EndpointState::Disabled => DiagnosticCode::DeviceDisabled,
        EndpointState::Unknown => DiagnosticCode::DeviceNotPresent,
    };
    issues.push(DiagnosticIssue {
        code,
        confidence: Confidence::Verified,
        health: HealthStatus::Problem,
        recommended_action: Some(RecommendedAction::RescanDevices),
    });
}

fn build_voicemeeter_candidate(
    snapshot: &EnvironmentSnapshot,
    goal: &RouteGoal,
    selected_session: Option<&ActiveAppSession>,
    target_output: Option<&EnvironmentEndpoint>,
) -> Option<(u8, RouteCandidate)> {
    let insert_driver = snapshot
        .asio_drivers
        .iter()
        .find(|d| is_voicemeeter_insert_driver(d))
        .cloned()?;

    let vm_running = snapshot.voicemeeter.running;
    let suggested_channels =
        voicemeeter_suggested_pair(snapshot.voicemeeter.edition_hint.as_deref());
    let app_already_on_vm = selected_session.is_some_and(|s| session_on_voicemeeter(snapshot, s));
    // 特定アプリの送り先が観測できているときは、Windows 既定が Voicemeeter でも加点・Ok 扱いにしない。
    let default_vm_applies = selected_session.is_none()
        && snapshot.endpoints.iter().any(|ep| {
            ep.direction == EndpointDirection::Render
                && ep.state == EndpointState::Active
                && ep.is_default
                && ep.kind == DeviceKind::Voicemeeter
        });
    let chosen_physical_output = target_output.filter(|ep| ep.kind == DeviceKind::Physical);

    let score = if vm_running && (app_already_on_vm || default_vm_applies) {
        100
    } else if vm_running {
        80
    } else {
        40
    };

    let mut checklist = vec![DiagnosticIssue {
        code: DiagnosticCode::VoicemeeterPatchInsertCheck,
        confidence: Confidence::Unverified,
        health: HealthStatus::ActionNeeded,
        recommended_action: Some(RecommendedAction::GuideCheckVoicemeeterPatchInsert {
            channel_pair: suggested_channels,
        }),
    }];
    if matches!(goal.source, SourceGoal::App { .. }) {
        checklist.push(DiagnosticIssue {
            code: DiagnosticCode::BusWideProcessingNotice,
            confidence: Confidence::Inferred,
            health: HealthStatus::ActionNeeded,
            recommended_action: None,
        });
    }
    if let Some(physical) = chosen_physical_output {
        checklist.push(DiagnosticIssue {
            code: DiagnosticCode::VoicemeeterA1OutputCheck,
            confidence: Confidence::Unverified,
            health: HealthStatus::ActionNeeded,
            recommended_action: Some(RecommendedAction::GuideCheckVoicemeeterA1 {
                target_output: physical.name.clone(),
            }),
        });
    }
    if !vm_running {
        checklist.push(DiagnosticIssue {
            code: DiagnosticCode::VoicemeeterNotRunning,
            confidence: Confidence::Verified,
            health: HealthStatus::Problem,
            recommended_action: Some(RecommendedAction::GuideStartVoicemeeter),
        });
    }

    let output_label = chosen_physical_output
        .map(|ep| format!("Voicemeeter A1（{}）", ep.name))
        .unwrap_or_else(|| "Voicemeeter A1 出力".to_string());
    let input_segment_label = match suggested_channels {
        Some([l, r]) => format!("{insert_driver} ({l}/{r})"),
        None => format!("{insert_driver}（探索で確認）"),
    };

    let segments = vec![
        RouteSegment {
            kind: RouteSegmentKind::SourceApp,
            label: match &goal.source {
                SourceGoal::App { app_name, .. } => app_name.clone(),
                SourceGoal::SystemBus => "PC の再生音".to_string(),
            },
            confidence: if app_already_on_vm {
                Confidence::Verified
            } else {
                Confidence::Inferred
            },
            health: if app_already_on_vm || default_vm_applies {
                HealthStatus::Ok
            } else {
                HealthStatus::ActionNeeded
            },
            detail: if app_already_on_vm {
                "Voicemeeter へ出力中".to_string()
            } else {
                "Voicemeeter VAIO への出力を確認".to_string()
            },
        },
        RouteSegment {
            kind: RouteSegmentKind::AuralynInput,
            label: input_segment_label,
            confidence: Confidence::Inferred,
            health: HealthStatus::ActionNeeded,
            detail: "再生中の音でチャンネル探索可能".to_string(),
        },
        RouteSegment {
            kind: RouteSegmentKind::AuralynEngine,
            label: "Auralyn".to_string(),
            confidence: Confidence::Verified,
            health: HealthStatus::Ok,
            detail: "Insert 経由で加工".to_string(),
        },
        RouteSegment {
            kind: RouteSegmentKind::OutputTarget,
            label: output_label,
            confidence: Confidence::Unverified,
            health: HealthStatus::ActionNeeded,
            detail: "PATCH INSERT ON と A1 出力を外部確認".to_string(),
        },
    ];

    let actions = if vm_running {
        vec![
            RecommendedAction::StartRecommendedRoute,
            RecommendedAction::RunChannelProbe,
            RecommendedAction::RunPassThroughTest,
        ]
    } else {
        vec![
            RecommendedAction::GuideStartVoicemeeter,
            RecommendedAction::RescanDevices,
        ]
    };

    let driver_id = EndpointId::Asio(insert_driver.clone());
    let candidate = RouteCandidate {
        kind: RouteKind::VoicemeeterInsertAsio,
        host: "ASIO".to_string(),
        input_id: Some(driver_id.clone()),
        input_name: Some(insert_driver.clone()),
        output_id: Some(driver_id),
        output_name: Some(insert_driver),
        suggested_channels,
        affects_all_bus_apps: true,
        confidence: Confidence::Inferred,
        health: if vm_running {
            HealthStatus::ActionNeeded
        } else {
            HealthStatus::Problem
        },
        segments,
        checklist,
        actions,
    };
    Some((score, candidate))
}

fn build_vb_cable_candidate(
    snapshot: &EnvironmentSnapshot,
    goal: &RouteGoal,
    selected_session: Option<&ActiveAppSession>,
    target_output: Option<&EnvironmentEndpoint>,
) -> Option<(u8, RouteCandidate)> {
    let mut checklist = Vec::new();
    let requested_unavailable = target_output.filter(|ep| ep.state != EndpointState::Active);
    if let Some(unavailable) = requested_unavailable {
        push_endpoint_state_issue(unavailable, &mut checklist);
    }

    // 出力先は非仮想ケーブルかつ Active な Render 端点を選ぶ（利用不可時は物理出力へ代替しつつ警告を残す）。
    let chosen_out = target_output
        .filter(|ep| ep.state == EndpointState::Active && ep.kind != DeviceKind::VirtualCable)
        .or_else(|| {
            snapshot.endpoints.iter().find(|ep| {
                ep.direction == EndpointDirection::Render
                    && ep.state == EndpointState::Active
                    && ep.kind == DeviceKind::Physical
            })
        })?;
    let substituted_output = requested_unavailable.is_some();

    // 複数 VB-CABLE がある場合、選択アプリが既に出力しているケーブル（または信号があるケーブル）を優先する。
    let active_cables: Vec<&EnvironmentEndpoint> = snapshot
        .endpoints
        .iter()
        .filter(|ep| {
            ep.direction == EndpointDirection::Capture
                && ep.state == EndpointState::Active
                && cable_playback_name(&ep.name).is_some()
                && !cable_loops(&ep.name, &chosen_out.name)
        })
        .collect();
    if active_cables.is_empty() {
        return None;
    }

    let cable_capture = active_cables.iter().copied().max_by_key(|ep| {
        let matching_render = snapshot.endpoints.iter().find(|r| {
            r.direction == EndpointDirection::Render
                && r.state == EndpointState::Active
                && cable_loops(&ep.name, &r.name)
        });
        let app_here = selected_session.is_some_and(|s| {
            matching_render.is_some_and(|r| r.id == s.endpoint_id)
                || cable_loops(&ep.name, &s.endpoint_name)
        });
        let signal_here = matching_render.is_some_and(|r| r.peak.is_above(ACTIVE_PEAK_THRESHOLD));
        (u8::from(app_here), u8::from(signal_here))
    })?;

    let expected_playback = cable_playback_name(&cable_capture.name)?;
    let matching_render = snapshot.endpoints.iter().find(|ep| {
        ep.direction == EndpointDirection::Render
            && ep.state == EndpointState::Active
            && cable_loops(&cable_capture.name, &ep.name)
    });

    let app_on_cable = selected_session.is_some_and(|s| {
        matching_render.is_some_and(|r| r.id == s.endpoint_id)
            || cable_loops(&cable_capture.name, &s.endpoint_name)
    });
    // 特定アプリのセッションがあるときは「そのアプリが CABLE へ出ているか」だけで判定する（他アプリの信号で誤認しない）。
    let source_confirmed_on_cable = if selected_session.is_some() {
        app_on_cable
    } else {
        matching_render.is_some_and(|r| r.peak.is_above(ACTIVE_PEAK_THRESHOLD))
    };

    if !source_confirmed_on_cable {
        checklist.push(DiagnosticIssue {
            code: DiagnosticCode::AppOutputNeedsRouting,
            confidence: Confidence::Verified,
            health: HealthStatus::ActionNeeded,
            recommended_action: Some(RecommendedAction::GuideRouteAppOutput {
                target_endpoint: matching_render
                    .map(|r| r.name.clone())
                    .unwrap_or_else(|| expected_playback.clone()),
            }),
        });
    }
    if matches!(goal.source, SourceGoal::App { .. }) {
        checklist.push(DiagnosticIssue {
            code: DiagnosticCode::BusWideProcessingNotice,
            confidence: Confidence::Inferred,
            health: HealthStatus::ActionNeeded,
            recommended_action: None,
        });
    }
    if let Some(target_hz) = goal.target_sample_rate_hz {
        for ep in [Some(cable_capture), matching_render].into_iter().flatten() {
            if let Some(rate) = ep.mix_format_sample_rate_hz {
                if rate != target_hz {
                    checklist.push(DiagnosticIssue {
                        code: DiagnosticCode::SampleRateMismatch,
                        confidence: Confidence::Verified,
                        health: HealthStatus::Problem,
                        recommended_action: Some(RecommendedAction::GuideMatchSampleRate {
                            device_name: ep.name.clone(),
                            device_hz: rate,
                            target_hz,
                        }),
                    });
                }
            }
        }
    }

    let has_problem = checklist.iter().any(|i| i.health == HealthStatus::Problem);
    let score = if source_confirmed_on_cable { 95 } else { 75 };

    let out_detail = match chosen_out.kind {
        DeviceKind::Physical => {
            if substituted_output {
                "代替の物理出力（選択機器は利用不可）".to_string()
            } else {
                "物理出力へ再生".to_string()
            }
        }
        DeviceKind::Voicemeeter => "Voicemeeter へ出力".to_string(),
        DeviceKind::VirtualCable | DeviceKind::Unknown => "出力先へ再生".to_string(),
    };

    let segments = vec![
        RouteSegment {
            kind: RouteSegmentKind::SourceApp,
            label: match &goal.source {
                SourceGoal::App { app_name, .. } => app_name.clone(),
                SourceGoal::SystemBus => "PC の再生音".to_string(),
            },
            confidence: if source_confirmed_on_cable {
                Confidence::Verified
            } else {
                Confidence::Inferred
            },
            health: if source_confirmed_on_cable {
                HealthStatus::Ok
            } else {
                HealthStatus::ActionNeeded
            },
            detail: format!("送り先: {expected_playback}"),
        },
        RouteSegment {
            kind: RouteSegmentKind::AuralynInput,
            label: cable_capture.name.clone(),
            confidence: Confidence::Verified,
            health: if has_problem && !substituted_output {
                HealthStatus::Problem
            } else {
                HealthStatus::Ok
            },
            detail: "WASAPI 仮想ケーブル入力".to_string(),
        },
        RouteSegment {
            kind: RouteSegmentKind::AuralynEngine,
            label: "Auralyn".to_string(),
            confidence: Confidence::Verified,
            health: HealthStatus::Ok,
            detail: "VST・出力保護を適用".to_string(),
        },
        RouteSegment {
            kind: RouteSegmentKind::OutputTarget,
            label: chosen_out.name.clone(),
            confidence: if substituted_output {
                Confidence::Inferred
            } else {
                Confidence::Verified
            },
            health: if substituted_output {
                HealthStatus::ActionNeeded
            } else {
                HealthStatus::Ok
            },
            detail: out_detail,
        },
    ];

    let candidate = RouteCandidate {
        kind: RouteKind::VbCableWasapi,
        host: "WASAPI".to_string(),
        input_id: Some(cable_capture.id.clone()),
        input_name: Some(cable_capture.name.clone()),
        output_id: Some(chosen_out.id.clone()),
        output_name: Some(chosen_out.name.clone()),
        suggested_channels: None,
        affects_all_bus_apps: true,
        confidence: if source_confirmed_on_cable && !substituted_output {
            Confidence::Verified
        } else {
            Confidence::Inferred
        },
        health: if has_problem {
            HealthStatus::Problem
        } else if substituted_output || checklist.iter().any(|i| i.health != HealthStatus::Ok) {
            HealthStatus::ActionNeeded
        } else {
            HealthStatus::Ok
        },
        segments,
        checklist,
        actions: vec![
            RecommendedAction::StartRecommendedRoute,
            RecommendedAction::RunPassThroughTest,
        ],
    };
    Some((score, candidate))
}

fn build_process_loopback_candidate(
    snapshot: &EnvironmentSnapshot,
    goal: &RouteGoal,
    selected_session: Option<&ActiveAppSession>,
    target_output: Option<&EnvironmentEndpoint>,
) -> Option<(u8, RouteCandidate)> {
    let SourceGoal::App { app_key, app_name } = &goal.source else {
        return None;
    };
    let physical_out = target_output.filter(|ep| ep.state == EndpointState::Active)?;

    // Process Loopback は原音側を「本人用とは別の出力先＋ミュート」にする必要がある（Windows Build 20348+ 要件あり）。
    let spare_sink = snapshot.endpoints.iter().find(|ep| {
        ep.direction == EndpointDirection::Render
            && ep.state == EndpointState::Active
            && ep.id != physical_out.id
    })?;

    // 原音はミュートした出力先へ出してもらう経路なので、ミュートを除く `is_sounding` では見ない。
    let app_is_playing = selected_session.is_some_and(|s| s.peak.is_above(ACTIVE_PEAK_THRESHOLD));
    let already_on_muted_spare = selected_session
        .is_some_and(|s| s.endpoint_id != physical_out.id && s.endpoint_muted == Some(true));

    let mut checklist = Vec::new();
    if !already_on_muted_spare {
        checklist.push(DiagnosticIssue {
            code: DiagnosticCode::ProcessLoopbackNeedsMutedSink,
            confidence: Confidence::Verified,
            health: HealthStatus::ActionNeeded,
            recommended_action: Some(RecommendedAction::GuideRouteAppOutput {
                target_endpoint: spare_sink.name.clone(),
            }),
        });
    }

    let segments = vec![
        RouteSegment {
            kind: RouteSegmentKind::SourceApp,
            label: app_name.clone(),
            confidence: if app_is_playing {
                Confidence::Verified
            } else {
                Confidence::Inferred
            },
            health: if already_on_muted_spare {
                HealthStatus::Ok
            } else {
                HealthStatus::ActionNeeded
            },
            detail: format!("原音用ミュート出力: {}", spare_sink.name),
        },
        RouteSegment {
            kind: RouteSegmentKind::AuralynInput,
            label: "アプリ音声直接取り込み".to_string(),
            confidence: Confidence::Inferred,
            health: HealthStatus::Ok,
            detail: "Process Loopback（Windows 11 等）".to_string(),
        },
        RouteSegment {
            kind: RouteSegmentKind::AuralynEngine,
            label: "Auralyn".to_string(),
            confidence: Confidence::Verified,
            health: HealthStatus::Ok,
            detail: "単一アプリに適用".to_string(),
        },
        RouteSegment {
            kind: RouteSegmentKind::OutputTarget,
            label: physical_out.name.clone(),
            confidence: Confidence::Verified,
            health: HealthStatus::Ok,
            detail: "出力先へ再生".to_string(),
        },
    ];

    let score = if already_on_muted_spare { 70 } else { 55 };
    Some((
        score,
        RouteCandidate {
            kind: RouteKind::ProcessLoopbackWasapi {
                app_key: app_key.clone(),
            },
            host: "WASAPI".to_string(),
            input_id: None,
            input_name: Some(app_name.clone()),
            output_id: Some(physical_out.id.clone()),
            output_name: Some(physical_out.name.clone()),
            suggested_channels: None,
            affects_all_bus_apps: false,
            confidence: if app_is_playing {
                Confidence::Verified
            } else {
                Confidence::Inferred
            },
            health: if checklist.is_empty() {
                HealthStatus::Ok
            } else {
                HealthStatus::ActionNeeded
            },
            segments,
            checklist,
            actions: vec![
                RecommendedAction::StartRecommendedRoute,
                RecommendedAction::RunPassThroughTest,
            ],
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::routing::VoicemeeterStatus;

    fn render_ep(
        raw_id: &str,
        name: &str,
        kind: DeviceKind,
        state: EndpointState,
        is_default: bool,
        rate: Option<u32>,
    ) -> EnvironmentEndpoint {
        EnvironmentEndpoint {
            id: EndpointId::from_raw_mmdevice_id(raw_id),
            name: name.to_string(),
            direction: EndpointDirection::Render,
            state,
            kind,
            mix_format_sample_rate_hz: rate,
            is_default,
            is_default_communications: false,
            endpoint_muted: Some(false),
            peak: PeakReading::Unverified,
        }
    }

    fn capture_ep(
        raw_id: &str,
        name: &str,
        kind: DeviceKind,
        state: EndpointState,
        rate: Option<u32>,
    ) -> EnvironmentEndpoint {
        EnvironmentEndpoint {
            id: EndpointId::from_raw_mmdevice_id(raw_id),
            name: name.to_string(),
            direction: EndpointDirection::Capture,
            state,
            kind,
            mix_format_sample_rate_hz: rate,
            is_default: false,
            is_default_communications: false,
            endpoint_muted: Some(false),
            peak: PeakReading::Unverified,
        }
    }

    #[test]
    fn voicemeeter_a1_bridge_and_edition_specific_channel_guidance() {
        let vm_render = render_ep(
            "{0.0.0.00000000}.{vm}",
            "Voicemeeter Input (VB-Audio Voicemeeter VAIO)",
            DeviceKind::Voicemeeter,
            EndpointState::Active,
            true,
            Some(48_000),
        );
        let topping = render_ep(
            "{0.0.0.00000000}.{dac}",
            "TOPPING USB Audio Device",
            DeviceKind::Physical,
            EndpointState::Active,
            false,
            Some(48_000),
        );
        let base_snapshot = EnvironmentSnapshot {
            collected_at_unix_ms: 1,
            endpoints: vec![vm_render.clone(), topping.clone()],
            sessions: vec![ActiveAppSession {
                app_key: "amazon".to_string(),
                name: "Amazon Music.exe".to_string(),
                endpoint_id: vm_render.id.clone(),
                endpoint_name: vm_render.name.clone(),
                endpoint_muted: Some(false),
                session_muted: Some(false),
                peak: PeakReading::Measured { peak: 0.35 },
            }],
            asio_drivers: vec!["Voicemeeter Insert Virtual ASIO".to_string()],
            voicemeeter: VoicemeeterStatus {
                installed_driver: true,
                running: true,
                edition_hint: Some("Banana".to_string()),
            },
            warnings: Vec::new(),
        };
        let goal = RouteGoal {
            source: SourceGoal::App {
                app_key: "amazon".to_string(),
                app_name: "Amazon Music.exe".to_string(),
            },
            output: OutputGoal::Endpoint {
                id: topping.id.clone(),
                name: topping.name.clone(),
            },
            target_sample_rate_hz: Some(48_000),
        };

        // Banana は 7/8 を提案＋A1 橋渡し＋バス全体影響通知。
        let banana = evaluate_listening_routes(&base_snapshot, &goal)
            .recommended
            .expect("Banana Insert");
        assert_eq!(banana.kind, RouteKind::VoicemeeterInsertAsio);
        assert_eq!(banana.suggested_channels, Some([7, 8]));
        assert!(banana.affects_all_bus_apps);
        assert!(banana
            .checklist
            .iter()
            .any(|i| i.code == DiagnosticCode::VoicemeeterA1OutputCheck));
        assert_eq!(
            banana.segments.last().unwrap().confidence,
            Confidence::Unverified
        );

        // Potato は 7/8 を決め打ちせず探索へ誘導する。
        let mut potato_snapshot = base_snapshot.clone();
        potato_snapshot.voicemeeter.edition_hint = Some("Potato".to_string());
        let potato = evaluate_listening_routes(&potato_snapshot, &goal)
            .recommended
            .expect("Potato Insert");
        assert_eq!(potato.suggested_channels, None);
    }

    #[test]
    fn app_already_on_vb_cable_beats_default_voicemeeter_and_picks_matching_cable() {
        let vm_render = render_ep(
            "{0.0.0.00000000}.{vm}",
            "Voicemeeter Input (VB-Audio Voicemeeter VAIO)",
            DeviceKind::Voicemeeter,
            EndpointState::Active,
            true, // 既定は Voicemeeter
            Some(48_000),
        );
        let cable_a_in = render_ep(
            "{0.0.0.00000000}.{cain}",
            "CABLE-A Input (VB-Audio Cable A)",
            DeviceKind::VirtualCable,
            EndpointState::Active,
            false,
            Some(48_000),
        );
        let cable_a_out = capture_ep(
            "{0.0.1.00000000}.{caout}",
            "CABLE-A Output (VB-Audio Cable A)",
            DeviceKind::VirtualCable,
            EndpointState::Active,
            Some(48_000),
        );
        let cable_b_in = render_ep(
            "{0.0.0.00000000}.{cbin}",
            "CABLE-B Input (VB-Audio Cable B)",
            DeviceKind::VirtualCable,
            EndpointState::Active,
            false,
            Some(48_000),
        );
        let cable_b_out = capture_ep(
            "{0.0.1.00000000}.{cbout}",
            "CABLE-B Output (VB-Audio Cable B)",
            DeviceKind::VirtualCable,
            EndpointState::Active,
            Some(48_000),
        );
        let dac = render_ep(
            "{0.0.0.00000000}.{dac}",
            "TOPPING USB Audio Device",
            DeviceKind::Physical,
            EndpointState::Active,
            false,
            Some(48_000),
        );

        let snapshot = EnvironmentSnapshot {
            collected_at_unix_ms: 1,
            endpoints: vec![
                vm_render,
                cable_a_in,
                cable_a_out,
                cable_b_in.clone(),
                cable_b_out,
                dac.clone(),
            ],
            sessions: vec![ActiveAppSession {
                app_key: "music".to_string(),
                name: "Amazon Music.exe".to_string(),
                endpoint_id: cable_b_in.id.clone(),
                endpoint_name: cable_b_in.name.clone(),
                endpoint_muted: Some(false),
                session_muted: Some(false),
                peak: PeakReading::Measured { peak: 0.4 },
            }],
            asio_drivers: vec!["Voicemeeter Insert Virtual ASIO".to_string()],
            voicemeeter: VoicemeeterStatus {
                installed_driver: true,
                running: true,
                edition_hint: Some("Banana".to_string()),
            },
            warnings: Vec::new(),
        };

        let plan = evaluate_listening_routes(
            &snapshot,
            &RouteGoal {
                source: SourceGoal::App {
                    app_key: "music".to_string(),
                    app_name: "Amazon Music.exe".to_string(),
                },
                output: OutputGoal::Endpoint {
                    id: dac.id.clone(),
                    name: dac.name.clone(),
                },
                target_sample_rate_hz: Some(48_000),
            },
        );
        // 既定が Voicemeeter でも、実測で CABLE-B へ出ているアプリには VB-CABLE (CABLE-B) が勝つ。
        let rec = plan.recommended.expect("should prefer active CABLE-B");
        assert_eq!(rec.kind, RouteKind::VbCableWasapi);
        assert_eq!(
            rec.input_name.as_deref(),
            Some("CABLE-B Output (VB-Audio Cable B)")
        );
        assert!(rec
            .checklist
            .iter()
            .any(|i| i.code == DiagnosticCode::BusWideProcessingNotice));
    }

    #[test]
    fn unavailable_selected_output_is_flagged_even_when_substituted_or_previously_verified() {
        let removed_dac = render_ep(
            "{0.0.0.00000000}.{dac}",
            "TOPPING USB Audio Device",
            DeviceKind::Physical,
            EndpointState::NotPresent,
            false,
            None,
        );
        let fallback_spk = render_ep(
            "{0.0.0.00000000}.{spk}",
            "Speakers",
            DeviceKind::Physical,
            EndpointState::Active,
            true,
            Some(48_000),
        );
        let cable_out = capture_ep(
            "{0.0.1.00000000}.{cout}",
            "CABLE Output (VB-Audio Virtual Cable)",
            DeviceKind::VirtualCable,
            EndpointState::Active,
            Some(48_000),
        );
        let snapshot = EnvironmentSnapshot {
            collected_at_unix_ms: 1,
            endpoints: vec![removed_dac.clone(), fallback_spk, cable_out],
            sessions: Vec::new(),
            asio_drivers: Vec::new(),
            voicemeeter: VoicemeeterStatus::default(),
            warnings: Vec::new(),
        };

        // 1. 選択出力が抜去済みなら、代替時でも DeviceNotPresent を含み Ok にしない。
        let plan = evaluate_listening_routes(
            &snapshot,
            &RouteGoal {
                source: SourceGoal::SystemBus,
                output: OutputGoal::Endpoint {
                    id: removed_dac.id.clone(),
                    name: removed_dac.name.clone(),
                },
                target_sample_rate_hz: Some(48_000),
            },
        );
        let rec = plan.recommended.expect("fallback physical route");
        assert!(rec
            .checklist
            .iter()
            .any(|i| i.code == DiagnosticCode::DeviceNotPresent));
        assert_ne!(rec.health, HealthStatus::Ok);

        // 2. 動作中評価でも、古い ClearlyQuieter より出力機器の NotPresent が優先される。
        let eval = evaluate_active_route(
            &snapshot,
            &ActiveRouteInput {
                host: "WASAPI".to_string(),
                input_id: None,
                input_name: Some("CABLE Output (VB-Audio Virtual Cable)".to_string()),
                app_input_name: None,
                app_input_key: None,
                output_id: Some(removed_dac.id.clone()),
                output_name: Some(removed_dac.name.clone()),
                running: true,
                muted: false,
                output_gain_zero: false,
                compare_bypassed: false,
                active_vst_count: Some(0),
                input_signal: InputSignalState::Present,
                sample_rate_hz: Some(48_000),
                pass_through_answer: Some(PassThroughAnswer::ClearlyQuieter),
            },
        );
        assert_eq!(eval.segments.last().unwrap().health, HealthStatus::Problem);
        assert!(eval
            .issues
            .iter()
            .any(|i| i.code == DiagnosticCode::BypassedOrNoActiveVst));
    }

    fn session(name: &str, endpoint: &EnvironmentEndpoint, peak: f32) -> ActiveAppSession {
        ActiveAppSession {
            app_key: name.to_lowercase(),
            name: name.to_string(),
            endpoint_id: endpoint.id.clone(),
            endpoint_name: endpoint.name.clone(),
            endpoint_muted: Some(false),
            session_muted: Some(false),
            peak: PeakReading::Measured { peak },
        }
    }

    fn cable_and_dac() -> (EnvironmentEndpoint, EnvironmentEndpoint) {
        (
            render_ep(
                "{0.0.0.00000000}.{cin}",
                "CABLE Input (VB-Audio Virtual Cable)",
                DeviceKind::VirtualCable,
                EndpointState::Active,
                false,
                Some(48_000),
            ),
            render_ep(
                "{0.0.0.00000000}.{dac}",
                "TOPPING USB Audio Device",
                DeviceKind::Physical,
                EndpointState::Active,
                true,
                Some(48_000),
            ),
        )
    }

    fn running_on(input: &str) -> ActiveRouteInput {
        ActiveRouteInput {
            host: "WASAPI".to_string(),
            input_id: None,
            input_name: Some(input.to_string()),
            app_input_name: None,
            app_input_key: None,
            output_id: None,
            output_name: Some("TOPPING USB Audio Device".to_string()),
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

    #[test]
    fn active_source_stays_put_while_other_apps_come_and_go() {
        let (cable, dac) = cable_and_dac();
        let muted = |mut session: ActiveAppSession| {
            session.session_muted = Some(true);
            session
        };
        // 壁紙が先頭に並ぶ観測、曲間、アプリのミュート、別の端点のアプリ、何も見えない観測。
        let observations = [
            vec![
                session("wallpaper64.exe", &dac, 0.4),
                session("Amazon Music.exe", &cable, 0.3),
            ],
            vec![
                session("wallpaper64.exe", &cable, 0.4),
                session("Amazon Music.exe", &cable, 0.0),
            ],
            vec![muted(session("Amazon Music.exe", &cable, 0.3))],
            vec![session("chrome.exe", &dac, 0.4)],
            Vec::new(),
        ];
        let app_input = ActiveRouteInput {
            app_input_name: Some("Amazon Music.exe".to_string()),
            ..running_on("Amazon Music.exe")
        };
        let voicemeeter = ActiveRouteInput {
            host: "ASIO".to_string(),
            ..running_on("Voicemeeter Insert Virtual ASIO")
        };
        let app = ActiveSource::App {
            name: "Amazon Music".to_string(),
        };
        for (active, source, confidence) in [
            (app_input, app, Confidence::Verified),
            (
                running_on("CABLE Output (VB-Audio Virtual Cable)"),
                ActiveSource::SystemAudio,
                Confidence::Verified,
            ),
            (voicemeeter, ActiveSource::SystemAudio, Confidence::Verified),
            (
                running_on("USB Microphone"),
                ActiveSource::Unknown,
                Confidence::Unverified,
            ),
        ] {
            let evaluations: Vec<_> = observations
                .iter()
                .map(|sessions| {
                    let snapshot = EnvironmentSnapshot {
                        endpoints: vec![cable.clone(), dac.clone()],
                        sessions: sessions.clone(),
                        ..Default::default()
                    };
                    evaluate_active_route(&snapshot, &active)
                })
                .collect();
            assert_eq!(evaluations[0].source, source);
            assert_eq!(evaluations[0].segments[0].confidence, confidence);
            for evaluation in &evaluations {
                assert_eq!(evaluation, &evaluations[0], "観測で評価が替わった");
            }
        }
    }

    #[test]
    fn source_is_inferred_until_the_running_input_has_signal() {
        let snapshot = EnvironmentSnapshot::default();
        let running = running_on("CABLE Output (VB-Audio Virtual Cable)");
        let confidence = |active: &ActiveRouteInput| {
            evaluate_active_route(&snapshot, active).segments[0].confidence
        };
        assert_eq!(confidence(&running), Confidence::Verified);
        let silent = ActiveRouteInput {
            input_signal: InputSignalState::Silent,
            ..running.clone()
        };
        assert_eq!(confidence(&silent), Confidence::Inferred);
        let stopped = ActiveRouteInput {
            running: false,
            ..running
        };
        assert_eq!(confidence(&stopped), Confidence::Inferred);
    }

    #[test]
    fn playing_elsewhere_is_a_note_for_a_silent_running_input_only() {
        let (cable, dac) = cable_and_dac();
        let silent = ActiveRouteInput {
            input_signal: InputSignalState::Silent,
            ..running_on("CABLE Output (VB-Audio Virtual Cable)")
        };
        let elsewhere = |active: &ActiveRouteInput, sessions: Vec<ActiveAppSession>| {
            let snapshot = EnvironmentSnapshot {
                endpoints: vec![cable.clone(), dac.clone()],
                sessions,
                ..Default::default()
            };
            evaluate_active_route(&snapshot, active).playing_elsewhere
        };
        let music = session("Amazon Music.exe", &dac, 0.3);
        assert!(elsewhere(&silent, vec![music.clone()]));

        // 壁紙だけ、ミュート済みだけ、今の入力へ流すアプリがあるときは言わない。
        assert!(!elsewhere(
            &silent,
            vec![session("wallpaper64.exe", &dac, 0.4)]
        ));
        let mut muted = music.clone();
        muted.endpoint_muted = Some(true);
        assert!(!elsewhere(&silent, vec![muted]));
        assert!(!elsewhere(
            &silent,
            vec![session("chrome.exe", &cable, 0.3), music.clone()]
        ));

        // 信号があるとき、停止中、アプリの音声を取り込むときも言わない。
        for active in [
            running_on("CABLE Output (VB-Audio Virtual Cable)"),
            ActiveRouteInput {
                running: false,
                ..silent.clone()
            },
            ActiveRouteInput {
                app_input_name: Some("Amazon Music.exe".to_string()),
                ..silent.clone()
            },
        ] {
            assert!(!elsewhere(&active, vec![music.clone()]));
        }
    }

    #[test]
    fn silence_is_a_problem_only_while_something_is_sounding() {
        let (cable, dac) = cable_and_dac();
        let silent = ActiveRouteInput {
            input_signal: InputSignalState::Silent,
            ..running_on("CABLE Output (VB-Audio Virtual Cable)")
        };
        // 待っているだけか、入口の異常か。どちらか一方だけになる。
        let awaiting = |active: &ActiveRouteInput, sessions: Vec<ActiveAppSession>| {
            let snapshot = EnvironmentSnapshot {
                endpoints: vec![cable.clone(), dac.clone()],
                sessions,
                ..Default::default()
            };
            let eval = evaluate_active_route(&snapshot, active);
            let problem = eval
                .issues
                .iter()
                .any(|issue| issue.code == DiagnosticCode::InputSilent);
            assert_eq!(
                problem,
                active.running
                    && active.input_signal == InputSignalState::Silent
                    && !eval.awaiting_playback
            );
            eval.awaiting_playback
        };
        let paused = session("Amazon Music.exe", &cable, 0.0);
        let wallpaper = session("wallpaper64.exe", &cable, 0.4);
        assert!(awaiting(&silent, Vec::new()));
        assert!(awaiting(&silent, vec![paused.clone(), wallpaper]));
        // 入力へ流しているのに届かない（チャンネル違いなど）、別の出力先で鳴っている。
        for endpoint in [&cable, &dac] {
            assert!(!awaiting(
                &silent,
                vec![session("Amazon Music.exe", endpoint, 0.3)]
            ));
        }

        // アプリの音声を取り込むときは、そのアプリだけを見る。
        let app = ActiveRouteInput {
            app_input_name: Some("Amazon Music.exe".to_string()),
            app_input_key: Some("amazon music.exe".to_string()),
            ..silent.clone()
        };
        let other = session("chrome.exe", &dac, 0.3);
        assert!(awaiting(&app, vec![paused, other]));
        let playing = session("Amazon Music.exe", &dac, 0.3);
        assert!(!awaiting(&app, vec![playing.clone()]));
        // 案内どおり原音の出力先をミュートしていても、取り込みの故障を隠さない。
        let mut muted_sink = playing.clone();
        muted_sink.endpoint_muted = Some(true);
        assert!(!awaiting(&app, vec![muted_sink]));
        // 同じ名前の別のアプリは、選んだアプリではない。
        let mut namesake = playing.clone();
        namesake.app_key = "other".to_string();
        assert!(awaiting(&app, vec![namesake]));

        // 測れていないときは、届いているとも、入口の異常とも言わない。
        let unmeasured = ActiveRouteInput {
            input_signal: InputSignalState::Unmeasured,
            ..app
        };
        assert!(awaiting(&unmeasured, vec![playing]));
        let eval = evaluate_active_route(&EnvironmentSnapshot::default(), &unmeasured);
        assert_eq!(eval.segments[0].confidence, Confidence::Inferred);
        assert!(eval.issues.is_empty(), "{:?}", eval.issues);

        // 信号があるとき、停止中は待っていない。
        for active in [
            running_on("CABLE Output (VB-Audio Virtual Cable)"),
            ActiveRouteInput {
                running: false,
                ..silent
            },
        ] {
            assert!(!awaiting(&active, Vec::new()));
        }
    }

    #[test]
    fn sounding_ignores_confirmed_mutes_and_keeps_unknown_ones() {
        let (cable, _) = cable_and_dac();
        let base = session("Amazon Music.exe", &cable, 0.3);
        assert!(is_sounding(&base));
        for (app_muted, endpoint_muted, expected) in [
            (None, None, true),
            (Some(true), Some(false), false),
            (Some(false), Some(true), false),
        ] {
            let session = ActiveAppSession {
                session_muted: app_muted,
                endpoint_muted,
                ..base.clone()
            };
            assert_eq!(is_sounding(&session), expected);
        }
        assert!(!is_sounding(&session("Amazon Music.exe", &cable, 0.001)));
    }

    #[test]
    fn zero_virtual_devices_and_no_spare_sink_falls_back_without_recommending_microphone() {
        let speaker = render_ep(
            "{0.0.0.00000000}.{spk}",
            "Realtek Speakers",
            DeviceKind::Physical,
            EndpointState::Active,
            true,
            Some(48_000),
        );
        let mic = capture_ep(
            "{0.0.1.00000000}.{mic}",
            "USB Microphone",
            DeviceKind::Physical,
            EndpointState::Active,
            Some(48_000),
        );
        let snapshot = EnvironmentSnapshot {
            collected_at_unix_ms: 1,
            endpoints: vec![speaker.clone(), mic],
            sessions: vec![ActiveAppSession {
                app_key: "chrome".to_string(),
                name: "chrome.exe".to_string(),
                endpoint_id: speaker.id.clone(),
                endpoint_name: speaker.name.clone(),
                endpoint_muted: Some(false),
                session_muted: Some(false),
                peak: PeakReading::Measured { peak: 0.4 },
            }],
            asio_drivers: Vec::new(),
            voicemeeter: VoicemeeterStatus::default(),
            warnings: Vec::new(),
        };

        let plan = evaluate_listening_routes(
            &snapshot,
            &RouteGoal {
                source: SourceGoal::App {
                    app_key: "chrome".to_string(),
                    app_name: "chrome.exe".to_string(),
                },
                output: OutputGoal::CurrentActiveOutput,
                target_sample_rate_hz: Some(48_000),
            },
        );
        assert!(plan.recommended.is_none());
        let fb = plan.fallback.expect("must return explicit fallback");
        assert_eq!(fb.code, DiagnosticCode::NoVirtualRouteAvailable);
        assert!(fb.actions.contains(&RecommendedAction::GuideInstallVbCable));
    }

    #[test]
    fn json_enum_struct_variants_use_camel_case_fields() {
        let goal = SourceGoal::App {
            app_key: "k1".to_string(),
            app_name: "app.exe".to_string(),
        };
        let goal_json = serde_json::to_string(&goal).expect("serialize SourceGoal");
        assert!(goal_json.contains("\"appKey\""), "got: {goal_json}");
        assert!(goal_json.contains("\"appName\""), "got: {goal_json}");
        assert!(!goal_json.contains("app_key"));

        let action = RecommendedAction::GuideCheckVoicemeeterPatchInsert {
            channel_pair: Some([7, 8]),
        };
        let action_json = serde_json::to_string(&action).expect("serialize Action");
        assert!(
            action_json.contains("\"channelPair\""),
            "got: {action_json}"
        );
        assert!(!action_json.contains("channel_pair"));

        let rate_action = RecommendedAction::GuideMatchSampleRate {
            device_name: "CABLE Input".to_string(),
            device_hz: 44_100,
            target_hz: 48_000,
        };
        let rate_json = serde_json::to_string(&rate_action).expect("serialize rate action");
        assert!(rate_json.contains("\"deviceName\""), "got: {rate_json}");
        assert!(rate_json.contains("\"deviceHz\""), "got: {rate_json}");
        assert!(rate_json.contains("\"targetHz\""), "got: {rate_json}");
    }
}

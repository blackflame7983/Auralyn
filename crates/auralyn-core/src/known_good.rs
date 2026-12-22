//! 前回正常時スナップショット（Last-Known-Good）の 2 層保存契約と差分診断エンジン。
//!
//! - `last_verified_good`: 通過確認テストで「はっきり小さくなった」を確認した構成（最優先・未確認で降格しない）。
//! - `last_flowing_good`: −40 dBFS 以上の実信号を 60 秒以上継続した構成（`last_verified_good` は絶対に上書きしない）。
//! - 差分診断 `diff_known_good` は異常時に「前回と変わった点」を優先度順で最大 2 件へ絞って返す。

use crate::route_eval::{
    is_sounding, session_feeds_input, source_is_sounding, DiagnosticCode, RecommendedAction,
};
use crate::routing::{
    app_label, is_ambient_app, ActiveAppSession, EndpointDirection, EndpointId, EndpointState,
    EnvironmentEndpoint, EnvironmentSnapshot,
};
use serde::{Deserialize, Serialize};

/// `gpui_known_good.json` のスキーマ版。
pub const KNOWN_GOOD_VERSION: u32 = 1;

/// 異常時に利用者へ提示する差分の最大件数（情報過多を防ぐ）。
pub const MAX_DIFF_ISSUES: usize = 2;

/// 1 回分の正常動作スナップショット（フルパス等の機微情報は含まない）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KnownGoodRecord {
    pub recorded_at_unix_ms: u64,
    pub host: String,
    pub input_id: Option<EndpointId>,
    pub input_name: Option<String>,
    pub output_id: Option<EndpointId>,
    pub output_name: Option<String>,
    /// ASIO の選択チャンネル対（1 始まり、例: `[7, 8]`）。
    pub input_pair: Option<[u16; 2]>,
    pub sample_rate_hz: Option<u32>,
    pub buffer_size: Option<u32>,
    pub default_render_id: Option<EndpointId>,
    pub default_render_name: Option<String>,
    pub active_app_name: Option<String>,
    pub active_app_endpoint_id: Option<EndpointId>,
    pub active_app_endpoint_name: Option<String>,
}

/// 用途別 `gpui_known_good.json` に保存する 2 層＋複数世代ストア。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KnownGoodStore {
    pub version: u32,
    /// 通過確認テストで耳確認まで完了した最新構成。
    pub last_verified_good: Option<KnownGoodRecord>,
    /// 1 つ前の通過確認済み構成（復旧時の予備履歴）。
    pub previous_verified_good: Option<KnownGoodRecord>,
    /// 60 秒以上の実信号継続（−40 dBFS 以上）で確認された構成。
    pub last_flowing_good: Option<KnownGoodRecord>,
}

impl Default for KnownGoodStore {
    fn default() -> Self {
        Self {
            version: KNOWN_GOOD_VERSION,
            last_verified_good: None,
            previous_verified_good: None,
            last_flowing_good: None,
        }
    }
}

impl KnownGoodStore {
    /// 通過確認済みの構成を記録する。直前の確認済み構成は `previous_verified_good` へ退避する。
    pub fn record_verified(&mut self, record: KnownGoodRecord) {
        self.version = KNOWN_GOOD_VERSION;
        if let Some(prev) = self.last_verified_good.take() {
            if prev.host != record.host
                || prev.input_id != record.input_id
                || prev.output_id != record.output_id
                || prev.input_pair != record.input_pair
            {
                self.previous_verified_good = Some(prev);
            }
        }
        self.last_verified_good = Some(record);
    }

    /// 60 秒以上の実信号継続を記録する。`last_verified_good` は絶対に上書き・降格しない。
    pub fn record_flowing(&mut self, record: KnownGoodRecord) {
        self.version = KNOWN_GOOD_VERSION;
        self.last_flowing_good = Some(record);
    }

    /// 差分診断に使う基準記録を返す（`last_verified_good` を優先し、無ければ `last_flowing_good`）。
    pub fn preferred(&self) -> Option<&KnownGoodRecord> {
        self.last_verified_good
            .as_ref()
            .or(self.last_flowing_good.as_ref())
    }
}

/// 前回正常時と現在環境の構造化差分。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KnownGoodDiff {
    pub code: DiagnosticCode,
    /// 対象の機器名やアプリ名。
    pub subject: String,
    pub previous: Option<String>,
    pub current: Option<String>,
    pub recommended_action: RecommendedAction,
}

/// 正常時の記録に残すアプリ。選んだアプリを優先し、無ければ今の入力へ流しているものが1つのときだけ選ぶ。
/// `input_name` は音の集まる機器。アプリから直接取り込むときは `None` で、選んだアプリをそのまま使う。
/// 機器から取り込むときは、選んだアプリでも、今の入力へ流していなければ使わない。
/// 選んだアプリが止まっていて、ほかのアプリが今の入力へ流しているときも、聴いているのは選んだアプリではないので使わない。
pub fn app_to_record<'a>(
    snapshot: &'a EnvironmentSnapshot,
    input_name: Option<&str>,
    selected_key: Option<&str>,
) -> Option<&'a ActiveAppSession> {
    let feeds = |session: &ActiveAppSession| {
        input_name.is_some_and(|input| session_feeds_input(snapshot, input, session))
    };
    let is_selected = |session: &&ActiveAppSession| Some(session.app_key.as_str()) == selected_key;
    let mut candidates = snapshot
        .sessions
        .iter()
        .filter(|session| is_sounding(session) && !is_ambient_app(&session.name) && feeds(session))
        .peekable();
    let selected_plays = snapshot
        .sessions
        .iter()
        .filter(is_selected)
        .any(is_sounding);
    if let Some(selected) = snapshot
        .sessions
        .iter()
        .filter(is_selected)
        .filter(|session| input_name.is_none() || feeds(session))
        .filter(|_| selected_plays || candidates.peek().is_none())
        .max_by_key(|session| is_sounding(session))
    {
        return Some(selected);
    }
    let first = candidates.next()?;
    candidates
        .all(|session| session.app_key == first.app_key)
        .then_some(first)
}

/// 前回正常時の記録と現在の `EnvironmentSnapshot` を比較し、優先度順で最大 2 件の差分を返す。
/// `app_key` は、アプリの音声を取り込んでいるときのそのアプリ。無音の原因を、接続マップと同じ相手で判断する。
pub fn diff_known_good(
    record: &KnownGoodRecord,
    snapshot: &EnvironmentSnapshot,
    input_silent: bool,
    app_key: Option<&str>,
) -> Vec<KnownGoodDiff> {
    let mut ranked: Vec<(u8, KnownGoodDiff)> = Vec::new();
    let is_asio = record.host.eq_ignore_ascii_case("asio");

    if !is_asio {
        // 1. 出力機器の状態変化（USB 抜去・端子抜け・無効化）
        if let Some(diff) = check_saved_endpoint_state(
            snapshot,
            record.output_id.as_ref(),
            record.output_name.as_deref(),
            EndpointDirection::Render,
        ) {
            ranked.push(diff);
        }
        // 2. 入力機器の状態変化
        if let Some(diff) = check_saved_endpoint_state(
            snapshot,
            record.input_id.as_ref(),
            record.input_name.as_deref(),
            EndpointDirection::Capture,
        ) {
            ranked.push(diff);
        }
        // 3. 入力機器の共有モード周波数不一致
        if let Some(saved_hz) = record.sample_rate_hz {
            if let Some(ep) = find_endpoint(
                snapshot,
                record.input_id.as_ref(),
                record.input_name.as_deref(),
                EndpointDirection::Capture,
            ) {
                if let Some(cur_hz) = ep.mix_format_sample_rate_hz {
                    if cur_hz != saved_hz {
                        ranked.push((
                            80,
                            KnownGoodDiff {
                                code: DiagnosticCode::SampleRateMismatch,
                                subject: ep.name.clone(),
                                previous: Some(saved_hz.to_string()),
                                current: Some(cur_hz.to_string()),
                                recommended_action: RecommendedAction::GuideMatchSampleRate {
                                    device_name: ep.name.clone(),
                                    device_hz: cur_hz,
                                    target_hz: saved_hz,
                                },
                            },
                        ));
                    }
                }
            }
        }
    } else if !snapshot.voicemeeter.running
        && record
            .input_name
            .as_deref()
            .is_some_and(|n| n.to_lowercase().contains("voicemeeter"))
    {
        ranked.push((
            92,
            KnownGoodDiff {
                code: DiagnosticCode::VoicemeeterNotRunning,
                subject: record
                    .input_name
                    .clone()
                    .unwrap_or_else(|| "Voicemeeter".to_string()),
                previous: Some("起動中".to_string()),
                current: Some("未起動".to_string()),
                recommended_action: RecommendedAction::GuideStartVoicemeeter,
            },
        ));
    }

    // 4. Windows 既定再生デバイスの変化
    if let Some(prev_def_id) = &record.default_render_id {
        if let Some(cur_def) = snapshot.endpoints.iter().find(|ep| {
            ep.direction == EndpointDirection::Render
                && ep.state == EndpointState::Active
                && ep.is_default
        }) {
            if cur_def.id != *prev_def_id {
                ranked.push((
                    70,
                    KnownGoodDiff {
                        code: DiagnosticCode::DefaultOutputChanged,
                        subject: "Windows Default Output".to_string(),
                        previous: record.default_render_name.clone(),
                        current: Some(cur_def.name.clone()),
                        recommended_action: RecommendedAction::OpenAdvancedConnect,
                    },
                ));
            }
        }
    }

    // 5. 再生アプリの出力先変化（保存済みの記録に壁紙が残っていることがあるので、壁紙は比べない）
    if let (Some(app_name), Some(prev_ep_id)) = (
        record
            .active_app_name
            .as_ref()
            .filter(|name| !is_ambient_app(name)),
        &record.active_app_endpoint_id,
    ) {
        let sessions = || {
            snapshot
                .sessions
                .iter()
                .filter(|s| s.name.eq_ignore_ascii_case(app_name))
        };
        let moved = !sessions().any(|s| s.endpoint_id == *prev_ep_id);
        if let Some(cur_session) = sessions().next().filter(|_| moved) {
            let target = record
                .active_app_endpoint_name
                .clone()
                .unwrap_or_else(|| cur_session.endpoint_name.clone());
            ranked.push((
                65,
                KnownGoodDiff {
                    code: DiagnosticCode::AppOutputNeedsRouting,
                    subject: app_label(&cur_session.name).to_string(),
                    previous: record.active_app_endpoint_name.clone(),
                    current: Some(cur_session.endpoint_name.clone()),
                    recommended_action: RecommendedAction::GuideRouteAppOutput {
                        target_endpoint: target,
                    },
                },
            ));
        }
    }

    // 6. 入力無音継続（他の原因が無いとき、または 2 件枠に余裕があるときに提示）。曲を止めているだけなら出さない
    if input_silent && source_is_sounding(snapshot, app_key) {
        ranked.push((
            50,
            KnownGoodDiff {
                code: DiagnosticCode::InputSilent,
                subject: record
                    .input_name
                    .clone()
                    .unwrap_or_else(|| "Input".to_string()),
                previous: None,
                current: None,
                recommended_action: if is_asio {
                    RecommendedAction::RunChannelProbe
                } else {
                    RecommendedAction::OpenAdvancedConnect
                },
            },
        ));
    }

    ranked.sort_by_key(|(priority, _)| std::cmp::Reverse(*priority));
    ranked
        .into_iter()
        .map(|(_, diff)| diff)
        .take(MAX_DIFF_ISSUES)
        .collect()
}

fn find_endpoint<'a>(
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

fn check_saved_endpoint_state(
    snapshot: &EnvironmentSnapshot,
    id: Option<&EndpointId>,
    name: Option<&str>,
    direction: EndpointDirection,
) -> Option<(u8, KnownGoodDiff)> {
    if id.is_none() && name.is_none() {
        return None;
    }
    let Some(ep) = find_endpoint(snapshot, id, name, direction) else {
        // スナップショットから消えている場合は USB 抜去相当として案内する。
        return Some((
            100,
            KnownGoodDiff {
                code: DiagnosticCode::DeviceNotPresent,
                subject: name.unwrap_or("Audio Device").to_string(),
                previous: name.map(str::to_string),
                current: None,
                recommended_action: RecommendedAction::RescanDevices,
            },
        ));
    };
    let (priority, code) = match ep.state {
        EndpointState::Active => return None,
        EndpointState::NotPresent | EndpointState::Unknown => {
            (100, DiagnosticCode::DeviceNotPresent)
        }
        EndpointState::Unplugged => (95, DiagnosticCode::DeviceUnplugged),
        EndpointState::Disabled => (90, DiagnosticCode::DeviceDisabled),
    };
    Some((
        priority,
        KnownGoodDiff {
            code,
            subject: ep.name.clone(),
            previous: Some(ep.name.clone()),
            current: None,
            recommended_action: RecommendedAction::RescanDevices,
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::routing::{ActiveAppSession, DeviceKind, PeakReading, VoicemeeterStatus};

    fn sample_record() -> KnownGoodRecord {
        KnownGoodRecord {
            recorded_at_unix_ms: 1_000,
            host: "WASAPI".to_string(),
            input_id: Some(EndpointId::from_raw_mmdevice_id("{0.0.1}.{cout}")),
            input_name: Some("CABLE Output (VB-Audio Virtual Cable)".to_string()),
            output_id: Some(EndpointId::from_raw_mmdevice_id("{0.0.0}.{dac}")),
            output_name: Some("TOPPING USB Audio Device".to_string()),
            input_pair: None,
            sample_rate_hz: Some(48_000),
            buffer_size: Some(256),
            default_render_id: Some(EndpointId::from_raw_mmdevice_id("{0.0.0}.{cin}")),
            default_render_name: Some("CABLE Input (VB-Audio Virtual Cable)".to_string()),
            active_app_name: Some("Amazon Music.exe".to_string()),
            active_app_endpoint_id: Some(EndpointId::from_raw_mmdevice_id("{0.0.0}.{cin}")),
            active_app_endpoint_name: Some("CABLE Input (VB-Audio Virtual Cable)".to_string()),
        }
    }

    #[test]
    fn flowing_record_never_overwrites_or_downgrades_verified_good() {
        let mut store = KnownGoodStore::default();
        let verified = sample_record();
        store.record_verified(verified.clone());
        assert_eq!(store.preferred(), Some(&verified));

        let mut flowing = sample_record();
        flowing.recorded_at_unix_ms = 2_000;
        flowing.output_name = Some("Other Device".to_string());
        store.record_flowing(flowing.clone());

        // last_verified_good は維持され、preferred() も verified を返す。
        assert_eq!(store.last_verified_good, Some(verified.clone()));
        assert_eq!(store.last_flowing_good, Some(flowing));
        assert_eq!(store.preferred(), Some(&verified));

        // 別の verified を記録すると前世代が previous_verified_good へ退避される。
        let mut verified2 = sample_record();
        verified2.recorded_at_unix_ms = 3_000;
        verified2.output_id = Some(EndpointId::from_raw_mmdevice_id("{0.0.0}.{dac2}"));
        store.record_verified(verified2.clone());
        assert_eq!(store.last_verified_good, Some(verified2));
        assert_eq!(store.previous_verified_good, Some(verified));
    }

    #[test]
    fn diff_detects_usb_not_present_default_change_rate_mismatch_and_caps_to_two() {
        let record = sample_record();
        let snapshot = EnvironmentSnapshot {
            collected_at_unix_ms: 5_000,
            endpoints: vec![
                EnvironmentEndpoint {
                    id: EndpointId::from_raw_mmdevice_id("{0.0.0}.{dac}"),
                    name: "TOPPING USB Audio Device".to_string(),
                    direction: EndpointDirection::Render,
                    state: EndpointState::NotPresent,
                    kind: DeviceKind::Physical,
                    mix_format_sample_rate_hz: None,
                    is_default: false,
                    is_default_communications: false,
                    endpoint_muted: None,
                    peak: PeakReading::Unverified,
                },
                EnvironmentEndpoint {
                    id: EndpointId::from_raw_mmdevice_id("{0.0.1}.{cout}"),
                    name: "CABLE Output (VB-Audio Virtual Cable)".to_string(),
                    direction: EndpointDirection::Capture,
                    state: EndpointState::Active,
                    kind: DeviceKind::VirtualCable,
                    mix_format_sample_rate_hz: Some(44_100),
                    is_default: false,
                    is_default_communications: false,
                    endpoint_muted: Some(false),
                    peak: PeakReading::Unverified,
                },
                EnvironmentEndpoint {
                    id: EndpointId::from_raw_mmdevice_id("{0.0.0}.{spk}"),
                    name: "Realtek Speakers".to_string(),
                    direction: EndpointDirection::Render,
                    state: EndpointState::Active,
                    kind: DeviceKind::Physical,
                    mix_format_sample_rate_hz: Some(48_000),
                    is_default: true,
                    is_default_communications: false,
                    endpoint_muted: Some(false),
                    peak: PeakReading::Unverified,
                },
            ],
            sessions: vec![ActiveAppSession {
                app_key: "amz".to_string(),
                name: "Amazon Music.exe".to_string(),
                endpoint_id: EndpointId::from_raw_mmdevice_id("{0.0.0}.{spk}"),
                endpoint_name: "Realtek Speakers".to_string(),
                endpoint_muted: Some(false),
                session_muted: Some(false),
                peak: PeakReading::Measured { peak: 0.3 },
            }],
            asio_drivers: Vec::new(),
            voicemeeter: VoicemeeterStatus::default(),
            warnings: Vec::new(),
        };

        let diffs = diff_known_good(&record, &snapshot, true, None);
        // 最大 2 件へ絞られ、最優先の USB 抜去 + 周波数不一致が上位に来る。
        assert_eq!(diffs.len(), 2);
        assert_eq!(diffs[0].code, DiagnosticCode::DeviceNotPresent);
        assert_eq!(diffs[1].code, DiagnosticCode::SampleRateMismatch);
    }

    #[test]
    fn diff_detects_app_output_change_and_input_silent_when_devices_are_active() {
        let record = sample_record();
        let snapshot = EnvironmentSnapshot {
            collected_at_unix_ms: 6_000,
            endpoints: vec![
                EnvironmentEndpoint {
                    id: EndpointId::from_raw_mmdevice_id("{0.0.0}.{dac}"),
                    name: "TOPPING USB Audio Device".to_string(),
                    direction: EndpointDirection::Render,
                    state: EndpointState::Active,
                    kind: DeviceKind::Physical,
                    mix_format_sample_rate_hz: Some(48_000),
                    is_default: false,
                    is_default_communications: false,
                    endpoint_muted: Some(false),
                    peak: PeakReading::Unverified,
                },
                EnvironmentEndpoint {
                    id: EndpointId::from_raw_mmdevice_id("{0.0.1}.{cout}"),
                    name: "CABLE Output (VB-Audio Virtual Cable)".to_string(),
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
                    id: EndpointId::from_raw_mmdevice_id("{0.0.0}.{cin}"),
                    name: "CABLE Input (VB-Audio Virtual Cable)".to_string(),
                    direction: EndpointDirection::Render,
                    state: EndpointState::Active,
                    kind: DeviceKind::VirtualCable,
                    mix_format_sample_rate_hz: Some(48_000),
                    is_default: true,
                    is_default_communications: false,
                    endpoint_muted: Some(false),
                    peak: PeakReading::Unverified,
                },
            ],
            sessions: vec![ActiveAppSession {
                app_key: "amz".to_string(),
                name: "Amazon Music.exe".to_string(),
                endpoint_id: EndpointId::from_raw_mmdevice_id("{0.0.0}.{dac}"),
                endpoint_name: "TOPPING USB Audio Device".to_string(),
                endpoint_muted: Some(false),
                session_muted: Some(false),
                peak: PeakReading::Measured { peak: 0.35 },
            }],
            asio_drivers: Vec::new(),
            voicemeeter: VoicemeeterStatus::default(),
            warnings: Vec::new(),
        };

        let diffs = diff_known_good(&record, &snapshot, true, None);
        assert_eq!(diffs.len(), 2);
        assert_eq!(diffs[0].code, DiagnosticCode::AppOutputNeedsRouting);
        assert_eq!(diffs[1].code, DiagnosticCode::InputSilent);
    }

    fn session(name: &str, endpoint: &str, peak: f32) -> ActiveAppSession {
        ActiveAppSession {
            app_key: name.to_lowercase(),
            name: name.to_string(),
            endpoint_id: EndpointId::from_raw_mmdevice_id(endpoint),
            endpoint_name: endpoint.to_string(),
            endpoint_muted: Some(false),
            session_muted: Some(false),
            peak: PeakReading::Measured { peak },
        }
    }

    fn with_sessions(sessions: Vec<ActiveAppSession>) -> EnvironmentSnapshot {
        EnvironmentSnapshot {
            sessions,
            ..Default::default()
        }
    }

    #[test]
    fn only_an_unambiguous_listening_app_is_recorded() {
        const INPUT: Option<&str> = Some("CABLE Output");
        let recorded = |sessions: Vec<ActiveAppSession>, selected: Option<&str>| {
            app_to_record(&with_sessions(sessions), INPUT, selected).map(|s| s.name.clone())
        };
        let music = || session("Amazon Music.exe", "CABLE Input", 0.3);
        let wallpaper = || session("wallpaper64.exe", "CABLE Input", 0.4);
        let chrome = || session("chrome.exe", "CABLE Input", 0.3);

        assert_eq!(
            recorded(vec![wallpaper(), music()], None).as_deref(),
            Some("Amazon Music.exe")
        );
        assert_eq!(recorded(vec![wallpaper()], None), None);
        assert_eq!(recorded(vec![chrome(), music()], None), None);
        // 今の入力へ流していないアプリと、鳴っていないアプリは記録しない。
        assert_eq!(
            recorded(vec![session("chrome.exe", "Speakers", 0.3)], None),
            None
        );
        assert_eq!(
            recorded(vec![session("chrome.exe", "CABLE Input", 0.0)], None),
            None
        );
        // 選んだアプリは曲間でも記録し、今の入力へ流している出力先を残す。
        let sessions = with_sessions(vec![
            chrome(),
            session("Amazon Music.exe", "Speakers", 0.3),
            session("Amazon Music.exe", "CABLE Input", 0.0),
        ]);
        let selected = app_to_record(&sessions, INPUT, Some("amazon music.exe")).unwrap();
        assert_eq!(selected.name, "Amazon Music.exe");
        assert_eq!(selected.endpoint_name, "CABLE Input");
        // 選んだアプリでも、今の入力へ流していなければ、流しているアプリを記録する。
        let away = vec![session("chrome.exe", "Speakers", 0.3), music()];
        assert_eq!(
            recorded(away.clone(), Some("chrome.exe")).as_deref(),
            Some("Amazon Music.exe")
        );
        // アプリから直接取り込むときは、出力先によらない。
        let direct = with_sessions(away);
        let selected = app_to_record(&direct, None, Some("chrome.exe")).unwrap();
        assert_eq!(selected.endpoint_name, "Speakers");
        // 選んだアプリを止めて別のアプリを聴いているときは、流しているほうを記録する。
        let paused = || session("Amazon Music.exe", "CABLE Input", 0.0);
        let selected = Some("amazon music.exe");
        assert_eq!(
            recorded(vec![paused(), chrome()], selected).as_deref(),
            Some("chrome.exe")
        );
        for quiet in [vec![paused()], vec![paused(), wallpaper()]] {
            assert_eq!(
                recorded(quiet, selected).as_deref(),
                Some("Amazon Music.exe")
            );
        }
    }

    #[test]
    fn input_silence_is_reported_only_when_the_captured_app_is_sounding() {
        let silent = |sessions: Vec<ActiveAppSession>, app_key: Option<&str>| {
            // 機器の差分が 2 件の枠を埋めると、無音の差分が隠れる。
            let record = KnownGoodRecord {
                input_id: None,
                input_name: None,
                output_id: None,
                output_name: None,
                active_app_name: None,
                ..sample_record()
            };
            diff_known_good(&record, &with_sessions(sessions), true, app_key)
                .iter()
                .any(|diff| diff.code == DiagnosticCode::InputSilent)
        };
        let paused = session("Amazon Music.exe", "Speakers", 0.0);
        let chrome = session("chrome.exe", "Speakers", 0.3);
        let sessions = vec![paused, chrome];
        assert!(!silent(sessions.clone(), Some("amazon music.exe")));
        assert!(silent(sessions.clone(), Some("chrome.exe")));
        assert!(silent(sessions, None));
    }

    #[test]
    fn app_diff_skips_wallpaper_records_and_apps_still_on_the_recorded_output() {
        let app_diffs = |app: &str, sessions: Vec<ActiveAppSession>| {
            // 機器の差分が 2 件の枠を埋めると、アプリの差分が無いのか隠れたのか分からない。
            let record = KnownGoodRecord {
                active_app_name: Some(app.to_string()),
                input_id: None,
                input_name: None,
                output_id: None,
                output_name: None,
                ..sample_record()
            };
            diff_known_good(&record, &with_sessions(sessions), false, None)
                .into_iter()
                .filter(|diff| diff.code == DiagnosticCode::AppOutputNeedsRouting)
                .map(|diff| diff.subject)
                .collect::<Vec<_>>()
        };
        let away = |name: &str| session(name, "{0.0.0}.{spk}", 0.3);
        let there = |name: &str| session(name, "{0.0.0}.{cin}", 0.3);
        assert_eq!(
            app_diffs("Amazon Music.exe", vec![away("Amazon Music.exe")]),
            ["Amazon Music"]
        );
        assert!(app_diffs("wallpaper64.exe", vec![away("wallpaper64.exe")]).is_empty());
        assert!(app_diffs(
            "Amazon Music.exe",
            vec![away("Amazon Music.exe"), there("Amazon Music.exe")]
        )
        .is_empty());
    }
}

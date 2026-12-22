//! 読み取り専用の Windows オーディオ環境観測（非同期 MTA ワーカー＋短 TTL キャッシュ）。
//!
//! - 既存の `process_capture::candidates()` の Windows Build 20348+ 録音ゲートを通らない。
//! - 呼び出し元スレッドを `join()` で待たせず、`begin` / `poll` で非同期に取得する。
//! - 1 つの端点の COM 呼び出しが失敗しても列挙全体を失敗させない。
//! - `DEVICE_STATE_ACTIVE` 以外の端点には `Activate()` を一切呼ばない。
//! - 実行ファイルのフルパスは一切外部へ出さない（ファイル名と SHA-256 `app_key` のみ）。

use auralyn_core::route_eval::is_muted;
use auralyn_core::routing::{
    classify_device_kind, detect_voicemeeter_edition, is_asio_driver_voicemeeter,
    sanitize_external_label, sanitized_app_display_name, should_activate_endpoint,
    ActiveAppSession, EndpointDirection, EndpointId, EndpointState, EnvironmentEndpoint,
    EnvironmentSnapshot, PeakReading, VoicemeeterStatus,
};
use std::collections::BTreeMap;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// 既定の環境スナップショットキャッシュ有効期間。
pub const DEFAULT_CACHE_TTL: Duration = Duration::from_secs(2);

/// Windows `DEVICE_STATE_*` の生ビット値（定数）。
const RAW_DEVICE_STATE_ACTIVE: u32 = 0x0000_0001;
const RAW_DEVICE_STATE_DISABLED: u32 = 0x0000_0002;
const RAW_DEVICE_STATE_NOTPRESENT: u32 = 0x0000_0004;
const RAW_DEVICE_STATE_UNPLUGGED: u32 = 0x0000_0008;

/// `IMMDevice::GetState()` の生値を共有 `EndpointState` へ変換する純粋関数。
pub fn endpoint_state_from_raw(raw: u32) -> EndpointState {
    match raw {
        RAW_DEVICE_STATE_ACTIVE => EndpointState::Active,
        RAW_DEVICE_STATE_UNPLUGGED => EndpointState::Unplugged,
        RAW_DEVICE_STATE_NOTPRESENT => EndpointState::NotPresent,
        RAW_DEVICE_STATE_DISABLED => EndpointState::Disabled,
        _ => EndpointState::Unknown,
    }
}

/// ピーク値の複数サンプルから最大値を求める純粋関数（`NaN`・無限大・負値を除外）。
pub fn combine_peak_samples(samples: impl IntoIterator<Item = Option<f32>>) -> PeakReading {
    let mut best: Option<f32> = None;
    for sample in samples.into_iter().flatten() {
        if !sample.is_finite() || sample < 0.0 {
            continue;
        }
        let clamped = sample.min(1.0);
        best = Some(best.map_or(clamped, |cur| cur.max(clamped)));
    }
    match best {
        Some(peak) => PeakReading::Measured { peak },
        None => PeakReading::Unverified,
    }
}

/// 端点の方向と共有セッション有無を考慮し、ゼロピークを無音確定として扱えるか判定する純粋関数。
/// - 未オープン Capture 端点や排他（ASIO/WASAPI Exclusive）出力では `IAudioMeterInformation` が常に `0.0` を返す。
/// - 実信号（`peak > 0.0`）が観測された場合は常に `Measured`。
/// - `peak == 0.0` は「共有セッションが開いている Render 端点」だけ `Measured { peak: 0.0 }` とし、それ以外は `Unverified` に留める。
pub fn finalize_endpoint_peak(
    direction: EndpointDirection,
    has_active_shared_session: bool,
    reading: PeakReading,
) -> PeakReading {
    match reading {
        PeakReading::Measured { peak } if peak > 0.0 => PeakReading::Measured { peak },
        PeakReading::Measured { .. } => {
            if direction == EndpointDirection::Render && has_active_shared_session {
                PeakReading::Measured { peak: 0.0 }
            } else {
                PeakReading::Unverified
            }
        }
        PeakReading::Unverified => PeakReading::Unverified,
    }
}

/// 複数セッションのミュート状態を保守的に統合する純粋関数。
/// - 1 つでも明示的に解除（`Some(false)`）なら `Some(false)`（音が出得る）。
/// - 全件が確認済みかつミュート（`Some(true)`）なら `Some(true)`。
/// - 確認不能（`None`）が混ざる場合は `None`（未確認）を保つ。
pub fn merge_mute_states(a: Option<bool>, b: Option<bool>) -> Option<bool> {
    match (a, b) {
        (Some(false), _) | (_, Some(false)) => Some(false),
        (Some(true), Some(true)) => Some(true),
        _ => None,
    }
}

/// 同一アプリ・同一エンドポイントに複数セッションがあるときに最大ピークで統合する純粋関数。
/// ミュートと確かめられたセッションのピークは聴こえないので、ほかのセッションがあれば数えない。
pub fn aggregate_sessions(raw_sessions: Vec<ActiveAppSession>) -> Vec<ActiveAppSession> {
    let mut merged: BTreeMap<(String, String), ActiveAppSession> = BTreeMap::new();
    for session in raw_sessions {
        let endpoint_key = session
            .endpoint_id
            .as_raw_mmdevice_id()
            .unwrap_or(&session.endpoint_name)
            .to_ascii_lowercase();
        let key = (session.app_key.clone(), endpoint_key);
        match merged.get_mut(&key) {
            Some(existing) => {
                existing.peak = match (is_muted(existing), is_muted(&session)) {
                    (true, false) => session.peak,
                    (false, true) => existing.peak,
                    _ => merge_peak_readings(existing.peak, session.peak),
                };
                existing.endpoint_muted =
                    merge_mute_states(existing.endpoint_muted, session.endpoint_muted);
                existing.session_muted =
                    merge_mute_states(existing.session_muted, session.session_muted);
            }
            None => {
                merged.insert(key, session);
            }
        }
    }
    merged.into_values().collect()
}

fn merge_peak_readings(a: PeakReading, b: PeakReading) -> PeakReading {
    match (a, b) {
        (PeakReading::Measured { peak: pa }, PeakReading::Measured { peak: pb }) => {
            PeakReading::Measured { peak: pa.max(pb) }
        }
        (PeakReading::Measured { peak }, PeakReading::Unverified)
        | (PeakReading::Unverified, PeakReading::Measured { peak }) => {
            PeakReading::Measured { peak }
        }
        (PeakReading::Unverified, PeakReading::Unverified) => PeakReading::Unverified,
    }
}

/// 非同期環境観測のポーリング結果。
#[derive(Debug, Clone, PartialEq)]
pub enum DiagPoll {
    /// まだ専用 MTA ワーカーで収集中。
    Pending,
    /// 最新またはキャッシュ有効期間内のスナップショットが利用可能。
    Ready(EnvironmentSnapshot),
}

/// UI スレッドをブロックせずに環境スナップショットを取得・キャッシュする非同期ワーカー。
pub struct EnvironmentDiagWorker {
    ttl: Duration,
    cached: Option<(Instant, EnvironmentSnapshot)>,
    pending: Option<Receiver<(Instant, EnvironmentSnapshot)>>,
    collector: fn() -> EnvironmentSnapshot,
}

impl Default for EnvironmentDiagWorker {
    fn default() -> Self {
        Self::new()
    }
}

impl EnvironmentDiagWorker {
    /// 既定 TTL（2 秒）で非同期ワーカーを作る。
    pub fn new() -> Self {
        Self::with_ttl(DEFAULT_CACHE_TTL)
    }

    /// 任意のキャッシュ TTL で非同期ワーカーを作る。
    pub fn with_ttl(ttl: Duration) -> Self {
        Self {
            ttl,
            cached: None,
            pending: None,
            collector: collect_environment_snapshot,
        }
    }

    #[cfg(test)]
    fn with_collector(ttl: Duration, collector: fn() -> EnvironmentSnapshot) -> Self {
        Self {
            ttl,
            cached: None,
            pending: None,
            collector,
        }
    }

    /// 進行中ワーカーの完了だけを取り込む（キャッシュ期限はここでは評価しない）。
    fn drain_pending(&mut self) -> Option<DiagPoll> {
        let rx = self.pending.as_ref()?;
        match rx.try_recv() {
            Ok((finished_at, snapshot)) => {
                self.pending = None;
                self.cached = Some((finished_at, snapshot.clone()));
                Some(DiagPoll::Ready(snapshot))
            }
            Err(TryRecvError::Empty) => Some(DiagPoll::Pending),
            Err(TryRecvError::Disconnected) => {
                self.pending = None;
                let mut fallback = self
                    .cached
                    .as_ref()
                    .map(|(_, s)| s.clone())
                    .unwrap_or_default();
                fallback
                    .warnings
                    .push("環境観測ワーカーが応答前に終了しました".to_string());
                Some(DiagPoll::Ready(fallback))
            }
        }
    }

    /// 観測を開始する。キャッシュが TTL 内（かつ `force_refresh == false`）なら即座に `Ready` を返す。
    pub fn begin(&mut self, force_refresh: bool) -> DiagPoll {
        // 進行中のワーカーがあればまず回収する（完了直後なら TTL 内であればそのまま返す）。
        if let Some(state) = self.drain_pending() {
            match state {
                DiagPoll::Pending => return DiagPoll::Pending,
                DiagPoll::Ready(snapshot) => {
                    if !force_refresh && self.is_cache_fresh() {
                        return DiagPoll::Ready(snapshot);
                    }
                }
            }
        }
        if !force_refresh && self.is_cache_fresh() {
            if let Some((_, snapshot)) = &self.cached {
                return DiagPoll::Ready(snapshot.clone());
            }
        }
        let collector = self.collector;
        let (tx, rx) = mpsc::channel();
        let spawn = std::thread::Builder::new()
            .name("auralyn-env-diag".to_string())
            .spawn(move || {
                let snapshot = collector();
                let finished_at = Instant::now();
                let _ = tx.send((finished_at, snapshot));
            });
        match spawn {
            Ok(_) => {
                self.pending = Some(rx);
                DiagPoll::Pending
            }
            Err(err) => {
                let mut fallback = self
                    .cached
                    .as_ref()
                    .map(|(_, s)| s.clone())
                    .unwrap_or_default();
                fallback
                    .warnings
                    .push(format!("環境観測スレッドを起動できませんでした: {err}"));
                DiagPoll::Ready(fallback)
            }
        }
    }

    /// 進行中の観測結果をノンブロッキングで確認する。完了していなければ `Pending`。
    pub fn poll(&mut self) -> DiagPoll {
        if let Some(state) = self.drain_pending() {
            return state;
        }
        match &self.cached {
            Some((_, snapshot)) => DiagPoll::Ready(snapshot.clone()),
            None => DiagPoll::Pending,
        }
    }

    fn is_cache_fresh(&self) -> bool {
        !self.ttl.is_zero()
            && self
                .cached
                .as_ref()
                .is_some_and(|(collected_at, _)| collected_at.elapsed() < self.ttl)
    }

    /// 最新のキャッシュ済みスナップショットを返す（未取得なら `None`）。
    pub fn latest_cached(&self) -> Option<&EnvironmentSnapshot> {
        self.cached.as_ref().map(|(_, s)| s)
    }
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis().min(u128::from(u64::MAX)) as u64)
        .unwrap_or(0)
}

/// 現在のオーディオ環境を読み取り専用で収集する（専用スレッド内からの呼び出しを推奨）。
#[cfg(windows)]
pub fn collect_environment_snapshot() -> EnvironmentSnapshot {
    windows_impl::collect()
}

#[cfg(not(windows))]
pub fn collect_environment_snapshot() -> EnvironmentSnapshot {
    EnvironmentSnapshot {
        collected_at_unix_ms: now_unix_ms(),
        warnings: vec!["環境観測は Windows でのみ利用できます".to_string()],
        ..EnvironmentSnapshot::default()
    }
}

#[cfg(windows)]
mod windows_impl {
    use super::*;
    use sha2::{Digest, Sha256};
    use std::collections::{BTreeSet, HashMap};
    use std::mem::size_of;
    use std::thread;
    use windows::core::{Interface, PWSTR};
    use windows::Win32::Devices::FunctionDiscovery::{
        PKEY_Device_DeviceDesc, PKEY_Device_FriendlyName,
    };
    use windows::Win32::Foundation::{CloseHandle, HANDLE, PROPERTYKEY};
    use windows::Win32::Media::Audio::Endpoints::{IAudioEndpointVolume, IAudioMeterInformation};
    use windows::Win32::Media::Audio::{
        eCapture, eCommunications, eConsole, eRender, AudioSessionStateActive, EDataFlow,
        IAudioClient, IAudioSessionControl2, IAudioSessionManager2, IMMDevice, IMMDeviceEnumerator,
        ISimpleAudioVolume, MMDeviceEnumerator, DEVICE_STATE, DEVICE_STATEMASK_ALL,
    };
    use windows::Win32::System::Com::StructuredStorage::{
        PropVariantClear, PropVariantToStringAlloc, PROPVARIANT,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
        COINIT_MULTITHREADED, STGM,
    };
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
    use winreg::enums::HKEY_LOCAL_MACHINE;
    use winreg::RegKey;

    /// ピークの短窓サンプリング回数と間隔（計 100ms 窓で 3 サンプル）。
    const PEAK_SAMPLES: usize = 3;
    const PEAK_SAMPLE_GAP: Duration = Duration::from_millis(50);

    struct MtaGuard;

    impl MtaGuard {
        fn enter() -> Result<Self, String> {
            // SAFETY: このスレッドで MTA を初期化する。成功時（S_OK / S_FALSE）のみ対応する CoUninitialize を呼ぶ。
            let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            if hr.is_ok() {
                Ok(Self)
            } else {
                Err(format!(
                    "COM MTA の初期化に失敗しました: 0x{:08x}",
                    hr.0 as u32
                ))
            }
        }
    }

    impl Drop for MtaGuard {
        fn drop(&mut self) {
            // SAFETY: 同一スレッドで成功した CoInitializeEx に対して一度だけ CoUninitialize を呼ぶ。
            unsafe { CoUninitialize() };
        }
    }

    struct OwnedHandle(HANDLE);
    impl Drop for OwnedHandle {
        fn drop(&mut self) {
            // SAFETY: 取得に成功したカーネルハンドルを Drop 時に一度だけ閉じる。
            let _ = unsafe { CloseHandle(self.0) };
        }
    }

    pub(super) fn collect() -> EnvironmentSnapshot {
        let collected_at_unix_ms = now_unix_ms();
        let mut warnings = Vec::new();
        let asio_drivers = enumerate_asio_drivers();
        let process_table = snapshot_processes();
        let (vm_running, edition_hint) =
            detect_voicemeeter_edition(process_table.names.values().map(String::as_str));

        let _mta = match MtaGuard::enter() {
            Ok(guard) => guard,
            Err(msg) => {
                warnings.push(msg);
                let installed_driver = asio_drivers.iter().any(|d| is_asio_driver_voicemeeter(d));
                return EnvironmentSnapshot {
                    collected_at_unix_ms,
                    endpoints: Vec::new(),
                    sessions: Vec::new(),
                    asio_drivers,
                    voicemeeter: VoicemeeterStatus {
                        installed_driver,
                        running: vm_running,
                        edition_hint,
                    },
                    warnings,
                };
            }
        };

        let enumerator: IMMDeviceEnumerator = match
            // SAFETY: MTA 初期化済みのスレッド上で標準 MMDeviceEnumerator を生成する。
            unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
        {
            Ok(e) => e,
            Err(err) => {
                warnings.push(format!(
                    "Windows オーディオ列挙を初期化できませんでした: {err}"
                ));
                let installed_driver = asio_drivers.iter().any(|d| is_asio_driver_voicemeeter(d));
                return EnvironmentSnapshot {
                    collected_at_unix_ms,
                    endpoints: Vec::new(),
                    sessions: Vec::new(),
                    asio_drivers,
                    voicemeeter: VoicemeeterStatus {
                        installed_driver,
                        running: vm_running,
                        edition_hint,
                    },
                    warnings,
                };
            }
        };

        let default_render_id = default_endpoint_id(&enumerator, eRender, eConsole);
        let default_render_comms_id = default_endpoint_id(&enumerator, eRender, eCommunications);
        let default_capture_id = default_endpoint_id(&enumerator, eCapture, eConsole);
        let default_capture_comms_id = default_endpoint_id(&enumerator, eCapture, eCommunications);

        let mut ctx = CollectCtx {
            process_table: &process_table,
            endpoints: Vec::new(),
            endpoint_meters: Vec::new(),
            raw_sessions: Vec::new(),
            warnings,
        };

        ctx.collect_direction(
            &enumerator,
            eRender,
            EndpointDirection::Render,
            default_render_id.as_ref(),
            default_render_comms_id.as_ref(),
        );
        ctx.collect_direction(
            &enumerator,
            eCapture,
            EndpointDirection::Capture,
            default_capture_id.as_ref(),
            default_capture_comms_id.as_ref(),
        );

        let CollectCtx {
            mut endpoints,
            endpoint_meters,
            raw_sessions,
            warnings,
            ..
        } = ctx;

        // 1 回の短窓サンプリングで全エンドポイントと全セッションのピークを同時観測する。
        let mut endpoint_peaks: Vec<Vec<Option<f32>>> =
            vec![Vec::with_capacity(PEAK_SAMPLES); endpoint_meters.len()];
        let mut session_peaks: Vec<Vec<Option<f32>>> =
            vec![Vec::with_capacity(PEAK_SAMPLES); raw_sessions.len()];

        for step in 0..PEAK_SAMPLES {
            for (slot, (_, meter)) in endpoint_meters.iter().enumerate() {
                // SAFETY: 同一 MTA スレッド上で所有する有効な IAudioMeterInformation から読み取り専用ピークを取得する。
                let reading = unsafe { meter.GetPeakValue().ok() };
                endpoint_peaks[slot].push(reading);
            }
            for (slot, (_, meter_opt)) in raw_sessions.iter().enumerate() {
                let reading = meter_opt.as_ref().and_then(|meter| {
                    // SAFETY: 同一 MTA スレッド上で所有する有効な IAudioMeterInformation から読み取り専用ピークを取得する。
                    unsafe { meter.GetPeakValue().ok() }
                });
                session_peaks[slot].push(reading);
            }
            if step + 1 < PEAK_SAMPLES {
                thread::sleep(PEAK_SAMPLE_GAP);
            }
        }

        let sessions = aggregate_sessions(
            raw_sessions
                .into_iter()
                .zip(session_peaks)
                .map(|((mut session, _), samples)| {
                    session.peak = combine_peak_samples(samples);
                    session
                })
                .collect(),
        );

        for ((endpoint_idx, _), samples) in endpoint_meters.into_iter().zip(endpoint_peaks) {
            let ep = &mut endpoints[endpoint_idx];
            let has_shared_session = sessions.iter().any(|s| s.endpoint_id == ep.id);
            let raw_reading = combine_peak_samples(samples);
            ep.peak = finalize_endpoint_peak(ep.direction, has_shared_session, raw_reading);
        }

        let installed_driver = asio_drivers.iter().any(|d| is_asio_driver_voicemeeter(d))
            || endpoints
                .iter()
                .any(|ep| ep.kind == auralyn_core::routing::DeviceKind::Voicemeeter);

        EnvironmentSnapshot {
            collected_at_unix_ms,
            endpoints,
            sessions,
            asio_drivers,
            voicemeeter: VoicemeeterStatus {
                installed_driver,
                running: vm_running,
                edition_hint,
            },
            warnings,
        }
    }

    struct ProcessTable {
        parents: HashMap<u32, u32>,
        names: HashMap<u32, String>,
    }

    struct CollectCtx<'a> {
        process_table: &'a ProcessTable,
        endpoints: Vec<EnvironmentEndpoint>,
        endpoint_meters: Vec<(usize, IAudioMeterInformation)>,
        raw_sessions: Vec<(ActiveAppSession, Option<IAudioMeterInformation>)>,
        warnings: Vec<String>,
    }

    impl CollectCtx<'_> {
        fn collect_direction(
            &mut self,
            enumerator: &IMMDeviceEnumerator,
            data_flow: EDataFlow,
            direction: EndpointDirection,
            default_id: Option<&EndpointId>,
            default_comms_id: Option<&EndpointId>,
        ) {
            // SAFETY: MTA 初期化済みの enumerator に対して読み取り専用で全状態の端点を列挙する。
            let collection = match unsafe {
                enumerator.EnumAudioEndpoints(data_flow, DEVICE_STATE(DEVICE_STATEMASK_ALL))
            } {
                Ok(col) => col,
                Err(err) => {
                    self.warnings.push(format!(
                        "Windows オーディオ端点一覧（{direction:?}）を取得できませんでした: {err}"
                    ));
                    return;
                }
            };
            // SAFETY: 所有する collection から件数を取得する。
            let count = match unsafe { collection.GetCount() } {
                Ok(n) => n,
                Err(_) => return,
            };

            for index in 0..count {
                // SAFETY: GetCount() の範囲内 index で端点を取得する。失敗しても他の端点を続行する。
                let Ok(device) = (unsafe { collection.Item(index) }) else {
                    continue;
                };
                let Some(raw_id) = read_device_id(&device) else {
                    continue;
                };
                let id = EndpointId::from_raw_mmdevice_id(&raw_id);
                // SAFETY: 所有する device から状態ビットを読む（Activate 前に必ず確認する）。
                let state = unsafe { device.GetState() }
                    .map(|raw| endpoint_state_from_raw(raw.0))
                    .unwrap_or(EndpointState::Unknown);

                let (friendly, desc) = read_device_labels(&device);
                // 取得失敗時の代替表示名で Physical へ誤分類しないよう、分類は生ラベルで行う。
                let kind = classify_device_kind(friendly.as_deref().unwrap_or(""), desc.as_deref());
                let name = friendly.unwrap_or_else(|| "Unknown Audio Device".to_string());
                let is_default = default_id.is_some_and(|def| def.matches_raw_mmdevice_id(&raw_id));
                let is_default_communications =
                    default_comms_id.is_some_and(|def| def.matches_raw_mmdevice_id(&raw_id));

                // 非 ACTIVE 端点には Activate() を一切呼ばない（純粋ガード経由）。
                let (mix_format_sample_rate_hz, endpoint_muted) = if should_activate_endpoint(state)
                {
                    let rate = read_mix_format_hz(&device);
                    let muted = read_endpoint_mute(&device);
                    if let Some(meter) = activate_endpoint_meter(&device) {
                        self.endpoint_meters.push((self.endpoints.len(), meter));
                    }
                    if direction == EndpointDirection::Render {
                        collect_render_sessions(
                            &device,
                            &id,
                            &name,
                            muted,
                            self.process_table,
                            &mut self.raw_sessions,
                        );
                    }
                    (rate, muted)
                } else {
                    (None, None)
                };

                self.endpoints.push(EnvironmentEndpoint {
                    id,
                    name,
                    direction,
                    state,
                    kind,
                    mix_format_sample_rate_hz,
                    is_default,
                    is_default_communications,
                    endpoint_muted,
                    peak: PeakReading::Unverified,
                });
            }
        }
    }

    fn default_endpoint_id(
        enumerator: &IMMDeviceEnumerator,
        flow: EDataFlow,
        role: windows::Win32::Media::Audio::ERole,
    ) -> Option<EndpointId> {
        // SAFETY: MTA スレッド上で所有する enumerator から既定端点を読み取る。
        let device = unsafe { enumerator.GetDefaultAudioEndpoint(flow, role).ok()? };
        read_device_id(&device).map(|raw| EndpointId::from_raw_mmdevice_id(&raw))
    }

    fn read_device_id(device: &IMMDevice) -> Option<String> {
        // SAFETY: 所有する device から COM allocator 確保の ID 文字列を取得する。
        let pwstr = unsafe { device.GetId().ok()? };
        // SAFETY: 解放前に有効な NUL 終端 UTF-16 文字列を Rust String へコピーする。
        let text = unsafe { pwstr.to_string().ok() };
        // SAFETY: GetId が確保した文字列をコピー後に一度だけ解放する。
        unsafe { CoTaskMemFree(Some(pwstr.0.cast())) };
        text
    }

    fn read_property_string(store: &IPropertyStore, key: &PROPERTYKEY) -> Option<String> {
        // SAFETY: 所有する読み取り専用 IPropertyStore から PROPVARIANT を取得する。
        let mut prop: PROPVARIANT = unsafe { store.GetValue(key).ok()? };
        // SAFETY: 生存中の PROPVARIANT から COM allocator 所有の文字列を得る。
        let pwstr = unsafe { PropVariantToStringAlloc(&prop) };
        let value = pwstr.ok().and_then(|ptr| {
            // SAFETY: 解放前に有効な NUL 終端 UTF-16 文字列を Rust String へコピーする。
            let text = unsafe { ptr.to_string().ok() };
            // SAFETY: PropVariantToStringAlloc が確保した文字列を一度だけ解放する。
            unsafe { CoTaskMemFree(Some(ptr.0.cast())) };
            text
        });
        // SAFETY: 取得した PROPVARIANT を確実に解放する。
        let _ = unsafe { PropVariantClear(&mut prop) };
        value
            .map(|s| sanitize_external_label(&s))
            .filter(|s| !s.is_empty())
    }

    fn read_device_labels(device: &IMMDevice) -> (Option<String>, Option<String>) {
        // SAFETY: 所有する device の読み取り専用プロパティストアを開く。
        let Ok(store) = (unsafe { device.OpenPropertyStore(STGM(0)) }) else {
            return (None, None);
        };
        let friendly = read_property_string(&store, &PKEY_Device_FriendlyName);
        let desc = read_property_string(&store, &PKEY_Device_DeviceDesc);
        (friendly, desc)
    }

    fn read_mix_format_hz(device: &IMMDevice) -> Option<u32> {
        // SAFETY: ACTIVE 確認済みの device から読み取り用 IAudioClient を取得する。
        let client: IAudioClient = unsafe { device.Activate(CLSCTX_ALL, None).ok()? };
        // SAFETY: 取得した IAudioClient から共有モードの WAVEFORMATEX ポインタを取得する。
        let format_ptr = unsafe { client.GetMixFormat().ok()? };
        if format_ptr.is_null() {
            return None;
        }
        // SAFETY: null チェック済みの有効な WAVEFORMATEX ポインタから周波数を読む。
        let rate = unsafe { (*format_ptr).nSamplesPerSec };
        // SAFETY: GetMixFormat が確保した領域を一度だけ解放する。
        unsafe { CoTaskMemFree(Some(format_ptr.cast())) };
        Some(rate)
    }

    fn read_endpoint_mute(device: &IMMDevice) -> Option<bool> {
        // SAFETY: ACTIVE 確認済みの device から IAudioEndpointVolume を取得する。
        let volume: IAudioEndpointVolume = unsafe { device.Activate(CLSCTX_ALL, None).ok()? };
        // SAFETY: 同一 MTA スレッド上で所有する IAudioEndpointVolume からミュート状態を読む。
        unsafe { volume.GetMute().ok().map(|b| b.as_bool()) }
    }

    fn activate_endpoint_meter(device: &IMMDevice) -> Option<IAudioMeterInformation> {
        // SAFETY: ACTIVE 確認済みの device から読み取り専用 IAudioMeterInformation を取得する。
        unsafe { device.Activate(CLSCTX_ALL, None).ok() }
    }

    fn collect_render_sessions(
        device: &IMMDevice,
        endpoint_id: &EndpointId,
        endpoint_name: &str,
        endpoint_muted: Option<bool>,
        process_table: &ProcessTable,
        out: &mut Vec<(ActiveAppSession, Option<IAudioMeterInformation>)>,
    ) {
        // SAFETY: ACTIVE 確認済みの再生端点から IAudioSessionManager2 を取得する。
        let Ok(manager) = (unsafe { device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) })
        else {
            return;
        };
        // SAFETY: 所有する session manager から列挙子を取得する。
        let Ok(enumerator) = (unsafe { manager.GetSessionEnumerator() }) else {
            return;
        };
        // SAFETY: 有効な列挙子からセッション件数を取得する。
        let Ok(count) = (unsafe { enumerator.GetCount() }) else {
            return;
        };

        for idx in 0..count {
            // SAFETY: GetCount() の範囲内 idx でセッション制御を取得する。個別失敗は無視して続行する。
            let Ok(base) = (unsafe { enumerator.GetSession(idx) }) else {
                continue;
            };
            let Ok(control) = base.cast::<IAudioSessionControl2>() else {
                continue;
            };
            // SAFETY: 所有する session control からアクティブ状態を読む。
            let Ok(state) = (unsafe { control.GetState() }) else {
                continue;
            };
            if state != AudioSessionStateActive {
                continue;
            }
            // SAFETY: 所有する session control から PID を取得する。
            let Ok(pid) = (unsafe { control.GetProcessId() }) else {
                continue;
            };
            if pid == 0 || is_own_process_family(pid, process_table) {
                continue;
            }
            let image_opt = query_process_image(pid);
            let display_name = image_opt
                .as_deref()
                .map(sanitized_app_display_name)
                .or_else(|| {
                    process_table
                        .names
                        .get(&pid)
                        .map(|n| sanitize_external_label(n))
                })
                .unwrap_or_default();
            if display_name.is_empty() || is_auralyn_binary(&display_name) {
                continue;
            }
            let key_source = image_opt
                .as_deref()
                .map(|p| p.to_lowercase())
                .unwrap_or_else(|| display_name.to_lowercase());
            let app_key = format!("{:x}", Sha256::digest(key_source.as_bytes()));

            let session_muted = control.cast::<ISimpleAudioVolume>().ok().and_then(|vol| {
                // SAFETY: 同一 MTA スレッド上で所有する ISimpleAudioVolume からアプリ個別ミュートを読む。
                unsafe { vol.GetMute().ok().map(|b| b.as_bool()) }
            });
            let meter = control.cast::<IAudioMeterInformation>().ok();

            out.push((
                ActiveAppSession {
                    app_key,
                    name: display_name,
                    endpoint_id: endpoint_id.clone(),
                    endpoint_name: endpoint_name.to_string(),
                    endpoint_muted,
                    session_muted,
                    peak: PeakReading::Unverified,
                },
                meter,
            ));
        }
    }

    fn snapshot_processes() -> ProcessTable {
        let mut parents = HashMap::new();
        let mut names = HashMap::new();
        // SAFETY: プロセス一覧の読み取り専用スナップショットを取得し、成功時のみ OwnedHandle へ渡す。
        let Ok(raw) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
            return ProcessTable { parents, names };
        };
        let snapshot = OwnedHandle(raw);
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        // SAFETY: 有効なスナップショットハンドルと dwSize 初期化済みの entry を渡す。
        let mut next = unsafe { Process32FirstW(snapshot.0, &mut entry) };
        while next.is_ok() {
            let pid = entry.th32ProcessID;
            parents.insert(pid, entry.th32ParentProcessID);
            let len = entry
                .szExeFile
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(entry.szExeFile.len());
            let exe = String::from_utf16_lossy(&entry.szExeFile[..len]);
            if !exe.is_empty() {
                names.insert(pid, sanitized_app_display_name(&exe));
            }
            // SAFETY: 同じ列挙ループ内で有効なスナップショットから次のエントリを読む。
            next = unsafe { Process32NextW(snapshot.0, &mut entry) };
        }
        ProcessTable { parents, names }
    }

    fn query_process_image(pid: u32) -> Option<String> {
        // SAFETY: 最小権限（PROCESS_QUERY_LIMITED_INFORMATION）でプロセスハンドルを開き、OwnedHandle で自動解放する。
        let handle = OwnedHandle(unsafe {
            OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?
        });
        let mut buf = vec![0u16; 1024];
        let mut len = buf.len() as u32;
        // SAFETY: 有効な所有ハンドルと十分な容量の UTF-16 バッファを渡す。
        unsafe {
            QueryFullProcessImageNameW(
                handle.0,
                PROCESS_NAME_WIN32,
                PWSTR(buf.as_mut_ptr()),
                &mut len,
            )
            .ok()?;
        }
        buf.truncate(len as usize);
        Some(String::from_utf16_lossy(&buf))
    }

    fn is_auralyn_binary(name: &str) -> bool {
        ["auralyn-gpui.exe", "audio_engine.exe", "plugin_scanner.exe"]
            .iter()
            .any(|own| name.eq_ignore_ascii_case(own))
    }

    fn is_own_process_family(mut pid: u32, table: &ProcessTable) -> bool {
        let mut visited = BTreeSet::new();
        for _ in 0..64 {
            if pid == std::process::id() {
                return true;
            }
            if !visited.insert(pid) {
                break;
            }
            if table.names.get(&pid).is_some_and(|n| is_auralyn_binary(n)) {
                return true;
            }
            let Some(&parent) = table.parents.get(&pid) else {
                break;
            };
            pid = parent;
        }
        false
    }

    /// レジストリ（`HKLM\SOFTWARE\ASIO`）から登録済み ASIO ドライバー名だけを安全に列挙する（ドライバーは開かない）。
    fn enumerate_asio_drivers() -> Vec<String> {
        let Ok(root) = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey("SOFTWARE\\ASIO") else {
            return Vec::new();
        };
        let mut names: Vec<String> = root
            .enum_keys()
            .filter_map(|res| res.ok())
            .map(|name| sanitize_external_label(&name))
            .filter(|name| !name.is_empty())
            .collect();
        names.sort();
        names.dedup();
        names
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn raw_device_state_maps_correctly_and_guards_activate() {
        assert_eq!(
            endpoint_state_from_raw(RAW_DEVICE_STATE_ACTIVE),
            EndpointState::Active
        );
        assert_eq!(
            endpoint_state_from_raw(RAW_DEVICE_STATE_UNPLUGGED),
            EndpointState::Unplugged
        );
        assert_eq!(
            endpoint_state_from_raw(RAW_DEVICE_STATE_NOTPRESENT),
            EndpointState::NotPresent
        );
        assert_eq!(
            endpoint_state_from_raw(RAW_DEVICE_STATE_DISABLED),
            EndpointState::Disabled
        );
        assert_eq!(endpoint_state_from_raw(0x9999), EndpointState::Unknown);

        assert!(should_activate_endpoint(endpoint_state_from_raw(
            RAW_DEVICE_STATE_ACTIVE
        )));
        for raw in [
            RAW_DEVICE_STATE_UNPLUGGED,
            RAW_DEVICE_STATE_NOTPRESENT,
            RAW_DEVICE_STATE_DISABLED,
            0x9999,
        ] {
            assert!(!should_activate_endpoint(endpoint_state_from_raw(raw)));
        }
    }

    #[test]
    fn peak_samples_take_max_and_reject_negative_or_nan() {
        assert_eq!(
            combine_peak_samples([Some(0.05), Some(0.42), Some(0.18)]),
            PeakReading::Measured { peak: 0.42 }
        );
        assert_eq!(
            combine_peak_samples([None, Some(f32::NAN), Some(-0.2), Some(1.5)]),
            PeakReading::Measured { peak: 1.0 }
        );
        assert_eq!(
            combine_peak_samples([Some(-0.1), Some(f32::NEG_INFINITY), Some(f32::NAN)]),
            PeakReading::Unverified
        );

        // 未オープン Capture と共有セッション無しの Render では 0.0 を無音確定にしない。
        assert_eq!(
            finalize_endpoint_peak(
                EndpointDirection::Capture,
                false,
                PeakReading::Measured { peak: 0.0 }
            ),
            PeakReading::Unverified
        );
        assert_eq!(
            finalize_endpoint_peak(
                EndpointDirection::Capture,
                false,
                PeakReading::Measured { peak: 0.1 }
            ),
            PeakReading::Measured { peak: 0.1 }
        );
        assert_eq!(
            finalize_endpoint_peak(
                EndpointDirection::Render,
                false,
                PeakReading::Measured { peak: 0.0 }
            ),
            PeakReading::Unverified
        );
        assert_eq!(
            finalize_endpoint_peak(
                EndpointDirection::Render,
                true,
                PeakReading::Measured { peak: 0.0 }
            ),
            PeakReading::Measured { peak: 0.0 }
        );
    }

    #[test]
    fn aggregate_sessions_merges_same_app_on_same_endpoint_and_preserves_mute_axes() {
        // ミュート統合の代表組み合わせを検証する。
        assert_eq!(merge_mute_states(Some(false), Some(true)), Some(false));
        assert_eq!(merge_mute_states(Some(false), None), Some(false));
        assert_eq!(merge_mute_states(Some(true), Some(true)), Some(true));
        assert_eq!(merge_mute_states(Some(true), None), None);
        assert_eq!(merge_mute_states(None, None), None);

        let ep = EndpointId::from_raw_mmdevice_id("{0.0.0.00000000}.{111}");
        let merged = aggregate_sessions(vec![
            ActiveAppSession {
                app_key: "app1".to_string(),
                name: "chrome.exe".to_string(),
                endpoint_id: ep.clone(),
                endpoint_name: "Voicemeeter Input".to_string(),
                endpoint_muted: None,
                session_muted: Some(true),
                peak: PeakReading::Measured { peak: 0.01 },
            },
            ActiveAppSession {
                app_key: "app1".to_string(),
                name: "chrome.exe".to_string(),
                endpoint_id: ep.clone(),
                endpoint_name: "Voicemeeter Input".to_string(),
                endpoint_muted: None,
                session_muted: None,
                peak: PeakReading::Measured { peak: 0.55 },
            },
        ]);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].endpoint_muted, None);
        // Some(true) と None の統合は未確認（None）を維持する。
        assert_eq!(merged[0].session_muted, None);
        assert_eq!(merged[0].peak, PeakReading::Measured { peak: 0.55 });
    }

    #[test]
    fn a_muted_session_does_not_lend_its_peak_to_the_same_app() {
        let session = |muted: Option<bool>, peak: f32| ActiveAppSession {
            app_key: "app1".to_string(),
            name: "chrome.exe".to_string(),
            endpoint_id: EndpointId::from_raw_mmdevice_id("{0.0.0.00000000}.{111}"),
            endpoint_name: "Speakers".to_string(),
            endpoint_muted: Some(false),
            session_muted: muted,
            peak: PeakReading::Measured { peak },
        };
        let muted = session(Some(true), 0.5);
        let also_muted = session(Some(true), 0.3);
        for silent in [session(Some(false), 0.0), session(None, 0.0)] {
            for order in [
                [&muted, &silent, &also_muted],
                [&silent, &muted, &also_muted],
                [&muted, &also_muted, &silent],
            ] {
                let merged = aggregate_sessions(order.map(Clone::clone).to_vec());
                assert_eq!(merged[0].peak, PeakReading::Measured { peak: 0.0 });
                assert_eq!(
                    merged[0].session_muted,
                    if silent.session_muted.is_some() {
                        Some(false)
                    } else {
                        None
                    }
                );
            }
        }
        let playing = aggregate_sessions(vec![muted.clone(), session(Some(false), 0.2)]);
        assert_eq!(playing[0].peak, PeakReading::Measured { peak: 0.2 });
    }

    static TEST_CALLS: AtomicUsize = AtomicUsize::new(0);

    fn fake_collector() -> EnvironmentSnapshot {
        let n = TEST_CALLS.fetch_add(1, Ordering::SeqCst) + 1;
        EnvironmentSnapshot {
            collected_at_unix_ms: n as u64,
            ..EnvironmentSnapshot::default()
        }
    }

    fn wait_ready(worker: &mut EnvironmentDiagWorker) -> EnvironmentSnapshot {
        loop {
            match worker.poll() {
                DiagPoll::Ready(snapshot) => return snapshot,
                DiagPoll::Pending => std::thread::sleep(Duration::from_millis(5)),
            }
        }
    }

    #[test]
    fn async_worker_respects_ttl_expiration_zero_ttl_and_force_refresh() {
        TEST_CALLS.store(0, Ordering::SeqCst);

        // 1. TTL 内のキャッシュ返却と force_refresh の再収集。
        let mut worker =
            EnvironmentDiagWorker::with_collector(Duration::from_secs(30), fake_collector);
        assert_eq!(worker.begin(false), DiagPoll::Pending);
        // 進行中の再要求は二重起動せず Pending を返す。
        assert_eq!(worker.begin(false), DiagPoll::Pending);
        let first = wait_ready(&mut worker);
        assert_eq!(first.collected_at_unix_ms, 1);

        assert_eq!(worker.begin(false), DiagPoll::Ready(first.clone()));
        assert_eq!(TEST_CALLS.load(Ordering::SeqCst), 1);

        assert_eq!(worker.begin(true), DiagPoll::Pending);
        let second = wait_ready(&mut worker);
        assert_eq!(second.collected_at_unix_ms, 2);
        assert_eq!(worker.latest_cached(), Some(&second));

        // 2. TTL 期限切れで再収集する。
        let mut short_ttl =
            EnvironmentDiagWorker::with_collector(Duration::from_millis(20), fake_collector);
        assert_eq!(short_ttl.begin(false), DiagPoll::Pending);
        let third = wait_ready(&mut short_ttl);
        assert_eq!(third.collected_at_unix_ms, 3);
        std::thread::sleep(Duration::from_millis(30));
        assert_eq!(short_ttl.begin(false), DiagPoll::Pending);
        let fourth = wait_ready(&mut short_ttl);
        assert_eq!(fourth.collected_at_unix_ms, 4);

        // 3. TTL ゼロは毎回再収集する。
        let mut zero_ttl = EnvironmentDiagWorker::with_collector(Duration::ZERO, fake_collector);
        assert_eq!(zero_ttl.begin(false), DiagPoll::Pending);
        let fifth = wait_ready(&mut zero_ttl);
        assert_eq!(fifth.collected_at_unix_ms, 5);
        assert_eq!(zero_ttl.begin(false), DiagPoll::Pending);
        let sixth = wait_ready(&mut zero_ttl);
        assert_eq!(sixth.collected_at_unix_ms, 6);
    }
}

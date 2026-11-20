import type { InputSource, InputSourceRequest, ProcessInputCandidate } from '@/lib/inputSource';
import { beginEngineAudioStateRead, publishEngineAudioState } from '@/lib/engineInputSource';
import { readExtraScanFolders } from '@/lib/vstScanFolders';
import { invoke } from "@tauri-apps/api/core";
import type { ChannelRouting, OutputRouting } from '@/lib/audioChannelRouting';

export interface AudioDevice {
    /** 現在取得済みの既定ch/F32対応範囲。未取得と空の対応表を区別する。 */
    sample_rate_ranges?: [number, number][];
    name: string;
    host: string;
    is_input: boolean;
    index: number;
    is_default: boolean;
    buffer_size_range?: [number, number];
    channels: number;
    id?: string;
}

export interface AudioDeviceList {
    inputs: AudioDevice[];
    outputs: AudioDevice[];
}

export interface VstPlugin {
    name: string;
    path: string;
    vendor: string;
    category: string;
    version?: string;
    id: string;
    classId?: string;
    subCategories?: string;
    /** "class" はクラス名、"file" はファイル名への退避。 */
    nameSource?: string;
}

export type ScanFailureKind =
    | 'crashed'
    | 'timed_out'
    | 'load_failed'
    | 'no_factory'
    | 'invalid_output'
    | 'spawn_failed'
    | 'legacy_blacklisted'
    | 'unknown';

export interface ScanFailure {
    path: string;
    name: string;
    kind: ScanFailureKind;
    detail?: string | null;
    scannedAt: string;
    attempts: number;
}

export interface ScanStats {
    reused: number;
    scanned: number;
    removed: number;
}

export type SkippedScanRootReason = 'missing' | 'not_directory' | 'invalid';

export interface SkippedScanRoot {
    path: string;
    reason: SkippedScanRootReason;
}

export interface PluginCatalog {
    plugins: VstPlugin[];
    failures: ScanFailure[];
    stats: ScanStats;
    generation: number;
    recoveredFromCorrupt: boolean;
    saveError: string | null;
    skippedRoots?: SkippedScanRoot[];
}

export interface PluginScanRequest {
    mode?: 'incremental' | 'full';
    retryFailed?: boolean;
    extraRoots?: string[];
}

function withExtraRoots(extraRoots: string[] | undefined): { extraRoots?: string[] } {
    const roots = extraRoots ?? readExtraScanFolders();
    return roots.length > 0 ? { extraRoots: roots } : {};
}

export interface AudioConfig {
    sample_rate: number;
    buffer_size: number;
    channels: number;
    routing?: ChannelRouting;
    /**
     * この開始で動き始めた音声の番号（`"{engine}:{child}"`）。`audio-started`・`audio-level` の `stream_generation` と照合する。
     * その音声の終了は、`audio-stopped` の `ended_stream_generation` と照合する（`stream_generation` は最後の開始の試行で、失敗した試行のこともある）。
     */
    stream_generation?: string;
}
/**
 * `audio-stopped` の中身。`stream_generation` は最後の開始の試行、`ended_stream_generation` はこの停止で実際に終わった音声。
 * 動いている音声を新しい試行が片付けてから失敗すると、2つは異なる。
 */
export interface AudioStoppedPayload {
    stream_generation?: string;
    ended_stream_generation?: string;
}
export interface MusicCheckConnection {
    host?: string; input?: string; output?: string; bufferSize?: number; sampleRate?: number; inputId?: string; outputId?: string; channelRouting?: ChannelRouting;
}
/** needs_consent の generation は、そのとき動いている音声の番号。同意と一緒に送り返し、停止の直前に照合させる。 */
export type MusicCheckBegin = { outcome: 'needs_consent'; generation: string | null } | { outcome: 'started'; config: AudioConfig };
/** restored_running は元の音声を開き直した、restored_stopped は元が停止中なので開かず設定だけ戻した、kept_other は別の音声が動いていたので触れなかった。 */
export type MusicCheckCancel = 'nothing_to_restore' | 'restored_running' | 'restored_stopped' | 'kept_other';
export interface FrontendBootstrapRequest {
    config: { host: string; input?: string; output?: string; inputId?: string; outputId?: string; sampleRate?: number; bufferSize?: number; inputChannels?: [number, number]; outputRouting?: OutputRouting; inputSource?: InputSource } | null;
    inputGain: number;
    outputGain: number;
}
export interface FrontendBootstrapReply {
    outcome: 'started' | 'attached' | 'inactive';
    initialPage: boolean;
    error: string | null;
}

export interface RackPlugin {
    id: string; path: string; name: string; enabled: boolean; muted: boolean; gain: number; classId?: string;
    /** 無い旧応答はステレオ。ステレオは省略されることがある。 */
    channelLayout?: 'stereo' | 'mono' | 'monoToStereo';
}
export type SessionRackRequest = { action: 'snapshot' }
    | { action: 'retain'; generation: string; revision: string; ids: string[]; inputGain: number | null }
    | { action: 'begin'; generation: string; revision: string; ids: string[]; inputGain: number; outputGain: number; explicit?: boolean }
    | { action: 'add'; token: string; request: RestorePluginRequest }
    | { action: 'finish'; token: string };
export type SessionRackReply = { status: 'snapshot'; generation: string; revision: string; running: boolean; present: boolean; restoreEligible: boolean; plugins: RackPlugin[] }
    | { status: 'ready'; token: string; generation: string }
    | { status: 'restored'; plugin: RestoredPlugin }
    | { status: 'finished' | 'busy' | 'conflict' }
    | { status: 'failed'; message: string };

export const audioApi = {
    processInputSources: (): Promise<ProcessInputCandidate[]> => invoke('get_process_input_sources'),
    frontendBootstrap: async (request: FrontendBootstrapRequest): Promise<FrontendBootstrapReply> => invoke('audio_frontend_bootstrap', { request }),
    sessionRack: async (request: SessionRackRequest): Promise<SessionRackReply> => invoke('session_rack', { request }),
    missingVstPaths: async (paths: string[]): Promise<boolean[]> => invoke('missing_vst_paths', { paths }),
    saveVstRecoveryProfile: async (name: string, plugins: import('./presets').PresetPlugin[]): Promise<void> => invoke('save_vst_recovery_profile', { name, plugins }),
    // 既存の状態取得コマンドで実ストリームを確認する。プロセスの常駐とは区別する。
    getAudioStreamState: async (): Promise<{ running: boolean; streamFailed: boolean }> =>
        invoke('auto_gain', { request: { action: 'status' } }),
    setLoudnessMeasurement: async (id: number | null): Promise<void> =>
        invoke('set_loudness_measurement', { id }),
    getDevices: async (forceRefresh: boolean = false): Promise<AudioDeviceList> => {
        return await invoke("get_audio_devices", { forceRefresh });
    },
    start: async (host?: string, input?: string, output?: string, bufferSize?: number, sampleRate?: number, inputId?: string, outputId?: string, expectedState?: AudioStateInfo, channelRouting?: ChannelRouting, inputSource?: InputSourceRequest): Promise<AudioConfig> => {
        return await invoke("start_audio", {
            host,
            input,
            output,
            bufferSize,
            sampleRate,
            inputId,
            outputId,
            ...(expectedState ? {expectedState} : {}),
            ...(channelRouting ? { channelRouting } : {}),
            ...(inputSource ? { inputSource } : {}),
        });
    },
    /**
     * 音楽鑑賞のセットアップの確認（Rust の確認のセッション）。確認の音声は、保存設定を書かず、音楽の機器入力で始まる。
     * 別の音声が動いていて、同意（stopRunning と、見せた音声の番号 consentGeneration）が今の音声と一致しないときは、何も変えずに needs_consent を返す。
     */
    beginMusicCheck: async (connection: MusicCheckConnection, stopRunning: boolean, consentGeneration: string | null): Promise<MusicCheckBegin> =>
        invoke('begin_music_check', { ...connection, stopRunning, consentGeneration }),
    /** 確かめた音声を開き直さずに本番にする。Rust が、番号の照合・処理設定の適用・保存の書き込みを1回の操作で行い、途中で失敗したら処理設定を戻す。 */
    commitMusicCheck: async (streamGeneration: string): Promise<void> => invoke('commit_music_check', { streamGeneration }),
    /** 声の確認（配信・通話・自分の声を聴く）を始める。保存設定は書かず、元の状態を確認のセッションに記録する。 */
    beginVoiceCheck: async (connection: MusicCheckConnection): Promise<MusicCheckBegin> => invoke('begin_voice_check', { ...connection }),
    /** 確認を取り消して元の状態へ戻す。保存設定は書かない。別の音声が動いていれば止めず、kept_other を返す。 */
    cancelMusicCheck: async (): Promise<MusicCheckCancel> => invoke('cancel_music_check'),
    stop: async () => {
        return await invoke("stop_audio");
    },
    scanPlugins: async (extraRoots?: string[]): Promise<VstPlugin[]> => {
        return await invoke("scan_plugins", withExtraRoots(extraRoots));
    },
    scanPluginCatalog: async (request?: PluginScanRequest): Promise<PluginCatalog> => {
        return await invoke("scan_plugin_catalog", {
            mode: request?.mode,
            retryFailed: request?.retryFailed ?? false,
            ...withExtraRoots(request?.extraRoots),
        });
    },
    retryPluginScan: async (path: string, extraRoots?: string[]): Promise<PluginCatalog> => {
        return await invoke("retry_plugin_scan", { path, ...withExtraRoots(extraRoots) });
    },
    clearBlacklist: async (): Promise<void> => {
        return await invoke("clear_blacklist");
    },
    restorePlugin: async (request: RestorePluginRequest): Promise<RestoredPlugin> => invoke('restore_plugin', { request }),
    loadPlugin: async (path: string, classId?: string): Promise<string | LoadedPlugin> => {
        return await invoke("load_plugin", classId ? { path, classId } : { path });
    },
    removePlugin: async (id: string) => {
        return await invoke("remove_plugin", { id });
    },
    reorderPlugins: async (order: string[]) => {
        return await invoke("reorder_plugins", { order });
    },
    setBypass: async (id: string, active: boolean) => {
        return await invoke("set_bypass", { id, active });
    },
    setMute: async (id: string, active: boolean) => {
        return await invoke("set_mute", { id, active });
    },
    setGain: async (id: string, value: number) => {
        return await invoke("set_gain", { id, value });
    },
    resumePlugin: async (id: string) => {
        return await invoke("resume_plugin", { id });
    },
    restart: async (host?: string, input?: string, output?: string, bufferSize?: number, sampleRate?: number, inputId?: string, outputId?: string, expectedState?: AudioStateInfo, channelRouting?: ChannelRouting, inputSource?: InputSourceRequest): Promise<AudioConfig> => {
        return await invoke("restart_audio_engine", {
            host,
            input,
            output,
            bufferSize,
            sampleRate,
            inputId,
            outputId,
            ...(expectedState ? {expectedState} : {}),
            ...(channelRouting ? { channelRouting } : {}),
            ...(inputSource ? { inputSource } : {}),
        });
    },
    openEditor: async (id: string) => {
        window.dispatchEvent(new Event('preparation-external-change'));
        return await invoke("open_editor", { id });
    },
    setGlobalMute: async (active: boolean) => {
        return await invoke("set_global_mute", { active });
    },
    toggleGlobalMute: async () => {
        return await invoke("toggle_global_mute");
    },
    setInputGain: async (value: number) => {
        return await invoke("set_input_gain", { value });
    },
    setNoiseReduction: async (active: boolean, mode?: NoiseControlMode) => {
        return await invoke("set_noise_reduction", { active, mode });
    },
    startNoiseLearning: async (durationMs = 3000) => {
        return await invoke("start_noise_learning", { durationMs });
    },
    cancelNoiseLearning: async () => {
        return await invoke("cancel_noise_learning");
    },
    setNoiseControlConfig: async (config: NoiseControlConfig) => {
        return await invoke("set_noise_control_config", {
            active: config.active,
            mode: config.mode,
            strength: config.strength,
            voiceGuard: config.voiceGuard,
            ...(config.requireRunning ? { requireRunning: true } : {}),
        });
    },
    setBuiltInEffects: async (config: BuiltInEffectsConfig) => {
        return await invoke("set_built_in_effects", {
            active: config.active,
            preset: config.preset,
            amount: config.amount,
            ...(config.requireRunning ? { requireRunning: true } : {}),
        });
    },
    setOutputGain: async (value: number) => {
        return await invoke("set_output_gain", { value });
    },
    setGlobalBypass: async (active: boolean) => {
        return await invoke("set_global_bypass", { active });
    },
    getPluginState: async (id: string): Promise<string> => {
        return await invoke("get_plugin_state", { id });
    },
    setPluginState: async (id: string, state: string) => {
        return await invoke("set_plugin_state", { id, state });
    },
    setInputChannels: async (left: number, right: number) => {
        return await invoke("set_input_channels", { left, right });
    },
    setChannelScan: async (active: boolean) => {
        return await invoke("set_channel_scan", { active });
    },
    getAudioState: async (): Promise<AudioStateInfo> => {
        const readGeneration = beginEngineAudioStateRead();
        try {
            const state = await invoke<AudioStateInfo>("get_audio_state");
            publishEngineAudioState(state, readGeneration);
            return state;
        } catch (error) {
            publishEngineAudioState(null, readGeneration);
            throw error;
        }
    },
    getSavedAudioConfig: async (): Promise<ActiveAudioConfig | null> => invoke('get_saved_audio_config'),
    getEngineTuningConfig: async (): Promise<EngineTuningConfig> => {
        return await invoke("get_engine_tuning_config");
    },
    setEngineTuningConfig: async (config: EngineTuningConfig): Promise<void> => {
        return await invoke("set_engine_tuning_config", { config });
    },
    getEngineRuntimeStats: async (): Promise<EngineRuntimeStats> => {
        return await invoke("get_engine_runtime_stats");
    },
    startVoiceCheck: async (maxMs = 10_000) => {
        return await invoke("start_voice_check", { maxMs });
    },
    stopVoiceCheck: async () => {
        return await invoke("stop_voice_check");
    },
    playVoiceCheck: async (source: VoiceCheckSource, loopPlayback = true) => {
        return await invoke("play_voice_check", { source, loopPlayback });
    },
    stopVoiceCheckPlayback: async () => {
        return await invoke("stop_voice_check_playback");
    },
    exportVoiceCheck: async (path: string, source: VoiceCheckSource) => {
        return await invoke("export_voice_check", { path, source });
    },
    exportVoiceCheckWav: async (source: VoiceCheckSource) => {
        return await invoke("export_voice_check_wav", { source });
    },
    analyzeVoiceCheck: async (): Promise<QualityReport> => {
        return await invoke("analyze_voice_check");
    },
    playTestTone: async (freqHz = 1000, durationMs = 1500, levelDb = -20) => {
        return await invoke("play_test_tone", { freqHz, durationMs, levelDb });
    },
    stopTestTone: async () => {
        return await invoke("stop_test_tone");
    },
    probeLoopback: async (
        inputDevice: string,
        durationMs = 1500,
        freqHz = 1000,
    ): Promise<LoopbackProbeResult> => {
        return await invoke("probe_loopback", { inputDevice, durationMs, freqHz });
    },
    measureRoundTrip: async (levelDb?: number | null): Promise<RoundTripSnapshot> => {
        return await invoke("measure_round_trip", { levelDb: levelDb ?? null });
    },
    cancelRoundTripMeasurement: async (): Promise<RoundTripSnapshot> => {
        return await invoke("cancel_round_trip_measurement");
    },
    getRoundTripMeasurement: async (): Promise<RoundTripSnapshot> => {
        return await invoke("get_round_trip_measurement");
    },
    getRoutingDiagnostics: async (): Promise<RoutingDiagnosticsReport> => {
        return await invoke("get_routing_diagnostics");
    },
};

export interface ActiveAudioConfig {
    input_source?: InputSource;
    routing?: ChannelRouting;
    host: string;
    input: string | null;
    output: string | null;
    input_id?: string;
    output_id?: string;
    sample_rate: number | null;
    buffer_size: number | null;
}

export interface AudioStateInfo {
    is_running: boolean;
    config: ActiveAudioConfig | null;
    condition_witness?: { revision: string; epoch: string };
}

export interface EngineTuningConfig {
    enableAffinityPinning: boolean;
    affinityMask: string | null;
    enableRealtimePriority: boolean;
    enableTimeCriticalAudioThreads: boolean;
}

export type NoiseControlMode = 'low' | 'high' | 'smart' | 'venue';
export type BuiltInEffectsPreset = 'broadcast' | 'warm' | 'bright' | 'singing';
export type VoiceCheckSource = 'raw' | 'processed';
export type VoiceCheckStateKind = 'idle' | 'recording' | 'ready' | 'playing' | string;

export interface VoiceCheckState {
    state: VoiceCheckStateKind;
    position_ms: number;
    duration_ms: number;
}

export interface VoiceCheckEnvelope {
    raw_peaks: number[];
    processed_peaks: number[];
}

export type QualityVerdict = 'good' | 'warn' | 'bad';

export interface QualityClipReport {
    count: number;
    ratio: number;
    positionsMs: number[];
}

export interface QualityDropoutReport {
    count: number;
    positionsMs: number[];
}

export interface QualityNoiseFloorDb {
    raw: number;
    processed: number;
}

export interface QualityBandDeltaDb {
    bandHz: number;
    deltaDb: number;
}

export interface QualityLoudnessReport {
    rmsDb: number;
    peakDb: number;
}

export interface QualityAdvice {
    severity: 'info' | 'warn' | 'bad' | string;
    messageKey: string;
    params: Record<string, number | string>;
}

export interface QualityReport {
    clip: QualityClipReport;
    dropouts: QualityDropoutReport;
    noiseFloorDb: QualityNoiseFloorDb;
    snrImprovementDb: number;
    bandDeltaDb: QualityBandDeltaDb[];
    loudness: QualityLoudnessReport;
    verdict: QualityVerdict;
    advices: QualityAdvice[];
}

export interface NoiseControlConfig {
    active: boolean;
    mode: NoiseControlMode;
    strength: number;
    voiceGuard: boolean;
    /** 音声エンジンが居るときだけ届ける。居なければ起こさず失敗にする（停止中のホーム用）。 */
    requireRunning?: boolean;
}

export interface BuiltInEffectsConfig {
    active: boolean;
    preset?: BuiltInEffectsPreset;
    amount: number;
    /** 音声エンジンが居るときだけ届ける。居なければ起こさず失敗にする（停止中のホーム用）。 */
    requireRunning?: boolean;
}

export interface LoopbackProbeResult {
    detected: boolean;
    levelDb: number;
    unavailable: string | null;
}

export interface RoundTripConditions {
    outputDeviceId: string;
    inputDeviceId: string;
    inputChannel: number;
    inputChannelRight: number;
    inputMixed: boolean;
    sampleRate: number;
    bufferSize: number;
    engineEpoch: string;
}

export interface RoundTripMeasurement {
    kind: 'success' | 'uncertain' | 'failure';
    reason: string | null;
    delayFrames: number | null;
    delayMs: number | null;
    resolutionMs: number | null;
    inverted: boolean;
    confidence: number | null;
    conditions: RoundTripConditions;
    measuredAtMs: number;
    levelDb: number;
}

export interface RoundTripSnapshot {
    phase: 'idle' | 'running' | 'done';
    progress: number;
    result: RoundTripMeasurement | null;
}

export interface RoutingDeviceInfo {
    name: string;
    direction: 'render' | 'capture' | string;
    mixFormatSampleRateHz: number | null;
    isDefault: boolean;
    isDefaultCommunications: boolean;
    isVirtualCable: boolean;
}

export interface SampleRateMismatch {
    deviceName: string;
    deviceRateHz: number;
    engineRateHz: number;
    message: string;
}

export interface RoutingDiagnosticsReport {
    devices: RoutingDeviceInfo[];
    engineSampleRateHz: number | null;
    sampleRateMismatches: SampleRateMismatch[];
    defaultCommsRenderIsVirtual: boolean;
    defaultCommsRenderName: string | null;
    warnings: string[];
}

export interface QueueDiagnosticsSnapshot {
    /** PCMキュー1フレームの物理ch数。旧エンジンでは未取得。 */
    queueChannels?: number | null;
    recoveryDiscardedFrames?: number | null; recoveryCount?: number | null;
    recoveryStatus?: number | null; recoveryTargetFrames?: number | null; recoveryHighFrames?: number | null;
    epoch: string;
    state: 'preparing' | 'running' | 'stopped' | 'failed';
    inputRateHz: number; outputRateHz: number;
    inputChannels: number; outputChannels: number;
    capacitySlots: number; capacityFrames: number; capacityRemainderSlots: number;
    currentSlots: number | null; currentFrames: number | null; currentPartialSlots: number | null;
    currentAudioMs: number | null;
    maxObservedSlots: number; maxObservedFrames: number; maxObservedAudioMs: number | null;
    queuedSlotsAtStop: number | null; queuedFramesAtStop: number | null;
    receivedInputFrames: number; generatedOutputFrames: number; offeredOutputFrames: number;
    acceptedOutputFrames: number; droppedOutputFrames: number;
    requestedOutputFrames: number; consumedOutputFrames: number; zeroFilledOutputFrames: number;
    queueReadCallbacks: number; underflowCallbacks: number;
    /** 最初に実入力を消費するcallbackまで。総ゼロ埋め数にも含まれる。旧engineでは未取得。 */
    startupZeroFilledOutputFrames?: number | null;
    startupUnderflowCallbacks?: number | null;
}

export interface LatencyMetadata {
    broadcastState?: string | null; processingContext?: string | null; streamEpoch?: string | null; comparisonRevision?: string | null;
    schemaVersion: 1; streamRunning: boolean; nominalSampleRateHz: number | null;
    fixedBufferRequestFrames: number | null; nrConfiguredEnabled: boolean;
    nrProcessingRateHz: number | null; nrProcessingFrameSamples: number | null;
    stageBreakdown?: LatencyStageBreakdown | null;
    vstReportedLatencySamples: number; signalCorrespondence: 'unmeasured';
}

export interface LatencyStageBreakdown {
    schemaVersion: 1; queryBasis: 'queriedAtRuntimeStats'; current: boolean; streamEpoch: string | null;
    globalBypass: boolean; vstKnownSubtotalSamples: number | null; vstSubtotalOverflow: boolean;
    vst: { id: string; name: string; state: 'active' | 'bypassed' | 'muted' | 'unavailable'; bypassed: boolean; muted: boolean; declaredSamples: number | null }[];
    nr: { enabled: boolean; configuredRateHz: number | null; frameSamples: number | null; framePeriodMs: number | null; modelRateHz: number; modelFrameSamples: number; signalDelay: 'unknown' };
    builtinVoiceEnabled: boolean; builtinReverbEnabled: boolean; builtinSignalDelay: 'unknown';
    broadcastTruePeakSamples?: number; broadcastTruePeakMs?: number; monitorTruePeakSamples?: number;
}

export interface FrameTimingSnapshot {
    epoch: string; supported: boolean; sealed: boolean; counterInvalid: boolean;
    consumedFrames: number; matchedFrames: number; pendingFrames: number; unknownFrames: number;
    coveragePercent: number | null;
    p50: { lowerMs: number; upperMs: number | null } | null;
    p95: { lowerMs: number; upperMs: number | null } | null;
    histogramResolutionMs: number; observationMs: number;
    inputMetadataDropped: number; outputMetadataDropped: number;
    invalidEvents: number; pendingEvictions: number; overlappingCallbackFrames: number;
    asioCycleClassification: string;
}

// 異率の生成batchが揃ったcallbackからqueue読出完了まで。raw信号の点対応ではない。
export interface ResamplerBatchTimingSnapshot extends FrameTimingSnapshot {
    mode: 'callbackBatchReadiness';
    declaredResampler: {
        inputRateHz: number; outputRateHz: number; inputChunkFrames: number;
        maxOutputChunkFrames: number; declaredOutputDelayFrames: number;
    };
}

// 処理に消費された入力cohortの到着区間。FIR/NR/VSTの信号対応ではない。
export interface TimingDistribution {
    matchedFrames: number;
    earliestArrivalToEnd: { p50: FrameTimingSnapshot['p50']; p95: FrameTimingSnapshot['p95'] };
    latestArrivalToEnd: { p50: FrameTimingSnapshot['p50']; p95: FrameTimingSnapshot['p95'] };
}
export interface ResamplerCohortTimingSnapshot {
    periods?: { windowSeconds: number; updateIntervalMs: number; startupDurationMs: number; startNs: string | null; endNs: string; recent: TimingDistribution; startup: TimingDistribution; steady: TimingDistribution } | null;
    schemaVersion: 1 | 2; epoch: string; mode: 'inputCohortToOutputBufferEnd' | 'sameRateInputToOutputBufferEnd';
    // applied = RT受理・状態反映。gain平滑化／VST内部完了のACKではない。
    windowId?: string; requestedRevision?: string; completedRevision?: string; appliedRevision?: string; rejectedRevision?: string | null; normalMicOutput?: boolean; streamConsumedFrames?: number;
    status: 'collecting' | 'partial' | 'invalid' | 'sealed' | 'unsupported' | 'pending' | 'substituted';
    signalCorrespondence: 'notMeasured';
    geometry: { inputUnitFrames: number; outputUnitFrames: number } | null;
    receivedInputFrames: number; cohortInputFrames: number; unemittedInputFrames: number | null;
    consumedFrames: number; matchedFrames: number; pendingFrames: number; unknownFrames: number;
    zeroFilledFrames: number; coveragePercent: number | null;
    earliestArrivalToEnd: { p50: FrameTimingSnapshot['p50']; p95: FrameTimingSnapshot['p95'] };
    latestArrivalToEnd: { p50: FrameTimingSnapshot['p50']; p95: FrameTimingSnapshot['p95'] };
    invalidReasons: string[];
}

export interface PreparationSnapshot {
    engineEpoch: string; processingRevision: string; routingRevision: string; inputGain: number; inputChannels: [number, number];
    outputGain: number; outputRevision: string; muted: boolean; controlsPending: boolean;
    nrBackend: string; nrModel: string;
    outputRouting?: OutputRouting;
}
export interface PluginHealthEntry {
    id: string;
    state: 'isolated';
    invalidBlocks: number;
    /** この token で停止へ遷移した回数。古い統計では欠ける。 */
    isolationSeq?: number;
    /** 起動ごとに振り直す世代。古い統計では欠ける。 */
    token?: number;
}
export interface ProcessingHealthSnapshot {
    state: 'idle' | 'grace' | 'normal' | 'stalled';
    stallKind?: 'outputCallback' | 'processing' | null;
    stalledMs: number;
    recentLate: number;
    recentUnderflow: number;
    windowSecs: number;
}

export interface EngineRuntimeStats {
    processInput?: { capturedFrames: number; nonzeroFrames: number; failed: boolean; waitingForAudio: boolean; inputRateHz: number; correctionLimitPpm: number };
    preparation?: PreparationSnapshot | null;
    resamplerCohortTiming?: ResamplerCohortTimingSnapshot | null;
    frameTiming?: FrameTimingSnapshot | null;
    resamplerBatchTiming?: ResamplerBatchTimingSnapshot | null;
    latencyMetadata?: LatencyMetadata | null;
    activePluginCount: number;
    enabledPluginCount: number;
    pendingUnloadCount: number;
    burnedLibraryCount: number;
    globalBypass: boolean;
    pluginHealth?: PluginHealthEntry[];
    queueDiagnostics?: QueueDiagnosticsSnapshot | null;
    callbackDiagnostics?: {
        count: number;
        minFrames: number;
        maxFrames: number;
        totalProcessingUs: number;
        maxProcessingUs: number;
    };
    maxJitterUs: number;
    glitchCount: number;
    totalPluginLatencySamples: number;
    totalPluginLatencyMs: number;
    noiseReductionLatencySamples: number;
    noiseReductionLatencyMs: number;
    totalChainLatencySamples: number;
    totalChainLatencyMs: number;
    noiseReductionEnabled: boolean;
    noiseReductionActive: boolean;
    noiseReductionMode: string;
    noiseLearningState: 'idle' | 'capturing' | 'ready' | string;
    noiseLearningProgress: number;
    noiseProfileAvailable: boolean;
    noiseProfileRms: number;
    recommendedNoiseMix: number;
    speechDetected: boolean;
    noiseVoiceGuard: boolean;
    noiseControlStrength: number;
    builtInEffectsEnabled: boolean;
    builtInEffectsPreset: string;
    builtInEffectsAmount: number;
    builtInSinging?: import('./builtinEffects').SingingParams | null;
    builtInReverb?: import('./builtinEffects').ReverbParams | null;
    processingHealth?: ProcessingHealthSnapshot | null;
    builtInDeesser?: import('./builtinEffects').DeEsserParams | null;
}


export interface RestorePluginRequest {
    path: string;
    state: string | null;
    bypassed: boolean;
    muted: boolean;
    gain: number;
    classId?: string;
}
// prepared:falseは停止中の復元成功。次回Startで処理準備される。
export interface RestoredPlugin { id: string; name: string; prepared: boolean; classId?: string; legacyClassAmbiguous?: boolean; channelLayout?: 'stereo' | 'mono' | 'monoToStereo' }
export interface LoadedPlugin { id: string; name: string; classId?: string; legacyClassAmbiguous?: boolean; channelLayout?: 'stereo' | 'mono' | 'monoToStereo' }

import { explicitSessionStartRequired, acknowledgeSessionStart } from '@/lib/temporarySession';
import { isAppHidden, addAppVisibilityListener, removeAppVisibilityListener } from '@/lib/appVisibility';
import {
    beginAudioStateSnapshotRead,
    confirmAudioStreamPoll,
    confirmUnnumberedStreamStopped,
    ensureAudioStreamSubscriptions,
    getAudioStreamSnapshot,
    publishProfileAudioApplied,
    subscribeAudioStreamEvents,
    subscribeAudioStreamState,
} from '@/lib/audioStreamGeneration';
import { delay, every } from './internal/schedule';
import { useMessages } from '../i18n/LocaleProvider';
import { useState, useEffect, useRef, useSyncExternalStore } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { toast } from 'sonner';
import { audioApi, type FrontendBootstrapReply } from '../api/audio';
import { REVIEW_KEY } from '../api/migration';
import { readAudioPreferences, savedAudioPreferences, deviceIdsForUpdate, type AudioPreferences as AudioConfig } from '../lib/audioPreferences';

let initializationPromise: Promise<FrontendBootstrapReply> | null = null;

function readSavedRates(rawJson: string | null): { sampleRate?: number; bufferSize?: number } | null {
    if (!rawJson) return null;
    const parsed: unknown = JSON.parse(rawJson);
    if (typeof parsed !== 'object' || parsed === null) return null;
    const record = parsed as Record<string, unknown>;
    return {
        sampleRate: typeof record.sampleRate === 'number' ? record.sampleRate : undefined,
        bufferSize: typeof record.bufferSize === 'number' ? record.bufferSize : undefined,
    };
}

function readStartedAudioMetrics(payload: unknown): { sampleRate: number; bufferSize: number } | null {
    if (typeof payload !== 'object' || payload === null) return null;
    const record = payload as { sample_rate?: unknown; buffer_size?: unknown };
    if (typeof record.sample_rate !== 'number' || typeof record.buffer_size !== 'number') return null;
    return { sampleRate: record.sample_rate, bufferSize: record.buffer_size };
}

export const useAudioConfig = (onWizardRequired: () => void, onOpenSettings?: () => void) => {
    const t = useMessages();
    const tRef = useRef(t);
    const onWizardRequiredRef = useRef(onWizardRequired);
    const onOpenSettingsRef = useRef(onOpenSettings);
    useEffect(() => {
        tRef.current = t;
        onWizardRequiredRef.current = onWizardRequired;
        onOpenSettingsRef.current = onOpenSettings;
    });
    const [audioConfig, setAudioConfig] = useState<AudioConfig>({ host: '' });
    const [isInitializing, setIsInitializing] = useState(true);
    const isEngineRunning = useSyncExternalStore(
        subscribeAudioStreamState,
        () => getAudioStreamSnapshot().running,
        () => getAudioStreamSnapshot().running,
    );
    const [engineProcessReady, setEngineProcessReady] = useState<boolean | null>(null);
    // 初期化と定期取得で共用し、古い応答よりイベント通知を優先する。
    const engineRevision = useRef(0);
    const stopRevision = useRef(0);
    const initializationStarted = useRef(false);
    const initializationActive = useRef(true);

    const handleConfigUpdate = (config: Partial<AudioConfig> & { host: string }, options?: { audioStarted: true }) => {
        const { host, input, output, sampleRate, bufferSize, inputChannels } = config;
        const outputRouting = config.outputRouting ?? audioConfig.outputRouting;

        const channels: [number, number] | undefined =
            host.toLowerCase() === 'asio' ? (inputChannels ?? audioConfig.inputChannels) : [0, 1];

        setAudioConfig(prev => ({
            ...prev,
            host,
            input: config.inputSource?.kind === 'process_loopback' ? undefined : input ?? prev.input,
            inputSource: 'inputSource' in config ? config.inputSource : prev.inputSource,
            output: output ?? prev.output,
            sampleRate: sampleRate ?? prev.sampleRate,
            bufferSize: bufferSize ?? prev.bufferSize,
            inputChannels: channels,
            outputRouting,
            ...deviceIdsForUpdate(prev, config),
        }));

        // Save User Preference to localStorage immediately on manual update
        const newConfig = {
            host,
            input: config.inputSource?.kind === 'process_loopback' ? undefined : input ?? audioConfig.input,
            inputSource: 'inputSource' in config ? config.inputSource : audioConfig.inputSource,
            output: output ?? audioConfig.output,
            sampleRate: sampleRate ?? audioConfig.sampleRate,
            bufferSize: bufferSize ?? audioConfig.bufferSize,
            inputChannels: channels,
            outputRouting,
            ...deviceIdsForUpdate(audioConfig, config),
        };
        localStorage.setItem('vst_host_audio_config', JSON.stringify(newConfig));
        const acknowledge = options?.audioStarted ? acknowledgeSessionStart() : Promise.resolve();
        // 入力ペアなどの設定保存だけでは、移行確認とVST復元を開始しない。
        if (options?.audioStarted && localStorage.getItem(REVIEW_KEY) === 'true') {
            // 保存済み選択とチャンネル適用が揃った後に、永続マーカーを解除する。
            // 失敗時は確認待ちを保持し、再試行と次回起動の確認を可能にする。
            return acknowledge.then(() => invoke('migration_complete_review')).then(() => {
                localStorage.removeItem(REVIEW_KEY);
                window.dispatchEvent(new Event('migration-review-completed'));
            });
        }
        return acknowledge;
    };

    // 初回の自動開始はHost寿命gateが調停する。画面は通常Start/pair setterを送らない。
    useEffect(() => {
        initializationActive.current = true;
        if (initializationStarted.current) return () => { initializationActive.current = false; };
        initializationStarted.current = true;
        let cancelInitTimer: (() => void) | undefined;
        const init = async () => {
            let config = readAudioPreferences();
            let recovered: AudioConfig | null = null;
            if (!config) {
                try {
                    const saved = await audioApi.getSavedAudioConfig();
                    if (!initializationActive.current) return;
                    // 読み込み待ち中に行われた手動保存を、古いnative設定で上書きしない。
                    config = readAudioPreferences();
                    if (!config && saved) recovered = savedAudioPreferences(saved);
                } catch { /* 保存先の読取失敗でも元ファイルとWebViewの値を変更しない。 */ }
            }
            if (!initializationActive.current) return;
            if (recovered) {
                // 表示を復帰するだけで、保存・Start・移行確認完了には読み替えない。
                const restored = recovered;
                setAudioConfig(previous => previous.host ? previous : restored);
            }
            if (explicitSessionStartRequired() || localStorage.getItem(REVIEW_KEY) === 'true') {
                try {
                    const saved = readAudioPreferences();
                    if (saved && typeof saved.host === 'string') setAudioConfig(saved);
                } catch (error) { console.error('移行した音声設定を読み取れませんでした', error); }
                confirmUnnumberedStreamStopped(beginAudioStateSnapshotRead());
                setIsInitializing(false); onOpenSettingsRef.current?.(); return;
            }
            if (recovered) onOpenSettingsRef.current?.();
            if (!recovered && !localStorage.getItem('vst_host_wizard_done')) onWizardRequiredRef.current();
            if (config?.host) {
                if (config.host.toLowerCase() !== 'asio') config.inputChannels = [0, 1];
                config.sampleRate ||= 48000;
                config.bufferSize = !config.bufferSize || config.bufferSize > 4096 ? 512 : config.bufferSize;
                setAudioConfig(config);
            }
            let request = engineRevision.current;
            const stopAtInitialization = stopRevision.current;
            const current = () => initializationActive.current && stopAtInitialization === stopRevision.current;
            try {
                const firstConsumer = initializationPromise === null;
                if (!initializationPromise) {
                    initializationPromise = audioApi.frontendBootstrap({
                        config: config?.host ? { host: config.host, input: config.input, output: config.output,
                            inputId: config.inputId, outputId: config.outputId, inputSource: config.inputSource,
                            sampleRate: config.sampleRate, bufferSize: config.bufferSize, inputChannels: config.inputChannels,
                            outputRouting: config.outputRouting } : null,
                        inputGain: Number(localStorage.getItem('vst_host_input_gain') ?? '100') / 100,
                        outputGain: Number(localStorage.getItem('vst_host_output_gain') ?? '100') / 100,
                    });
                }
                const bootstrap = await initializationPromise;
                if (!current()) return;
                if (bootstrap?.error) throw new Error(bootstrap.error);
                if (!config?.host) return;
                await ensureAudioStreamSubscriptions();
                if (!current()) return;
                let snapshot: { state: Awaited<ReturnType<typeof audioApi.getAudioState>>; streamRunning: boolean } | null = null;
                // warmup通知で古くなったsnapshotだけ最大3回取り直す。bootstrap自体は再送しない。
                for (let attempt = 0; attempt < 3; attempt += 1) {
                    if (!current()) return;
                    request = engineRevision.current;
                    const preStateEpoch = beginAudioStateSnapshotRead();
                    try {
                        const state = await audioApi.getAudioState();
                        if (!current()) return;
                        if (request !== engineRevision.current) continue;
                        const postStateEpoch = beginAudioStateSnapshotRead();
                        const streamRunning = Boolean(state.is_running && state.config
                            && await audioApi.getAudioStreamState().then(value => value.running && !value.streamFailed));
                        if (!current()) return;
                        if (request !== engineRevision.current) continue;
                        confirmAudioStreamPoll(state, streamRunning, preStateEpoch, postStateEpoch);
                        snapshot = { state, streamRunning }; break;
                    } catch (error) {
                        if (!current()) return;
                        if (request !== engineRevision.current) continue;
                        confirmUnnumberedStreamStopped(preStateEpoch);
                        throw error;
                    }
                }
                if (!snapshot) {
                    console.warn('[AudioConfig] 起動状態の変更が続いたため状態取得を中止しました。設定で現在値を確認してください。');
                    return;
                }
                if (snapshot.streamRunning && snapshot.state.config) {
                    const actual = snapshot.state.config;
                    setAudioConfig(previous => ({ ...previous, host: actual.host || previous.host,
                        sampleRate: actual.sample_rate ?? previous.sampleRate, bufferSize: actual.buffer_size ?? previous.bufferSize }));
                    if (firstConsumer && bootstrap?.outcome === 'started') toast.success(tRef.current('audioNotices.engineStarted'));
                }
            } catch (error) {
                if (!current() || request !== engineRevision.current) return;
                console.error('Auto-start failed:', error);
                toast.error(tRef.current('audioNotices.startFailed'), {
                    description: /アクセス.*拒否|0x80070005|access.*denied/i.test(String(error))
                        ? tRef.current('audioNotices.microphonePermission') : tRef.current('audioNotices.checkSettings'),
                    action: onOpenSettingsRef.current
                        ? { label: tRef.current('audioNotices.settings'), onClick: () => onOpenSettingsRef.current?.() }
                        : undefined,
                    duration: 8000,
                });
            } finally {
                if (initializationActive.current) {
                    cancelInitTimer = delay(500, () => { if (initializationActive.current) setIsInitializing(false); });
                }
            }
        };
        void init();
        return () => {
            initializationActive.current = false;
            cancelInitTimer?.();
        };
    }, []);

    // イベント通知と独立した状態取得で、常駐プロセスと実ストリームを区別する。
    useEffect(() => {
        let active = true;
        let checking = false;
        const refresh = async () => {
            if (checking || isAppHidden()) return;
            checking = true;
            await ensureAudioStreamSubscriptions();
            if (!active || isAppHidden()) {
                checking = false;
                return;
            }
            const request = engineRevision.current;
            const preStateEpoch = beginAudioStateSnapshotRead();
            try {
                const process = await audioApi.getAudioState();
                if (!active || request !== engineRevision.current) return;
                if (!process.is_running) {
                    setEngineProcessReady(false);
                    return;
                }
                const postStateEpoch = beginAudioStateSnapshotRead();
                const stream = await audioApi.getAudioStreamState();
                if (!active || request !== engineRevision.current) return;
                const streamRunning = Boolean(process.is_running && process.config && stream.running && !stream.streamFailed);
                confirmAudioStreamPoll(process, streamRunning, preStateEpoch, postStateEpoch);
                setEngineProcessReady(!!process.is_running);
                if (process.config && stream.running && !stream.streamFailed) {
                    const config = process.config;
                    setAudioConfig(prev => ({ ...prev, host: config.host, sampleRate: config.sample_rate ?? prev.sampleRate, bufferSize: config.buffer_size ?? prev.bufferSize }));
                }
            } catch {
                if (active && request === engineRevision.current) {
                    setEngineProcessReady(null);
                    confirmUnnumberedStreamStopped(preStateEpoch);
                }
            } finally { checking = false; }
        };
        const stop = () => {
            engineRevision.current += 1;
            stopRevision.current += 1;
        };
        const unsubscribe = subscribeAudioStreamEvents({
            onStarted: payload => {
                engineRevision.current += 1;
                setEngineProcessReady(true);
                const metrics = readStartedAudioMetrics(payload);
                if (!metrics) return;
                const { sampleRate: actualSr, bufferSize: actualBs } = metrics;
                try {
                    const saved = readSavedRates(localStorage.getItem('vst_host_audio_config'));
                    if (saved) {
                        const reqSr = saved.sampleRate;
                        const reqBs = saved.bufferSize;
                        const srMismatch = reqSr && reqSr !== actualSr;
                        const bsMismatch = reqBs && reqBs !== actualBs;
                        if (srMismatch || bsMismatch) {
                            toast.info(tRef.current('audioNotices.adjusted', { rate: actualSr, buffer: actualBs }));
                        }
                    }
                } catch {
                    // ignore
                }
                setAudioConfig(prev => {
                    if (prev.sampleRate === actualSr && prev.bufferSize === actualBs) return prev;
                    return { ...prev, sampleRate: actualSr, bufferSize: actualBs };
                });
            },
            onStopped: stop,
            onError: stop,
            onStreamError: stop,
            onEngineExited: stop,
        });
        void refresh();
        const stopPolling = every(2000, () => void refresh());
        const visibility = () => { if (isAppHidden()) engineRevision.current += 1; else void refresh(); };
        addAppVisibilityListener(visibility);
        return () => {
            active = false;
            stopPolling();
            removeAppVisibilityListener(visibility);
            unsubscribe();
        };
    }, []);

    // プロファイル適用後のオーディオ設定同期
    useEffect(() => {
        const handler = (e: Event) => {
            const ac = (e as CustomEvent<{
                host: string;
                inputDevice?: string;
                outputDevice?: string;
                sampleRate: number;
                bufferSize: number;
                inputChannels?: number[];
                outputRouting?: import('@/lib/audioChannelRouting').OutputRouting;
            }>).detail;
            if (!ac) return;
            setAudioConfig(prev => ({
                ...prev,
                host: ac.host,
                input: ac.inputDevice ?? prev.input,
                output: ac.outputDevice ?? prev.output,
                sampleRate: ac.sampleRate,
                bufferSize: ac.bufferSize,
                inputChannels: ac.inputChannels?.length === 2
                    ? [ac.inputChannels[0], ac.inputChannels[1]] as [number, number]
                    : prev.inputChannels,
                outputRouting: ac.outputRouting ?? { mode: 'legacy' },
            }));
            publishProfileAudioApplied();
        };
        window.addEventListener('profile-audio-applied', handler);
        return () => window.removeEventListener('profile-audio-applied', handler);
    }, []);

    return {
        audioConfig,
        setAudioConfig,
        handleConfigUpdate,
        isInitializing,
        isEngineRunning,
        engineProcessReady
    };
};

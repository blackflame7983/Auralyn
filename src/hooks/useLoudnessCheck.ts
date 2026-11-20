import { useCallback, useEffect, useRef, useState } from 'react';
import { listen } from '@tauri-apps/api/event';
import { audioApi } from '@/api/audio';
import { notice, type SettingsNotice } from '@/components/features/AudioSettings/settingsNotice';
import {
    classifyLoudness,
    DEFAULT_TARGET,
    type LoudnessReading,
    type Verdict,
} from '@/components/features/LevelMeter/loudnessVerdict';
import { every } from '@/hooks/internal/schedule';
import { addAppVisibilityListener, isAppHidden, removeAppVisibilityListener } from '@/lib/appVisibility';
import { ensureAudioStreamSubscriptions, subscribeAudioStreamEvents } from '@/lib/audioStreamGeneration';

let nextMeasurement = Date.now();
// ライフサイクルによる停止と、新しい開始のIPC適用順をそろえる。
let measurementCommands = Promise.resolve();
function requestMeasurement(id: number | null) {
    const request = measurementCommands.then(() => audioApi.setLoudnessMeasurement(id));
    measurementCommands = request.catch(() => {});
    return request;
}

interface UseLoudnessCheckOptions {
    running: boolean;
    stateKnown: boolean;
    enabled: boolean;
    music: boolean;
    request?: { id: number; action: 'start' | 'stop' };
    onStateChange?: (state: { active: boolean; busy: boolean; stopUnconfirmed: boolean }) => void;
}

export function useLoudnessCheck({
    running,
    stateKnown,
    enabled,
    music,
    request,
    onStateChange,
}: UseLoudnessCheckOptions) {
    const musicRef = useRef(music);
    musicRef.current = music;
    const [autoGainOpen, setAutoGainOpen] = useState(false);
    useEffect(() => { if (music) setAutoGainOpen(false); }, [music]);
    const [visible, setVisible] = useState(() => !isAppHidden());
    const available = enabled && visible;
    useEffect(() => { if (!available || !running) setAutoGainOpen(false); }, [available, running]);
    useEffect(() => {
        const update = () => setVisible(!isAppHidden());
        addAppVisibilityListener(update);
        return () => removeAppVisibilityListener(update);
    }, []);

    const [active, setActive] = useState(false);
    const [busy, setBusy] = useState(false);
    const [target, setTarget] = useState(DEFAULT_TARGET);
    const [reading, setReading] = useState<LoudnessReading | null>(null);
    const [verdict, setVerdict] = useState<Verdict | null>(null);
    const [error, setError] = useState<SettingsNotice>('');
    const [stale, setStale] = useState(false);
    const [stopUnconfirmed, setStopUnconfirmed] = useState(false);
    const consumedRequest = useRef<number | null>(null);
    const heading = useRef<HTMLHeadingElement>(null);
    const id = useRef<number | null>(null);
    const generation = useRef(0);
    const pending = useRef(false);
    const suppressReading = useRef(false);
    const lastEvent = useRef(0);
    const current = useRef<Verdict | null>(null);
    const candidate = useRef<{ verdict: Verdict | null; since: number }>({
        verdict: null,
        since: 0,
    });
    const targetRef = useRef(target);
    targetRef.current = target;

    const clear = useCallback(() => {
        current.current = null;
        candidate.current = { verdict: null, since: 0 };
        setReading(null);
        setVerdict(null);
        setStale(false);
    }, []);
    const invalidate = useCallback(() => {
        generation.current += 1;
        id.current = null;
        pending.current = false;
        suppressReading.current = false;
        setBusy(false);
        setActive(false);
        setStopUnconfirmed(false);
        setError('');
        clear();
    }, [clear]);

    useEffect(() => {
        let disposed = false;
        const handleStreamEvent = (isStreamError: boolean) => {
            if (disposed) return;
            // 入力エラーは出力や測定の停止を保証しない。
            const confirmStop =
                isStreamError &&
                (id.current !== null || pending.current || suppressReading.current);
            invalidate();
            if (!confirmStop) {
                // 停止・デバイス再起動後に古い測定を継続しない。
                void requestMeasurement(null).catch(() => {});
                return;
            }
            const operation = generation.current;
            pending.current = true;
            suppressReading.current = true;
            setActive(true);
            setBusy(true);
            void requestMeasurement(null)
                .then(() => {
                    if (generation.current !== operation) return;
                    suppressReading.current = false;
                    setActive(false);
                })
                .catch(() => {
                    if (generation.current !== operation) return;
                    setStopUnconfirmed(true);
                    setError(notice('loudness.statusFailed'));
                })
                .finally(() => {
                    if (generation.current !== operation) return;
                    pending.current = false;
                    setBusy(false);
                });
        };
        const loudnessSub = listen<LoudnessReading>('audio-loudness', ({ payload }) => {
            if (
                disposed ||
                suppressReading.current ||
                id.current === null ||
                payload.id !== id.current
            ) {
                return;
            }
            lastEvent.current = performance.now();
            setStale(false);
            setReading(payload);
            const next = musicRef.current ? null : classifyLoudness(payload, targetRef.current, current.current);
            const now = performance.now();
            if (next === null) {
                current.current = null;
                candidate.current = { verdict: null, since: now };
                setVerdict(null);
                return;
            }
            if (candidate.current.verdict !== next) {
                candidate.current = { verdict: next, since: now };
            }
            // 過大ピークは即時、それ以外は同じ判定が800ms続いたときに切り替える。
            if (
                (payload.true_peak_dbtp ?? -Infinity) > -1 ||
                now - candidate.current.since >= 800
            ) {
                current.current = next;
                setVerdict(next);
            }
        });
        const unsubscribeAudio = subscribeAudioStreamEvents({
            onStarted: () => handleStreamEvent(false),
            onStopped: () => handleStreamEvent(false),
            onError: () => handleStreamEvent(false),
            onStreamError: () => handleStreamEvent(true),
        });
        void Promise.all([loudnessSub, ensureAudioStreamSubscriptions()]).catch(() => {});
        return () => {
            disposed = true;
            generation.current += 1;
            id.current = null;
            unsubscribeAudio();
            void loudnessSub.then(unlisten => unlisten()).catch(() => {});
            void requestMeasurement(null).catch(() => {});
        };
    }, [invalidate]);

    useEffect(() => {
        if (available && running) return;
        clear();
        // 取得失敗もrunning=falseになる。停止済みとは扱わず、測定の停止応答を確認する。
        // 既に停止待機中・停止未確認の場合は、その処理と再試行の導線を維持する。
        if (suppressReading.current || (id.current === null && !pending.current)) return;
        const operation = ++generation.current;
        pending.current = true;
        suppressReading.current = true;
        setActive(true);
        setBusy(true);
        setError('');
        void requestMeasurement(null)
            .then(() => {
                if (generation.current !== operation) return;
                id.current = null;
                suppressReading.current = false;
                setActive(false);
                setStopUnconfirmed(false);
            })
            .catch(() => {
                if (generation.current !== operation) return;
                setStopUnconfirmed(true);
                setError(notice('loudness.statusFailed'));
            })
            .finally(() => {
                if (generation.current !== operation) return;
                pending.current = false;
                setBusy(false);
            });
    }, [available, running, clear]);

    useEffect(() => {
        if (!active) return;
        return every(500, () => {
            if (performance.now() - lastEvent.current > 1500) {
                current.current = null;
                candidate.current = { verdict: null, since: 0 };
                setVerdict(null);
                setReading(null);
                setStale(true);
            }
        });
    }, [active]);

    const toggle = async () => {
        if (pending.current) return;
        pending.current = true;
        const operation = ++generation.current;
        setBusy(true);
        setError('');
        clear();
        const next = active ? null : ++nextMeasurement;
        suppressReading.current = next === null;
        // 停止が失敗したときは、元の測定IDと停止再試行の導線を保持する。
        if (next !== null) id.current = next;
        lastEvent.current = performance.now();
        try {
            await requestMeasurement(next);
            // 起動・停止イベントが先に届いた場合の古い応答を採用しない。
            if (generation.current !== operation) return;
            id.current = next;
            setActive(next !== null);
            setStopUnconfirmed(false);
        } catch {
            if (generation.current !== operation) return;
            // 開始応答を失った場合も測定開始済みの可能性があるため、停止で確認する。
            suppressReading.current = true;
            setActive(true);
            setStopUnconfirmed(true);
            setError(notice('loudness.statusFailed'));
        } finally {
            if (generation.current === operation) {
                pending.current = false;
                setBusy(false);
            }
        }
    };

    useEffect(() => {
        onStateChange?.({ active, busy, stopUnconfirmed });
    }, [active, busy, stopUnconfirmed, onStateChange]);

    const requestContext = useRef({ active, toggle });
    requestContext.current = { active, toggle };
    // 表示や復元ではなく、利用者の新しい要求だけを一度消費する。
    useEffect(() => {
        if (!request || consumedRequest.current === request.id) return;
        consumedRequest.current = request.id;
        const ctx = requestContext.current;
        if (request.action === 'start' && (!available || !running || !stateKnown || ctx.active || pending.current)) return;
        if (request.action === 'stop' && (!ctx.active || pending.current)) return;
        heading.current?.scrollIntoView?.({ block: 'start' });
        heading.current?.focus({ preventScroll: true });
        void ctx.toggle();
    }, [request, available, running, stateKnown]);

    return {
        autoGainOpen,
        setAutoGainOpen,
        available,
        active,
        busy,
        target,
        setTarget,
        reading,
        verdict,
        error,
        stale,
        stopUnconfirmed,
        heading,
        clear,
        toggle,
    };
}

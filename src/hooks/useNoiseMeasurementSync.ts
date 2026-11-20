import { useEffect, useRef, type Dispatch, type MutableRefObject, type SetStateAction } from 'react';
import { listen } from '@tauri-apps/api/event';
import { noiseMeasurementApi, type NoiseMeasurementSnapshot } from '@/api/noiseMeasurement';
import { every } from '@/hooks/internal/schedule';
import { addAppVisibilityListener, isAppHidden, removeAppVisibilityListener } from '@/lib/appVisibility';
import { ensureAudioStreamSubscriptions, subscribeAudioStreamEvents } from '@/lib/audioStreamGeneration';

const validStates = new Set<NoiseMeasurementSnapshot['state']>([
    'idle', 'capturing', 'review', 'approved', 'invalid', 'stale',
]);

interface NoiseMeasurementSyncOptions {
    active: MutableRefObject<boolean>;
    serial: MutableRefObject<number>;
    writing: MutableRefObject<boolean>;
    reading: MutableRefObject<boolean>;
    owned: MutableRefObject<{ epoch: string; generation: string } | null>;
    conditionEvents: MutableRefObject<number>;
    lastGeneration: MutableRefObject<string | null>;
    cancelOwned: () => void;
    setQuiet: Dispatch<SetStateAction<boolean>>;
    setSnapshot: Dispatch<SetStateAction<NoiseMeasurementSnapshot | null>>;
    setError: Dispatch<SetStateAction<boolean>>;
}

export function useNoiseMeasurementSync(options: NoiseMeasurementSyncOptions): void {
    const optionsRef = useRef(options);
    optionsRef.current = options;
    useEffect(() => {
        const ctx = optionsRef.current;
        ctx.active.current = true;
        let live = true;
        const refresh = async () => {
            if (!live || isAppHidden() || ctx.writing.current || ctx.reading.current) return;
            ctx.reading.current = true;
            const version = ctx.serial.current;
            try {
                const next = await noiseMeasurementApi.request({ action: 'snapshot' });
                if (live && ctx.active.current && version === ctx.serial.current && !isAppHidden()) {
                    if (!next || typeof next.generation !== 'string' || !validStates.has(next.state)) throw Error('Unknown measurement state');
                    if (ctx.lastGeneration.current !== `${next.epoch}:${next.generation}`) ctx.setQuiet(false);
                    ctx.lastGeneration.current = `${next.epoch}:${next.generation}`;
                    ctx.setSnapshot(next);
                    ctx.setError(false);
                    if (next.state !== 'capturing') ctx.owned.current = null;
                }
            } catch {
                if (ctx.active.current && version === ctx.serial.current) {
                    ctx.setSnapshot(null);
                    ctx.setError(true);
                }
            } finally {
                ctx.reading.current = false;
            }
        };
        const hidden = () => {
            ctx.serial.current++;
            ctx.setQuiet(false);
            if (isAppHidden()) {
                ctx.cancelOwned();
                ctx.setSnapshot(null);
            } else {
                void refresh();
            }
        };
        const changed = () => {
            if (!live) return;
            ctx.serial.current++;
            ctx.setQuiet(false);
            ctx.setSnapshot(null);
            void refresh();
        };
        const conditionsChanged = () => {
            if (!live) return;
            ctx.conditionEvents.current++;
            ctx.setQuiet(false);
            ctx.setSnapshot(null);
            // 自分の開始/採用でもHostは条件変更を通知する。所有する開始を自己取消せず、応答後に読み直す。
            if (!ctx.writing.current) {
                ctx.serial.current++;
                void refresh();
            }
        };
        const unsubscribeAudio = subscribeAudioStreamEvents({
            onStarted: changed,
            onStopped: changed,
            onError: changed,
            onStreamError: changed,
        });
        const conditionsSub = listen('audio-conditions-changed', conditionsChanged);
        void Promise.all([conditionsSub, ensureAudioStreamSubscriptions()]).catch(() => {});
        const stopPolling = every(500, () => { void refresh(); });
        addAppVisibilityListener(hidden);
        void refresh();
        return () => {
            live = false;
            ctx.active.current = false;
            ctx.serial.current++;
            ctx.cancelOwned();
            stopPolling();
            removeAppVisibilityListener(hidden);
            unsubscribeAudio();
            void conditionsSub.then(stop => stop()).catch(() => {});
        };
    }, []);
}

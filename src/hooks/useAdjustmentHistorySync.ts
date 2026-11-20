import { useEffect, useRef, type Dispatch, type MutableRefObject, type SetStateAction } from 'react';
import { listen } from '@tauri-apps/api/event';
import { delay } from '@/hooks/internal/schedule';
import { addAppVisibilityListener, removeAppVisibilityListener } from '@/lib/appVisibility';
import { ensureAudioStreamSubscriptions, subscribeAudioStreamEvents } from '@/lib/audioStreamGeneration';

interface AdjustmentHistorySyncOptions {
    alive: MutableRefObject<boolean>;
    generation: MutableRefObject<number>;
    setKnown: Dispatch<SetStateAction<boolean>>;
    setEventsReady: Dispatch<SetStateAction<boolean>>;
    setFailed: Dispatch<SetStateAction<boolean>>;
    setStream: Dispatch<SetStateAction<'running' | 'stopped' | 'failed' | null>>;
}

export function pauseAdjustmentPoll(ms: number): Promise<void> {
    return new Promise(resolve => { delay(ms, resolve); });
}

export function useAdjustmentHistorySync(options: AdjustmentHistorySyncOptions): void {
    const optionsRef = useRef(options);
    optionsRef.current = options;

    useEffect(() => {
        const ctx = optionsRef.current;
        ctx.alive.current = true;
        const invalidate = () => {
            ctx.generation.current++;
            ctx.setKnown(false);
            ctx.setFailed(false);
            ctx.setStream(null);
        };
        const unsubscribeAudio = subscribeAudioStreamEvents({
            onStarted: invalidate,
            onStopped: invalidate,
            onStreamError: invalidate,
            onError: invalidate,
        });
        const native = [
            listen('audio-conditions-changed', invalidate),
            listen('global-bypass-changed', invalidate),
        ];
        void Promise.all([...native, ensureAudioStreamSubscriptions()])
            .then(() => { if (ctx.alive.current) ctx.setEventsReady(true); })
            .catch(() => {
                if (ctx.alive.current) {
                    ctx.setKnown(false);
                    ctx.setEventsReady(false);
                }
            });
        window.addEventListener('profile-fx-applied', invalidate);
        window.addEventListener('output-gain-sync', invalidate);
        addAppVisibilityListener(invalidate);
        return () => {
            ctx.alive.current = false;
            ctx.generation.current++;
            unsubscribeAudio();
            native.forEach(entry => void entry.then(stop => stop()).catch(() => {}));
            window.removeEventListener('profile-fx-applied', invalidate);
            window.removeEventListener('output-gain-sync', invalidate);
            removeAppVisibilityListener(invalidate);
        };
    }, []);
}

import { useEffect, useRef, type Dispatch, type MutableRefObject, type SetStateAction } from 'react';
import { addAppVisibilityListener, isAppHidden, removeAppVisibilityListener } from '@/lib/appVisibility';
import { ensureAudioStreamSubscriptions, subscribeAudioStreamEvents } from '@/lib/audioStreamGeneration';
import type { MessageKey } from '@/i18n/messages';

interface RecoveryActionsSyncOptions {
    alive: MutableRefObject<boolean>;
    generation: MutableRefObject<number>;
    setEventsReady: Dispatch<SetStateAction<boolean>>;
    setStream: Dispatch<SetStateAction<'unknown' | 'running' | 'stopped' | 'failed'>>;
    setDiagnostics: Dispatch<SetStateAction<MessageKey[]>>;
}

export function useRecoveryActionsSync(options: RecoveryActionsSyncOptions): void {
    const optionsRef = useRef(options);
    optionsRef.current = options;

    useEffect(() => {
        const ctx = optionsRef.current;
        ctx.alive.current = true;
        ctx.setEventsReady(false);
        let active = true;
        const invalidate = () => {
            if (!active) return;
            ctx.generation.current++;
            ctx.setStream('unknown');
            ctx.setDiagnostics([]);
        };
        const hidden = () => { if (isAppHidden()) invalidate(); };
        const unsubscribeAudio = subscribeAudioStreamEvents({
            onStarted: invalidate,
            onStopped: invalidate,
            onError: invalidate,
            onStreamError: invalidate,
        });
        void ensureAudioStreamSubscriptions()
            .then(() => { if (active) ctx.setEventsReady(true); })
            .catch(() => {
                if (active) {
                    invalidate();
                    ctx.setEventsReady(false);
                }
            });
        addAppVisibilityListener(hidden);
        return () => {
            active = false;
            ctx.alive.current = false;
            ctx.generation.current++;
            removeAppVisibilityListener(hidden);
            unsubscribeAudio();
        };
    }, []);
}

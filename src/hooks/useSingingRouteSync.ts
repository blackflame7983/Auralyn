import { useEffect, useRef } from 'react';
import { listen } from '@tauri-apps/api/event';
import { ensureAudioStreamSubscriptions, subscribeAudioStreamEvents } from '@/lib/audioStreamGeneration';

export function useSingingRouteSync(fingerprint: string, onReset: () => void): void {
    const onResetRef = useRef(onReset);
    onResetRef.current = onReset;

    useEffect(() => {
        onResetRef.current();
    }, [fingerprint]);

    useEffect(() => {
        const invalidate = () => { onResetRef.current(); };
        const unsubscribeAudio = subscribeAudioStreamEvents({
            onStarted: invalidate,
            onStopped: invalidate,
            onError: invalidate,
            onStreamError: invalidate,
        });
        const conditionsSub = listen('audio-conditions-changed', invalidate);
        void Promise.all([conditionsSub, ensureAudioStreamSubscriptions()]).catch(() => {});
        return () => {
            unsubscribeAudio();
            void conditionsSub.then(stop => stop()).catch(() => {});
        };
    }, []);
}

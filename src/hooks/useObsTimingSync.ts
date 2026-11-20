import { useEffect, useRef, type MutableRefObject } from 'react';
import { listen } from '@tauri-apps/api/event';
import { ensureAudioStreamSubscriptions, subscribeAudioStreamEvents } from '@/lib/audioStreamGeneration';

interface ObsTimingSyncOptions {
    obsInUse: boolean;
    mixed: boolean;
    contextKey: string;
    alive: MutableRefObject<boolean>;
    revision: MutableRefObject<number>;
    connectionRevision: MutableRefObject<number>;
    refreshConnection: () => Promise<void>;
    onObsUnused: () => void;
    onInvalidateContext: () => void;
    onSubscriptionError: () => void;
    onContextChanged: () => void;
}

export function useObsTimingSync({
    obsInUse,
    mixed,
    contextKey,
    alive,
    revision,
    connectionRevision,
    refreshConnection,
    onObsUnused,
    onInvalidateContext,
    onSubscriptionError,
    onContextChanged,
}: ObsTimingSyncOptions): void {
    const callbacksRef = useRef({ onObsUnused, onInvalidateContext, onSubscriptionError, onContextChanged });
    callbacksRef.current = { onObsUnused, onInvalidateContext, onSubscriptionError, onContextChanged };

    useEffect(() => {
        void refreshConnection();
        if (!obsInUse) {
            revision.current += 1;
            callbacksRef.current.onObsUnused();
        }
    }, [refreshConnection, obsInUse, revision]);

    useEffect(() => {
        alive.current = true;
        const invalidateContext = () => {
            if (!alive.current) return;
            revision.current += 1;
            callbacksRef.current.onInvalidateContext();
        };
        const unsubscribeAudio = subscribeAudioStreamEvents({
            onStarted: invalidateContext,
            onStopped: invalidateContext,
            onStreamError: invalidateContext,
            onError: invalidateContext,
        });
        const native = [
            listen('obs://timing-invalidated', () => {
                if (!alive.current) return;
                invalidateContext();
                void refreshConnection();
            }),
            listen('global-bypass-changed', invalidateContext),
            listen('audio-conditions-changed', invalidateContext),
        ];
        void Promise.all([...native, ensureAudioStreamSubscriptions()]).catch(() => {
            if (alive.current) callbacksRef.current.onSubscriptionError();
        });
        window.addEventListener('profile-fx-applied', invalidateContext);
        return () => {
            alive.current = false;
            revision.current += 1;
            window.removeEventListener('profile-fx-applied', invalidateContext);
            connectionRevision.current += 1;
            unsubscribeAudio();
            native.forEach(subscription => { void subscription.then(stop => stop()).catch(() => {}); });
        };
    }, [alive, connectionRevision, refreshConnection, revision]);

    useEffect(() => {
        revision.current += 1;
        callbacksRef.current.onContextChanged();
    }, [mixed, contextKey, revision]);
}

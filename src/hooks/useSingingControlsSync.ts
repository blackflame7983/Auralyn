import { useEffect, type Dispatch, type MutableRefObject, type SetStateAction } from 'react';
import { audioApi } from '@/api/audio';
import { every } from '@/hooks/internal/schedule';
import { addAppVisibilityListener, isAppHidden, removeAppVisibilityListener } from '@/lib/appVisibility';
import { ensureAudioStreamSubscriptions, subscribeAudioStreamEvents } from '@/lib/audioStreamGeneration';

interface SingingControlsSyncOptions {
    running?: boolean;
    pending?: boolean;
    suspendActivation: boolean;
    activate: () => () => void;
    refresh: () => Promise<unknown>;
    setObservedRunning: Dispatch<SetStateAction<boolean | undefined>>;
    refreshStream: MutableRefObject<() => void>;
}

export function useSingingControlsSync({
    running,
    pending,
    suspendActivation,
    activate,
    refresh,
    setObservedRunning,
    refreshStream,
}: SingingControlsSyncOptions): void {
    useEffect(() => {
        if (running !== undefined) return;
        let disposed = false;
        let generation = 0;
        let fetching = false;
        let refreshNeeded = false;
        const refreshStatus = async () => {
            if (disposed || isAppHidden()) return;
            const requested = ++generation;
            if (fetching) {
                refreshNeeded = true;
                return;
            }
            fetching = true;
            try {
                const value = await audioApi.getAudioStreamState();
                if (!disposed && requested === generation) {
                    setObservedRunning(value && typeof value.running === 'boolean' && typeof value.streamFailed === 'boolean'
                        ? value.running && !value.streamFailed
                        : undefined);
                }
            } catch {
                if (!disposed && requested === generation) setObservedRunning(undefined);
            } finally {
                fetching = false;
                if (refreshNeeded && !disposed) {
                    refreshNeeded = false;
                    void refreshStatus();
                }
            }
        };
        const stopped = () => {
            if (!disposed) {
                generation += 1;
                refreshNeeded = false;
                setObservedRunning(false);
            }
        };
        const started = () => {
            if (!disposed) {
                setObservedRunning(undefined);
                void refreshStatus();
            }
        };
        const unsubscribeAudio = subscribeAudioStreamEvents({
            onStarted: started,
            onStopped: stopped,
            onStreamError: stopped,
            onError: stopped,
        });
        void ensureAudioStreamSubscriptions()
            .then(() => { if (!disposed) void refreshStatus(); })
            .catch(() => { if (!disposed) setObservedRunning(undefined); });
        refreshStream.current = () => { void refreshStatus(); };
        const stopPolling = every(1000, () => { if (!fetching) void refreshStatus(); });
        const visibility = () => {
            if (isAppHidden()) {
                generation += 1;
                setObservedRunning(undefined);
            } else {
                void refreshStatus();
            }
        };
        addAppVisibilityListener(visibility);
        return () => {
            disposed = true;
            generation += 1;
            refreshStream.current = () => {};
            stopPolling();
            removeAppVisibilityListener(visibility);
            unsubscribeAudio();
        };
    }, [running, refreshStream, setObservedRunning]);

    useEffect(() => {
        if (suspendActivation) return;
        const release = activate();
        void refresh();
        return release;
    }, [activate, refresh, suspendActivation]);

    useEffect(() => {
        if (!pending) return;
        const pollPending = () => { if (!isAppHidden()) void refresh(); };
        const stopPolling = every(250, pollPending);
        addAppVisibilityListener(pollPending);
        return () => {
            stopPolling();
            removeAppVisibilityListener(pollPending);
        };
    }, [pending, refresh]);
}

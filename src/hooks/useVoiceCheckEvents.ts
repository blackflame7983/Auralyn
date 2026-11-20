import { useEffect, useRef } from 'react';
import { listen } from '@tauri-apps/api/event';
import type { VoiceCheckEnvelope, VoiceCheckState } from '@/api/audio';
import { ensureAudioStreamSubscriptions, subscribeAudioStreamEvents } from '@/lib/audioStreamGeneration';

export function useVoiceCheckStreamEvents(
    isOpen: boolean,
    handlers: {
        onReady: () => void;
        onStarted: () => void;
        onStopped: () => void;
        onSubscriptionError: () => void;
    },
): void {
    const handlersRef = useRef(handlers);
    handlersRef.current = handlers;
    useEffect(() => {
        if (!isOpen) return;
        let disposed = false;
        const unsubscribe = subscribeAudioStreamEvents({
            onStarted: () => { if (!disposed) handlersRef.current.onStarted(); },
            onStopped: () => { if (!disposed) handlersRef.current.onStopped(); },
            onError: () => { if (!disposed) handlersRef.current.onStopped(); },
            onStreamError: () => { if (!disposed) handlersRef.current.onStopped(); },
        });
        void ensureAudioStreamSubscriptions()
            .then(() => { if (!disposed) handlersRef.current.onReady(); })
            .catch(() => { if (!disposed) handlersRef.current.onSubscriptionError(); });
        return () => {
            disposed = true;
            unsubscribe();
        };
    }, [isOpen]);
}

export function useVoiceCheckRecordingEvents(
    isOpen: boolean,
    handlers: {
        onState: (state: VoiceCheckState) => void;
        onEnvelope: (envelope: VoiceCheckEnvelope) => void;
        onError: () => void;
    },
): void {
    const handlersRef = useRef(handlers);
    handlersRef.current = handlers;
    useEffect(() => {
        if (!isOpen) return;
        let active = true;
        const unlistenState = listen<VoiceCheckState>('voice-check-state', event => {
            if (active) handlersRef.current.onState(event.payload);
        });
        const unlistenEnvelope = listen<VoiceCheckEnvelope>('voice-check-envelope', event => {
            if (active) handlersRef.current.onEnvelope(event.payload);
        });
        void Promise.all([unlistenState, unlistenEnvelope]).catch(() => {
            if (active) handlersRef.current.onError();
        });
        return () => {
            active = false;
            void unlistenState.then(stop => stop()).catch(() => {});
            void unlistenEnvelope.then(stop => stop()).catch(() => {});
        };
    }, [isOpen]);
}

export function useVoicePreviewInterruptEvents(
    isOpen: boolean,
    handlers: {
        onInterrupt: () => void;
        onConditionsChanged: () => void;
    },
): void {
    const handlersRef = useRef(handlers);
    handlersRef.current = handlers;
    useEffect(() => {
        if (!isOpen) return;
        let listening = true;
        const unsubscribeAudio = subscribeAudioStreamEvents({
            onStopped: () => { if (listening) handlersRef.current.onInterrupt(); },
            onStreamError: () => { if (listening) handlersRef.current.onInterrupt(); },
            onError: () => { if (listening) handlersRef.current.onInterrupt(); },
        });
        const native = [
            listen('global-bypass-changed', () => { if (listening) handlersRef.current.onInterrupt(); }),
            listen('audio-conditions-changed', () => { if (listening) handlersRef.current.onConditionsChanged(); }),
        ];
        void Promise.all([...native, ensureAudioStreamSubscriptions()]).catch(() => {});
        return () => {
            listening = false;
            unsubscribeAudio();
            native.forEach(subscription => { void subscription.then(stop => stop()).catch(() => {}); });
        };
    }, [isOpen]);
}

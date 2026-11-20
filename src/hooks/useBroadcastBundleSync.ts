import { useEffect, useRef, type MutableRefObject } from 'react';
import { listen } from '@tauri-apps/api/event';
import { addAppVisibilityListener, isAppHidden, removeAppVisibilityListener } from '@/lib/appVisibility';
import { ensureAudioStreamSubscriptions, subscribeAudioStreamEvents } from '@/lib/audioStreamGeneration';

interface BroadcastBundleSyncOptions {
    alive: MutableRefObject<boolean>;
    version: MutableRefObject<number>;
    listVersion: MutableRefObject<number>;
    loadInitial: () => void;
    onInvalidatePlan: () => void;
    onContextChanged: () => void;
}

export function useBroadcastBundleSync(options: BroadcastBundleSyncOptions): void {
    const optionsRef = useRef(options);
    optionsRef.current = options;

    useEffect(() => {
        const ctx = optionsRef.current;
        ctx.alive.current = true;
        ctx.loadInitial();
        const invalidatePlan = () => {
            if (!ctx.alive.current) return;
            ctx.version.current += 1;
            ctx.onInvalidatePlan();
            // 自分の適用通知でも変更予定は失効するが、操作結果・Undo履歴は捨てない。
        };
        const unsubscribeAudio = subscribeAudioStreamEvents({
            onStopped: invalidatePlan,
            onStreamError: invalidatePlan,
            onError: invalidatePlan,
        });
        const native = [
            listen('audio-conditions-changed', invalidatePlan),
            listen('obs://timing-invalidated', invalidatePlan),
        ];
        void Promise.all([...native, ensureAudioStreamSubscriptions()]).catch(() => {});
        const contextChanged = () => {
            ctx.version.current++;
            ctx.onContextChanged();
        };
        window.addEventListener('preparation-purpose-changed', contextChanged);
        window.addEventListener('preparation-external-change', contextChanged);
        const hidden = () => {
            if (isAppHidden()) {
                ctx.version.current += 1;
                ctx.onInvalidatePlan();
            }
        };
        addAppVisibilityListener(hidden);
        return () => {
            ctx.alive.current = false;
            ctx.version.current += 1;
            ctx.listVersion.current += 1;
            removeAppVisibilityListener(hidden);
            window.removeEventListener('preparation-purpose-changed', contextChanged);
            window.removeEventListener('preparation-external-change', contextChanged);
            unsubscribeAudio();
            native.forEach(entry => { void entry.then(unlisten => unlisten()).catch(() => {}); });
        };
    }, []);
}

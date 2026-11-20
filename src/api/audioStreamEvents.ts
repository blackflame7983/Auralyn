import { listen } from '@tauri-apps/api/event';

export interface RawAudioStreamEventHandlers {
    onStarted: (payload: unknown) => void;
    onStopped: (payload: unknown) => void;
    onError: (payload: unknown) => void;
    onStreamError: (payload: unknown) => void;
    onLevel: (payload: unknown) => void;
    onEngineExited: (payload: unknown) => void;
}

interface ActiveSubscription {
    cleanedUp: boolean;
    unlisteners: Array<() => void>;
    ready: Promise<void>;
}

let subscriptionRefCount = 0;
let activeSubscription: ActiveSubscription | null = null;

function teardownSubscription(entry: ActiveSubscription): void {
    entry.cleanedUp = true;
    const toUnlisten = entry.unlisteners.splice(0, entry.unlisteners.length);
    for (const unlisten of toUnlisten) {
        unlisten();
    }
}

function startSubscription(handlers: RawAudioStreamEventHandlers): ActiveSubscription {
    const entry: ActiveSubscription = {
        cleanedUp: false,
        unlisteners: [],
        ready: Promise.resolve(),
    };
    activeSubscription = entry;
    const bind = (eventName: string, onPayload: (payload: unknown) => void): Promise<void> =>
        listen(eventName, event => {
            if (entry.cleanedUp || activeSubscription !== entry) return;
            onPayload(event?.payload);
        }).then(unlisten => {
            if (entry.cleanedUp || activeSubscription !== entry) {
                unlisten();
                return;
            }
            entry.unlisteners.push(unlisten);
        });
    entry.ready = Promise.all([
        bind('audio-started', handlers.onStarted),
        bind('audio-stopped', handlers.onStopped),
        bind('audio-error', handlers.onError),
        bind('audio-stream-error', handlers.onStreamError),
        bind('audio-level', handlers.onLevel),
        bind('audio-engine-exited', handlers.onEngineExited),
    ])
        .then(() => undefined)
        .catch(error => {
            if (activeSubscription === entry) {
                activeSubscription = null;
                teardownSubscription(entry);
            }
            throw error;
        });
    // バックグラウンド購読開始だけを行う呼び出しでも未処理拒否にしない。
    void entry.ready.catch(() => {});
    return entry;
}

export function acquireAudioStreamEventTransport(
    handlers: RawAudioStreamEventHandlers,
): () => void {
    subscriptionRefCount += 1;
    if (!activeSubscription) {
        startSubscription(handlers);
    }
    let released = false;
    return () => {
        if (released) return;
        released = true;
        subscriptionRefCount = Math.max(0, subscriptionRefCount - 1);
        if (subscriptionRefCount === 0 && activeSubscription) {
            const entry = activeSubscription;
            activeSubscription = null;
            teardownSubscription(entry);
        }
    };
}

export function ensureAudioStreamEventTransport(
    handlers: RawAudioStreamEventHandlers,
): Promise<void> {
    if (activeSubscription) return activeSubscription.ready;
    if (subscriptionRefCount > 0) {
        return startSubscription(handlers).ready;
    }
    return Promise.resolve();
}

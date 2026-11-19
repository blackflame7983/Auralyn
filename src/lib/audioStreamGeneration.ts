import { listen } from '@tauri-apps/api/event';

export type AudioStreamGeneration = string;

const STREAM_GENERATION_SEGMENTS = /^\d+(?::\d+)*$/;
const POSITIVE_INT = /^\d+$/;

export interface AudioStreamSnapshot {
    running: boolean;
    generation: AudioStreamGeneration | null;
    latest: AudioStreamGeneration | null;
    latestEnded: boolean;
    engineGeneration: number | null;
}

export interface AudioStreamEventHandlers {
    onStarted?: (payload: unknown, generation: AudioStreamGeneration | null) => void;
    onStopped?: (payload: unknown, generation: AudioStreamGeneration | null) => void;
    onError?: (payload: unknown, generation: AudioStreamGeneration | null) => void;
    onStreamError?: (payload: unknown, generation: AudioStreamGeneration | null) => void;
    onLevel?: (payload: unknown, generation: AudioStreamGeneration | null) => void;
    onEngineExited?: (payload: unknown, engineGeneration: number | null) => void;
    onManualStop?: () => void;
}

export function readAudioStreamGeneration(payload: unknown): AudioStreamGeneration | null {
    if (typeof payload !== 'object' || payload === null) return null;
    const record = payload as { stream_generation?: unknown; streamGeneration?: unknown };
    const value = record.stream_generation ?? record.streamGeneration;
    if (typeof value !== 'string') return null;
    const trimmed = value.trim();
    return trimmed.length > 0 ? trimmed : null;
}

export function readAudioEngineGeneration(payload: unknown): number | null {
    if (typeof payload !== 'object' || payload === null) return null;
    const record = payload as { engineGeneration?: unknown; engine_generation?: unknown };
    const value = record.engineGeneration ?? record.engine_generation;
    if (typeof value !== 'number' || !Number.isSafeInteger(value) || value <= 0) return null;
    return value;
}

export function readAudioErrorMessage(payload: unknown): string {
    if (typeof payload === 'string') return payload;
    if (typeof payload === 'object' && payload !== null && 'message' in payload) {
        const message = (payload as { message?: unknown }).message;
        if (typeof message === 'string') return message;
    }
    return '';
}

function parseLeadingEngineGeneration(generation: AudioStreamGeneration): number | null {
    const colon = generation.indexOf(':');
    const head = colon === -1 ? generation : generation.slice(0, colon);
    if (!POSITIVE_INT.test(head)) return null;
    const parsed = Number(head);
    return Number.isSafeInteger(parsed) && parsed > 0 ? parsed : null;
}

export function compareAudioStreamGeneration(
    left: AudioStreamGeneration,
    right: AudioStreamGeneration,
): -1 | 0 | 1 {
    if (left === right) return 0;
    if (STREAM_GENERATION_SEGMENTS.test(left) && STREAM_GENERATION_SEGMENTS.test(right)) {
        const leftParts = left.split(':').map(part => BigInt(part));
        const rightParts = right.split(':').map(part => BigInt(part));
        const length = Math.max(leftParts.length, rightParts.length);
        for (let index = 0; index < length; index++) {
            const leftPart = leftParts[index] ?? 0n;
            const rightPart = rightParts[index] ?? 0n;
            if (leftPart < rightPart) return -1;
            if (leftPart > rightPart) return 1;
        }
        return 0;
    }
    return left < right ? -1 : 1;
}

function normalizeGeneration(generation: AudioStreamGeneration | null | undefined): AudioStreamGeneration | null {
    if (typeof generation !== 'string') return null;
    const normalized = generation.trim();
    return normalized.length > 0 ? normalized : null;
}

// すべての通知・開始応答・状態取得が参照するフロントエンド唯一の音声ストリーム／エンジン世代正本。
let latest: AudioStreamGeneration | null = null;
let latestEnded = false;
let latestEngineGeneration: number | null = null;
let exitedEngineGeneration: number | null = null;
let unnumberedRunning = false;
let authorityEpoch = 0;

const snapshotSubscribers = new Set<() => void>();
const generationSubscribers = new Set<(generation: AudioStreamGeneration) => void>();
const eventSubscribers = new Set<AudioStreamEventHandlers>();

function hasNumberedState(): boolean {
    return latest !== null || latestEngineGeneration !== null || exitedEngineGeneration !== null;
}

function computeSnapshot(): AudioStreamSnapshot {
    const running = latest !== null
        ? !latestEnded
        : (hasNumberedState() ? false : unnumberedRunning);
    const generation = latest !== null && !latestEnded ? latest : null;
    return {
        running,
        generation,
        latest,
        latestEnded,
        engineGeneration: latestEngineGeneration,
    };
}

let currentSnapshot: AudioStreamSnapshot = computeSnapshot();

function notifyStateChange(notifyGeneration?: AudioStreamGeneration): void {
    const nextSnapshot = computeSnapshot();
    const changed = nextSnapshot.running !== currentSnapshot.running
        || nextSnapshot.generation !== currentSnapshot.generation
        || nextSnapshot.latest !== currentSnapshot.latest
        || nextSnapshot.latestEnded !== currentSnapshot.latestEnded
        || nextSnapshot.engineGeneration !== currentSnapshot.engineGeneration;
    if (changed) {
        currentSnapshot = nextSnapshot;
        for (const listener of [...snapshotSubscribers]) {
            listener();
        }
    }
    if (notifyGeneration !== undefined) {
        for (const listener of [...generationSubscribers]) {
            listener(notifyGeneration);
        }
    }
}

function recordEngineGenerationFromStream(generation: AudioStreamGeneration): void {
    const engineGen = parseLeadingEngineGeneration(generation);
    if (engineGen !== null && (latestEngineGeneration === null || engineGen > latestEngineGeneration)) {
        latestEngineGeneration = engineGen;
    }
}

function advanceStartedGeneration(normalized: AudioStreamGeneration): boolean {
    const engineGen = parseLeadingEngineGeneration(normalized);
    if (engineGen !== null) {
        if (exitedEngineGeneration !== null && engineGen <= exitedEngineGeneration) return false;
        if (latestEngineGeneration !== null && engineGen < latestEngineGeneration) return false;
    }
    if (latest !== null) {
        const cmp = compareAudioStreamGeneration(normalized, latest);
        if (cmp < 0) return false;
        if (cmp === 0) {
            if (latestEnded) return false;
            return true;
        }
    }
    latest = normalized;
    latestEnded = false;
    unnumberedRunning = false;
    recordEngineGenerationFromStream(normalized);
    authorityEpoch += 1;
    notifyStateChange(normalized);
    return true;
}

export function getCurrentAudioStreamGeneration(): AudioStreamGeneration | null {
    return currentSnapshot.generation;
}

export function getAudioStreamSnapshot(): AudioStreamSnapshot {
    return currentSnapshot;
}

export function subscribeAudioStreamState(listener: () => void): () => void {
    snapshotSubscribers.add(listener);
    return () => {
        snapshotSubscribers.delete(listener);
    };
}

export function subscribeAudioStreamGeneration(
    listener: (generation: AudioStreamGeneration) => void,
): () => void {
    generationSubscribers.add(listener);
    return () => {
        generationSubscribers.delete(listener);
    };
}

export function publishStartedAudioStreamGeneration(
    generation: AudioStreamGeneration | null | undefined,
): AudioStreamGeneration | null {
    const normalized = normalizeGeneration(generation);
    if (normalized === null) return currentSnapshot.generation;
    advanceStartedGeneration(normalized);
    return currentSnapshot.generation;
}

export function publishManualAudioStop(): void {
    if (latest !== null) {
        latestEnded = true;
    }
    unnumberedRunning = false;
    authorityEpoch += 1;
    notifyStateChange();
    for (const handlers of [...eventSubscribers]) {
        handlers.onManualStop?.();
    }
}

export function publishProfileAudioApplied(): void {
    if (hasNumberedState()) return;
    unnumberedRunning = true;
    authorityEpoch += 1;
    notifyStateChange();
}

export function acceptAudioStartedEvent(payload: unknown): boolean {
    const generation = readAudioStreamGeneration(payload);
    if (generation === null) {
        if (hasNumberedState()) return false;
        unnumberedRunning = true;
        authorityEpoch += 1;
        notifyStateChange();
        return true;
    }
    return advanceStartedGeneration(generation);
}

export function acceptAudioTerminationEvent(payload: unknown): boolean {
    const generation = readAudioStreamGeneration(payload);
    if (generation === null) {
        if (hasNumberedState()) return false;
        unnumberedRunning = false;
        authorityEpoch += 1;
        notifyStateChange();
        return true;
    }
    const engineGen = parseLeadingEngineGeneration(generation);
    if (engineGen !== null && latestEngineGeneration !== null && engineGen < latestEngineGeneration) {
        return false;
    }
    if (latest !== null) {
        const cmp = compareAudioStreamGeneration(generation, latest);
        if (cmp < 0) return false;
        if (cmp === 0 && latestEnded) return false;
    }
    latest = generation;
    latestEnded = true;
    unnumberedRunning = false;
    recordEngineGenerationFromStream(generation);
    authorityEpoch += 1;
    notifyStateChange();
    return true;
}

export function acceptAudioLevelEvent(payload: unknown): boolean {
    const generation = readAudioStreamGeneration(payload);
    if (generation === null) {
        return !hasNumberedState();
    }
    return latest !== null && !latestEnded && generation === latest;
}

export function acceptAudioEngineExitedEvent(payload: unknown): boolean {
    const engineGen = readAudioEngineGeneration(payload);
    if (engineGen === null) {
        if (hasNumberedState()) return false;
        unnumberedRunning = false;
        authorityEpoch += 1;
        notifyStateChange();
        return true;
    }
    if (latestEngineGeneration !== null && engineGen < latestEngineGeneration) return false;
    if (exitedEngineGeneration !== null && engineGen <= exitedEngineGeneration) return false;
    exitedEngineGeneration = engineGen;
    if (latestEngineGeneration === null || engineGen > latestEngineGeneration) {
        latestEngineGeneration = engineGen;
    }
    if (latest !== null) {
        const latestEng = parseLeadingEngineGeneration(latest);
        if (latestEng === null || latestEng <= engineGen) {
            latestEnded = true;
        }
    }
    unnumberedRunning = false;
    authorityEpoch += 1;
    notifyStateChange();
    return true;
}

export function beginAudioStateSnapshotRead(): number {
    return authorityEpoch;
}

export function syncAudioStateStreamGeneration(
    state: {
        is_running: boolean;
        config: unknown;
        stream_generation?: AudioStreamGeneration | null;
        last_stream_generation?: AudioStreamGeneration | null;
    },
    readEpoch: number,
): void {
    const runningGeneration = state.is_running && state.config
        ? normalizeGeneration(state.stream_generation)
        : null;
    if (runningGeneration !== null) {
        advanceStartedGeneration(runningGeneration);
        return;
    }
    const stoppedGeneration = normalizeGeneration(state.last_stream_generation);
    if (state.is_running && state.config && stoppedGeneration === null) {
        // 番号なし実行中は auto_gain 確認前の process 応答だけでは稼働確定しない。
        return;
    }
    if (readEpoch !== authorityEpoch) return;
    if (stoppedGeneration !== null) {
        const engineGen = parseLeadingEngineGeneration(stoppedGeneration);
        if (engineGen !== null && latestEngineGeneration !== null && engineGen < latestEngineGeneration) {
            return;
        }
        if (latest === null || compareAudioStreamGeneration(stoppedGeneration, latest) >= 0) {
            latest = stoppedGeneration;
            latestEnded = true;
            recordEngineGenerationFromStream(stoppedGeneration);
        }
    } else if (latest !== null) {
        latestEnded = true;
    }
    unnumberedRunning = false;
    authorityEpoch += 1;
    notifyStateChange();
}

export function confirmAudioStreamPoll(
    state: {
        is_running: boolean;
        config: unknown;
        stream_generation?: AudioStreamGeneration | null;
        last_stream_generation?: AudioStreamGeneration | null;
    },
    streamRunning: boolean,
    preStateEpoch: number,
    postStateEpoch: number,
): void {
    if (postStateEpoch !== authorityEpoch) return;
    if (!hasNumberedState()) {
        if (preStateEpoch !== authorityEpoch) return;
        const nextRunning = Boolean(state.is_running && state.config && streamRunning);
        if (unnumberedRunning !== nextRunning) {
            unnumberedRunning = nextRunning;
            authorityEpoch += 1;
            notifyStateChange();
        }
        return;
    }
    if (!streamRunning && latest !== null && !latestEnded) {
        latestEnded = true;
        authorityEpoch += 1;
        notifyStateChange();
    }
}

export function confirmUnnumberedStreamStopped(readEpoch: number): void {
    if (hasNumberedState() || readEpoch !== authorityEpoch) return;
    if (!unnumberedRunning) return;
    unnumberedRunning = false;
    authorityEpoch += 1;
    notifyStateChange();
}

interface ActiveSubscription {
    cleanedUp: boolean;
    unlisteners: Array<() => void>;
    ready: Promise<void>;
}

let subscriptionRefCount = 0;
let activeSubscription: ActiveSubscription | null = null;

function dispatchStarted(payload: unknown): void {
    if (!acceptAudioStartedEvent(payload)) return;
    const generation = readAudioStreamGeneration(payload);
    for (const handlers of [...eventSubscribers]) {
        handlers.onStarted?.(payload, generation);
    }
}

function dispatchTermination(
    kind: 'audio-stopped' | 'audio-error' | 'audio-stream-error',
    payload: unknown,
): void {
    if (!acceptAudioTerminationEvent(payload)) return;
    const generation = readAudioStreamGeneration(payload);
    for (const handlers of [...eventSubscribers]) {
        if (kind === 'audio-stopped') handlers.onStopped?.(payload, generation);
        else if (kind === 'audio-error') handlers.onError?.(payload, generation);
        else handlers.onStreamError?.(payload, generation);
    }
}

function dispatchLevel(payload: unknown): void {
    if (!acceptAudioLevelEvent(payload)) return;
    const generation = readAudioStreamGeneration(payload);
    for (const handlers of [...eventSubscribers]) {
        handlers.onLevel?.(payload, generation);
    }
}

function dispatchEngineExited(payload: unknown): void {
    if (!acceptAudioEngineExitedEvent(payload)) return;
    const engineGen = readAudioEngineGeneration(payload);
    for (const handlers of [...eventSubscribers]) {
        handlers.onEngineExited?.(payload, engineGen);
    }
}

function teardownSubscription(entry: ActiveSubscription): void {
    entry.cleanedUp = true;
    const toUnlisten = entry.unlisteners.splice(0, entry.unlisteners.length);
    for (const unlisten of toUnlisten) {
        unlisten();
    }
}

export function acquireAudioStreamSubscriptions(): () => void {
    subscriptionRefCount += 1;
    if (subscriptionRefCount === 1) {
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
            bind('audio-started', dispatchStarted),
            bind('audio-stopped', payload => dispatchTermination('audio-stopped', payload)),
            bind('audio-error', payload => dispatchTermination('audio-error', payload)),
            bind('audio-stream-error', payload => dispatchTermination('audio-stream-error', payload)),
            bind('audio-level', dispatchLevel),
            bind('audio-engine-exited', dispatchEngineExited),
        ]).then(() => undefined);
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

export function ensureAudioStreamSubscriptions(): Promise<void> {
    return activeSubscription ? activeSubscription.ready : Promise.resolve();
}

export function subscribeAudioStreamEvents(handlers: AudioStreamEventHandlers): () => void {
    eventSubscribers.add(handlers);
    const release = acquireAudioStreamSubscriptions();
    return () => {
        eventSubscribers.delete(handlers);
        release();
    };
}

export function clearAudioStreamGeneration(): void {
    latest = null;
    latestEnded = false;
    latestEngineGeneration = null;
    exitedEngineGeneration = null;
    unnumberedRunning = false;
    authorityEpoch += 1;
    notifyStateChange();
}

export interface AudioStreamGenerationGate {
    acceptStart: (generation: AudioStreamGeneration | null) => boolean;
    acceptLevel: (generation: AudioStreamGeneration | null) => boolean;
    acceptTermination: (generation: AudioStreamGeneration | null) => boolean;
}

export function createAudioStreamGenerationGate(
    initialGeneration: AudioStreamGeneration | null = null,
): AudioStreamGenerationGate {
    let active: AudioStreamGeneration | null = initialGeneration;
    let latestSeen: AudioStreamGeneration | null = initialGeneration;

    return {
        acceptStart(generation) {
            if (generation === null) {
                return latestSeen === null;
            }
            if (latestSeen !== null && compareAudioStreamGeneration(generation, latestSeen) <= 0) {
                return false;
            }
            active = generation;
            latestSeen = generation;
            return true;
        },
        acceptLevel(generation) {
            if (generation === null) {
                return latestSeen === null;
            }
            return active !== null && generation === active;
        },
        acceptTermination(generation) {
            if (generation === null) {
                return latestSeen === null;
            }
            if (active === null || generation !== active) {
                return false;
            }
            active = null;
            return true;
        },
    };
}

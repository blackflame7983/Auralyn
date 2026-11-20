import {
    acquireAudioStreamEventTransport,
    ensureAudioStreamEventTransport,
    type RawAudioStreamEventHandlers,
} from '@/api/audioStreamEvents';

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

// すべての通知・開始応答・状態取得が参照するフロントエンド唯一の音声ストリーム世代正本。
let latest: AudioStreamGeneration | null = null;
let latestEnded = false;
let exitedEngineGeneration: number | null = null;

const snapshotSubscribers = new Set<() => void>();
const generationSubscribers = new Set<(generation: AudioStreamGeneration) => void>();
const eventSubscribers = new Set<AudioStreamEventHandlers>();

function computeSnapshot(): AudioStreamSnapshot {
    const running = latest !== null && !latestEnded;
    const generation = running ? latest : null;
    const engineGeneration = latest !== null ? parseLeadingEngineGeneration(latest) : null;
    return {
        running,
        generation,
        latest,
        latestEnded,
        engineGeneration,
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

function advanceStartedGeneration(normalized: AudioStreamGeneration): boolean {
    const engineGen = parseLeadingEngineGeneration(normalized);
    if (engineGen !== null && exitedEngineGeneration !== null && engineGen <= exitedEngineGeneration) {
        return false;
    }
    if (latest !== null) {
        const cmp = compareAudioStreamGeneration(normalized, latest);
        if (cmp < 0) return false;
        if (cmp === 0) {
            return !latestEnded;
        }
    }
    latest = normalized;
    latestEnded = false;
    notifyStateChange(normalized);
    return true;
}

function applyTerminationGeneration(normalized: AudioStreamGeneration): boolean {
    if (latest !== null) {
        const cmp = compareAudioStreamGeneration(normalized, latest);
        if (cmp < 0) return false;
        if (cmp === 0 && latestEnded) return false;
    }
    latest = normalized;
    latestEnded = true;
    notifyStateChange();
    return true;
}

function notifyManualStop(): void {
    for (const handlers of [...eventSubscribers]) {
        handlers.onManualStop?.();
    }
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

export function endAudioStreamGeneration(
    generation: AudioStreamGeneration | null | undefined,
): void {
    const normalized = normalizeGeneration(generation);
    if (normalized !== null) {
        applyTerminationGeneration(normalized);
    }
}

export function publishManualAudioStop(
    stoppedGeneration?: AudioStreamGeneration | null,
): void {
    const normalized = normalizeGeneration(stoppedGeneration);
    if (normalized !== null) {
        applyTerminationGeneration(normalized);
        if (latest === null || compareAudioStreamGeneration(normalized, latest) >= 0) {
            notifyManualStop();
        }
        return;
    }
    // 停止した世代が null の場合（再接続待機中の停止など）は、
    // 既に新しい番号付きストリームが稼働中なら状態変更もキャンセル通知もしない。
    if (latest === null || latestEnded) {
        notifyManualStop();
    }
}

export function acceptAudioStartedEvent(payload: unknown): boolean {
    const generation = readAudioStreamGeneration(payload);
    if (generation === null) {
        // 番号確立前のレガシー無番号イベントは状態を書き換えずにイベント配送だけ許可する。
        return latest === null;
    }
    return advanceStartedGeneration(generation);
}

export function acceptAudioTerminationEvent(payload: unknown): boolean {
    const generation = readAudioStreamGeneration(payload);
    if (generation === null) {
        return latest === null;
    }
    return applyTerminationGeneration(generation);
}

export function acceptAudioLevelEvent(payload: unknown): boolean {
    const generation = readAudioStreamGeneration(payload);
    if (generation === null) {
        return latest === null;
    }
    return latest !== null && !latestEnded && generation === latest;
}

export function acceptAudioEngineExitedEvent(payload: unknown): boolean {
    const engineGen = readAudioEngineGeneration(payload);
    if (engineGen === null) {
        return latest === null;
    }
    const latestEng = latest !== null ? parseLeadingEngineGeneration(latest) : null;
    if (latestEng !== null && engineGen < latestEng) {
        return false;
    }
    if (exitedEngineGeneration !== null && engineGen <= exitedEngineGeneration) {
        return false;
    }
    exitedEngineGeneration = engineGen;
    if (latest !== null && latestEng !== null && latestEng <= engineGen && !latestEnded) {
        latestEnded = true;
        notifyStateChange();
    }
    return true;
}

export function syncAudioStateStreamGeneration(
    state: {
        is_running: boolean;
        config: unknown;
        stream_generation?: AudioStreamGeneration | null;
        last_stream_generation?: AudioStreamGeneration | null;
    },
): void {
    const runningGeneration = state.is_running && state.config
        ? normalizeGeneration(state.stream_generation)
        : null;
    if (runningGeneration !== null) {
        advanceStartedGeneration(runningGeneration);
        return;
    }
    const stoppedGeneration = normalizeGeneration(state.last_stream_generation);
    if (stoppedGeneration !== null) {
        applyTerminationGeneration(stoppedGeneration);
    }
}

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

const rawTransportHandlers: RawAudioStreamEventHandlers = {
    onStarted: dispatchStarted,
    onStopped: payload => dispatchTermination('audio-stopped', payload),
    onError: payload => dispatchTermination('audio-error', payload),
    onStreamError: payload => dispatchTermination('audio-stream-error', payload),
    onLevel: dispatchLevel,
    onEngineExited: dispatchEngineExited,
};

export function acquireAudioStreamSubscriptions(): () => void {
    return acquireAudioStreamEventTransport(rawTransportHandlers);
}

export function ensureAudioStreamSubscriptions(): Promise<void> {
    return ensureAudioStreamEventTransport(rawTransportHandlers);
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
    exitedEngineGeneration = null;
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

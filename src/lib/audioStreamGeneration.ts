export type AudioStreamGeneration = string;

const STREAM_GENERATION_SEGMENTS = /^\d+(?::\d+)*$/;

export function readAudioStreamGeneration(payload: unknown): AudioStreamGeneration | null {
    if (typeof payload !== 'object' || payload === null) return null;
    const record = payload as { stream_generation?: unknown; streamGeneration?: unknown };
    const value = record.stream_generation ?? record.streamGeneration;
    if (typeof value !== 'string') return null;
    const trimmed = value.trim();
    return trimmed.length > 0 ? trimmed : null;
}

export function readAudioErrorMessage(payload: unknown): string {
    if (typeof payload === 'string') return payload;
    if (typeof payload === 'object' && payload !== null && 'message' in payload) {
        const message = (payload as { message?: unknown }).message;
        if (typeof message === 'string') return message;
    }
    return '';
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

let currentGeneration: AudioStreamGeneration | null = null;
const subscribers = new Set<(generation: AudioStreamGeneration) => void>();

export function getCurrentAudioStreamGeneration(): AudioStreamGeneration | null {
    return currentGeneration;
}

export function publishStartedAudioStreamGeneration(
    generation: AudioStreamGeneration | null | undefined,
): AudioStreamGeneration | null {
    if (typeof generation !== 'string') return currentGeneration;
    const normalized = generation.trim();
    if (normalized.length === 0) return currentGeneration;
    if (currentGeneration !== null && compareAudioStreamGeneration(normalized, currentGeneration) <= 0) {
        return currentGeneration;
    }
    currentGeneration = normalized;
    for (const listener of [...subscribers]) {
        listener(normalized);
    }
    return currentGeneration;
}

export function subscribeAudioStreamGeneration(
    listener: (generation: AudioStreamGeneration) => void,
): () => void {
    subscribers.add(listener);
    return () => {
        subscribers.delete(listener);
    };
}

export function clearAudioStreamGeneration(): void {
    currentGeneration = null;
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

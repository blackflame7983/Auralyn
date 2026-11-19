import { isAppHidden, addAppVisibilityListener, removeAppVisibilityListener } from '@/lib/appVisibility';
import {
    getCurrentAudioStreamGeneration,
    subscribeAudioStreamEvents,
    subscribeAudioStreamGeneration,
    type AudioStreamGeneration,
} from '@/lib/audioStreamGeneration';
import { every } from '@/hooks/internal/schedule';
import type { MessageKey } from '@/i18n/messages';
import { useCallback, useEffect, useRef, useState, useMemo } from 'react';

import { CLIP_LEVEL, METER_TIMEOUT_MS, type Pair, type MeterState, type MeterReading } from '@/lib/model/meter';
export { CLIP_LEVEL, WARNING_LEVEL, METER_FLOOR_DB, METER_TIMEOUT_MS, toDbfs, meterPosition, type Pair, type MeterState, type MeterReading } from '@/lib/model/meter';
export const meterStatusLabel = (state: MeterState): MessageKey => state === 'stopped' ? 'meter.state.stopped' : state === 'waiting' || state === 'stale' ? 'meter.state.waiting' : state === 'silent' ? 'meter.state.silent' : 'meter.state.active';
const empty = (state: MeterState, clipped = false) => ({ levels: [0, 0] as Pair, peak: [0, 0] as Pair, clipped, state });

function readLevelPair(payload: unknown, type: 'input' | 'output'): unknown {
    if (typeof payload !== 'object' || payload === null) return undefined;
    return (payload as Record<string, unknown>)[type];
}

// レベル通知は到達確認ではない。連続するゼロ通知はエンジン側で省略される。
export function useMeterLevels({ running, type = 'output', enabled = true, stateOnly = false }: { stateOnly?: boolean; running: boolean; type?: 'input' | 'output'; large?: boolean; enabled?: boolean }): MeterReading {
    const [reading, setReading] = useState<Omit<MeterReading, 'resetClip'>>(() => empty(running ? 'waiting' : 'stopped'));
    const published = useRef(reading);
    const publish = useCallback((next: Omit<MeterReading, 'resetClip'>) => {
        if (isAppHidden()) return;
        const previous = published.current;
        if (stateOnly && previous.state === next.state) return;
        if (previous.state === next.state && previous.clipped === next.clipped &&
            (previous.clipSecondsAgo ?? null) === (next.clipSecondsAgo ?? null) &&
            previous.levels.every((value, i) => value === next.levels[i]) &&
            previous.peak.every((value, i) => value === next.peak[i])) return;
        published.current = next;
        setReading(next);
    }, [stateOnly]);
    const clipped = useRef(false);
    const lastClipAt = useRef<number | null>(null);
    const acceptingRef = useRef(running);
    const trackedGenerationRef = useRef<AudioStreamGeneration | null>(getCurrentAudioStreamGeneration());
    const targetRef = useRef<Pair>([0, 0]);
    const currentRef = useRef<Omit<MeterReading, 'resetClip'>>(empty(running ? 'waiting' : 'stopped', clipped.current));
    const receivedAtRef = useRef(0);
    const peakAtRef = useRef(Date.now());
    const prevRunningRef = useRef<boolean | null>(null);
    const resetClip = useCallback(() => { clipped.current = false; lastClipAt.current = null; publish({ ...published.current, clipped: false, clipSecondsAgo: null }); }, [publish]);

    useEffect(() => {
        if (!enabled) return;
        let active = true;
        const clipAge = () => lastClipAt.current === null ? null : Math.max(0, Math.floor((Date.now() - lastClipAt.current) / 1000));
        const clear = (state: MeterState) => {
            targetRef.current = [0, 0];
            currentRef.current = { ...empty(state, clipped.current), clipSecondsAgo: clipAge() };
            if (active) publish(currentRef.current);
        };
        const beginGeneration = (generation: AudioStreamGeneration | null) => {
            if (!active) return;
            // 同世代の開始通知と開始コマンド応答が二重に届いても、先行して届いた初回レベルや無音を消さない。
            if (generation !== null && trackedGenerationRef.current === generation) return;
            trackedGenerationRef.current = generation;
            acceptingRef.current = true;
            clipped.current = false;
            lastClipAt.current = null;
            clear('waiting');
        };
        const stop = () => {
            if (!active) return;
            acceptingRef.current = false;
            trackedGenerationRef.current = null;
            clear('stopped');
        };
        const unsubscribeEvents = subscribeAudioStreamEvents({
            onLevel: (payload, eventGeneration) => {
                if (!active) return;
                if (eventGeneration === null) {
                    if (!acceptingRef.current) return;
                } else if (trackedGenerationRef.current !== eventGeneration) {
                    if (getCurrentAudioStreamGeneration() !== eventGeneration) return;
                    trackedGenerationRef.current = eventGeneration;
                    acceptingRef.current = true;
                    clipped.current = false;
                    lastClipAt.current = null;
                } else if (!acceptingRef.current) {
                    return;
                }
                const value = readLevelPair(payload, type);
                if (!Array.isArray(value) || value.length !== 2) { clear('stale'); return; }
                const [left, right] = value as unknown[];
                if (typeof left !== 'number' || typeof right !== 'number' || !Number.isFinite(left) || !Number.isFinite(right) || left < 0 || right < 0) {
                    clear('stale');
                    return;
                }
                targetRef.current = [left, right];
                receivedAtRef.current = Date.now();
                if (targetRef.current.some(n => n >= CLIP_LEVEL)) { clipped.current = true; lastClipAt.current = receivedAtRef.current; }
                currentRef.current = { ...currentRef.current, clipped: clipped.current, clipSecondsAgo: clipAge(), state: targetRef.current.every(n => n === 0) ? 'silent' : 'live' };
            },
            onStopped: stop,
            onError: stop,
            onStreamError: stop,
            onEngineExited: stop,
            onManualStop: stop,
            onStarted: (_payload, generation) => {
                beginGeneration(generation);
            },
        });
        const unsubscribeGeneration = subscribeAudioStreamGeneration(generation => { beginGeneration(generation); });
        const update = () => {
            if (!active || isAppHidden()) return;
            const age = clipAge();
            if (currentRef.current.clipSecondsAgo !== age || currentRef.current.clipped !== clipped.current) {
                currentRef.current = { ...currentRef.current, clipped: clipped.current, clipSecondsAgo: age };
                publish(currentRef.current);
            }
            if (!acceptingRef.current) { publish(currentRef.current); return; }
            const now = Date.now();
            if (currentRef.current.state === 'live' && now - receivedAtRef.current >= METER_TIMEOUT_MS) { clear('stale'); return; }
            if (currentRef.current.state !== 'live' && currentRef.current.state !== 'silent') { publish(currentRef.current); return; }
            const levels = currentRef.current.levels.map((n, i) => {
                const next = n + (targetRef.current[i] - n) * (targetRef.current[i] > n ? .8 : .4);
                return targetRef.current[i] === 0 && next < .0001 ? 0 : next;
            }) as Pair;
            const decay = now - peakAtRef.current >= 2000;
            if (decay) peakAtRef.current = now;
            const peak = currentRef.current.peak.map((n, i) => {
                const next = Math.max(decay ? n * .9 : n, targetRef.current[i]);
                return targetRef.current[i] === 0 && next < .0001 ? 0 : next;
            }) as Pair;
            currentRef.current = { ...currentRef.current, levels, peak, clipped: clipped.current };
            publish(currentRef.current);
        };
        const stopTimer = every(16, update);
        addAppVisibilityListener(update);
        return () => { active = false; stopTimer(); unsubscribeEvents(); unsubscribeGeneration(); removeAppVisibilityListener(update); };
    }, [type, enabled, publish]);

    useEffect(() => {
        const previousRunning = prevRunningRef.current;
        prevRunningRef.current = running;
        if (!enabled) return;
        const age = lastClipAt.current === null ? null : Math.max(0, Math.floor((Date.now() - lastClipAt.current) / 1000));
        if (!running) {
            acceptingRef.current = false;
            trackedGenerationRef.current = null;
            targetRef.current = [0, 0];
            currentRef.current = { ...empty('stopped', clipped.current), clipSecondsAgo: age };
            publish(currentRef.current);
            return;
        }
        const activeGen = getCurrentAudioStreamGeneration();
        if (
            previousRunning === false &&
            activeGen !== null &&
            trackedGenerationRef.current === activeGen &&
            acceptingRef.current
        ) {
            publish(currentRef.current);
            return;
        }
        acceptingRef.current = true;
        clipped.current = false;
        lastClipAt.current = null;
        targetRef.current = [0, 0];
        currentRef.current = { ...empty('waiting', false), clipSecondsAgo: null };
        publish(currentRef.current);
    }, [running, enabled, publish]);

    return useMemo(() => ({ ...(running ? reading : { ...empty('stopped', reading.clipped), clipSecondsAgo: reading.clipSecondsAgo }), resetClip }), [running, reading, resetClip]);
}

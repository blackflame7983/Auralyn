import { isAppHidden, addAppVisibilityListener, removeAppVisibilityListener } from '@/lib/appVisibility';
import {
    createAudioStreamGenerationGate,
    getCurrentAudioStreamGeneration,
    readAudioStreamGeneration,
    subscribeAudioStreamGeneration,
    type AudioStreamGeneration,
} from '@/lib/audioStreamGeneration';
import { every } from '@/hooks/internal/schedule';
import type { MessageKey } from '@/i18n/messages';
import { useCallback, useEffect, useRef, useState, useMemo } from 'react';
import { listen } from '@tauri-apps/api/event';

import { CLIP_LEVEL, METER_TIMEOUT_MS, type Pair, type MeterState, type MeterReading } from '@/lib/model/meter';
export { CLIP_LEVEL, WARNING_LEVEL, METER_FLOOR_DB, METER_TIMEOUT_MS, toDbfs, meterPosition, type Pair, type MeterState, type MeterReading } from '@/lib/model/meter';
export const meterStatusLabel = (state: MeterState): MessageKey => state === 'stopped' ? 'meter.state.stopped' : state === 'waiting' || state === 'stale' ? 'meter.state.waiting' : state === 'silent' ? 'meter.state.silent' : 'meter.state.active';
const empty = (state: MeterState, clipped = false) => ({ levels: [0, 0] as Pair, peak: [0, 0] as Pair, clipped, state });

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
    const resetClip = useCallback(() => { clipped.current = false; lastClipAt.current = null; publish({ ...published.current, clipped: false, clipSecondsAgo: null }); }, [publish]);
    useEffect(() => {
        if (!enabled) return;
        let active = true;
        let accepting = running;
        let target: Pair = [0, 0];
        let current: Omit<MeterReading, 'resetClip'> = empty(running ? 'waiting' : 'stopped', clipped.current);
        let receivedAt = 0;
        let peakAt = Date.now();
        const gate = createAudioStreamGenerationGate(getCurrentAudioStreamGeneration());
        const clipAge = () => lastClipAt.current === null ? null : Math.max(0, Math.floor((Date.now() - lastClipAt.current) / 1000));
        const clear = (state: MeterState) => {
            target = [0, 0];
            current = { ...empty(state, clipped.current), clipSecondsAgo: clipAge() };
            if (active) publish(current);
        };
        // 新しい稼働開始では前の区間のクリップを引き継がない。
        if (running) { clipped.current = false; lastClipAt.current = null; }
        clear(running ? 'waiting' : 'stopped');
        const startGeneration = (generation: AudioStreamGeneration | null) => {
            if (!active || !gate.acceptStart(generation)) return;
            accepting = true;
            clipped.current = false;
            lastClipAt.current = null;
            clear('waiting');
        };
        const stop = (event: { payload?: unknown }) => {
            if (!active || !gate.acceptTermination(readAudioStreamGeneration(event.payload))) return;
            accepting = false;
            clear('stopped');
        };
        const subscriptions = [
            listen<{ input: Pair; output: Pair; stream_generation?: AudioStreamGeneration }>('audio-level', event => {
                if (!active || !accepting) return;
                if (!gate.acceptLevel(readAudioStreamGeneration(event.payload))) return;
                const value = event.payload?.[type];
                if (!Array.isArray(value) || value.length !== 2 || !value.every(n => Number.isFinite(n) && n >= 0)) { clear('stale'); return; }
                target = [value[0], value[1]];
                receivedAt = Date.now();
                if (target.some(n => n >= CLIP_LEVEL)) { clipped.current = true; lastClipAt.current = receivedAt; }
                current = { ...current, clipped: clipped.current, clipSecondsAgo: clipAge(), state: target.every(n => n === 0) ? 'silent' : 'live' };
            }),
            ...['audio-stopped', 'audio-error', 'audio-stream-error'].map(name => listen(name, stop)),
            listen('audio-started', event => { startGeneration(readAudioStreamGeneration(event.payload)); }),
        ];
        const unsubscribeGeneration = subscribeAudioStreamGeneration(startGeneration);
        const update = () => {
            if (!active || isAppHidden()) return;
            const age = clipAge();
            if (current.clipSecondsAgo !== age || current.clipped !== clipped.current) {
                current = { ...current, clipped: clipped.current, clipSecondsAgo: age };
                publish(current);
            }
            if (!accepting) { publish(current); return; }
            const now = Date.now();
            if (current.state === 'live' && now - receivedAt >= METER_TIMEOUT_MS) { clear('stale'); return; }
            if (current.state !== 'live' && current.state !== 'silent') { publish(current); return; }
            const levels = current.levels.map((n, i) => {
                const next = n + (target[i] - n) * (target[i] > n ? .8 : .4);
                return target[i] === 0 && next < .0001 ? 0 : next;
            }) as Pair;
            const decay = now - peakAt >= 2000;
            if (decay) peakAt = now;
            const peak = current.peak.map((n, i) => {
                const next = Math.max(decay ? n * .9 : n, target[i]);
                return target[i] === 0 && next < .0001 ? 0 : next;
            }) as Pair;
            current = { ...current, levels, peak, clipped: clipped.current };
            publish(current);
        };
        const stopTimer = every(16, update);
        addAppVisibilityListener(update);
        return () => { active = false; stopTimer(); unsubscribeGeneration(); removeAppVisibilityListener(update); subscriptions.forEach(p => { void p.then(unlisten => unlisten()).catch(() => {}); }); };
    }, [running, type, enabled, publish]);
    return useMemo(() => ({ ...(running ? reading : { ...empty('stopped', reading.clipped), clipSecondsAgo: reading.clipSecondsAgo }), resetClip }), [running, reading, resetClip]);
}

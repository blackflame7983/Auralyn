import { act, cleanup, renderHook, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { audioApi } from '../../api/audio';
import {
    acceptAudioStartedEvent,
    clearAudioStreamGeneration,
    getAudioStreamSnapshot,
    subscribeAudioStreamEvents,
} from '../../lib/audioStreamGeneration';
import { useAudioConfig } from '../useAudioConfig';

const config = { host: 'WASAPI', input: 'Mic', output: 'Out', sampleRate: 48000, bufferSize: 512 };
let callbacks: Map<string, Set<(event: { payload: unknown }) => void>>;
const registerCallback = (event: string, fn: (event: { payload: unknown }) => void) => {
    const set = callbacks.get(event) ?? new Set<(event: { payload: unknown }) => void>();
    set.add(fn);
    callbacks.set(event, set);
    return () => { set.delete(fn); };
};

beforeEach(() => {
    clearAudioStreamGeneration();
    localStorage.clear();
    localStorage.setItem('vst_host_wizard_done', 'true');
    localStorage.setItem('vst_host_audio_config', JSON.stringify(config));
    callbacks = new Map();
    vi.mocked(invoke).mockReset();
    vi.mocked(listen).mockReset();
    vi.spyOn(audioApi, 'frontendBootstrap').mockResolvedValue({ outcome: 'attached', initialPage: false, error: null });
    vi.mocked(listen).mockImplementation(async (event, callback) => {
        const fn = callback as (event: { payload: unknown }) => void;
        return registerCallback(event, fn);
    });
});

afterEach(() => {
    cleanup();
    clearAudioStreamGeneration();
    vi.useRealTimers();
    vi.restoreAllMocks();
    localStorage.clear();
});

it('get_audio_state 読取前に ensureAudioStreamSubscriptions の listen 完了を待つ', async () => {
    const order: string[] = [];
    let resolveStartedListen!: (unlisten: () => void) => void;
    vi.mocked(listen).mockImplementation((eventName, cb) => {
        registerCallback(eventName, cb as (event: { payload: unknown }) => void);
        if (eventName === 'audio-started') {
            return new Promise<() => void>(resolve => {
                resolveStartedListen = fn => {
                    order.push('listen:audio-started');
                    resolve(fn);
                };
            });
        }
        return Promise.resolve(() => {});
    });
    vi.mocked(invoke).mockImplementation(async command => {
        order.push(`invoke:${command}`);
        if (command === 'get_audio_state') return { is_running: false, config: null };
        if (command === 'auto_gain') return { running: false, streamFailed: false };
        return undefined;
    });

    renderHook(() => useAudioConfig(vi.fn()));
    await act(async () => {});
    expect(order).not.toContain('invoke:get_audio_state');

    await act(async () => { resolveStartedListen(() => {}); });
    await waitFor(() => expect(order).toContain('invoke:get_audio_state'));
    expect(order.indexOf('listen:audio-started')).toBeLessThan(order.indexOf('invoke:get_audio_state'));
});

it('isEngineRunning は共有世代正本から導出され、start/stop API と last_stream_generation 停止スナップショットに追従する', async () => {
    vi.mocked(invoke).mockImplementation(async command => {
        if (command === 'get_audio_state') {
            return { is_running: true, config, last_stream_generation: '1:1' };
        }
        if (command === 'auto_gain') return { running: false, streamFailed: false };
        if (command === 'start_audio') {
            return { sample_rate: 48000, buffer_size: 512, channels: 2, stream_generation: '1:2' };
        }
        if (command === 'stop_audio') return { stopped_generation: '1:2' };
        return undefined;
    });

    const { result } = renderHook(() => useAudioConfig(vi.fn()));
    await waitFor(() => expect(result.current.engineProcessReady).toBe(true));

    expect(result.current.isEngineRunning).toBe(false);
    expect(getAudioStreamSnapshot().latest).toBe('1:1');
    // 停止スナップショットの last_stream_generation を受けた後は番号なし開始イベントを受け付けない
    expect(acceptAudioStartedEvent({})).toBe(false);

    await act(async () => {
        await audioApi.start('WASAPI', 'Mic', 'Out');
    });
    expect(result.current.isEngineRunning).toBe(true);
    expect(getAudioStreamSnapshot().generation).toBe('1:2');

    await act(async () => {
        await audioApi.stop();
    });
    expect(result.current.isEngineRunning).toBe(false);
    expect(getAudioStreamSnapshot()).toMatchObject({ running: false, latest: '1:2', latestEnded: true });
});

it('遅れて解決する古い stop_audio 応答は開始済み新世代を停止せず onManualStop も呼ばない', async () => {
    let resolveStop1!: (value: unknown) => void;
    let resolveStop2!: (value: unknown) => void;
    let stopCalls = 0;
    vi.mocked(invoke).mockImplementation(async command => {
        if (command === 'get_audio_state') return { is_running: false, config: null };
        if (command === 'auto_gain') return { running: false, streamFailed: false };
        if (command === 'stop_audio') {
            stopCalls += 1;
            return new Promise(resolve => {
                if (stopCalls === 1) resolveStop1 = resolve;
                else resolveStop2 = resolve;
            });
        }
        return undefined;
    });

    const onManualStop = vi.fn();
    const unsubscribe = subscribeAudioStreamEvents({ onManualStop });
    try {
        const { result } = renderHook(() => useAudioConfig(vi.fn()));
        await waitFor(() => expect(result.current.engineProcessReady).toBe(false));

        act(() => {
            callbacks.get('audio-started')?.forEach(cb => cb({ payload: { stream_generation: '1:1', sample_rate: 48000, buffer_size: 512 } }));
        });
        expect(result.current.isEngineRunning).toBe(true);

        const stop1 = audioApi.stop();
        const stop2 = audioApi.stop();
        await act(async () => {});

        act(() => {
            callbacks.get('audio-started')?.forEach(cb => cb({ payload: { stream_generation: '1:2', sample_rate: 48000, buffer_size: 512 } }));
        });
        expect(result.current.isEngineRunning).toBe(true);

        await act(async () => {
            resolveStop1({ stopped_generation: '1:1' });
            await stop1;
            resolveStop2({ stopped_generation: null });
            await stop2;
        });

        expect(onManualStop).not.toHaveBeenCalled();
        expect(result.current.isEngineRunning).toBe(true);
        expect(getAudioStreamSnapshot()).toMatchObject({ running: true, generation: '1:2', latestEnded: false });
    } finally {
        unsubscribe();
    }
});

it('新世代開始後に届いた古い get_audio_state 応答は稼働状態と設定を上書きしない', async () => {
    vi.useFakeTimers();
    let staleMode = false;
    let streamRunning = false;
    vi.mocked(invoke).mockImplementation(async command => {
        if (command === 'get_audio_state') {
            if (staleMode) {
                return {
                    is_running: true,
                    config: { host: 'WASAPI', sample_rate: 44100, buffer_size: 128 },
                    stream_generation: '1:1',
                };
            }
            return { is_running: false, config: null };
        }
        if (command === 'auto_gain') return { running: streamRunning, streamFailed: false };
        return undefined;
    });

    const { result } = renderHook(() => useAudioConfig(vi.fn()));
    await act(async () => { await vi.advanceTimersByTimeAsync(0); });
    expect(result.current.engineProcessReady).toBe(false);

    act(() => {
        callbacks.get('audio-started')?.forEach(cb => cb({
            payload: { stream_generation: '1:2', sample_rate: 96000, buffer_size: 256 },
        }));
    });
    expect(result.current.isEngineRunning).toBe(true);
    expect(result.current.audioConfig.sampleRate).toBe(96000);

    // 1つ古い世代 (1:1) を返す poll 結果（streamRunning=false）でも稼働中の 1:2 を停止しない
    staleMode = true;
    streamRunning = false;
    await act(async () => { await vi.advanceTimersByTimeAsync(2100); });
    expect(result.current.isEngineRunning).toBe(true);
    expect(getAudioStreamSnapshot()).toMatchObject({ running: true, generation: '1:2', latestEnded: false });

    // streamRunning=true の古い世代 (1:1) 応答でも sampleRate を 44100 へ先祖返りさせない
    streamRunning = true;
    await act(async () => { await vi.advanceTimersByTimeAsync(2100); });
    expect(result.current.isEngineRunning).toBe(true);
    expect(result.current.audioConfig.sampleRate).toBe(96000);
});

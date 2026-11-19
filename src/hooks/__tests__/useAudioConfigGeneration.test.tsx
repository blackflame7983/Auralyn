import { act, cleanup, renderHook, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { audioApi } from '../../api/audio';
import {
    acceptAudioStartedEvent,
    clearAudioStreamGeneration,
    getAudioStreamSnapshot,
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
        if (command === 'stop_audio') return undefined;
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

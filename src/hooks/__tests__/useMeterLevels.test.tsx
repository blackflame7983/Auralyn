import { LocaleProvider } from '@/i18n/LocaleProvider';
import { createLocaleStore } from '@/i18n/locale';
import { LevelMeter } from '@/components/features/LevelMeter/LevelMeter';
import { StrictMode } from 'react';
import { act, cleanup, render, renderHook, screen } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { listen } from '@tauri-apps/api/event';
import { invoke } from '@tauri-apps/api/core';
import { clearAudioStreamGeneration } from '@/lib/audioStreamGeneration';
import { METER_TIMEOUT_MS, meterPosition, useMeterLevels } from '../useMeterLevels';

const handlers = new Map<string, Set<(event: { payload: unknown }) => void>>();
const emit = (name: string, payload?: unknown) => act(() => handlers.get(name)?.forEach(fn => fn({ payload })));
const level = (value: number) => emit('audio-level', { input: [value, value], output: [value, value] });
const tick = (ms: number) => act(() => vi.advanceTimersByTime(ms));
beforeEach(() => {
    clearAudioStreamGeneration();
    vi.useFakeTimers(); handlers.clear();
    vi.mocked(listen).mockImplementation(async (name, callback) => {
        const fn = (event: { payload: unknown }) => callback({ event: name, id: 0, payload: event.payload });
        const set = handlers.get(name) ?? new Set<(event: { payload: unknown }) => void>();
        set.add(fn);
        handlers.set(name, set);
        return () => { set.delete(fn); };
    });
});
afterEach(() => { cleanup(); clearAudioStreamGeneration(); vi.useRealTimers(); vi.mocked(listen).mockReset(); });

it.each(['audio-stopped', 'audio-error', 'audio-stream-error'])('%sでバー・peakを即座に破棄し、クリップは新しい開始まで保持する', event => {
    const { result } = renderHook(() => useMeterLevels({ running: true, large: true }));
    level(1.2); tick(16);
    expect(result.current.clipped).toBe(true);
    emit(event); level(1.3); tick(16);
    expect(result.current).toMatchObject({ levels: [0, 0], peak: [0, 0], clipped: true, state: 'stopped' });
    emit('audio-started');
    expect(result.current.state).toBe('waiting');
    expect(result.current.clipped).toBe(false);
    level(.5); tick(16);
    expect(result.current.levels[0]).toBeGreaterThan(0);
});
it('非ゼロtimeoutは更新待ちとし、ゼロ通知の省略は正常な無音として保持する', () => {
    const { result } = renderHook(() => useMeterLevels({ running: true }));
    level(1.2); tick(METER_TIMEOUT_MS + 32);
    expect(result.current).toMatchObject({ levels: [0, 0], peak: [0, 0], clipped: true, state: 'stale' });
    level(0); tick(10000);
    expect(result.current.state).toBe('silent');
});
it.each([NaN, Infinity, -1])('不正値%sを新しい有効測定として表示しない', value => {
    const { result } = renderHook(() => useMeterLevels({ running: true }));
    level(.8); tick(16); level(value);
    expect(result.current.levels).toEqual([0, 0]);
    expect(result.current.state).toBe('stale');
});
it('−3 dBFS では点灯せず、0 dBFS で点灯し手動で消せる', () => {
    const { result } = renderHook(() => useMeterLevels({ running: true }));
    level(Math.pow(10, -3 / 20)); tick(16); expect(result.current.clipped).toBe(false);
    level(1); tick(16); expect(result.current.clipped).toBe(true);
    level(.2); tick(16); act(() => result.current.resetClip()); tick(16);
    expect(result.current.clipped).toBe(false);
});
it('prop停止・再開で前回値を使わない', () => {
    const { result, rerender } = renderHook(({ running }) => useMeterLevels({ running }), { initialProps: { running: true } });
    level(.8); tick(16); rerender({ running: false }); level(.9);
    expect(result.current.state).toBe('stopped');
    rerender({ running: true });
    expect(result.current.levels).toEqual([0, 0]);
    expect(result.current.state).toBe('waiting');
});
it('StrictModeの旧購読と遅れて解決するunlistenを回収し、unmount後のタイマーを残さない', async () => {
    const { result, unmount } = renderHook(() => useMeterLevels({ running: true }), { wrapper: StrictMode });
    await act(async () => {});
    expect(handlers.get('audio-level')!.size).toBe(1);
    level(.4); tick(16); expect(result.current.state).toBe('live');
    unmount(); await act(async () => {});
    expect(handlers.get('audio-level')!.size).toBe(0);
    expect(vi.getTimerCount()).toBe(0);
});

it('実メーターのlocale切替で購読・timeout・無音状態を作り直さない', async () => {
    const store = createLocaleStore(() => 'ja', () => true);
    render(<LocaleProvider store={store}><LevelMeter running type="input" /></LocaleProvider>);
    await act(async () => {});
    await level(.5); await tick(16);
    const meter = screen.getByLabelText('入力レベル：受信中');
    const subscriptions = vi.mocked(listen).mock.calls.length;
    await act(() => { store.setLocale('en'); });
    expect(screen.getByLabelText('Input level: Receiving')).toBe(meter);
    expect(vi.mocked(listen).mock.calls).toHaveLength(subscriptions);
    await tick(METER_TIMEOUT_MS + 32);
    expect(screen.getByLabelText('Input level: Waiting for level updates')).toBe(meter);
    await level(0); await tick(16);
    expect(screen.getByLabelText('Input level: Silent')).toBe(meter);
    await act(() => { store.setLocale('ja'); });
    expect(screen.getByLabelText('入力レベル：無音')).toBe(meter);
    expect(vi.mocked(listen).mock.calls).toHaveLength(subscriptions);
});

 it('最後のクリップからの経過秒を更新し、再検出・手動解除・再開始でリセットする', () => {
    const { result } = renderHook(() => useMeterLevels({ running: true, type: 'input' }));
    level(1); tick(16); tick(9984);
    expect(result.current).toMatchObject({ clipped: true, clipSecondsAgo: 10 });
    level(1); tick(16); expect(result.current.clipSecondsAgo).toBe(0);
    act(() => result.current.resetClip()); tick(16);
    expect(result.current).toMatchObject({ clipped: false, clipSecondsAgo: null });
    level(1); tick(16); emit('audio-started');
    expect(result.current).toMatchObject({ clipped: false, clipSecondsAgo: null });
});

it('2秒の無音では状態が安定しIPCを発行しない', () => {
    let renders = 0;
    vi.mocked(invoke).mockClear();
    renderHook(() => { renders++; return useMeterLevels({ running: true }); });
    level(0);
    for (let i = 0; i < 125; i++) tick(16);
    expect({ renders, ipc: vi.mocked(invoke).mock.calls.length }).toEqual({ renders: 2, ipc: 0 });
});



it('非表示中は描画せずクリップを記録し、復帰時に反映する', () => {
    let renders = 0;
    const { result } = renderHook(() => { renders++; return useMeterLevels({ running: true }); });
    const initialRenders = renders;
    vi.spyOn(document, 'hidden', 'get').mockReturnValue(true);
    level(1.2); tick(2000);
    expect(renders).toBe(initialRenders);
    expect(result.current.clipped).toBe(false);
    vi.mocked(Object.getOwnPropertyDescriptor(document, 'hidden')!.get!).mockReturnValue(false);
    act(() => document.dispatchEvent(new Event('visibilitychange')));
    expect(result.current).toMatchObject({ clipped: true, clipSecondsAgo: 2, state: 'stale' });
    vi.restoreAllMocks();
});

it('信号から無音になった後のレベルはゼロに収束する', () => {
    const { result } = renderHook(() => useMeterLevels({ running: true }));
    level(.5); tick(16); level(0); tick(1000);
    expect(result.current.levels).toEqual([0, 0]);
});


it('非表示中の停止と再開も復帰時に反映する', () => {
    const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(true);
    const { result } = renderHook(() => useMeterLevels({ running: true }));
    level(1); emit('audio-stopped');
    hidden.mockReturnValue(false);
    act(() => document.dispatchEvent(new Event('visibilitychange')));
    expect(result.current).toMatchObject({ state: 'stopped', clipped: true });
    hidden.mockReturnValue(true);
    emit('audio-started');
    hidden.mockReturnValue(false);
    act(() => document.dispatchEvent(new Event('visibilitychange')));
    expect(result.current).toMatchObject({ state: 'waiting', clipped: false });
    hidden.mockRestore();
});

it('meterPosition は −60〜0 dBFS を等間隔の 0〜1 にする', () => {
    // #570: 画面の位置だけ。0 dBFS が 1、−60 が 0、−30 が半分、−6 が 0.9。
    const linear = (db: number) => Math.pow(10, db / 20);
    expect(meterPosition(linear(0))).toBe(1);
    expect(meterPosition(1)).toBe(1);
    expect(meterPosition(linear(-60))).toBe(0);
    expect(meterPosition(linear(-30))).toBe(0.5);
    expect(meterPosition(linear(-6))).toBe(0.9);
    for (const value of [0, -1, -0.2, NaN, Infinity, -Infinity]) expect(meterPosition(value)).toBe(0);
    expect(meterPosition(1.2)).toBe(1);
});

it('状態だけの購読ではレベル値とピークの更新だけで再描画しない', () => {
    let renders = 0;
    const { result } = renderHook(() => { renders++; return useMeterLevels({ running: true, stateOnly: true }); });
    level(.2); tick(16);
    expect(result.current.state).toBe('live');
    const before = renders;
    for (const value of [.3, .4, .5]) { level(value); tick(32); }
    expect(renders).toBe(before);
    level(0); tick(16);
    expect(result.current.state).toBe('silent');
});

it('新しい音声世代の開始後に届く旧世代の停止・レベル・エラー通知を捨てる', async () => {
    const { audioApi } = await import('@/api/audio');
    const { clearAudioStreamGeneration } = await import('@/lib/audioStreamGeneration');
    clearAudioStreamGeneration();
    vi.mocked(invoke).mockImplementation(async (command) => {
        if (command === 'start_audio') {
            return { sample_rate: 48000, buffer_size: 512, channels: 2, stream_generation: '1:2' };
        }
        return undefined;
    });

    const { result } = renderHook(() => useMeterLevels({ running: true }));
    emit('audio-started', { sample_rate: 48000, buffer_size: 512, stream_generation: '1:1' });
    emit('audio-level', { input: [0.3, 0.3], output: [0.3, 0.3], stream_generation: '1:1' });
    await tick(16);
    expect(result.current.state).toBe('live');

    await act(async () => {
        await audioApi.start('WASAPI', 'Mic', 'Out');
    });
    expect(result.current.state).toBe('waiting');

    // start_audio応答の後に遅れて届いた旧世代(1:1)の停止・レベル・エラーを無視する
    emit('audio-stopped', { stream_generation: '1:1' });
    emit('audio-error', { message: 'old crash', stream_generation: '1:1' });
    emit('audio-stream-error', { message: 'Stream Error: old disconnect', stream_generation: '1:1' });
    emit('audio-level', { input: [0.95, 0.95], output: [0.95, 0.95], stream_generation: '1:1' });
    await tick(16);
    expect(result.current.state).toBe('waiting');
    expect(result.current.levels).toEqual([0, 0]);

    // 新世代(1:2)のレベルは受け取り、続く同世代の audio-started ではリセットしない
    emit('audio-level', { input: [0.25, 0.25], output: [0.25, 0.25], stream_generation: '1:2' });
    await tick(16);
    expect(result.current.state).toBe('live');
    emit('audio-started', { sample_rate: 48000, buffer_size: 512, stream_generation: '1:2' });
    expect(result.current.state).toBe('live');

    // 現世代(1:2)の停止は受け付ける
    emit('audio-stopped', { stream_generation: '1:2' });
    expect(result.current.state).toBe('stopped');
    clearAudioStreamGeneration();
});

it('共有メーター(MeterProvider)も旧世代の停止やレベルを捨て、子プロセス再作成後の世代へ追従する', async () => {
    const { MeterProvider, useSharedMeter } = await import('@/components/features/LevelMeter/MeterContext');
    const { clearAudioStreamGeneration } = await import('@/lib/audioStreamGeneration');
    clearAudioStreamGeneration();

    const { result } = renderHook(() => useSharedMeter(true, 'output'), {
        wrapper: ({ children }) => <MeterProvider running>{children}</MeterProvider>,
    });

    emit('audio-started', { sample_rate: 48000, buffer_size: 512, stream_generation: '1:1' });
    emit('audio-started', { sample_rate: 48000, buffer_size: 512, stream_generation: '2:1' });
    emit('audio-stopped', { stream_generation: '1:1' });
    emit('audio-level', { input: [0.8, 0.8], output: [0.8, 0.8], stream_generation: '1:1' });
    await tick(16);
    expect(result.current.state).toBe('waiting');
    expect(result.current.levels).toEqual([0, 0]);

    emit('audio-level', { input: [0, 0], output: [0.5, 0.5], stream_generation: '2:1' });
    await tick(16);
    expect(result.current.state).toBe('live');
    expect(result.current.levels[0]).toBeGreaterThan(0);
    clearAudioStreamGeneration();
});

it('複数メーター購読者でも Tauri listen は各イベント1回だけ登録し、全解除時にのみ unlisten する', async () => {
    const unlisteners = new Map<string, ReturnType<typeof vi.fn<() => void>>>();
    vi.mocked(listen).mockImplementation(async (name, callback) => {
        const fn = (event: { payload: unknown }) => callback({ event: name, id: 0, payload: event.payload });
        const set = handlers.get(name) ?? new Set<(event: { payload: unknown }) => void>();
        set.add(fn);
        handlers.set(name, set);
        const unlisten = vi.fn<() => void>(() => { set.delete(fn); });
        unlisteners.set(name, unlisten);
        return unlisten;
    });

    const first = renderHook(() => useMeterLevels({ running: true, type: 'input' }));
    const second = renderHook(() => useMeterLevels({ running: true, type: 'output' }));
    await act(async () => {});

    expect(handlers.get('audio-level')?.size).toBe(1);
    expect(vi.mocked(listen)).toHaveBeenCalledTimes(6);

    first.unmount();
    for (const unlisten of unlisteners.values()) {
        expect(unlisten).not.toHaveBeenCalled();
    }

    second.unmount();
    for (const unlisten of unlisteners.values()) {
        expect(unlisten).toHaveBeenCalledOnce();
    }
});


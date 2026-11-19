import { listen } from '@tauri-apps/api/event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
    acceptAudioEngineExitedEvent,
    acceptAudioLevelEvent,
    acceptAudioStartedEvent,
    acceptAudioTerminationEvent,
    acquireAudioStreamSubscriptions,
    beginAudioStateSnapshotRead,
    clearAudioStreamGeneration,
    compareAudioStreamGeneration,
    confirmAudioStreamPoll,
    createAudioStreamGenerationGate,
    ensureAudioStreamSubscriptions,
    getAudioStreamSnapshot,
    getCurrentAudioStreamGeneration,
    publishManualAudioStop,
    publishStartedAudioStreamGeneration,
    readAudioEngineGeneration,
    readAudioErrorMessage,
    readAudioStreamGeneration,
    subscribeAudioStreamEvents,
    subscribeAudioStreamGeneration,
    syncAudioStateStreamGeneration,
} from '../audioStreamGeneration';

describe('audioStreamGeneration', () => {
    beforeEach(() => {
        clearAudioStreamGeneration();
        vi.mocked(listen).mockReset();
        vi.mocked(listen).mockImplementation(async () => () => {});
    });

    afterEach(() => {
        clearAudioStreamGeneration();
        vi.mocked(listen).mockReset();
    });

    it('イベントとエラーペイロードから世代番号・エンジン世代・エラー文言を取り出す', () => {
        expect(readAudioStreamGeneration({ input: [0, 0], output: [0, 0], stream_generation: '1:2' })).toBe('1:2');
        expect(readAudioStreamGeneration({ stream_generation: '2:1' })).toBe('2:1');
        expect(readAudioStreamGeneration({ message: 'Stream Error: x', stream_generation: '3:4' })).toBe('3:4');
        expect(readAudioStreamGeneration({ streamGeneration: '4:1' })).toBe('4:1');
        expect(readAudioStreamGeneration(null)).toBeNull();
        expect(readAudioStreamGeneration({})).toBeNull();
        expect(readAudioStreamGeneration({ stream_generation: '' })).toBeNull();

        expect(readAudioEngineGeneration({ cause: 'unknown', engineGeneration: 3 })).toBe(3);
        expect(readAudioEngineGeneration({ engine_generation: 2 })).toBe(2);
        expect(readAudioEngineGeneration({ engineGeneration: 0 })).toBeNull();
        expect(readAudioEngineGeneration({})).toBeNull();

        expect(readAudioErrorMessage({ message: 'Stream Error: disconnected', stream_generation: '1:2' })).toBe('Stream Error: disconnected');
        expect(readAudioErrorMessage('legacy error')).toBe('legacy error');
        expect(readAudioErrorMessage(null)).toBe('');
    });

    it('子プロセス世代と開始試行番号の順序を比較できる', () => {
        expect(compareAudioStreamGeneration('1:1', '1:2')).toBe(-1);
        expect(compareAudioStreamGeneration('1:2', '1:1')).toBe(1);
        expect(compareAudioStreamGeneration('1:9', '2:1')).toBe(-1);
        expect(compareAudioStreamGeneration('2:1', '2:1')).toBe(0);
    });

    it('開始世代の共有状態が古い世代へ戻らず購読者へ通知される', () => {
        const received: string[] = [];
        const unsubscribe = subscribeAudioStreamGeneration(gen => received.push(gen));

        publishStartedAudioStreamGeneration('1:2');
        publishStartedAudioStreamGeneration('1:1');
        publishStartedAudioStreamGeneration('2:1');
        expect(getCurrentAudioStreamGeneration()).toBe('2:1');
        expect(received).toEqual(['1:2', '2:1']);

        unsubscribe();
    });

    it('ゲートが新世代開始後の旧世代の停止・レベル・エラー通知を捨てる', () => {
        const gate = createAudioStreamGenerationGate();
        expect(gate.acceptStart('1:1')).toBe(true);
        expect(gate.acceptLevel('1:1')).toBe(true);

        expect(gate.acceptStart('1:2')).toBe(true);
        expect(gate.acceptLevel('1:1')).toBe(false);
        expect(gate.acceptTermination('1:1')).toBe(false);
        expect(gate.acceptStart('1:1')).toBe(false);
        // 既に start_audio 応答等で開始済みの同世代 audio-started は二重初期化しない
        expect(gate.acceptStart('1:2')).toBe(false);
        expect(gate.acceptLevel('1:2')).toBe(true);

        expect(gate.acceptTermination('1:2')).toBe(true);
        expect(gate.acceptLevel('1:2')).toBe(false);
        expect(gate.acceptStart('1:2')).toBe(false);

        expect(gate.acceptStart('2:1')).toBe(true);
        expect(gate.acceptLevel('1:2')).toBe(false);
        expect(gate.acceptTermination('1:2')).toBe(false);
        expect(gate.acceptLevel('2:1')).toBe(true);
    });

    it('購読解除後は古いリスナーを呼ばない', () => {
        const spy = vi.fn();
        const unsubscribe = subscribeAudioStreamGeneration(spy);
        unsubscribe();
        publishStartedAudioStreamGeneration('1:1');
        expect(spy).not.toHaveBeenCalled();
    });

    it('単一参照カウント購読で6イベントへ1回ずつだけlistenし、全解除でunlistenする', async () => {
        const unlisteners = new Map<string, ReturnType<typeof vi.fn<() => void>>>();
        vi.mocked(listen).mockImplementation(async eventName => {
            const unlisten = vi.fn<() => void>();
            unlisteners.set(eventName, unlisten);
            return unlisten;
        });

        const release1 = acquireAudioStreamSubscriptions();
        const release2 = acquireAudioStreamSubscriptions();

        expect(listen).toHaveBeenCalledTimes(6);
        await ensureAudioStreamSubscriptions();

        release1();
        for (const unlisten of unlisteners.values()) {
            expect(unlisten).not.toHaveBeenCalled();
        }

        release2();
        for (const unlisten of unlisteners.values()) {
            expect(unlisten).toHaveBeenCalledOnce();
        }
    });

    it('StrictModeの解決前cleanupでは遅れて解決したunlistenを即回収し旧イベントを無視する', async () => {
        const pendingResolvers: Array<(unlisten: () => void) => void> = [];
        const callbacks = new Map<string, (event: { payload: unknown }) => void>();
        const staleUnlistenSpies: Array<ReturnType<typeof vi.fn<() => void>>> = [];
        vi.mocked(listen).mockImplementation((eventName, cb) => {
            callbacks.set(eventName, cb as (event: { payload: unknown }) => void);
            return new Promise<() => void>(resolve => {
                pendingResolvers.push(fn => resolve(fn));
            });
        });

        const onStarted = vi.fn();
        const unsubscribe = subscribeAudioStreamEvents({ onStarted });
        // listen解決前にクリーンアップ
        unsubscribe();

        for (const resolve of pendingResolvers) {
            const spy = vi.fn<() => void>();
            staleUnlistenSpies.push(spy);
            resolve(spy);
        }
        await Promise.resolve();
        await Promise.resolve();

        for (const spy of staleUnlistenSpies) {
            expect(spy).toHaveBeenCalledOnce();
        }
        callbacks.get('audio-started')?.({ payload: { stream_generation: '1:1' } });
        expect(onStarted).not.toHaveBeenCalled();
        expect(getCurrentAudioStreamGeneration()).toBeNull();
    });

    it('重複終了通知を破棄し、停止スナップショットの古いepochでは状態変更しない', () => {
        expect(acceptAudioStartedEvent({ stream_generation: '1:2' })).toBe(true);
        expect(getAudioStreamSnapshot()).toMatchObject({ running: true, generation: '1:2', latestEnded: false });

        // 重複終了は2回目以降false
        expect(acceptAudioTerminationEvent({ stream_generation: '1:2' })).toBe(true);
        expect(acceptAudioTerminationEvent({ stream_generation: '1:2' })).toBe(false);
        expect(acceptAudioStartedEvent({ stream_generation: '1:2' })).toBe(false);
        expect(getAudioStreamSnapshot()).toMatchObject({ running: false, generation: null, latest: '1:2', latestEnded: true });

        // 古いスナップショット読取エポックは停止後や新開始後を戻せない
        const staleEpoch = beginAudioStateSnapshotRead();
        expect(acceptAudioStartedEvent({ stream_generation: '1:3' })).toBe(true);
        syncAudioStateStreamGeneration({
            is_running: true,
            config: { host: 'WASAPI' },
            stream_generation: null,
            last_stream_generation: '1:2',
        }, staleEpoch);
        expect(getAudioStreamSnapshot()).toMatchObject({ running: true, generation: '1:3', latestEnded: false });

        // poll前の古いepochでは停止済み確定もしない
        confirmAudioStreamPoll({ is_running: false, config: null, last_stream_generation: '1:2' }, false, staleEpoch, staleEpoch);
        expect(getAudioStreamSnapshot().running).toBe(true);
    });

    it('番号付き状態確立後は番号なしイベントを拒否し、engineGenerationと手動停止を正しく反映する', () => {
        const onEngineExited = vi.fn();
        const onManualStop = vi.fn();
        const callbacks = new Map<string, (event: { payload: unknown }) => void>();
        vi.mocked(listen).mockImplementation(async (name, cb) => {
            callbacks.set(name, cb as (event: { payload: unknown }) => void);
            return () => {};
        });

        const unsubscribe = subscribeAudioStreamEvents({ onEngineExited, onManualStop });

        callbacks.get('audio-started')?.({ payload: { stream_generation: '1:1' } });
        expect(acceptAudioStartedEvent({})).toBe(false);
        expect(acceptAudioTerminationEvent({})).toBe(false);
        expect(acceptAudioLevelEvent({ input: [0.5, 0.5], output: [0.5, 0.5] })).toBe(false);
        expect(acceptAudioEngineExitedEvent({ cause: 'unknown' })).toBe(false);

        // engineGeneration: 1 の終了は1度だけ通し、重複・古い世代を弾く
        callbacks.get('audio-engine-exited')?.({ payload: { cause: 'unknown', engineGeneration: 1 } });
        callbacks.get('audio-engine-exited')?.({ payload: { cause: 'unknown', engineGeneration: 1 } });
        expect(onEngineExited).toHaveBeenCalledOnce();
        expect(getAudioStreamSnapshot().running).toBe(false);

        // 新エンジンの世代 2:1 は開始できるが、古い engineGeneration: 1 は無視する
        callbacks.get('audio-started')?.({ payload: { stream_generation: '2:1' } });
        expect(getAudioStreamSnapshot()).toMatchObject({ running: true, generation: '2:1', engineGeneration: 2 });
        callbacks.get('audio-engine-exited')?.({ payload: { cause: 'unknown', engineGeneration: 1 } });
        expect(onEngineExited).toHaveBeenCalledOnce();
        expect(getAudioStreamSnapshot().running).toBe(true);

        // 手動停止でrunningがfalseになりonManualStopが呼ばれる
        publishManualAudioStop();
        expect(onManualStop).toHaveBeenCalledOnce();
        expect(getAudioStreamSnapshot()).toMatchObject({ running: false, generation: null, latest: '2:1', latestEnded: true });

        unsubscribe();
    });
});

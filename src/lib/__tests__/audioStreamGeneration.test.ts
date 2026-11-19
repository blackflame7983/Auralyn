import { describe, expect, it, vi } from 'vitest';
import {
    clearAudioStreamGeneration,
    compareAudioStreamGeneration,
    createAudioStreamGenerationGate,
    getCurrentAudioStreamGeneration,
    publishStartedAudioStreamGeneration,
    readAudioErrorMessage,
    readAudioStreamGeneration,
    subscribeAudioStreamGeneration,
} from '../audioStreamGeneration';

describe('audioStreamGeneration', () => {
    it('イベントとエラーペイロードから世代番号とエラー文言を取り出す', () => {
        expect(readAudioStreamGeneration({ input: [0, 0], output: [0, 0], stream_generation: '1:2' })).toBe('1:2');
        expect(readAudioStreamGeneration({ stream_generation: '2:1' })).toBe('2:1');
        expect(readAudioStreamGeneration({ message: 'Stream Error: x', stream_generation: '3:4' })).toBe('3:4');
        expect(readAudioStreamGeneration({ streamGeneration: '4:1' })).toBe('4:1');
        expect(readAudioStreamGeneration(null)).toBeNull();
        expect(readAudioStreamGeneration({})).toBeNull();
        expect(readAudioStreamGeneration({ stream_generation: '' })).toBeNull();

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
        clearAudioStreamGeneration();
        const received: string[] = [];
        const unsubscribe = subscribeAudioStreamGeneration(gen => received.push(gen));

        publishStartedAudioStreamGeneration('1:2');
        publishStartedAudioStreamGeneration('1:1');
        publishStartedAudioStreamGeneration('2:1');
        expect(getCurrentAudioStreamGeneration()).toBe('2:1');
        expect(received).toEqual(['1:2', '2:1']);

        unsubscribe();
        clearAudioStreamGeneration();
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
        clearAudioStreamGeneration();
        const spy = vi.fn();
        const unsubscribe = subscribeAudioStreamGeneration(spy);
        unsubscribe();
        publishStartedAudioStreamGeneration('1:1');
        expect(spy).not.toHaveBeenCalled();
        clearAudioStreamGeneration();
    });
});

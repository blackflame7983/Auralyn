import { describe, expect, it } from 'vitest';
import { isSoundArriving, isSourceQuiet, type MeterState } from '../model/meter';

// 音楽鑑賞の「音が届いたか」は、ホームの案内（#718）とセットアップ（#806）で同じ入力メーターの状態から決める。
describe('入力メーターの状態から、音が届いたかを決める', () => {
    const states: MeterState[] = ['waiting', 'live', 'silent', 'stale', 'stopped'];

    it.each([
        ['waiting', true], ['stale', true], ['silent', true], ['live', false], ['stopped', false],
    ] as const)('届いていない状態：%s → %s', (state, quiet) => {
        expect(isSourceQuiet(state)).toBe(quiet);
    });
    it('届いたのは、受信中（live）だけ', () => {
        expect(states.filter(isSoundArriving)).toEqual(['live']);
    });
    it('届いた状態と届いていない状態は重ならない', () => {
        expect(states.filter(state => isSoundArriving(state) && isSourceQuiet(state))).toEqual([]);
    });
});

import { describe, expect, it } from 'vitest';
import { ARRIVAL_MIN_EVENTS, ARRIVAL_MIN_MS, createArrivalTracker } from '../soundArrival';

// 時計を手で進めて、レベルの通知を1件ずつ流す。
const setup = () => {
    let clock = 0;
    const tracker = createArrivalTracker(() => clock);
    const level = (generation: string | undefined, value: number, times = 1, gapMs = ARRIVAL_MIN_MS) => {
        for (let index = 0; index < times; index += 1) {
            clock += gapMs;
            tracker.level(generation, [value, value]);
        }
    };
    return { tracker, level, advance: (ms: number) => { clock += ms; } };
};

describe('確認の音声に音が届いたかを、自分の番号で決める', () => {
    it('番号が分かる前は idle。応答で番号を知ると、waiting から始まる', () => {
        const { tracker } = setup();
        expect(tracker.state()).toEqual({ generation: null, status: 'idle' });
        tracker.claim('1:3');
        expect(tracker.state()).toEqual({ generation: '1:3', status: 'waiting' });
        expect(tracker.levels()).toBeNull();
    });
    it('自分の番号のゼロでないレベルが、件数と時間の両方を満たして続いたときだけ届く', () => {
        const { tracker, level } = setup();
        tracker.claim('1:1');
        level('1:1', 0.2, ARRIVAL_MIN_EVENTS - 1, 1000);
        expect(tracker.state().status).toBe('waiting');
        level('1:1', 0.2);
        expect(tracker.state().status).toBe('arrived');
        const fast = setup();
        fast.tracker.claim('1:1');
        fast.level('1:1', 0.2, ARRIVAL_MIN_EVENTS * 3, 1);
        expect(fast.tracker.state().status).toBe('waiting');
    });
    it('ゼロは数えず、ゼロをはさむと数え直す。届いたあとは、ゼロでも戻さない', () => {
        const { tracker, level } = setup();
        tracker.claim('1:1');
        level('1:1', 0, 50);
        expect(tracker.state().status).toBe('waiting');
        for (let round = 0; round < 10; round += 1) {
            level('1:1', 0.1, ARRIVAL_MIN_EVENTS - 1);
            level('1:1', 0);
        }
        expect(tracker.state().status).toBe('waiting');
        level('1:1', 0.1, ARRIVAL_MIN_EVENTS);
        expect(tracker.state().status).toBe('arrived');
        level('1:1', 0, 10);
        expect(tracker.state().status).toBe('arrived');
        expect(tracker.levels()).toEqual([0, 0]);
    });
    it('番号のない通知と、別の番号の通知は、使わない', () => {
        const { tracker, level } = setup();
        tracker.claim('1:2');
        level(undefined, 0.3, 20);
        level('1:1', 0.3, 20);
        level('2:2', 0.3, 20);
        expect(tracker.state().status).toBe('waiting');
        expect(tracker.levels()).toBeNull();
    });
    it('読めないレベル（数・負・非数）は無視する', () => {
        const { tracker } = setup();
        tracker.claim('1:1');
        for (const bad of [undefined, null, [], [0.1], [0.1, 0.1, 0.1], [-1, 0.1], [Number.NaN, 0.1], ['0.1', '0.1'], { 0: 0.1 }]) tracker.level('1:1', bad);
        expect(tracker.levels()).toBeNull();
    });
    it('開始の応答より先に届いたレベルを、番号つきで持ち、応答で分かった番号と照合する', () => {
        const { tracker, level } = setup();
        level('1:5', 0.2, ARRIVAL_MIN_EVENTS);
        level('1:4', 0.2, ARRIVAL_MIN_EVENTS);
        expect(tracker.state().status).toBe('idle');
        tracker.claim('1:5');
        expect(tracker.state()).toEqual({ generation: '1:5', status: 'arrived' });
        tracker.claim('1:6');
        expect(tracker.state()).toEqual({ generation: '1:6', status: 'waiting' });
    });
    it('自分の音声の終了（ended_stream_generation が自分の番号）で ended。応答より先に届いた終了も照合する', () => {
        const { tracker, level } = setup();
        tracker.claim('1:2');
        tracker.stopped({ ended_stream_generation: '1:1' });
        tracker.stopped({});
        tracker.stopped(undefined);
        expect(tracker.state().status).toBe('waiting');
        tracker.stopped({ ended_stream_generation: '1:2' });
        expect(tracker.state()).toEqual({ generation: '1:2', status: 'ended' });
        level('1:2', 0.5, 20);
        expect(tracker.state().status).toBe('ended');
        expect(tracker.levels()).toBeNull();
        tracker.stopped({ ended_stream_generation: '1:3' });
        tracker.claim('1:3');
        expect(tracker.state()).toEqual({ generation: '1:3', status: 'ended' });
    });
    it('より新しい番号の開始で、自分の音声は終わっている。同じ・古い・番号のない開始は数えない', () => {
        const { tracker } = setup();
        tracker.claim('1:4');
        tracker.started('1:4');
        tracker.started('1:3');
        tracker.started(undefined);
        tracker.started('garbage');
        expect(tracker.state().status).toBe('waiting');
        tracker.started('1:5');
        expect(tracker.state().status).toBe('ended');
        const other = setup();
        other.tracker.claim('1:4');
        other.tracker.started('2:1');
        expect(other.tracker.state().status).toBe('ended');
    });
    it('エンジンの番号つきの喪失で、そのエンジンの音声だけが ended になる。別のエンジンの番号や、番号のない喪失は数えない', () => {
        const { tracker } = setup();
        tracker.claim('2:1');
        tracker.lost(1);
        tracker.lost(undefined);
        expect(tracker.state().status).toBe('waiting');
        tracker.lost(2);
        expect(tracker.state().status).toBe('ended');
    });
    it('ストリームの障害は、番号が自分の音声のときだけ ended にする。番号のない障害と別の番号の障害は数えない', () => {
        const { tracker } = setup();
        tracker.claim('1:2');
        tracker.failed(undefined);
        tracker.failed('1:1');
        expect(tracker.state().status).toBe('waiting');
        tracker.failed('1:2');
        expect(tracker.state().status).toBe('ended');
    });
    it('応答を待つあいだに届いた、自分の番号の障害と、自分のエンジンの喪失は、応答のあと ended にする。前の音声の障害では ended にしない', () => {
        const failed = setup();
        failed.tracker.failed('1:2');
        failed.tracker.claim('1:2');
        expect(failed.tracker.state().status).toBe('ended');
        const lost = setup();
        lost.tracker.lost(3);
        lost.tracker.claim('3:1');
        expect(lost.tracker.state().status).toBe('ended');
        // 切り替えの直前の、前の音声の障害・前のエンジンの喪失は、新しい確認を終わらせない。
        const previous = setup();
        previous.tracker.failed('1:1');
        previous.tracker.lost(1);
        previous.tracker.claim('2:2');
        expect(previous.tracker.state().status).toBe('waiting');
    });
    it('開始の応答を待つあいだに届いた、新しい番号の開始とプロセスの異常は、応答のあと自分の音声が終わったものとして扱う', () => {
        const newer = setup();
        newer.level('1:2', 0.2, ARRIVAL_MIN_EVENTS);
        newer.tracker.started('1:2');
        newer.tracker.started('1:3');
        newer.tracker.claim('1:2');
        expect(newer.tracker.state().status).toBe('ended');
        expect(newer.tracker.levels()).toBeNull();
        const lost = setup();
        lost.level('1:2', 0.2, ARRIVAL_MIN_EVENTS);
        lost.tracker.lost(1);
        lost.tracker.claim('1:2');
        expect(lost.tracker.state().status).toBe('ended');
        // 自分の開始と、古い番号の開始だけなら、終わっていない。
        const own = setup();
        own.tracker.started('1:2');
        own.tracker.started('1:1');
        own.tracker.claim('1:2');
        expect(own.tracker.state().status).toBe('waiting');
        // 確認を始め直す（release）より前に届いたものは、数えない。
        own.tracker.started('1:9');
        own.tracker.lost(1);
        own.tracker.release();
        own.tracker.claim('1:10');
        expect(own.tracker.state().status).toBe('waiting');
    });
    it('release で idle へ戻り、以後の自分の番号だった通知は使わない。reset ですべて忘れる', () => {
        const { tracker, level } = setup();
        tracker.claim('1:1');
        level('1:1', 0.2, ARRIVAL_MIN_EVENTS);
        tracker.release();
        expect(tracker.state()).toEqual({ generation: null, status: 'idle' });
        tracker.reset();
        tracker.claim('1:1');
        expect(tracker.state().status).toBe('waiting');
    });
    it('持っておく番号の数に上限があり、自分の番号は押し出さない', () => {
        const { tracker, level } = setup();
        tracker.claim('1:1');
        level('1:1', 0.2, ARRIVAL_MIN_EVENTS);
        for (let generation = 2; generation < 40; generation += 1) level(`1:${generation}`, 0.2);
        expect(tracker.state().status).toBe('arrived');
        tracker.claim('1:2');
        expect(tracker.state().status).toBe('waiting');
    });
    it('状態の購読は、状態が変わったときだけ呼ぶ。レベルの購読は、レベルが変わるたびに呼ぶ', () => {
        const { tracker, level } = setup();
        let states = 0;
        let levels = 0;
        const offState = tracker.subscribeState(() => { states += 1; });
        const offLevels = tracker.subscribeLevels(() => { levels += 1; });
        tracker.claim('1:1');
        level('1:1', 0.2, 2);
        expect(states).toBe(1);
        expect(levels).toBe(3);
        level('1:1', 0.2, ARRIVAL_MIN_EVENTS);
        expect(states).toBe(2);
        offState();
        offLevels();
        level('1:1', 0.3);
        expect(states).toBe(2);
        expect(levels).toBe(3 + ARRIVAL_MIN_EVENTS);
    });
});

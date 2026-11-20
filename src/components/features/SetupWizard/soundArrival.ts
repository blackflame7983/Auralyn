import type { Pair } from '@/lib/model/meter';

/** 無音のゼロは「届いた」に数えない。ゼロでないレベルが、ゼロをはさまずにこの時間・この件数続いたら、届いたとみなす。 */
export const ARRIVAL_MIN_MS = 250;
export const ARRIVAL_MIN_EVENTS = 5;
/** 開始の応答より先に届いたレベルを、番号つきで持っておく音声の数。 */
const REMEMBERED_STREAMS = 8;

/** 自分の音声の状態。idle は確認の音声がまだ無い（または手元で止めた）、ended は自分の音声が終わった。 */
export type ArrivalStatus = 'idle' | 'waiting' | 'arrived' | 'ended';
export interface ArrivalState { generation: string | null; status: ArrivalStatus }

interface Run {
    /** 最後に受けた入力レベル。受けていなければ null。 */
    levels: Pair | null;
    /** ゼロでないレベルが続いている区間。ゼロを受けたら null に戻る。 */
    streak: { since: number; count: number } | null;
    arrived: boolean;
}

/** 音声の番号 `"{engine}:{child}"`。読めなければ null。 */
const parseGeneration = (generation: string): [number, number] | null => {
    const match = /^(\d+):(\d+)$/.exec(generation);
    return match ? [Number(match[1]), Number(match[2])] : null;
};
const isNewer = (candidate: string, than: string) => {
    const a = parseGeneration(candidate);
    const b = parseGeneration(than);
    return !!a && !!b && (a[0] > b[0] || (a[0] === b[0] && a[1] > b[1]));
};

const readLevels = (value: unknown): Pair | null => {
    if (!Array.isArray(value) || value.length !== 2) return null;
    const left: unknown = value[0];
    const right: unknown = value[1];
    return typeof left === 'number' && typeof right === 'number' && Number.isFinite(left) && Number.isFinite(right) && left >= 0 && right >= 0 ? [left, right] : null;
};

/**
 * 音楽鑑賞の確認で、自分が始めた音声に音が届いたかを決める。
 * 通知は、番号（`audio-level`・`audio-started` の `stream_generation`、`audio-stopped` の `ended_stream_generation`）が
 * 自分の音声のものだけを使う。番号のない通知と別の番号の通知は、届いたことにも終わったことにも数えない。
 * 開始の応答（`claim`）より先に届いたレベルと終了は、番号つきで持っておき、応答で番号が分かってから照合する。
 */
export function createArrivalTracker(now: () => number = Date.now) {
    const runs = new Map<string, Run>();
    const ended = new Set<string>();
    // 開始の応答を待っているあいだに届いた、新しい音声の開始と、エンジンの喪失・ストリームの障害。応答で番号が分かってから照合する。
    const startedWhileWaiting = new Set<string>();
    const lostEngines = new Set<number>();
    const failedStreams = new Set<string>();
    let own: string | null = null;
    let state: ArrivalState = { generation: null, status: 'idle' };
    let levels: Pair | null = null;
    const stateListeners = new Set<() => void>();
    const levelListeners = new Set<() => void>();

    const trim = (keys: Map<string, Run> | Set<string>) => {
        while (keys.size > REMEMBERED_STREAMS) {
            const oldest = [...keys.keys()].find(candidate => candidate !== own);
            if (oldest === undefined) break;
            keys.delete(oldest);
        }
    };
    const markEnded = (generation: string) => { ended.add(generation); trim(ended); };
    const publish = (next: ArrivalState, nextLevels: Pair | null) => {
        const stateChanged = next.generation !== state.generation || next.status !== state.status;
        const levelsChanged = nextLevels !== levels;
        if (stateChanged) state = next;
        levels = nextLevels;
        if (stateChanged) stateListeners.forEach(listener => listener());
        if (levelsChanged || stateChanged) levelListeners.forEach(listener => listener());
    };
    const view = (generation: string): [ArrivalState, Pair | null] => {
        if (ended.has(generation)) return [{ generation, status: 'ended' }, null];
        const run = runs.get(generation);
        return [{ generation, status: run?.arrived ? 'arrived' : 'waiting' }, run?.levels ?? null];
    };

    return {
        /** 開始の応答で分かった自分の音声の番号。それまでに届いたレベル・終了を照合する。 */
        claim(generation: string) {
            own = generation;
            const engine = parseGeneration(generation)?.[0];
            if (failedStreams.has(generation) || (engine !== undefined && lostEngines.has(engine)) || [...startedWhileWaiting].some(started => isNewer(started, generation))) markEnded(generation);
            const [next, nextLevels] = view(generation);
            publish(next, nextLevels);
        },
        /** 自分の音声を手元で止めた、または確認をやめた。 */
        release() {
            own = null;
            startedWhileWaiting.clear();
            lostEngines.clear();
            failedStreams.clear();
            publish({ generation: null, status: 'idle' }, null);
        },
        reset() {
            runs.clear();
            ended.clear();
            startedWhileWaiting.clear();
            lostEngines.clear();
            failedStreams.clear();
            own = null;
            publish({ generation: null, status: 'idle' }, null);
        },
        level(generation: string | undefined, input: unknown) {
            const pair = readLevels(input);
            if (!generation || !pair || ended.has(generation)) return;
            const run = runs.get(generation) ?? { levels: null, streak: null, arrived: false };
            run.levels = pair;
            if (pair[0] === 0 && pair[1] === 0) run.streak = null;
            else {
                const at = now();
                run.streak = run.streak ? { since: run.streak.since, count: run.streak.count + 1 } : { since: at, count: 1 };
                if (!run.arrived && run.streak.count >= ARRIVAL_MIN_EVENTS && at - run.streak.since >= ARRIVAL_MIN_MS) run.arrived = true;
            }
            runs.set(generation, run);
            trim(runs);
            if (generation === own) publish({ generation, status: run.arrived ? 'arrived' : 'waiting' }, run.levels);
        },
        /** 自分より新しい音声が動き始めたら、自分の音声は終わっている。古い番号の通知は無視する。 */
        started(generation: string | undefined) {
            if (generation && own === null) startedWhileWaiting.add(generation);
            if (!generation || own === null || generation === own || !isNewer(generation, own) || state.status === 'ended') return;
            markEnded(own);
            publish({ generation: own, status: 'ended' }, null);
        },
        stopped(payload: { ended_stream_generation?: string } | null | undefined) {
            const generation = payload?.ended_stream_generation;
            if (!generation) return;
            markEnded(generation);
            if (generation === own) publish({ generation, status: 'ended' }, null);
        },
        /** 音声エンジンのプロセス（エンジンの番号）が失われた。その番号の音声は、すべて終わっている。 */
        lost(engineGeneration: number | undefined) {
            if (engineGeneration === undefined) return;
            lostEngines.add(engineGeneration);
            if (own !== null && parseGeneration(own)?.[0] === engineGeneration && state.status !== 'ended') {
                markEnded(own);
                publish({ generation: own, status: 'ended' }, null);
            }
        },
        /** ストリームの障害。番号が自分の音声のときだけ、終わった扱いにする。番号のない障害や、別の番号の障害は数えない。 */
        failed(generation: string | undefined) {
            if (!generation) return;
            failedStreams.add(generation);
            if (generation === own && state.status !== 'ended') {
                markEnded(generation);
                publish({ generation, status: 'ended' }, null);
            }
        },
        state: () => state,
        levels: () => levels,
        subscribeState(listener: () => void) { stateListeners.add(listener); return () => { stateListeners.delete(listener); }; },
        subscribeLevels(listener: () => void) { levelListeners.add(listener); return () => { levelListeners.delete(listener); }; },
    };
}

export type ArrivalTracker = ReturnType<typeof createArrivalTracker>;

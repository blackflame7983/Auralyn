// Rust の AudioHost と音声エンジンの子プロセスが持つ状態の模擬。音声の開始・停止と、音楽鑑賞の確認のセッション（src-tauri/src/audio/music_check.rs）の判断を、
// Rust と同じ規則で写す。IPC の応答は、フロントが実際に読む形にする。
export interface Source { kind: string; config: { purpose: string; appKey?: string; appName?: string; rawEndpointId?: string }; target?: string }
export interface RunningConfig {
    host: string; input: string | null; output: string; input_id?: string; output_id?: string; input_source?: Source; sample_rate?: number; buffer_size?: number;
}
interface Session {
    original: { config: RunningConfig; source: Source | null } | null;
    previousActive: RunningConfig | null;
    previousSource: Source | null;
    generation: string | null;
    config: RunningConfig | null;
}
/** 起動中のアプリの候補（process_input_sources）。 */
export interface Candidate { id: string; appKey: string; outputIds: string[] }

const isDefaultSource = (source?: Source | null) => !source || (source.kind === 'device' && source.config.purpose === 'voice');
const musicSource: Source = { kind: 'device', config: { purpose: 'music' } };
const voiceSource: Source = { kind: 'device', config: { purpose: 'voice' } };
export const NOT_HANDLED = Symbol('not handled');
const NOT_CHECKED = '確認した音声ではないため、設定を保存できません。もう一度確かめてください';
const NOT_READ = '音声の状態を取得できないため、何も変えずに中断しました。もう一度試してください';

export function createFakeEngine(emit: (name: string, payload?: unknown) => void) {
    const engine = {
        /** 子プロセス（reader_active）。 */
        process: false,
        /** ストリームの稼働。 */
        running: false,
        /** 出力側の障害のフラグ。停止しても残り、次の開始で消える（Rust と同じ）。ハンドルの有無は running で見る。 */
        failed: false,
        /** 状態の取得（auto_gain の状態）が失敗する。 */
        unreadable: false,
        /** 子のプロセスの世代（エンジンの番号）。 */
        engineGen: 1,
        /** 子が持つ前の入力元。停止しても残り、ResetInputSource で既定へ戻る。 */
        source: undefined as Source | undefined,
        /** Rust の active_config。 */
        active: null as RunningConfig | null,
        /** Rust の process_inputs.selected。 */
        selected: null as Source | null,
        attempts: 0,
        revision: 1,
        startedGeneration: null as string | null,
        session: null as Session | null,
        /** last_audio_config.json の中身。 */
        saved: null as RunningConfig | null,
        /** 処理設定（ノイズ低減・内蔵エフェクト）。commit が変え、失敗したら戻す。 */
        noiseOn: false,
        builtinOn: false,
        /** 処理設定の巻き戻しで、内蔵エフェクトの取り消しの記録が失効している。 */
        builtinUndoLost: false,
        startFailures: 0,
        restoreFails: false,
        commitFails: false,
        /** 最初の停止が一部だけ成功する（主の音声は止まるが、配信用の停止が失敗する）。 */
        partialStop: false,
        /** 次の停止が、何も変えずに拒まれる。 */
        rejectStop: false,
        /** 開始の応答に音声の番号が無い。 */
        omitGeneration: false,
        ops: [] as string[],
        candidates: [] as Candidate[],
        /** 開始の応答を返す直前に呼ぶ。応答より先に届く通知を作る。 */
        beforeResponse: null as ((generation: string) => void) | null,
        /** commit の処理設定の適用中に呼ぶ。 */
        duringProcessing: null as (() => void) | null,
    };
    const label = (attempt: number) => `${engine.engineGen}:${attempt}`;
    const own = () => label(engine.attempts);
    /** auto_gain の状態：止まっている・動いている・障害でハンドルが残っている・取得できない。 */
    const streamState = () => {
        if (!engine.process) return 'stopped' as const;
        if (engine.unreadable) return 'unknown' as const;
        // 障害のフラグは、ハンドルが残っているときだけ、障害のストリームとして扱う。
        if (!engine.running) return 'stopped' as const;
        return engine.failed ? 'failed' as const : 'running' as const;
    };
    const state = () => ({ is_running: engine.process, config: engine.active, condition_witness: { revision: String(engine.revision), epoch: '1' } });

    const stop = () => {
        if (engine.rejectStop) { engine.rejectStop = false; throw new Error('停止が拒まれました'); }
        engine.ops.push('stop');
        const ended = engine.running ? { ended_stream_generation: engine.startedGeneration ?? label(engine.attempts) } : {};
        engine.running = false;
        // 障害のフラグは、停止しても残る。
        engine.startedGeneration = null;
        engine.revision += 1;
        emit('audio-stopped', { stream_generation: label(engine.attempts), ...ended });
        if (engine.partialStop) { engine.partialStop = false; throw new Error('配信用の停止に失敗しました'); }
    };
    /** 開始した音声の登録（process_inputs.selected）。アプリの入力は、候補の ID を対象として持つ。 */
    /** start_internal_with_source。persist が偽の開始は、保存設定を書かない。 */
    const start = (request: { host: string; input: string | null; output: string; input_id?: string; output_id?: string }, requested: Source | undefined, persist: boolean) => {
        // resolve_input_source(None)：入力元を省いた開始は、Rust が持つ active_config の入力元が既定のときだけ通る。
        if (!requested && !isDefaultSource(engine.active?.input_source)) throw new Error('現在の入力はこの操作に対応していません。音声設定から入力を選んでください');
        // 子の validate_input_start：入力元を省いた開始は、子の前の入力元が既定以外なら拒む。動いたままの入力元の変更も拒む。
        if (!requested && !isDefaultSource(engine.source)) throw new Error('入力形式を確認できません。入力元を明示して開始してください');
        if ((!isDefaultSource(requested) || !isDefaultSource(engine.source)) && engine.running) throw new Error('音声を停止してから入力元・用途を変更してください');
        // 開始の試行は、失敗しても番号を使い切る。
        engine.attempts += 1;
        if (engine.startFailures > 0) { engine.startFailures -= 1; throw new Error('起動失敗'); }
        const config: RunningConfig = { host: request.host, input: request.input, output: request.output, input_id: request.input_id, output_id: request.output_id,
            ...(requested ? { input_source: requested } : {}), sample_rate: 48000, buffer_size: 512 };
        engine.process = true; engine.running = true; engine.failed = false;
        engine.source = requested; engine.active = config; engine.selected = requested ?? null;
        engine.startedGeneration = own();
        engine.revision += 1;
        if (persist) {
            engine.saved = config;
            // 保存を確定した開始は、確認のセッションを終わらせる。
            engine.session = null;
        }
        emit('audio-started', { sample_rate: 48000, buffer_size: 512, stream_generation: own() });
        return { sample_rate: 48000, buffer_size: 512, channels: 2, stream_generation: own() };
    };
    const owns = (generation: string | null) => !!generation && engine.startedGeneration === generation && generation.startsWith(`${engine.engineGen}:`);
    /** アプリの入力は、記録した古い PID でなく、今の候補をアプリの識別子と出力で照合し直す。1つに特定できたときだけ。 */
    const resolveOriginalSource = (original: NonNullable<Session['original']>): Source => {
        const source = original.config.input_source ?? voiceSource;
        if (source.kind !== 'process_loopback') return source;
        const key = (source.config.appKey ?? '').toLowerCase();
        const found = engine.candidates.filter(candidate => candidate.appKey.toLowerCase() === key);
        const sameOutput = found.filter(candidate => candidate.outputIds.includes(source.config.rawEndpointId ?? ''));
        const pool = sameOutput.length ? sameOutput : found;
        if (pool.length !== 1) throw new Error('元のアプリを1つに特定できないため、再開できません');
        return { ...source, target: pool[0].id };
    };
    const reopen = (original: NonNullable<Session['original']>) => {
        if (engine.restoreFails) throw new Error('元の音声を開き直せません');
        const source = resolveOriginalSource(original);
        engine.ops.push('start:restore');
        const c = original.config;
        start({ host: c.host, input: c.input, output: c.output, input_id: c.input_id, output_id: c.output_id }, source, false);
        if (engine.active) engine.active = { ...engine.active, input_source: c.input_source };
        // アプリの入力は、開始が登録した新しい対象をそのまま保持する。古い対象を書き戻さない。
        if (c.input_source?.kind !== 'process_loopback') engine.selected = original.source;
    };
    const verify = (generation: string) => {
        const session = engine.session;
        if (!session || session.generation !== generation || !owns(generation)) throw new Error(NOT_CHECKED);
        if (JSON.stringify(engine.active) !== JSON.stringify(session.config)) throw new Error('確認したあとに、音声の接続が変わりました。もう一度確かめてください');
        if (streamState() !== 'running') throw new Error('確認した音声が止まっているため、設定を保存できません。もう一度確かめてください');
    };

    interface BeginArgs { host: string; input: string; output: string; inputId?: string; outputId?: string; stopRunning?: boolean; consentGeneration?: string | null }
    /** begin_check：確認の音声を、保存設定を書かずに始める。同意は、見せた音声の番号が今の音声と一致するときだけ有効（声の確認は、同意なしで置き換える）。 */
    const beginCheck = (source: Source, request: BeginArgs, consent: 'consent' | 'implied') => {
        const stream = streamState();
        if (stream === 'unknown') throw new Error(NOT_READ);
        const occupied = stream === 'running' || stream === 'failed';
        const isOwn = occupied && owns(engine.session?.generation ?? null);
        const consented = consent === 'implied' || (!!request.stopRunning && (request.consentGeneration ?? null) === engine.startedGeneration);
        if (occupied && !isOwn && !consented) return { outcome: 'needs_consent', generation: engine.startedGeneration };
        if (!engine.session) {
            engine.session = { original: stream === 'running' && engine.active ? { config: engine.active, source: engine.selected } : null,
                previousActive: engine.active, previousSource: engine.selected, generation: null, config: null };
        }
        // 止めることに手をつけたら、結果に関わらず、記録を残す。
        if (occupied) stop();
        engine.session.generation = null; engine.session.config = null;
        engine.ops.push(source === musicSource ? 'start:music' : 'start:voice');
        const config = start({ host: request.host, input: request.input, output: request.output, input_id: request.inputId, output_id: request.outputId }, source, false);
        if (engine.omitGeneration) {
            // 番号の無い開始は、同じロックの中で片付けて、元へ戻してから、失敗を返す。
            stop();
            const session = engine.session;
            if (session.original) reopen(session.original);
            else { engine.active = session.previousActive; engine.selected = session.previousSource; if (engine.process) { engine.ops.push('reset-input-source'); engine.source = undefined; } }
            engine.session = null;
            throw new Error('開始した音声の番号を確認できないため、確認を取り消しました');
        }
        engine.session.generation = config.stream_generation; engine.session.config = engine.active;
        engine.beforeResponse?.(config.stream_generation);
        return { outcome: 'started', config };
    };

    const handle = (command: string, args: Record<string, unknown> | undefined): unknown => {
        switch (command) {
            case 'get_audio_state': return state();
            case 'auto_gain':
                // エンジンの子プロセスが無いとき、Rust は状態の取得を拒否する。
                if (!engine.process || engine.unreadable) throw new Error('音声エンジンに接続していません');
                return { running: engine.running && !engine.failed, streamFailed: engine.failed, streamOpen: engine.running };
            case 'stop_audio': stop(); return undefined;
            case 'start_audio': {
                const request = args as { host: string; input: string; output: string; inputId?: string; outputId?: string; inputSource?: { source: Source } };
                engine.ops.push('start');
                const requested = request.inputSource?.source;
                const withTarget = (args as { inputSource?: { candidateId?: string } }).inputSource?.candidateId;
                if (requested?.kind === 'process_loopback') {
                    // resolve_input_source：候補の ID があれば、その候補の対象を使う。省けば、登録された対象（selected）が今の候補のときだけ使える。
                    const target = withTarget ?? engine.selected?.target;
                    if (!target || !engine.candidates.some(candidate => candidate.id === target)) throw new Error('音声設定で起動中のアプリを選び直してください');
                    return start({ host: request.host, input: request.input, output: request.output, input_id: request.inputId, output_id: request.outputId }, { ...requested, target }, true);
                }
                return start({ host: request.host, input: request.input, output: request.output, input_id: request.inputId, output_id: request.outputId }, requested, true);
            }
            case 'begin_music_check': return beginCheck(musicSource, args as unknown as BeginArgs, 'consent');
            case 'begin_voice_check': return beginCheck(voiceSource, args as unknown as BeginArgs, 'implied');
            case 'commit_music_check': {
                const generation = (args as { streamGeneration: string }).streamGeneration;
                verify(generation);
                // 処理設定の適用：ノイズ低減・内蔵エフェクトをOFFにする。失敗したら、この操作で変えたものだけを戻す。
                const before = { noiseOn: engine.noiseOn, builtinOn: engine.builtinOn };
                engine.noiseOn = false; engine.builtinOn = false;
                engine.duringProcessing?.();
                try {
                    // 処理設定を変えているあいだに、障害や別の音声が入り込んでいないことを、書く直前に照合し直す。
                    verify(generation);
                    if (engine.commitFails) throw new Error('保存設定を書けません');
                } catch (error) {
                    engine.noiseOn = before.noiseOn;
                    // 反映待ちのあとでも、反映済みの状態から取り消せる。取り消しの記録が失効していれば、戻せない。
                    if (engine.builtinUndoLost) throw new Error(`${(error as Error).message}。処理設定を元へ戻せませんでした：内蔵エフェクト`);
                    engine.builtinOn = before.builtinOn;
                    throw error;
                }
                engine.saved = engine.active;
                engine.session = null;
                return undefined;
            }
            case 'cancel_music_check': {
                const session = engine.session;
                if (!session) return 'nothing_to_restore';
                const stream = streamState();
                if (stream === 'unknown') throw new Error(NOT_READ);
                const occupied = stream === 'running' || stream === 'failed';
                const ownHandle = occupied && owns(session.generation);
                if (!ownHandle && occupied) { engine.session = null; return 'kept_other'; }
                if (ownHandle) stop();
                if (session.original) {
                    reopen(session.original);
                    engine.session = null;
                    return 'restored_running';
                }
                engine.active = session.previousActive; engine.selected = session.previousSource;
                // 子は、停止しても直前の入力元を持ち続ける。既定へ戻す（ResetInputSource）。
                if (engine.process) { engine.ops.push('reset-input-source'); engine.source = undefined; }
                engine.session = null;
                return 'restored_stopped';
            }
            case 'get_process_input_sources': return engine.candidates.map(candidate => ({ id: candidate.id, appKey: candidate.appKey, name: candidate.appKey, routes: candidate.outputIds.map(id => ({ id, name: id, muted: false })) }));
            default: return NOT_HANDLED;
        }
    };

    /** 開いた時点の状態。動いていた音声と、保存設定を同じ内容にする。 */
    const given = (running: boolean, source?: Source, config: RunningConfig = { host: 'WASAPI', input: 'USB マイク', output: 'Speakers' }) => {
        const active = running ? { ...config, ...(source ? { input_source: source } : {}), sample_rate: 48000, buffer_size: 512 } : null;
        Object.assign(engine, { process: running, running, failed: false, unreadable: false, engineGen: 1, source, active, selected: source ?? null, attempts: running ? 1 : 0, revision: 1,
            startedGeneration: running ? '1:1' : null, session: null, saved: running ? { ...config } : null, noiseOn: false, builtinOn: false, builtinUndoLost: false, startFailures: 0, restoreFails: false,
            commitFails: false, partialStop: false, rejectStop: false, omitGeneration: false, ops: [], candidates: [], beforeResponse: null, duringProcessing: null });
    };
    given(false);
    return {
        engine, handle, given, own, label,
        /** 出力側の障害。ハンドルは残り、停止の通知は無い。番号つきの通知と、番号のない既存の通知を送る。 */
        failStream: () => { engine.failed = true; emit('audio-stream-failed', { stream_generation: engine.startedGeneration, message: 'device lost' }); emit('audio-stream-error', 'device lost'); },
        /** 子プロセスを作り直す。以前の音声は、すべて終わる。 */
        restartEngine: () => {
            const lost = engine.engineGen;
            Object.assign(engine, { engineGen: engine.engineGen + 1, attempts: 0, running: false, failed: false, startedGeneration: null, source: undefined, process: true });
            emit('audio-engine-lost', { engine_generation: lost });
        },
    };
}

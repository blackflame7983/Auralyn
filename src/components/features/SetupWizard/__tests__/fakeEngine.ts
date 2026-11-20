// Rust の AudioHost と音声エンジンが持つ状態の模擬。音声の開始・停止と、音楽鑑賞の確認のセッション（src-tauri/src/audio/music_check.rs）の判断を、
// Rust と同じ規則で写す。IPC の応答は、フロントが実際に読む形にする。
export interface Source { kind: string; config: { purpose: string } }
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

const isDefaultSource = (source?: Source | null) => !source || (source.kind === 'device' && source.config.purpose === 'voice');
const musicSource: Source = { kind: 'device', config: { purpose: 'music' } };
const voiceSource: Source = { kind: 'device', config: { purpose: 'voice' } };
export const NOT_HANDLED = Symbol('not handled');

export function createFakeEngine(emit: (name: string, payload?: unknown) => void) {
    const engine = {
        /** 子プロセス（reader_active）。 */
        process: false,
        /** ストリームの稼働。 */
        running: false,
        failed: false,
        /** 音声エンジンが持つ前の入力元。停止しても残る。 */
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
        startFailures: 0,
        restoreFails: false,
        commitFails: false,
        ops: [] as string[],
        /** 開始の応答を返す直前に呼ぶ。応答より先に届く通知を作る。 */
        beforeResponse: null as ((generation: string) => void) | null,
    };
    const label = (attempt: number) => `1:${attempt}`;
    const own = () => label(engine.attempts);
    const audioRunning = () => engine.process && engine.running && !engine.failed;
    const state = () => ({ is_running: engine.process, config: engine.active, condition_witness: { revision: String(engine.revision), epoch: '1' } });

    const stop = () => {
        engine.ops.push('stop');
        const ended = engine.running ? { ended_stream_generation: label(engine.attempts) } : {};
        engine.running = false;
        engine.failed = false;
        engine.startedGeneration = null;
        engine.revision += 1;
        emit('audio-stopped', { stream_generation: label(engine.attempts), ...ended });
    };
    /** start_internal_with_source。persist が偽の開始は、保存設定を書かない。 */
    const start = (request: { host: string; input: string | null; output: string; input_id?: string; output_id?: string }, requested: Source | undefined, persist: boolean) => {
        // resolve_input_source(None)：入力元を省いた開始は、Rust が持つ active_config の入力元が既定のときだけ通る（音声エンジン側の古い入力元は写していない）。
        if (!requested && !isDefaultSource(engine.active?.input_source)) throw new Error('現在の入力はこの操作に対応していません。音声設定から入力を選んでください');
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
        if (persist) engine.saved = config;
        emit('audio-started', { sample_rate: 48000, buffer_size: 512, stream_generation: own() });
        return { sample_rate: 48000, buffer_size: 512, channels: 2, stream_generation: own() };
    };
    const checkedRunning = (generation: string | null) => !!generation && engine.startedGeneration === generation && audioRunning();
    const reopen = (original: NonNullable<Session['original']>) => {
        if (engine.restoreFails) throw new Error('元の音声を開き直せません');
        engine.ops.push('start:restore');
        const c = original.config;
        start({ host: c.host, input: c.input, output: c.output, input_id: c.input_id, output_id: c.output_id }, c.input_source ?? voiceSource, false);
        if (engine.active) engine.active = { ...engine.active, input_source: c.input_source };
        engine.selected = original.source;
    };
    const verify = (generation: string) => {
        const session = engine.session;
        if (!session || session.generation !== generation || engine.startedGeneration !== generation) throw new Error('確認した音声ではないため、設定を保存できません。もう一度確かめてください');
        if (JSON.stringify(engine.active) !== JSON.stringify(session.config)) throw new Error('確認したあとに、音声の接続が変わりました。もう一度確かめてください');
        if (!audioRunning()) throw new Error('確認した音声が止まっているため、設定を保存できません。もう一度確かめてください');
    };

    const handle = (command: string, args: Record<string, unknown> | undefined): unknown => {
        switch (command) {
            case 'get_audio_state': return state();
            case 'auto_gain':
                // エンジンの子プロセスが無いとき、Rust は状態の取得を拒否する。
                if (!engine.process) throw new Error('音声エンジンに接続していません');
                return { running: audioRunning(), streamFailed: engine.failed };
            case 'stop_audio': stop(); return undefined;
            case 'start_audio': {
                const request = args as { host: string; input: string; output: string; inputId?: string; outputId?: string; inputSource?: { source: Source } };
                engine.ops.push('start');
                return start({ host: request.host, input: request.input, output: request.output, input_id: request.inputId, output_id: request.outputId }, request.inputSource?.source, true);
            }
            case 'begin_music_check': {
                const request = args as { host: string; input: string; output: string; inputId?: string; outputId?: string; stopRunning: boolean };
                const running = audioRunning();
                const isOwn = running && checkedRunning(engine.session?.generation ?? null);
                if (running && !isOwn && !request.stopRunning) return { outcome: 'needs_consent' };
                if (!engine.session) {
                    engine.session = { original: running && engine.active ? { config: engine.active, source: engine.selected } : null,
                        previousActive: engine.active, previousSource: engine.selected, generation: null, config: null };
                }
                if (running) stop();
                engine.session.generation = null; engine.session.config = null;
                engine.ops.push('start:music');
                const config = start({ host: request.host, input: request.input, output: request.output, input_id: request.inputId, output_id: request.outputId }, musicSource, false);
                engine.session.generation = config.stream_generation; engine.session.config = engine.active;
                engine.beforeResponse?.(config.stream_generation);
                return { outcome: 'started', config };
            }
            case 'verify_music_check': verify((args as { streamGeneration: string }).streamGeneration); return undefined;
            case 'commit_music_check': {
                if (engine.commitFails) throw new Error('保存設定を書けません');
                verify((args as { streamGeneration: string }).streamGeneration);
                engine.saved = engine.active;
                engine.session = null;
                return undefined;
            }
            case 'cancel_music_check': {
                const session = engine.session;
                if (!session) return 'nothing_to_restore';
                const isOwn = checkedRunning(session.generation);
                const any = isOwn || audioRunning();
                if (!isOwn && any) { engine.session = null; return 'kept_other'; }
                if (isOwn) stop();
                if (session.original) reopen(session.original);
                else { engine.active = session.previousActive; engine.selected = session.previousSource; }
                engine.session = null;
                return 'restored';
            }
            default: return NOT_HANDLED;
        }
    };

    /** 開いた時点の状態。動いていた音声と、保存設定を同じ内容にする。 */
    const given = (running: boolean, source?: Source, config: RunningConfig = { host: 'WASAPI', input: 'USB マイク', output: 'Speakers' }) => {
        const active = running ? { ...config, ...(source ? { input_source: source } : {}), sample_rate: 48000, buffer_size: 512 } : null;
        Object.assign(engine, { process: running, running, failed: false, source, active, selected: source ?? null, attempts: running ? 1 : 0, revision: 1,
            startedGeneration: running ? label(1) : null, session: null, saved: running ? { ...config } : null, startFailures: 0, restoreFails: false, commitFails: false, ops: [], beforeResponse: null });
    };
    given(false);
    return { engine, handle, given, own, label, failStream: () => { engine.failed = true; emit('audio-stream-error', 'device lost'); } };
}

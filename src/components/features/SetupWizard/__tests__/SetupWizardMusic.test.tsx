import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { toast } from 'sonner';
import { SetupWizardModal } from '../SetupWizardModal';
import type { SetupWizardModalProps } from '../wizardModel';
import type { AudioDevice } from '../../../../api/audio';
import { LocaleProvider } from '@/i18n/LocaleProvider';
import { MeterProvider } from '../../LevelMeter/MeterContext';
import { createLocaleStore, type Locale } from '@/i18n/locale';
import { message } from '@/i18n/messages';

vi.mock('sonner', () => ({ toast: { info: vi.fn(), success: vi.fn(), warning: vi.fn(), error: vi.fn() } }));

// アプリと同じく、ウィザードを MeterProvider（エンジンの稼働は常に true）の中に置く。音声の通知は、本物の購読（listen）へ流す。
const handlers: { name: string; callback: (event: { event: string; id: number; payload: unknown }) => void }[] = [];
const emit = (name: string, payload?: unknown) => handlers.filter(entry => entry.name === name).forEach(entry => entry.callback({ event: name, id: 1, payload }));
const label = (attempt: number) => `1:${attempt}`;
// 自分の番号のレベルを、時計を進めながら流す。届いたかは、ゼロでないレベルがゼロをはさまず少し続いたときだけ決まる。
const stream = (generation: string | undefined, level: number, count = 6, gapMs = 60) => {
    act(() => {
        for (let index = 0; index < count; index += 1) {
            vi.setSystemTime(Date.now() + gapMs);
            emit('audio-level', { input: [level, level], output: [level, level], ...(generation ? { stream_generation: generation } : {}) });
        }
    });
};

const device = (name: string, isInput = false, isDefault = false): AudioDevice => ({
    name, host: 'WASAPI', is_input: isInput, index: 0, channels: 2, is_default: isDefault,
});
let inputs: AudioDevice[];
let outputs: AudioDevice[];
let startFailures: number;
let saveFails: boolean;
// 開始の応答を返す直前に呼ぶ。応答より先に届くレベルを作る。
let beforeResponse: ((generation: string) => void) | null;

interface Source { kind: string; config: { purpose: string } }
interface RunningConfig { host: string; input: string; output: string; input_source?: Source; sample_rate?: number; buffer_size?: number }
// Rust の AudioHost と音声エンジンが持つ状態。process は子プロセス（reader_active）、running はストリーム、source は前の入力元、attempts は開始の試行の数。
let engine: { process: boolean; running: boolean; source?: Source; config: RunningConfig | null; attempts: number; revision: number };
// last_audio_config.json の中身（次回起動の自動開始が読む保存設定）。
let savedFile: RunningConfig | null;
const isDefaultSource = (source?: Source) => !source || (source.kind === 'device' && source.config.purpose === 'voice');
const musicSource: Source = { kind: 'device', config: { purpose: 'music' } };
const voiceSource: Source = { kind: 'device', config: { purpose: 'voice' } };
const originalConfig: RunningConfig = { host: 'WASAPI', input: 'USB マイク', output: 'Speakers' };
// 動いていた音声を、開いた時点の状態として与える。保存設定も同じ内容にする。
const givenEngine = (running: boolean, source?: Source, config: RunningConfig = originalConfig) => {
    engine = { process: running, running, source, config: running ? { ...config, ...(source ? { input_source: source } : {}) } : null, attempts: running ? 1 : 0, revision: 1 };
    savedFile = running ? { ...config } : null;
};
// 開いた時点のエンジンが動いていない（保存設定もない）状態から始める。
const stateNow = () => ({ is_running: engine.process, config: engine.running ? engine.config : null, condition_witness: { revision: String(engine.revision), epoch: '1' } });

const SAVE = '設定を保存して開始';
const musicPurpose = { source: musicSource };
let startOrder: string[];

beforeEach(() => {
    vi.useFakeTimers({ toFake: ['Date'] });
    localStorage.clear();
    handlers.length = 0;
    inputs = [device('USB マイク', true, true), device('CABLE Output (VB-Audio Virtual Cable)', true)];
    outputs = [device('CABLE Input (VB-Audio Virtual Cable)'), device('Headphones'), device('Speakers', false, true)];
    startFailures = 0;
    saveFails = false;
    beforeResponse = null;
    startOrder = [];
    givenEngine(false);
    vi.mocked(toast.success).mockClear();
    vi.mocked(listen).mockReset();
    vi.mocked(listen).mockImplementation((name: string, callback) => {
        const entry = { name, callback: callback as (typeof handlers)[number]['callback'] };
        handlers.push(entry);
        return Promise.resolve(() => { const index = handlers.indexOf(entry); if (index >= 0) handlers.splice(index, 1); });
    });
    vi.mocked(invoke).mockReset();
    vi.mocked(invoke).mockImplementation(async (command, args) => {
        switch (command) {
            case 'get_audio_devices': return { inputs, outputs };
            case 'begin_display_locale_session': return 1;
            case 'set_display_locale': return true;
            case 'get_audio_state': return stateNow();
            case 'auto_gain':
                // エンジンの子プロセスが無いとき、Rust は状態の取得を拒否する。
                if (!engine.process) throw new Error('音声エンジンに接続していません');
                return { running: engine.running, streamFailed: false };
            case 'stop_audio': {
                startOrder.push('stop');
                const ended = engine.running ? { ended_stream_generation: label(engine.attempts) } : {};
                engine = { ...engine, running: false, config: null, revision: engine.revision + 1 };
                emit('audio-stopped', { stream_generation: label(engine.attempts), ...ended });
                return;
            }
            case 'start_audio': {
                // src-tauri/src/audio/process_inputs.rs の resolve_input_source と、audio.rs・audio_engine/core/input.rs の拒否。
                const request = args as { host: string; input: string; output: string; inputSource?: { source: Source }; persist?: boolean };
                const requested = request.inputSource?.source;
                if (!requested && !isDefaultSource(engine.source)) throw new Error('現在の入力はこの操作に対応していません。音声設定から入力を選んでください');
                if ((!isDefaultSource(requested) || !isDefaultSource(engine.source)) && engine.running) throw new Error('音声を停止してから入力元・用途を変更してください');
                // 開始の試行は、失敗しても番号を使い切る。
                engine = { ...engine, attempts: engine.attempts + 1 };
                if (startFailures > 0) { startFailures -= 1; throw new Error('起動失敗'); }
                const config: RunningConfig = { host: request.host, input: request.input, output: request.output, ...(requested ? { input_source: requested } : {}), sample_rate: 48000, buffer_size: 512 };
                engine = { ...engine, process: true, running: true, source: requested, config, revision: engine.revision + 1 };
                startOrder.push('start');
                emit('audio-started', { sample_rate: 48000, buffer_size: 512, stream_generation: label(engine.attempts) });
                // persist=false の確認用の開始は、保存設定を書き換えない。
                if (request.persist !== false) savedFile = config;
                beforeResponse?.(label(engine.attempts));
                return { sample_rate: 48000, buffer_size: 512, channels: 2, stream_generation: label(engine.attempts) };
            }
            case 'save_running_audio_config': {
                if (saveFails) throw new Error('音声の条件が変わりました。現在の設定を確認してから再試行してください。');
                // validate_expected_start_state: 動いていて、呼び出し側が読んだ状態と今の状態が一致するときだけ書く。
                const expected = (args as { expectedState: unknown }).expectedState;
                // Rust は、動いている音声が、呼び出し側の確認した音声の番号のときだけ書く。
                if ((args as { streamGeneration?: string }).streamGeneration !== label(engine.attempts)) throw new Error('確認した音声ではないため、設定を保存できません。もう一度確かめてください');
                if (!engine.process || !engine.config || JSON.stringify(expected) !== JSON.stringify(stateNow())) throw new Error('音声の条件が変わりました。現在の設定を確認してから再試行してください。');
                savedFile = engine.config;
                return;
            }
            case 'get_engine_runtime_stats': return { latencyMetadata: { streamRunning: true }, noiseReductionEnabled: false, noiseReductionMode: 'high', noiseControlStrength: 0.6, noiseVoiceGuard: false };
            case 'builtin_effects': return { epoch: 'e', revision: '1', appliedRevision: '1', config: { active: false }, pending: false, undoToken: null, error: null };
            default: return;
        }
    });
});
afterEach(() => { cleanup(); vi.useRealTimers(); });

const renderWizard = async (locale: Locale = 'ja', extra: Partial<SetupWizardModalProps> = {}) => {
    const onApplyConfig = vi.fn<SetupWizardModalProps['onApplyConfig']>((host, input, output, actual, source) => {
        localStorage.setItem('vst_host_audio_config', JSON.stringify({ host, input, output, sampleRate: actual.sample_rate, bufferSize: actual.buffer_size,
            inputChannels: actual.routing?.inputChannels, outputRouting: actual.routing?.outputRouting, ...(source ? { inputSource: source } : {}) }));
        localStorage.setItem('vst_host_wizard_done', 'true');
    });
    const onClose = vi.fn();
    const store = createLocaleStore(() => locale, () => true);
    render(<MeterProvider running><LocaleProvider store={store}><SetupWizardModal isOpen onClose={onClose} onSkip={vi.fn()} onApplyConfig={onApplyConfig} {...extra} /></LocaleProvider></MeterProvider>);
    await screen.findByRole('radio', { name: message(locale, 'wizard.musicGoal') });
    return { onApplyConfig, onClose };
};
const toPcAudio = async (locale: Locale = 'ja', extra: Partial<SetupWizardModalProps> = {}) => {
    const callbacks = await renderWizard(locale, extra);
    fireEvent.click(screen.getByRole('radio', { name: message(locale, 'wizard.musicGoal') }));
    await screen.findByRole('heading', { name: message(locale, 'wizard.musicInput') });
    return callbacks;
};
const next = (locale: Locale = 'ja') => screen.getByRole('button', { name: new RegExp(message(locale, 'common.next')) });
const toListening = async (locale: Locale = 'ja', extra: Partial<SetupWizardModalProps> = {}) => {
    const callbacks = await toPcAudio(locale, extra);
    await waitFor(() => expect(next(locale)).toBeEnabled());
    fireEvent.click(next(locale));
    await screen.findByRole('heading', { name: message(locale, 'wizard.musicListenHeading') });
    return callbacks;
};
// 手順4へ進む。別の音声が動いていなければ、確認の音声がすぐ始まる。
const toCheck = async (locale: Locale = 'ja', output = 'Headphones', extra: Partial<SetupWizardModalProps> = {}) => {
    const callbacks = await toListening(locale, extra);
    fireEvent.change(screen.getByRole('combobox', { name: message(locale, 'wizard.musicListenLabel') }), { target: { value: output } });
    fireEvent.click(next(locale));
    await screen.findByRole('heading', { name: message(locale, 'wizard.musicCheck') });
    return callbacks;
};
// 手順4に入り、確認の音声が動いて、自分の番号が分かるまで待つ。
const toRunningCheck = async (locale: Locale = 'ja', output = 'Headphones', extra: Partial<SetupWizardModalProps> = {}) => {
    const callbacks = await toCheck(locale, output, extra);
    await screen.findByRole('meter', { name: message(locale, 'wizard.musicLevel') });
    return callbacks;
};
const commandCalls = (name: string) => vi.mocked(invoke).mock.calls.filter(([command]) => command === name);
const startCalls = () => commandCalls('start_audio');
const stopCalls = () => commandCalls('stop_audio');
const actions = () => within(screen.getByTestId('setup-actions'));
const ownGeneration = () => label(engine.attempts);

describe('音楽鑑賞の手順2：PCの音（#806）', () => {
    it('仮想ケーブルの録音側を自動で選び、矢印の説明と「マイク／PCの音」の切替を出さない', async () => {
        await toPcAudio();
        const select = screen.getByRole('combobox', { name: '機器' });
        await waitFor(() => expect(select).toHaveValue('CABLE Output (VB-Audio Virtual Cable)'));
        expect(screen.queryByText(/再生アプリ → CABLE Input/)).not.toBeInTheDocument();
        expect(screen.queryByRole('radio', { name: 'マイク' })).not.toBeInTheDocument();
        expect(screen.queryByRole('radio', { name: 'PCの音' })).not.toBeInTheDocument();
        expect(screen.queryByText('音の元')).not.toBeInTheDocument();
        expect(screen.queryByRole('button', { name: 'VB-CABLEをダウンロード' })).not.toBeInTheDocument();
        expect(screen.queryByText(message('ja', 'guide.copy.215'))).not.toBeInTheDocument();
        expect(next()).toBeEnabled();
    });
    it('自動で選んだあとも、別の機器を選び直せる', async () => {
        await toPcAudio();
        const select = screen.getByRole('combobox', { name: '機器' });
        await waitFor(() => expect(select).toHaveValue('CABLE Output (VB-Audio Virtual Cable)'));
        fireEvent.change(select, { target: { value: 'USB マイク' } });
        expect(select).toHaveValue('USB マイク');
    });
    it('仮想ケーブルが複数あれば、標準の CABLE Output を選ぶ。組を決められないときは選ばない', async () => {
        inputs = [device('CABLE-A Output (VB-Audio Cable A)', true), device('CABLE Output (VB-Audio Virtual Cable)', true)];
        await toPcAudio();
        await waitFor(() => expect(screen.getByRole('combobox', { name: '機器' })).toHaveValue('CABLE Output (VB-Audio Virtual Cable)'));
        cleanup();
        inputs = [device('CABLE-A Output (VB-Audio Cable A)', true), device('CABLE-B Output (VB-Audio Cable B)', true)];
        await toPcAudio();
        await waitFor(() => expect(screen.getByRole('combobox', { name: '機器' })).toBeEnabled());
        expect(screen.getByRole('combobox', { name: '機器' })).toHaveValue('');
        expect(next()).toBeDisabled();
    });
    it('仮想ケーブルが見つからないときだけ、導入の案内と配布ページへの入口を出す', async () => {
        inputs = [device('USB マイク', true, true)];
        await toPcAudio();
        expect(await screen.findByText(message('ja', 'guide.copy.215'))).toBeInTheDocument();
        expect(screen.getByRole('combobox', { name: '機器' })).toHaveValue('');
        expect(next()).toBeDisabled();
        expect(actions().getByRole('status')).toHaveTextContent(message('ja', 'wizard.musicInstallCable'));
        fireEvent.click(screen.getByRole('button', { name: 'VB-CABLEをダウンロード' }));
        expect(invoke).toHaveBeenCalledWith('open_url', { url: 'https://vb-audio.com/Cable/' });
    });
    it('機器の読み込み中は、導入の案内を出さない', async () => {
        const base = vi.mocked(invoke).getMockImplementation();
        if (!base) throw new Error('invoke の模擬実装がありません');
        let release!: () => void;
        const gate = new Promise<void>(resolve => { release = resolve; });
        vi.mocked(invoke).mockImplementation(async (command, args, options) => {
            if (command === 'get_audio_devices') await gate;
            return base(command, args, options);
        });
        inputs = [device('USB マイク', true, true)];
        await toPcAudio();
        expect(screen.queryByText(message('ja', 'guide.copy.215'))).not.toBeInTheDocument();
        await act(async () => { release(); });
        expect(await screen.findByText(message('ja', 'guide.copy.215'))).toBeInTheDocument();
    });
    it('配信・通話と「自分の声を聴く」の入力は、これまでどおり音の元の切替を出す', async () => {
        await renderWizard();
        fireEvent.click(screen.getByRole('radio', { name: '自分の声を聴く' }));
        await screen.findByRole('heading', { name: 'マイクを選んでください' });
        expect(screen.getByRole('radio', { name: 'マイク' })).toBeChecked();
        expect(screen.getByRole('radio', { name: 'PCの音' })).toBeInTheDocument();
    });
});

describe('音楽鑑賞の手順3：聴く機器（#806）', () => {
    it('「Windows既定」とマイクの注意を出さず、仮想ケーブルを除いた実機の一覧から名前で選ぶ', async () => {
        await toListening();
        expect(screen.queryByRole('radio')).not.toBeInTheDocument();
        expect(screen.queryByText(message('ja', 'guide.copy.198'))).not.toBeInTheDocument();
        expect(screen.queryByText(message('ja', 'guide.copy.201'))).not.toBeInTheDocument();
        expect(screen.queryByText(/マイク使用時/)).not.toBeInTheDocument();
        const select = screen.getByRole('combobox', { name: '聴く機器' });
        expect(within(select).getAllByRole('option').map(option => option.textContent)).toEqual(['聴く機器を選択してください', 'Headphones', 'Speakers']);
        expect(select).toHaveValue('');
        expect(next()).toBeDisabled();
        expect(actions().getByRole('status')).toHaveTextContent('聴く機器を選ぶと次へ進めます');
        fireEvent.change(select, { target: { value: 'Headphones' } });
        expect(next()).toBeEnabled();
    });
    it('保存済みの聴く機器があれば選んだ状態で出し、Windows既定の機器を黙って選ばない', async () => {
        givenEngine(true, undefined, { host: 'WASAPI', input: 'CABLE Output (VB-Audio Virtual Cable)', output: 'Headphones' });
        await toListening();
        await waitFor(() => expect(screen.getByRole('combobox', { name: '聴く機器' })).toHaveValue('Headphones'));
    });
    it('左の手順の名前は、音楽鑑賞では「PCの音」「聴く機器」「音を確かめる」になる', async () => {
        await toListening();
        const steps = within(screen.getByRole('navigation', { name: 'セットアップの進捗' })).getAllByRole('listitem').map(item => item.textContent);
        expect(steps).toEqual(['使い道（完了）', 'PCの音（完了）', '3聴く機器', '4音を確かめる']);
    });
    it('自分の声を聴くの出力は、これまでどおり「Windows既定」とマイクの注意を出す', async () => {
        await renderWizard();
        fireEvent.click(screen.getByRole('radio', { name: '自分の声を聴く' }));
        await waitFor(() => expect(next()).toBeEnabled());
        fireEvent.click(next());
        expect(await screen.findByRole('radio', { name: message('ja', 'guide.copy.198') })).toBeInTheDocument();
        expect(screen.getByText(message('ja', 'guide.copy.201'))).toBeInTheDocument();
    });
});

const closeSetup = () => {
    fireEvent.click(screen.getByRole('button', { name: 'セットアップを閉じる' }));
    fireEvent.click(within(screen.getByRole('alertdialog', { name: 'セットアップを中断しますか？' })).getByRole('button', { name: '中断する' }));
};
// 保存の前にやめたなら、確認の開始も元へ戻す開始も、保存設定を書かない。
const expectOriginalSaved = () => {
    expect(savedFile).toEqual(originalConfig);
};
// 描画の更新を待つ。通知が画面に反映されないことを確かめるときも、反映される時間は待つ。
const settle = () => act(async () => { await new Promise(resolve => setTimeout(resolve, 60)); });
const waiting = () => screen.queryByText('音を待っています');
const arrived = () => screen.queryByText('音が届きました');
const answer = (name: string) => fireEvent.click(screen.getByRole('button', { name }));

describe('音楽鑑賞の手順4：音を確かめる（#806）', () => {
    it('入ると、保存設定を書き換えない開始で確認の音声を始め、再生アプリの出力先を1文で案内して、音を待つ', async () => {
        await toRunningCheck();
        expect(startCalls()).toHaveLength(1);
        expect(startCalls()[0][1]).toMatchObject({ host: 'WASAPI', input: 'CABLE Output (VB-Audio Virtual Cable)', output: 'Headphones', inputSource: musicPurpose, persist: false });
        expect(screen.getByText('再生アプリの出力先を「CABLE Input」にして、音楽を再生してください。')).toBeInTheDocument();
        expect(waiting()).toBeInTheDocument();
        expect(arrived()).not.toBeInTheDocument();
        expect(screen.queryByRole('button', { name: '聞こえる' })).not.toBeInTheDocument();
        expect(actions().getByRole('button', { name: SAVE })).toBeDisabled();
        expect(actions().getByText(message('ja', 'wizard.musicCheckToContinue'))).toBeInTheDocument();
        // 動いている音声が無いので、状態の確認で子プロセスを探らず、止めもしない。
        expect(commandCalls('auto_gain')).toHaveLength(0);
        expect(stopCalls()).toHaveLength(0);
        expect(savedFile).toBeNull();
    });
    it('録音側と対になる再生側の名前を CABLE-A のような組でも求める', async () => {
        inputs = [device('CABLE-A Output (VB-Audio Cable A)', true)];
        await toRunningCheck();
        expect(screen.getByText('再生アプリの出力先を「CABLE-A Input」にして、音楽を再生してください。')).toBeInTheDocument();
    });
    it('対が分からない機器では、名前を出さない文にする', async () => {
        inputs = [device('Voicemeeter Output', true)];
        await toRunningCheck();
        expect(screen.getByText(message('ja', 'wizard.musicPlayToGeneric'))).toBeInTheDocument();
        expect(screen.queryByText(/「CABLE/)).not.toBeInTheDocument();
    });
    it('手順3で選んだ聴く機器の名前を出し、「あとで確かめる」は枠のある見た目にする', async () => {
        await toRunningCheck();
        expect(screen.getByText('聴く機器：Headphones')).toBeInTheDocument();
        expect(screen.getByRole('button', { name: 'あとで確かめる' })).toHaveAttribute('aria-pressed', 'false');
    });
});

describe('自分の音声の番号で見る（#806）', () => {
    it('番号のないレベルと、別の番号・古い番号のレベルでは、届いたことにしない。自分の番号のレベルで届く', async () => {
        await toRunningCheck();
        stream(undefined, 0.2, 20);
        stream('1:99', 0.2, 20);
        stream(label(engine.attempts - 1), 0.2, 20);
        await settle();
        expect(waiting()).toBeInTheDocument();
        expect(arrived()).not.toBeInTheDocument();
        stream(ownGeneration(), 0.2);
        expect(await screen.findByText('音が届きました')).toBeInTheDocument();
        expect(screen.getByText('聴く機器から聞こえますか？')).toBeInTheDocument();
    });
    it('メーターの帯には、自分の番号のレベルだけを出す', async () => {
        await toRunningCheck();
        const meterBar = () => screen.getByRole('meter', { name: '入力レベル' });
        stream('1:99', 0.9, 3);
        const before = meterBar().getAttribute('aria-valuetext') ?? '';
        stream(ownGeneration(), 0.1, 1);
        expect(meterBar().getAttribute('aria-valuetext')).not.toBe(before);
        expect(meterBar().getAttribute('aria-valuetext')).toContain('-20.0');
    });
    it('開始の応答より先に届いた自分の番号のレベルは、応答で番号が分かってから照合して、届いたことにする', async () => {
        beforeResponse = generation => { stream(generation, 0.2); };
        await toRunningCheck();
        expect(await screen.findByText('音が届きました')).toBeInTheDocument();
    });
    it('開始の応答より先に届いた、別の番号のレベルは、応答のあとも届いたことにしない', async () => {
        beforeResponse = () => { stream('1:77', 0.2); stream(undefined, 0.2); };
        await toRunningCheck();
        await settle();
        expect(waiting()).toBeInTheDocument();
        expect(arrived()).not.toBeInTheDocument();
    });
    it('開始の前から通知を受けられる。確認の音声は、購読が済んでから始める', async () => {
        const subscribed: string[] = [];
        let release!: () => void;
        const gate = new Promise<void>(resolve => { release = resolve; });
        vi.mocked(listen).mockImplementation((name: string, callback) => {
            const entry = { name, callback: callback as (typeof handlers)[number]['callback'] };
            handlers.push(entry);
            return gate.then(() => { subscribed.push(name); return () => undefined; });
        });
        await toCheck();
        await act(async () => { await Promise.resolve(); });
        expect(startCalls()).toHaveLength(0);
        await act(async () => { release(); await gate; });
        await waitFor(() => expect(startCalls()).toHaveLength(1));
        expect(subscribed).toEqual(expect.arrayContaining(['audio-level', 'audio-started', 'audio-stopped']));
    });
    it('無音のゼロは届いたことに数えない。ゼロでないレベルが、ゼロをはさまずに少し続いたときだけ届く', async () => {
        await toRunningCheck();
        stream(ownGeneration(), 0, 30);
        await settle();
        expect(arrived()).not.toBeInTheDocument();
        for (let round = 0; round < 6; round += 1) {
            stream(ownGeneration(), 0.2, 3);
            stream(ownGeneration(), 0, 1);
        }
        expect(arrived()).not.toBeInTheDocument();
        stream(ownGeneration(), 0.2, 1, 1000);
        await settle();
        expect(arrived()).not.toBeInTheDocument();
        stream(ownGeneration(), 0.2, 6);
        expect(await screen.findByText('音が届きました')).toBeInTheDocument();
    });
    it('一度届いたあと曲の合間で無音になっても、「音が届きました」と問いを保つ', async () => {
        await toRunningCheck();
        stream(ownGeneration(), 0.2);
        await screen.findByText('音が届きました');
        stream(ownGeneration(), 0, 10);
        expect(arrived()).toBeInTheDocument();
        expect(screen.getByRole('button', { name: '聞こえる' })).toBeInTheDocument();
    });
    it('前の音声で受信中だったメーターは、今回の音声の届いた判断に使わない', async () => {
        // 手順に入る前から、共有のメーターには前の音声のレベルが流れている。
        emit('audio-started', { stream_generation: '1:1' });
        stream('1:1', 0.3, 20);
        await toRunningCheck();
        await settle();
        expect(waiting()).toBeInTheDocument();
        expect(arrived()).not.toBeInTheDocument();
        stream(ownGeneration(), 0.2);
        expect(await screen.findByText('音が届きました')).toBeInTheDocument();
    });
    it('届いたあとに「聞こえる」で保存へ進める。「聞こえない」では進めず、確認を示す', async () => {
        await toRunningCheck();
        stream(ownGeneration(), 0.2);
        await screen.findByText('音が届きました');
        answer('聞こえない');
        expect(screen.getByText(message('ja', 'wizard.musicNotHeardHint'))).toBeInTheDocument();
        expect(actions().getByRole('button', { name: SAVE })).toBeDisabled();
        answer('聞こえる');
        expect(actions().getByRole('button', { name: SAVE })).toBeEnabled();
    });
    it('音が届かなくても「あとで確かめる」で保存へ進め、ホームの確認の入口を伝える', async () => {
        await toRunningCheck();
        answer('あとで確かめる');
        expect(actions().getByRole('button', { name: SAVE })).toBeEnabled();
        expect(screen.getByText(message('ja', 'wizard.musicLaterHint', { save: message('ja', 'wizard.saveStart'), name: message('ja', 'music.listenTitle') }))).toBeInTheDocument();
    });
});

describe('自分の音声が終わったとき（#806）', () => {
    const readyToSave = async () => {
        await toRunningCheck();
        stream(ownGeneration(), 0.2);
        await screen.findByText('音が届きました');
        answer('聞こえる');
        expect(actions().getByRole('button', { name: SAVE })).toBeEnabled();
    };
    it('自分の番号の終了で「止まった」にし、答えを消して保存へ進めない。別の番号の終了と、失敗した試行の番号だけの停止は数えない', async () => {
        await readyToSave();
        act(() => emit('audio-stopped', { stream_generation: ownGeneration(), ended_stream_generation: '1:77' }));
        act(() => emit('audio-stopped', { stream_generation: ownGeneration() }));
        act(() => emit('audio-stopped', {}));
        act(() => emit('audio-stopped', { ended_stream_generation: undefined }));
        expect(arrived()).toBeInTheDocument();
        expect(actions().getByRole('button', { name: SAVE })).toBeEnabled();
        act(() => emit('audio-stopped', { stream_generation: label(engine.attempts + 3), ended_stream_generation: ownGeneration() }));
        expect(await screen.findByText(message('ja', 'wizard.musicEnded'))).toBeInTheDocument();
        expect(arrived()).not.toBeInTheDocument();
        expect(screen.queryByRole('button', { name: '聞こえる' })).not.toBeInTheDocument();
        expect(actions().getByRole('button', { name: SAVE })).toBeDisabled();
    });
    it('止まったあとに届いた古いレベルや、古い通知の順序では、状態が戻らない', async () => {
        await readyToSave();
        act(() => emit('audio-stopped', { stream_generation: ownGeneration(), ended_stream_generation: ownGeneration() }));
        await screen.findByText(message('ja', 'wizard.musicEnded'));
        stream(ownGeneration(), 0.3, 20);
        act(() => emit('audio-started', { stream_generation: label(engine.attempts - 1) }));
        expect(arrived()).not.toBeInTheDocument();
        expect(screen.getByText(message('ja', 'wizard.musicEnded'))).toBeInTheDocument();
        expect(actions().getByRole('button', { name: SAVE })).toBeDisabled();
    });
    it('自分より古い番号の開始の通知では、自分の音声を終わったことにしない。新しい番号の開始なら、終わっている', async () => {
        await readyToSave();
        act(() => emit('audio-started', { stream_generation: label(engine.attempts - 1) }));
        act(() => emit('audio-started', {}));
        expect(arrived()).toBeInTheDocument();
        act(() => emit('audio-started', { stream_generation: label(engine.attempts + 1) }));
        expect(await screen.findByText(message('ja', 'wizard.musicEnded'))).toBeInTheDocument();
    });
    it('エンジンのプロセスが失われたら、止まったことにする。番号のないストリームのエラーでは止めない', async () => {
        await readyToSave();
        act(() => emit('audio-stream-error', 'transient'));
        expect(arrived()).toBeInTheDocument();
        act(() => emit('audio-error', '音声エンジンとの通信が切れました'));
        expect(await screen.findByText(message('ja', 'wizard.musicEnded'))).toBeInTheDocument();
    });
    it('「もう一度確かめる」で始め直し、前の答えと「届いた」を持ち越さない', async () => {
        await readyToSave();
        act(() => emit('audio-stopped', { ended_stream_generation: ownGeneration() }));
        engine = { ...engine, running: false, config: null };
        fireEvent.click(await screen.findByRole('button', { name: message('ja', 'wizard.musicRestartCheck') }));
        await waitFor(() => expect(startCalls()).toHaveLength(2));
        await waitFor(() => expect(waiting()).toBeInTheDocument());
        expect(actions().getByRole('button', { name: SAVE })).toBeDisabled();
        expect(screen.queryByRole('button', { name: '聞こえる' })).not.toBeInTheDocument();
        // 前の音声のレベルでは、新しい確認は届いたことにならない。
        stream(label(engine.attempts - 1), 0.3, 20);
        expect(arrived()).not.toBeInTheDocument();
    });
    it('開始できなかったときは、保存の失敗と区別して知らせ、「もう一度確かめる」で試し直せる。失敗した試行も番号を使い切る', async () => {
        startFailures = 1;
        await toCheck();
        const alert = await screen.findByRole('alert');
        expect(alert).toHaveTextContent(message('ja', 'wizard.musicStartFailed'));
        expect(screen.queryByText(message('ja', 'wizard.musicFailure'))).not.toBeInTheDocument();
        expect(screen.queryByRole('meter')).not.toBeInTheDocument();
        expect(actions().getByRole('button', { name: SAVE })).toBeDisabled();
        fireEvent.click(screen.getByRole('button', { name: message('ja', 'wizard.musicRestartCheck') }));
        await screen.findByRole('meter', { name: '入力レベル' });
        expect(screen.queryByRole('alert')).not.toBeInTheDocument();
        expect(startCalls()).toHaveLength(2);
        expect(ownGeneration()).toBe('1:2');
        // 失敗した試行の番号（1:1）のレベルでは届かない。
        stream('1:1', 0.3, 20);
        expect(arrived()).not.toBeInTheDocument();
        stream('1:2', 0.3);
        expect(await screen.findByText('音が届きました')).toBeInTheDocument();
    });
    it('開始の応答に音声の番号がないときは、確かめられない音声を動かしたままにせず、開始できなかったことにする', async () => {
        const base = vi.mocked(invoke).getMockImplementation();
        vi.mocked(invoke).mockImplementation(async (command, args, options) => {
            const result = await base?.(command, args, options);
            return command === 'start_audio' ? { ...(result as object), stream_generation: undefined } : result;
        });
        await toCheck();
        expect(await screen.findByRole('alert')).toHaveTextContent(message('ja', 'wizard.musicStartFailed'));
        expect(stopCalls()).toHaveLength(1);
        expect(engine.running).toBe(false);
    });
});

describe('別の用途で動いている音声があるとき（#806）', () => {
    it('利用者が操作するまで、動いている音声を止めず、確認も始めない。止めて確かめる操作で、止めてから確認を始める', async () => {
        givenEngine(true);
        await toCheck();
        const consent = await screen.findByRole('button', { name: '実行中の音声を止めて確かめる' });
        expect(screen.getByText(message('ja', 'wizard.musicConsent'))).toBeInTheDocument();
        expect(startCalls()).toHaveLength(0);
        expect(stopCalls()).toHaveLength(0);
        expect(engine.running).toBe(true);
        expect(actions().getByRole('button', { name: SAVE })).toBeDisabled();
        expect(actions().getByText(message('ja', 'wizard.musicRunToContinue'))).toBeInTheDocument();
        expect(screen.queryByRole('button', { name: 'あとで確かめる' })).not.toBeInTheDocument();
        fireEvent.click(consent);
        await screen.findByRole('meter', { name: '入力レベル' });
        expect(startOrder).toEqual(['stop', 'start']);
        expect(startCalls()[0][1]).toMatchObject({ inputSource: musicPurpose, persist: false });
        expect(savedFile).toEqual(originalConfig);
    });
    it('操作しないで戻る・閉じるときは、動いている音声に触れない', async () => {
        givenEngine(true);
        const { onClose } = await toCheck();
        await screen.findByRole('button', { name: '実行中の音声を止めて確かめる' });
        fireEvent.click(actions().getByRole('button', { name: '戻る' }));
        await screen.findByRole('heading', { name: '聴く機器を選んでください' });
        closeSetup();
        await waitFor(() => expect(onClose).toHaveBeenCalledOnce());
        expect(startCalls()).toHaveLength(0);
        expect(stopCalls()).toHaveLength(0);
        expect(engine.running).toBe(true);
        expect(savedFile).toEqual(originalConfig);
    });
    it('音楽の入力で動いている音声も、同じ操作を待つ', async () => {
        givenEngine(true, musicSource, { host: 'WASAPI', input: 'CABLE Output (VB-Audio Virtual Cable)', output: 'Headphones' });
        await toCheck();
        await screen.findByRole('button', { name: '実行中の音声を止めて確かめる' });
        expect(stopCalls()).toHaveLength(0);
    });
    it('エンジンの子プロセスが無いときは、状態の取得を拒まれずに確認を始め、止めない', async () => {
        givenEngine(false);
        await toCheck();
        await screen.findByRole('meter', { name: '入力レベル' });
        expect(commandCalls('auto_gain')).toHaveLength(0);
        expect(stopCalls()).toHaveLength(0);
    });
    it('止めて確かめる操作のあとで開始に失敗したら、元の音声は止まったままになるので、閉じると元の設定で戻す', async () => {
        givenEngine(true);
        const { onClose } = await toCheck();
        startFailures = 1;
        fireEvent.click(await screen.findByRole('button', { name: '実行中の音声を止めて確かめる' }));
        expect(await screen.findByRole('alert')).toHaveTextContent(message('ja', 'wizard.musicStartFailed'));
        expect(engine.running).toBe(false);
        closeSetup();
        await waitFor(() => expect(onClose).toHaveBeenCalledOnce());
        expect(startCalls()).toHaveLength(2);
        expect(startCalls()[1][1]).toMatchObject({ input: 'USB マイク', output: 'Speakers', inputSource: { source: voiceSource } });
        expect(engine.running).toBe(true);
        expectOriginalSaved();
    });
});

describe('やめたときの戻し（#806）', () => {
    it('動いていなかったなら、確認の音声だけを止めて閉じる。保存設定は書き換わらない', async () => {
        const { onClose } = await toRunningCheck();
        closeSetup();
        await waitFor(() => expect(onClose).toHaveBeenCalledOnce());
        expect(stopCalls()).toHaveLength(1);
        expect(startCalls()).toHaveLength(1);
        expect(engine.running).toBe(false);
        expect(savedFile).toBeNull();
        expect(localStorage.getItem('vst_host_setup_goal')).toBeNull();
        expect(localStorage.getItem('vst_host_wizard_done')).toBeNull();
        expect(commandCalls('save_running_audio_config')).toHaveLength(0);
    });
    it('動いていた音声は、確認の音声を止めてから、元の接続・元の入力元を明示して戻す。保存設定は元のまま', async () => {
        givenEngine(true);
        const { onClose } = await toCheck();
        fireEvent.click(await screen.findByRole('button', { name: '実行中の音声を止めて確かめる' }));
        await screen.findByRole('meter', { name: '入力レベル' });
        closeSetup();
        await waitFor(() => expect(onClose).toHaveBeenCalledOnce());
        // 止める（同意）→確認の開始→止める（確認の音声）→元の開始。
        expect(startOrder).toEqual(['stop', 'start', 'stop', 'start']);
        expect(startCalls()[1][1]).toMatchObject({ host: 'WASAPI', input: 'USB マイク', output: 'Speakers', inputSource: { source: voiceSource } });
        expect(startCalls()[1][1]).toHaveProperty('persist', false);
        expect(engine.running).toBe(true);
        expectOriginalSaved();
    });
    it('動いていた音楽の音声は、元の音楽の入力元を明示して戻す', async () => {
        const saved = { host: 'WASAPI', input: 'CABLE Output (VB-Audio Virtual Cable)', output: 'Speakers' };
        givenEngine(true, musicSource, saved);
        const { onClose } = await toCheck();
        fireEvent.click(await screen.findByRole('button', { name: '実行中の音声を止めて確かめる' }));
        await screen.findByRole('meter', { name: '入力レベル' });
        closeSetup();
        await waitFor(() => expect(onClose).toHaveBeenCalledOnce());
        expect(startCalls()[1][1]).toMatchObject({ input: saved.input, output: 'Speakers', inputSource: { source: musicSource } });
    });
    it('音を確かめる途中に戻って閉じても、動いていた音声を元へ戻す', async () => {
        givenEngine(true);
        const { onClose } = await toCheck();
        fireEvent.click(await screen.findByRole('button', { name: '実行中の音声を止めて確かめる' }));
        await screen.findByRole('meter', { name: '入力レベル' });
        fireEvent.click(actions().getByRole('button', { name: '戻る' }));
        await screen.findByRole('heading', { name: '聴く機器を選んでください' });
        expect(engine.running).toBe(false);
        closeSetup();
        await waitFor(() => expect(onClose).toHaveBeenCalledOnce());
        expect(engine.running).toBe(true);
        expect(engine.config).toMatchObject({ input: 'USB マイク', output: 'Speakers' });
        expectOriginalSaved();
    });
    it('戻しに失敗したときは、閉じずに残し、戻せなかった対象を画面に出す。やり直して閉じられる', async () => {
        givenEngine(true);
        const { onClose } = await toCheck();
        fireEvent.click(await screen.findByRole('button', { name: '実行中の音声を止めて確かめる' }));
        await screen.findByRole('meter', { name: '入力レベル' });
        const base = vi.mocked(invoke).getMockImplementation();
        let restoreFails = true;
        vi.mocked(invoke).mockImplementation(async (command, args, options) => {
            if (command === 'start_audio' && restoreFails) { restoreFails = false; throw new Error('戻せない'); }
            return base?.(command, args, options);
        });
        closeSetup();
        const alert = await screen.findByText(/元に戻せなかったものがあります/);
        expect(alert).toHaveTextContent('音声の接続');
        expect(onClose).not.toHaveBeenCalled();
        expect(vi.mocked(toast.error)).toHaveBeenCalled();
        expectOriginalSaved();
        closeSetup();
        await waitFor(() => expect(onClose).toHaveBeenCalledOnce());
        expect(engine.running).toBe(true);
        expect(screen.queryByText(/元に戻せなかったものがあります/)).not.toBeInTheDocument();
    });
    it('保存に失敗したときは、保存の失敗として知らせ、確かめた音声は戻して、もう一度確かめられる。保存設定は書き換わらない', async () => {
        const { onApplyConfig } = await toRunningCheck();
        answer('あとで確かめる');
        onApplyConfig.mockImplementationOnce(() => { throw new Error('save failure'); });
        fireEvent.click(actions().getByRole('button', { name: SAVE }));
        await waitFor(() => expect(screen.getByText(message('ja', 'wizard.musicFailure'))).toBeInTheDocument());
        expect(screen.getByRole('heading', { name: '音を確かめる' })).toBeInTheDocument();
        expect(screen.queryByText(message('ja', 'wizard.musicStartFailed'))).not.toBeInTheDocument();
        expect(engine.running).toBe(false);
        expect(savedFile).toBeNull();
        expect(actions().getByRole('button', { name: SAVE })).toBeDisabled();
        fireEvent.click(screen.getByRole('button', { name: message('ja', 'wizard.musicStartCheck') }));
        await screen.findByRole('meter', { name: '入力レベル' });
        expect(startCalls()).toHaveLength(2);
    });
});

describe('保存の時点で、確かめた音声をそのまま本番にする（#806）', () => {
    const saveAfterCheck = async (locale: Locale = 'ja') => {
        const callbacks = await toRunningCheck(locale);
        stream(ownGeneration(), 0.2);
        await screen.findByText(message(locale, 'wizard.musicArrived'));
        answer(message(locale, 'wizard.musicHeard'));
        fireEvent.click(actions().getByRole('button', { name: message(locale, 'wizard.saveStart') }));
        return callbacks;
    };
    it('音声を止めず、開き直さず、動いている音声の設定を保存設定へ書く', async () => {
        const { onApplyConfig } = await saveAfterCheck();
        await screen.findByRole('heading', { name: '音声設定を保存しました' });
        expect(startCalls()).toHaveLength(1);
        expect(stopCalls()).toHaveLength(0);
        expect(engine.running).toBe(true);
        expect(ownGeneration()).toBe('1:1');
        expect(commandCalls('save_running_audio_config')).toHaveLength(1);
        expect(savedFile).toMatchObject({ host: 'WASAPI', input: 'CABLE Output (VB-Audio Virtual Cable)', output: 'Headphones', input_source: musicSource });
        // 確かめたときの開始の応答（実際の周波数・バッファ）で、画面の保持値と保存値を決める。
        expect(onApplyConfig).toHaveBeenCalledOnce();
        expect(onApplyConfig.mock.calls[0][3]).toMatchObject({ sample_rate: 48000, buffer_size: 512 });
        expect(onApplyConfig.mock.calls[0][4]).toEqual(musicSource);
        expect(localStorage.getItem('vst_host_setup_goal')).toBe('music');
        expect(vi.mocked(toast.success)).toHaveBeenCalled();
    });
    it('確認の開始と本番の設定は同じ。保存の直前に読んだ状態を渡して、変わっていれば書かない', async () => {
        await saveAfterCheck();
        await screen.findByRole('heading', { name: '音声設定を保存しました' });
        const sent = commandCalls('save_running_audio_config')[0][1] as { expectedState: { config: RunningConfig; condition_witness: unknown } };
        expect(sent.expectedState.config).toEqual(engine.config);
        expect(sent.expectedState.config.input_source).toEqual(musicSource);
        expect(sent.expectedState.condition_witness).toBeDefined();
    });
    it('同じ設定で別の経路から始まった、別の番号の音声は、保存しない。確かめた音声の番号を渡して、Rust 側で拒まれる', async () => {
        const { onApplyConfig } = await toRunningCheck();
        stream(ownGeneration(), 0.2);
        await screen.findByText('音が届きました');
        answer('聞こえる');
        const checked = ownGeneration();
        // 通知のないまま、同じ接続・入力元で、番号の違う音声に入れ替わった。
        engine = { ...engine, attempts: engine.attempts + 1, revision: engine.revision + 1 };
        fireEvent.click(actions().getByRole('button', { name: SAVE }));
        await waitFor(() => expect(screen.getByText(message('ja', 'wizard.musicFailure'))).toBeInTheDocument());
        expect(commandCalls('save_running_audio_config')[0][1]).toMatchObject({ streamGeneration: checked });
        expect(savedFile).toBeNull();
        expect(localStorage.getItem('vst_host_wizard_done')).toBeNull();
        expect(onApplyConfig).toHaveBeenCalledOnce();
    });
    it('確かめた音声が終わったあとは、保存を求めない', async () => {
        await toRunningCheck();
        stream(ownGeneration(), 0.2);
        await screen.findByText('音が届きました');
        answer('聞こえる');
        const checked = ownGeneration();
        act(() => emit('audio-stopped', { ended_stream_generation: checked }));
        // 同じ設定の別の音声が、すぐ動き出した。
        engine = { ...engine, attempts: engine.attempts + 1 };
        await screen.findByText(message('ja', 'wizard.musicEnded'));
        expect(actions().getByRole('button', { name: SAVE })).toBeDisabled();
        fireEvent.click(actions().getByRole('button', { name: SAVE }));
        expect(commandCalls('save_running_audio_config')).toHaveLength(0);
        expect(savedFile).toBeNull();
    });
    it('動いている音声が、確かめた音声から別の接続へ変わっていたら、保存せず、元へ戻す', async () => {
        const { onApplyConfig } = await toRunningCheck();
        stream(ownGeneration(), 0.2);
        await screen.findByText('音が届きました');
        answer('聞こえる');
        // 確かめたあとに、別の入力へ入れ替わった。
        engine = { ...engine, config: engine.config && { ...engine.config, input: 'USB マイク' } };
        fireEvent.click(actions().getByRole('button', { name: SAVE }));
        await waitFor(() => expect(screen.getByText(message('ja', 'wizard.musicFailure'))).toBeInTheDocument());
        expect(commandCalls('save_running_audio_config')).toHaveLength(0);
        expect(onApplyConfig).not.toHaveBeenCalled();
        expect(savedFile).toBeNull();
        expect(localStorage.getItem('vst_host_wizard_done')).toBeNull();
    });
    it('音声の保存設定への書き込みに失敗したら、保存の失敗として知らせ、画面の保存値も戻し、音声も元へ戻す', async () => {
        givenEngine(true);
        const { onApplyConfig } = await toCheck();
        fireEvent.click(await screen.findByRole('button', { name: '実行中の音声を止めて確かめる' }));
        await screen.findByRole('meter', { name: '入力レベル' });
        stream(ownGeneration(), 0.2);
        await screen.findByText('音が届きました');
        answer('聞こえる');
        saveFails = true;
        fireEvent.click(actions().getByRole('button', { name: SAVE }));
        await waitFor(() => expect(screen.getByText(message('ja', 'wizard.musicFailure'))).toBeInTheDocument());
        expect(onApplyConfig).toHaveBeenCalledOnce();
        expect(localStorage.getItem('vst_host_audio_config')).toBeNull();
        expect(localStorage.getItem('vst_host_wizard_done')).toBeNull();
        expect(localStorage.getItem('vst_host_setup_goal')).toBeNull();
        // 確かめた音声を止めて、元の音声を元の設定で戻す。保存設定は元のまま。
        await waitFor(() => expect(engine.config).toMatchObject({ input: 'USB マイク', output: 'Speakers' }));
        expectOriginalSaved();
    });
    it('英語でも、手順の名前・案内・状態・問い・止めて確かめる操作が同じ流れで出る', async () => {
        givenEngine(true);
        await toCheck('en');
        const steps = within(screen.getByRole('navigation', { name: 'Setup progress' })).getAllByRole('listitem').map(item => item.textContent);
        expect(steps).toEqual(['Use (completed)', 'PC audio (completed)', 'Listening device (completed)', '4Check the sound']);
        expect(screen.getByText("Set your player's output to “CABLE Input”, then play some music.")).toBeInTheDocument();
        fireEvent.click(await screen.findByRole('button', { name: 'Stop running audio and check sound' }));
        await screen.findByRole('meter', { name: 'Input level' });
        expect(screen.getByText('Waiting for sound')).toBeInTheDocument();
        stream(ownGeneration(), 0.2);
        expect(await screen.findByText('Sound arrived')).toBeInTheDocument();
        expect(screen.getByText('Can you hear it on your listening device?')).toBeInTheDocument();
        fireEvent.click(screen.getByRole('button', { name: 'I can hear it' }));
        expect(within(screen.getByTestId('setup-actions')).getByRole('button', { name: 'Save settings and start' })).toBeEnabled();
    });
    it('新しい文言は日本語と英語の両方にあり、英語は日本語のままではない', () => {
        const keys = ['wizard.musicInput', 'wizard.musicListenDevice', 'wizard.musicListenHeading', 'wizard.musicListenLabel', 'wizard.musicListenHint', 'wizard.musicListenPlaceholder',
            'wizard.selectListenToContinue', 'wizard.musicInstallCable', 'wizard.musicCheck', 'wizard.musicPlayTo', 'wizard.musicPlayToGeneric', 'wizard.musicWaiting', 'wizard.musicArrived',
            'wizard.musicHearQuestion', 'wizard.musicHeard', 'wizard.musicNotHeard', 'wizard.musicNotHeardHint', 'wizard.musicLater', 'wizard.musicLaterHint', 'wizard.musicStartCheck',
            'wizard.musicStartFailed', 'wizard.musicCheckToContinue', 'wizard.musicRunToContinue', 'wizard.musicStarting', 'wizard.musicConsent', 'wizard.musicStopAndCheck',
            'wizard.musicEnded', 'wizard.musicRestartCheck'] as const;
        for (const key of keys) {
            expect(message('ja', key)).not.toBe(key);
            expect(message('en', key)).not.toBe(key);
            expect(message('en', key)).not.toBe(message('ja', key));
            expect(message('en', key)).not.toMatch(/[぀-ヿ一-鿿]/);
        }
    });
});

describe('配信・通話と「自分の声を聴く」は変えない（#806）', () => {
    it('配信・通話の確認は、これまでどおり手動の音の確認から始まり、確認の音声を始めない', async () => {
        await renderWizard();
        fireEvent.click(screen.getByRole('radio', { name: 'OBSで配信' }));
        await waitFor(() => expect(next()).toBeEnabled());
        fireEvent.click(next());
        await waitFor(() => expect(next()).toBeEnabled());
        fireEvent.click(next());
        await screen.findByRole('heading', { name: '設定と接続の確認' });
        expect(startCalls()).toHaveLength(0);
        expect(screen.queryByRole('button', { name: '実行中の音声を止めて確かめる' })).not.toBeInTheDocument();
    });
});

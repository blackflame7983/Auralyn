import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { toast } from 'sonner';
import { SetupWizardModal } from '../SetupWizardModal';
import type { SetupWizardModalProps } from '../wizardModel';
import type { AudioDevice } from '../../../../api/audio';
import type { MeterState } from '@/lib/model/meter';
import { LocaleProvider } from '@/i18n/LocaleProvider';
import { MeterProvider } from '../../LevelMeter/MeterContext';
import { createLocaleStore, type Locale } from '@/i18n/locale';
import { message } from '@/i18n/messages';

vi.mock('sonner', () => ({ toast: { info: vi.fn(), success: vi.fn(), warning: vi.fn(), error: vi.fn() } }));

// アプリと同じく、ウィザードを MeterProvider（エンジンの稼働は常に true）の中に置き、音声のレベル通知は本物の購読（listen）へ流す。
// 届いたかの判定は、ホームの #718 と同じ MeterState で行う。
const handlers: { name: string; callback: (event: { event: string; id: number; payload: unknown }) => void }[] = [];
const emit = (name: string, payload?: unknown) => handlers.filter(entry => entry.name === name).forEach(entry => entry.callback({ event: name, id: 1, payload }));
const levels: Record<MeterState, () => void> = {
    live: () => emit('audio-level', { input: [0.1, 0.1], output: [0, 0] }),
    silent: () => emit('audio-level', { input: [0, 0], output: [0, 0] }),
    stale: () => emit('audio-level', { input: [], output: [] }),
    waiting: () => emit('audio-started', {}),
    stopped: () => emit('audio-stopped', {}),
};
const meter = {
    // メーターは一定の間隔で描画を更新するので、その分だけ待つ。
    async set(state: MeterState) {
        levels[state]();
        await act(async () => { await new Promise(resolve => setTimeout(resolve, 60)); });
    },
};

const device = (name: string, isInput = false, isDefault = false): AudioDevice => ({
    name, host: 'WASAPI', is_input: isInput, index: 0, channels: 2, is_default: isDefault,
});
let inputs: AudioDevice[];
let outputs: AudioDevice[];
let startFailures: number;
// Rust の AudioHost が持つ、エンジンの子プロセス（reader_active）・ストリームの稼働・前の入力元（active_config.input_source）。
let engine: { process: boolean; running: boolean; source?: { kind: string; config: { purpose: string } }; config: { host: string; input: string; output: string } };
const isDefaultSource = (source?: { kind: string; config: { purpose: string } }) => !source || (source.kind === 'device' && source.config.purpose === 'voice');
const musicSource = { kind: 'device', config: { purpose: 'music' } };
const voiceSource = { kind: 'device', config: { purpose: 'voice' } };
// 動いていた音声を、開いた時点の状態として与える。
const givenEngine = (running: boolean, source?: typeof musicSource, config = { host: 'WASAPI', input: 'USB マイク', output: 'Speakers' }) => {
    engine = { process: running, running, source, config };
};

const SAVE = '設定を保存して開始';
const musicPurpose = { source: { kind: 'device', config: { purpose: 'music' } } };

beforeEach(() => {
    localStorage.clear();
    handlers.length = 0;
    inputs = [device('USB マイク', true, true), device('CABLE Output (VB-Audio Virtual Cable)', true)];
    outputs = [device('CABLE Input (VB-Audio Virtual Cable)'), device('Headphones'), device('Speakers', false, true)];
    startFailures = 0;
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
            case 'get_audio_state': return engine.process
                ? { is_running: true, config: { ...engine.config, ...(engine.source ? { input_source: engine.source } : {}) } }
                : { is_running: false, config: null };
            case 'auto_gain':
                // エンジンの子プロセスが無いとき、Rust は状態の取得を拒否する。
                if (!engine.process) throw new Error('音声エンジンに接続していません');
                return { running: engine.running, streamFailed: false };
            case 'stop_audio': engine = { ...engine, running: false }; return;
            case 'start_audio': {
                // src-tauri/src/audio/process_inputs.rs の resolve_input_source と、src-tauri/src/audio.rs の start_internal_with_source の拒否。
                const requested = (args as { inputSource?: { source: typeof musicSource } } | undefined)?.inputSource?.source;
                if (!requested && !isDefaultSource(engine.source)) throw new Error('現在の入力はこの操作に対応していません。音声設定から入力を選んでください');
                if ((!isDefaultSource(requested) || !isDefaultSource(engine.source)) && engine.running) throw new Error('音声を停止してから入力元・用途を変更してください');
                if (startFailures > 0) { startFailures -= 1; throw new Error('起動失敗'); }
                const started = args as { host: string; input: string; output: string };
                engine = { process: true, running: true, source: requested, config: { host: started.host, input: started.input, output: started.output } };
                return { sample_rate: 48000, buffer_size: 512, channels: 2 };
            }
            case 'get_engine_runtime_stats': return { latencyMetadata: { streamRunning: true }, noiseReductionEnabled: false, noiseReductionMode: 'high', noiseControlStrength: 0.6, noiseVoiceGuard: false };
            case 'builtin_effects': return { epoch: 'e', revision: '1', appliedRevision: '1', config: { active: false }, pending: false, undoToken: null, error: null };
            default: return;
        }
    });
});
afterEach(cleanup);

const renderWizard = async (locale: Locale = 'ja') => {
    const onApplyConfig = vi.fn<SetupWizardModalProps['onApplyConfig']>((host, input, output, actual, source) => {
        localStorage.setItem('vst_host_audio_config', JSON.stringify({ host, input, output, sampleRate: actual.sample_rate, bufferSize: actual.buffer_size,
            inputChannels: actual.routing?.inputChannels, outputRouting: actual.routing?.outputRouting, ...(source ? { inputSource: source } : {}) }));
        localStorage.setItem('vst_host_wizard_done', 'true');
    });
    const onClose = vi.fn();
    const store = createLocaleStore(() => locale, () => true);
    render(<MeterProvider running><LocaleProvider store={store}><SetupWizardModal isOpen onClose={onClose} onSkip={vi.fn()} onApplyConfig={onApplyConfig} /></LocaleProvider></MeterProvider>);
    await screen.findByRole('radio', { name: message(locale, 'wizard.musicGoal') });
    return { onApplyConfig, onClose };
};
const toPcAudio = async (locale: Locale = 'ja') => {
    const callbacks = await renderWizard(locale);
    fireEvent.click(screen.getByRole('radio', { name: message(locale, 'wizard.musicGoal') }));
    await screen.findByRole('heading', { name: message(locale, 'wizard.musicInput') });
    return callbacks;
};
const next = (locale: Locale = 'ja') => screen.getByRole('button', { name: new RegExp(message(locale, 'common.next')) });
const toListening = async (locale: Locale = 'ja') => {
    const callbacks = await toPcAudio(locale);
    await waitFor(() => expect(next(locale)).toBeEnabled());
    fireEvent.click(next(locale));
    await screen.findByRole('heading', { name: message(locale, 'wizard.musicListenHeading') });
    return callbacks;
};
const toCheck = async (locale: Locale = 'ja', output = 'Headphones') => {
    const callbacks = await toListening(locale);
    fireEvent.change(screen.getByRole('combobox', { name: message(locale, 'wizard.musicListenLabel') }), { target: { value: output } });
    fireEvent.click(next(locale));
    await screen.findByRole('heading', { name: message(locale, 'wizard.musicCheck') });
    return callbacks;
};
const startCalls = () => vi.mocked(invoke).mock.calls.filter(([command]) => command === 'start_audio');
const lastStart = () => startCalls().slice(-1)[0]?.[1];
const stopCalls = () => vi.mocked(invoke).mock.calls.filter(([command]) => command === 'stop_audio');
const actions = () => within(screen.getByTestId('setup-actions'));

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

describe('音楽鑑賞の手順4：音を確かめる（#806）', () => {
    it('入ると音声を始め、再生アプリの出力先を1文で案内して、音を待つ', async () => {
        await toCheck();
        await waitFor(() => expect(startCalls()).toHaveLength(1));
        expect(startCalls()[0][1]).toMatchObject({ host: 'WASAPI', input: 'CABLE Output (VB-Audio Virtual Cable)', output: 'Headphones', inputSource: musicPurpose });
        expect(screen.getByText('再生アプリの出力先を「CABLE Input」にして、音楽を再生してください。')).toBeInTheDocument();
        expect(await screen.findByRole('meter', { name: '入力レベル' })).toBeInTheDocument();
        expect(screen.getByRole('status')).toHaveTextContent('音を待っています');
        expect(screen.queryByText('音が届きました')).not.toBeInTheDocument();
        expect(screen.queryByRole('button', { name: '聞こえる' })).not.toBeInTheDocument();
        expect(actions().getByRole('button', { name: SAVE })).toBeDisabled();
        expect(actions().getByText(message('ja', 'wizard.musicCheckToContinue'))).toBeInTheDocument();
    });
    it('録音側と対になる再生側の名前を CABLE-A のような組でも求める', async () => {
        inputs = [device('CABLE-A Output (VB-Audio Cable A)', true)];
        await toCheck();
        expect(screen.getByText('再生アプリの出力先を「CABLE-A Input」にして、音楽を再生してください。')).toBeInTheDocument();
    });
    it('対が分からない機器では、名前を出さない文にする', async () => {
        inputs = [device('Voicemeeter Output', true)];
        await toCheck();
        expect(screen.getByText(message('ja', 'wizard.musicPlayToGeneric'))).toBeInTheDocument();
        expect(screen.queryByText(/「CABLE/)).not.toBeInTheDocument();
    });
    it('音が届かないあいだは「音を待っています」のまま、無音でも変わらない', async () => {
        await toCheck();
        for (const state of ['waiting', 'stale', 'silent'] as const) {
            await meter.set(state);
            expect(screen.getByRole('status')).toHaveTextContent('音を待っています');
            expect(screen.queryByText('音が届きました')).not.toBeInTheDocument();
            expect(screen.queryByRole('button', { name: '聞こえる' })).not.toBeInTheDocument();
        }
        expect(actions().getByRole('button', { name: SAVE })).toBeDisabled();
    });
    it('音が届くと「音が届きました」に変わり、「聞こえる」で完了へ進める', async () => {
        const { onApplyConfig } = await toCheck();
        await screen.findByRole('meter', { name: '入力レベル' });
        await meter.set('live');
        expect(screen.getByRole('status')).toHaveTextContent('音が届きました');
        expect(screen.getByText('聴く機器から聞こえますか？')).toBeInTheDocument();
        expect(actions().getByRole('button', { name: SAVE })).toBeDisabled();
        fireEvent.click(screen.getByRole('button', { name: '聞こえる' }));
        expect(screen.getByRole('button', { name: '聞こえる' })).toHaveAttribute('aria-pressed', 'true');
        expect(actions().getByRole('button', { name: SAVE })).toBeEnabled();
        fireEvent.click(actions().getByRole('button', { name: SAVE }));
        await screen.findByRole('heading', { name: '音声設定を保存しました' });
        expect(onApplyConfig).toHaveBeenCalledOnce();
        expect(onApplyConfig.mock.calls[0].slice(0, 3)).toEqual(['WASAPI', 'CABLE Output (VB-Audio Virtual Cable)', 'Headphones']);
        expect(localStorage.getItem('vst_host_setup_goal')).toBe('music');
        expect(lastStart()).toMatchObject({ inputSource: musicPurpose });
    });
    it('一度届いたあと曲の合間で無音になっても、「音が届きました」と問いを保つ', async () => {
        await toCheck();
        await screen.findByRole('meter', { name: '入力レベル' });
        await meter.set('live');
        await meter.set('silent');
        expect(screen.getByRole('status')).toHaveTextContent('音が届きました');
        expect(screen.getByRole('button', { name: '聞こえる' })).toBeInTheDocument();
    });
    it('音が届かなくても「あとで確かめる」で完了へ進め、ホームの確認の入口を伝える', async () => {
        const { onApplyConfig } = await toCheck();
        await screen.findByRole('meter', { name: '入力レベル' });
        fireEvent.click(screen.getByRole('button', { name: 'あとで確かめる' }));
        expect(screen.getByText(message('ja', 'wizard.musicLaterHint', { name: message('ja', 'music.listenTitle') }))).toBeInTheDocument();
        expect(actions().getByRole('button', { name: SAVE })).toBeEnabled();
        fireEvent.click(actions().getByRole('button', { name: SAVE }));
        await screen.findByRole('heading', { name: '音声設定を保存しました' });
        expect(onApplyConfig).toHaveBeenCalledOnce();
    });
    it('「聞こえない」では、二重再生や出力先の確認を示し、まだ進めない。そのあと「あとで確かめる」なら進める', async () => {
        await toCheck();
        await screen.findByRole('meter', { name: '入力レベル' });
        await meter.set('live');
        fireEvent.click(screen.getByRole('button', { name: '聞こえない' }));
        expect(screen.getByText(message('ja', 'wizard.musicNotHeardHint'))).toBeInTheDocument();
        expect(message('ja', 'wizard.musicNotHeardHint')).toMatch(/二重/);
        expect(message('ja', 'wizard.musicNotHeardHint')).toMatch(/聴く機器/);
        expect(actions().getByRole('button', { name: SAVE })).toBeDisabled();
        fireEvent.click(screen.getByRole('button', { name: '聞こえる' }));
        expect(screen.queryByText(message('ja', 'wizard.musicNotHeardHint'))).not.toBeInTheDocument();
        expect(actions().getByRole('button', { name: SAVE })).toBeEnabled();
    });
    it('音声を始められなかったときは、保存の失敗と区別して知らせ、もう一度試せる', async () => {
        startFailures = 1;
        await toCheck();
        const alert = await screen.findByRole('alert');
        expect(alert).toHaveTextContent(message('ja', 'wizard.musicStartFailed'));
        expect(screen.queryByText(message('ja', 'wizard.musicFailure'))).not.toBeInTheDocument();
        expect(screen.queryByRole('meter')).not.toBeInTheDocument();
        fireEvent.click(screen.getByRole('button', { name: message('ja', 'wizard.musicStartCheck') }));
        await screen.findByRole('meter', { name: '入力レベル' });
        expect(screen.queryByRole('alert')).not.toBeInTheDocument();
        expect(startCalls()).toHaveLength(2);
    });
    it('「戻る」で音声を止めて聴く機器へ戻り、入り直すと始め直して、答えを持ち越さない', async () => {
        await toCheck();
        await screen.findByRole('meter', { name: '入力レベル' });
        await meter.set('live');
        fireEvent.click(screen.getByRole('button', { name: '聞こえる' }));
        fireEvent.click(actions().getByRole('button', { name: '戻る' }));
        await screen.findByRole('heading', { name: '聴く機器を選んでください' });
        expect(stopCalls()).toHaveLength(1);
        expect(screen.getByRole('combobox', { name: '聴く機器' })).toHaveValue('Headphones');
        await meter.set('waiting');
        fireEvent.click(next());
        await screen.findByRole('heading', { name: '音を確かめる' });
        await waitFor(() => expect(startCalls()).toHaveLength(2));
        expect(screen.getByRole('status')).toHaveTextContent('音を待っています');
        expect(screen.queryByRole('button', { name: '聞こえる' })).not.toBeInTheDocument();
        expect(actions().getByRole('button', { name: SAVE })).toBeDisabled();
    });
    it('左の手順から戻っても、音声を止めてから移る', async () => {
        await toCheck();
        await screen.findByRole('meter', { name: '入力レベル' });
        fireEvent.click(screen.getByRole('button', { name: 'PCの音へ戻る' }));
        await screen.findByRole('heading', { name: 'PCの音を受ける仮想ケーブル' });
        expect(stopCalls()).toHaveLength(1);
    });
    it('閉じると、開いたときの音声へ戻す（止まっていたなら止める）', async () => {
        const { onClose } = await toCheck();
        await screen.findByRole('meter', { name: '入力レベル' });
        fireEvent.click(screen.getByRole('button', { name: 'セットアップを閉じる' }));
        fireEvent.click(within(screen.getByRole('alertdialog', { name: 'セットアップを中断しますか？' })).getByRole('button', { name: '中断する' }));
        await waitFor(() => expect(onClose).toHaveBeenCalledOnce());
        expect(stopCalls()).toHaveLength(1);
        expect(localStorage.getItem('vst_host_setup_goal')).toBeNull();
        expect(localStorage.getItem('vst_host_wizard_done')).toBeNull();
    });
    it('閉じると、動いていた音声を元の機器で再開する', async () => {
        givenEngine(true);
        const { onClose } = await toCheck();
        await screen.findByRole('meter', { name: '入力レベル' });
        fireEvent.click(screen.getByRole('button', { name: 'セットアップを閉じる' }));
        fireEvent.click(within(screen.getByRole('alertdialog', { name: 'セットアップを中断しますか？' })).getByRole('button', { name: '中断する' }));
        await waitFor(() => expect(onClose).toHaveBeenCalledOnce());
        expect(lastStart()).toMatchObject({ input: 'USB マイク', output: 'Speakers' });
    });
    it('音を確かめる途中に戻って閉じても、動いていた音声を元へ戻す', async () => {
        givenEngine(true);
        const { onClose } = await toCheck();
        await screen.findByRole('meter', { name: '入力レベル' });
        fireEvent.click(actions().getByRole('button', { name: '戻る' }));
        await screen.findByRole('heading', { name: '聴く機器を選んでください' });
        fireEvent.click(screen.getByRole('button', { name: 'セットアップを閉じる' }));
        fireEvent.click(within(screen.getByRole('alertdialog', { name: 'セットアップを中断しますか？' })).getByRole('button', { name: '中断する' }));
        await waitFor(() => expect(onClose).toHaveBeenCalledOnce());
        expect(lastStart()).toMatchObject({ input: 'USB マイク', output: 'Speakers' });
    });
    it('保存に失敗したときは、保存の失敗として知らせ、音を確かめ直さなくても保存し直せる', async () => {
        const { onApplyConfig } = await toCheck();
        await screen.findByRole('meter', { name: '入力レベル' });
        fireEvent.click(screen.getByRole('button', { name: 'あとで確かめる' }));
        onApplyConfig.mockImplementationOnce(() => { throw new Error('save failure'); });
        fireEvent.click(actions().getByRole('button', { name: SAVE }));
        await waitFor(() => expect(screen.getByText(message('ja', 'wizard.musicFailure'))).toBeInTheDocument());
        expect(screen.getByRole('heading', { name: '音を確かめる' })).toBeInTheDocument();
        expect(screen.queryByText(message('ja', 'wizard.musicStartFailed'))).not.toBeInTheDocument();
    });
    it('配信・通話の確認は、これまでどおり手動の音の確認から始まる', async () => {
        await renderWizard();
        fireEvent.click(screen.getByRole('radio', { name: 'OBSで配信' }));
        await waitFor(() => expect(next()).toBeEnabled());
        fireEvent.click(next());
        await waitFor(() => expect(next()).toBeEnabled());
        fireEvent.click(next());
        await screen.findByRole('heading', { name: '設定と接続の確認' });
        expect(startCalls()).toHaveLength(0);
        expect(screen.queryByRole('button', { name: '聞こえる' })).not.toBeInTheDocument();
    });
});

describe('動いている音声がある状態で入る（#806 レビュー）', () => {
    const closeWizard = async (onClose: () => void) => {
        fireEvent.click(screen.getByRole('button', { name: 'セットアップを閉じる' }));
        fireEvent.click(within(screen.getByRole('alertdialog', { name: 'セットアップを中断しますか？' })).getByRole('button', { name: '中断する' }));
        await waitFor(() => expect(onClose).toHaveBeenCalledOnce());
    };
    const lastOf = (indexes: number[]) => indexes[indexes.length - 1] ?? -1;
    const order = (command: string) => vi.mocked(invoke).mock.calls.map(([name], index) => name === command ? index : -1).filter(index => index >= 0);

    it('音楽の入力で動いていても、止めてから確認を始め、「あとで確かめる」からも保存できる', async () => {
        givenEngine(true, musicSource);
        const { onApplyConfig } = await toCheck();
        await screen.findByRole('meter', { name: '入力レベル' });
        expect(screen.queryByRole('alert')).not.toBeInTheDocument();
        expect(order('stop_audio')[0]).toBeLessThan(order('start_audio')[0]);
        fireEvent.click(screen.getByRole('button', { name: 'あとで確かめる' }));
        fireEvent.click(actions().getByRole('button', { name: SAVE }));
        await screen.findByRole('heading', { name: '音声設定を保存しました' });
        expect(onApplyConfig).toHaveBeenCalledOnce();
    });
    it('確認を始められなかったときも、「あとで確かめる」の保存は、動いている音声を止めてから始める', async () => {
        givenEngine(true, musicSource);
        startFailures = 1;
        const { onApplyConfig } = await toCheck();
        await screen.findByRole('alert');
        fireEvent.click(screen.getByRole('button', { name: 'あとで確かめる' }));
        // 確認の開始は拒まれて音声は動いたまま。保存して開始は、先に止めないと拒まれる。
        engine = { ...engine, process: true, running: true, source: musicSource };
        fireEvent.click(actions().getByRole('button', { name: SAVE }));
        await screen.findByRole('heading', { name: '音声設定を保存しました' });
        expect(onApplyConfig).toHaveBeenCalledOnce();
    });
    it('動いていた音楽の音声は、閉じるときも止めてから、元の入力元を明示して再開する', async () => {
        givenEngine(true, musicSource);
        const { onClose } = await toCheck();
        await screen.findByRole('meter', { name: '入力レベル' });
        await closeWizard(onClose);
        expect(lastStart()).toMatchObject({ input: 'USB マイク', output: 'Speakers', inputSource: { source: musicSource } });
        expect(lastOf(order('stop_audio'))).toBeLessThan(lastOf(order('start_audio')));
    });
    it('動いていた声の音声は、確認が音楽の入力元に変えても、閉じるときに声の入力元を明示して戻す', async () => {
        givenEngine(true);
        const { onClose } = await toCheck();
        await screen.findByRole('meter', { name: '入力レベル' });
        await closeWizard(onClose);
        expect(lastStart()).toMatchObject({ input: 'USB マイク', output: 'Speakers', inputSource: { source: voiceSource } });
        expect(engine).toMatchObject({ running: true, source: voiceSource });
    });
    it('手順4から使い道へ戻って配信を選び、音の確認を押しても、拒まれずに始まる', async () => {
        await toCheck();
        await screen.findByRole('meter', { name: '入力レベル' });
        for (let step = 0; step < 3; step += 1) {
            fireEvent.click(actions().getByRole('button', { name: '戻る' }));
            await act(async () => {});
        }
        fireEvent.click(await screen.findByRole('radio', { name: 'OBSで配信' }));
        await waitFor(() => expect(next()).toBeEnabled());
        fireEvent.click(next());
        await waitFor(() => expect(next()).toBeEnabled());
        fireEvent.click(next());
        await screen.findByRole('heading', { name: '設定と接続の確認' });
        fireEvent.click(screen.getByRole('button', { name: message('ja', 'guide.copy.229') }));
        await screen.findByRole('meter');
        expect(lastStart()).toMatchObject({ inputSource: { source: voiceSource } });
        expect(engine).toMatchObject({ running: true, source: voiceSource });
    });
    it('配信の確認が声の入力元で動いたあとの保存・閉じるも、拒まれない', async () => {
        givenEngine(true, musicSource);
        const { onClose } = await renderWizard();
        fireEvent.click(screen.getByRole('radio', { name: 'OBSで配信' }));
        await waitFor(() => expect(next()).toBeEnabled());
        fireEvent.click(next());
        await waitFor(() => expect(next()).toBeEnabled());
        fireEvent.click(next());
        await screen.findByRole('heading', { name: '設定と接続の確認' });
        fireEvent.click(screen.getByRole('button', { name: message('ja', 'guide.copy.229') }));
        await screen.findByRole('meter');
        await closeWizard(onClose);
        expect(lastStart()).toMatchObject({ inputSource: { source: musicSource } });
    });
});

describe('エンジンの子プロセスが無い状態で入る（#806 再レビュー）', () => {
    it('ウォームアップ前でも、状態の取得を拒まれずに確認を始め、「あとで確かめる」から保存できる', async () => {
        givenEngine(false);
        const { onApplyConfig } = await toCheck();
        await screen.findByRole('meter', { name: '入力レベル' });
        expect(screen.queryByRole('alert')).not.toBeInTheDocument();
        expect(vi.mocked(invoke).mock.calls.some(([command]) => command === 'auto_gain')).toBe(false);
        fireEvent.click(screen.getByRole('button', { name: 'あとで確かめる' }));
        fireEvent.click(actions().getByRole('button', { name: SAVE }));
        await screen.findByRole('heading', { name: '音声設定を保存しました' });
        expect(onApplyConfig).toHaveBeenCalledOnce();
    });
    it('開始に失敗したあとでも、始め直せて、保存もできる', async () => {
        startFailures = 1;
        const { onApplyConfig } = await toCheck();
        await screen.findByRole('alert');
        fireEvent.click(screen.getByRole('button', { name: message('ja', 'wizard.musicStartCheck') }));
        await screen.findByRole('meter', { name: '入力レベル' });
        fireEvent.click(screen.getByRole('button', { name: 'あとで確かめる' }));
        fireEvent.click(actions().getByRole('button', { name: SAVE }));
        await screen.findByRole('heading', { name: '音声設定を保存しました' });
        expect(onApplyConfig).toHaveBeenCalledOnce();
    });
    it('子プロセスが無いまま閉じても、止めるだけで閉じられる', async () => {
        givenEngine(false);
        const { onClose } = await toCheck();
        await screen.findByRole('meter', { name: '入力レベル' });
        fireEvent.click(screen.getByRole('button', { name: 'セットアップを閉じる' }));
        fireEvent.click(within(screen.getByRole('alertdialog', { name: 'セットアップを中断しますか？' })).getByRole('button', { name: '中断する' }));
        await waitFor(() => expect(onClose).toHaveBeenCalledOnce());
    });
});

describe('前の音声の古いメーターで届いたことにしない（#806 レビュー）', () => {
    it('手順に入る前から受信中だった状態では確定せず、今回の音声が始まってから届いたときだけ確定する', async () => {
        const { onApplyConfig } = await toListening();
        await meter.set('live');
        fireEvent.change(screen.getByRole('combobox', { name: '聴く機器' }), { target: { value: 'Headphones' } });
        fireEvent.click(next());
        await screen.findByRole('heading', { name: '音を確かめる' });
        await screen.findByRole('meter', { name: '入力レベル' });
        await act(async () => { await new Promise(resolve => setTimeout(resolve, 80)); });
        expect(screen.getByRole('status')).toHaveTextContent('音を待っています');
        expect(screen.queryByRole('button', { name: '聞こえる' })).not.toBeInTheDocument();
        await meter.set('live');
        expect(screen.getByRole('status')).toHaveTextContent('音が届きました');
        expect(onApplyConfig).not.toHaveBeenCalled();
    });
    it('受信中でない状態を描画しないまま届いても、今回の音声が始まってから届いたなら確定する', async () => {
        await toListening();
        await meter.set('live');
        fireEvent.change(screen.getByRole('combobox', { name: '聴く機器' }), { target: { value: 'Headphones' } });
        fireEvent.click(next());
        await screen.findByRole('heading', { name: '音を確かめる' });
        await screen.findByRole('meter', { name: '入力レベル' });
        // 共有のメーターは受信中のまま変わらず、確認の音声の通知だけが届く。
        await meter.set('live');
        await waitFor(() => expect(screen.getByRole('status')).toHaveTextContent('音が届きました'));
    });
    it('確認が止まったら、届いたことと答えを消し、始め直すと数え直す', async () => {
        await toCheck();
        await screen.findByRole('meter', { name: '入力レベル' });
        await meter.set('live');
        fireEvent.click(screen.getByRole('button', { name: '聞こえる' }));
        await act(async () => { emit('audio-stream-error', 'x'); });
        expect(actions().getByRole('button', { name: SAVE })).toBeDisabled();
        fireEvent.click(screen.getByRole('button', { name: message('ja', 'wizard.musicStartCheck') }));
        await screen.findByRole('meter', { name: '入力レベル' });
        await act(async () => { await new Promise(resolve => setTimeout(resolve, 80)); });
        expect(screen.getByRole('status')).toHaveTextContent('音を待っています');
        expect(screen.queryByRole('button', { name: '聞こえる' })).not.toBeInTheDocument();
    });
});

describe('通知の文言と、答えの無効化（#806 レビュー）', () => {
    const toastIds = () => vi.mocked(toast.success).mock.calls.map(([content]) => (content as { props?: { id?: string } }).props?.id);

    it('手順4に自動で入ったときは、配信向けの「テスト開始」を出さない。「確かめ始める」を押したときは、音楽の文を出す', async () => {
        startFailures = 1;
        await toCheck();
        await screen.findByRole('alert');
        expect(toastIds()).not.toContain('guide.copy.251');
        fireEvent.click(screen.getByRole('button', { name: message('ja', 'wizard.musicStartCheck') }));
        await screen.findByRole('meter', { name: '入力レベル' });
        expect(toastIds()).toContain('wizard.musicStartedToast');
        expect(toastIds()).not.toContain('guide.copy.251');
    });
    it('手順4に自動で入って始まったときは、通知を出さない', async () => {
        await toCheck();
        await screen.findByRole('meter', { name: '入力レベル' });
        expect(toastIds()).toEqual([]);
    });
    it.each([['音楽鑑賞', 'music'], ['自分の声を聴く', 'listening']] as const)('完了の通知は、%sでは受け側の文を出さない', async (_name, goal) => {
        const { onApplyConfig } = await renderWizard();
        if (goal === 'music') {
            fireEvent.click(screen.getByRole('radio', { name: message('ja', 'wizard.musicGoal') }));
            await screen.findByRole('heading', { name: message('ja', 'wizard.musicInput') });
            await waitFor(() => expect(next()).toBeEnabled());
            fireEvent.click(next());
            await screen.findByRole('heading', { name: message('ja', 'wizard.musicListenHeading') });
            fireEvent.change(screen.getByRole('combobox', { name: '聴く機器' }), { target: { value: 'Headphones' } });
            fireEvent.click(next());
            await screen.findByRole('heading', { name: '音を確かめる' });
            fireEvent.click(screen.getByRole('button', { name: 'あとで確かめる' }));
        } else {
            fireEvent.click(screen.getByRole('radio', { name: '自分の声を聴く' }));
            await waitFor(() => expect(next()).toBeEnabled());
            fireEvent.click(next());
            await waitFor(() => expect(next()).toBeEnabled());
            fireEvent.click(next());
            await screen.findByRole('heading', { name: '設定と接続の確認' });
        }
        fireEvent.click(actions().getByRole('button', { name: SAVE }));
        await screen.findByRole('heading', { name: '音声設定を保存しました' });
        expect(onApplyConfig).toHaveBeenCalledOnce();
        expect(toastIds()).toContain('wizard.savedToast');
        expect(toastIds()).not.toContain('guide.copy.254');
    });
    it('配信・通話の完了の通知は、これまでどおり', async () => {
        await renderWizard();
        fireEvent.click(screen.getByRole('radio', { name: 'OBSで配信' }));
        await waitFor(() => expect(next()).toBeEnabled());
        fireEvent.click(next());
        await waitFor(() => expect(next()).toBeEnabled());
        fireEvent.click(next());
        await screen.findByRole('heading', { name: '設定と接続の確認' });
        fireEvent.click(screen.getByRole('button', { name: SAVE }));
        await screen.findByRole('heading', { name: '音声設定を保存しました' });
        expect(toastIds()).toContain('guide.copy.254');
    });
    it('ストリームのエラーで確認が止まったら、「聞こえる」の答えを消し、保存へ進めない。「あとで確かめる」は残す', async () => {
        await toCheck();
        await screen.findByRole('meter', { name: '入力レベル' });
        await meter.set('live');
        fireEvent.click(screen.getByRole('button', { name: '聞こえる' }));
        expect(actions().getByRole('button', { name: SAVE })).toBeEnabled();
        await act(async () => { emit('audio-stream-error', 'x'); });
        expect(actions().getByRole('button', { name: SAVE })).toBeDisabled();
        expect(screen.getByRole('button', { name: message('ja', 'wizard.musicStartCheck') })).toBeInTheDocument();
        fireEvent.click(screen.getByRole('button', { name: 'あとで確かめる' }));
        expect(actions().getByRole('button', { name: SAVE })).toBeEnabled();
        await act(async () => { emit('audio-stream-error', 'x'); });
        expect(actions().getByRole('button', { name: SAVE })).toBeEnabled();
    });
    it('ウィザードの外でエンジンが止まったときも、確認を止めて答えを消す。自分の操作の途中の停止は数えない', async () => {
        await toCheck();
        await screen.findByRole('meter', { name: '入力レベル' });
        await meter.set('live');
        fireEvent.click(screen.getByRole('button', { name: '聞こえる' }));
        expect(actions().getByRole('button', { name: SAVE })).toBeEnabled();
        await act(async () => { emit('audio-stopped', {}); });
        expect(actions().getByRole('button', { name: SAVE })).toBeDisabled();
        expect(screen.getByRole('button', { name: message('ja', 'wizard.musicStartCheck') })).toBeInTheDocument();
        expect(screen.queryByRole('button', { name: '聞こえる' })).not.toBeInTheDocument();
    });
    it('手順4に、手順3で選んだ聴く機器の名前を出す', async () => {
        await toCheck('ja', 'Speakers');
        expect(screen.getByText(message('ja', 'wizard.musicListenOn', { name: 'Speakers' }))).toBeInTheDocument();
    });
    it('「あとで確かめる」は、ボタンと分かる枠のある見た目にする', async () => {
        await toCheck();
        expect(screen.getByRole('button', { name: 'あとで確かめる' })).toHaveClass('border');
    });
});

describe('日本語と英語（#806）', () => {
    it('英語でも、手順の名前・案内・状態・問いが同じ流れで出る', async () => {
        await toCheck('en');
        await screen.findByRole('meter', { name: 'Input level' });
        const steps = within(screen.getByRole('navigation', { name: 'Setup progress' })).getAllByRole('listitem').map(item => item.textContent);
        expect(steps).toEqual(['Use (completed)', 'PC audio (completed)', 'Listening device (completed)', '4Check the sound']);
        expect(screen.getByText("Set your player's output to “CABLE Input”, then play some music.")).toBeInTheDocument();
        expect(screen.getByRole('status')).toHaveTextContent('Waiting for sound');
        await meter.set('live');
        expect(screen.getByRole('status')).toHaveTextContent('Sound is arriving');
        expect(screen.getByText('Can you hear it from your listening device?')).toBeInTheDocument();
        fireEvent.click(screen.getByRole('button', { name: 'I can hear it' }));
        expect(within(screen.getByTestId('setup-actions')).getByRole('button', { name: 'Save settings and start' })).toBeEnabled();
    });
    it('新しい文言は日本語と英語の両方にあり、英語は日本語のままではない', () => {
        const keys = ['wizard.musicInput', 'wizard.musicListenDevice', 'wizard.musicListenHeading', 'wizard.musicListenLabel', 'wizard.musicListenHint', 'wizard.musicListenPlaceholder',
            'wizard.selectListenToContinue', 'wizard.musicInstallCable', 'wizard.musicCheck', 'wizard.musicPlayTo', 'wizard.musicPlayToGeneric', 'wizard.musicWaiting', 'wizard.musicArrived',
            'wizard.musicHearQuestion', 'wizard.musicHeard', 'wizard.musicNotHeard', 'wizard.musicNotHeardHint', 'wizard.musicLater', 'wizard.musicLaterHint', 'wizard.musicStartCheck',
            'wizard.musicStartFailed', 'wizard.musicCheckToContinue'] as const;
        for (const key of keys) {
            expect(message('ja', key)).not.toBe(key);
            expect(message('en', key)).not.toBe(key);
            expect(message('en', key)).not.toBe(message('ja', key));
            expect(message('en', key)).not.toMatch(/[぀-ヿ一-鿿]/);
        }
    });
});

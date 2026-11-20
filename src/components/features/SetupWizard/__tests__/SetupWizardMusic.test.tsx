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
import { createFakeEngine, NOT_HANDLED, type RunningConfig, type Source } from './fakeEngine';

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

const fake = createFakeEngine((name, payload) => emit(name, payload));
const { engine } = fake;
const musicSource: Source = { kind: 'device', config: { purpose: 'music' } };
const originalConfig: RunningConfig = { host: 'WASAPI', input: 'USB マイク', output: 'Speakers' };
// 動いていた音声を、開いた時点の状態として与える。保存設定も同じ内容にする。
const givenEngine = (running: boolean, source?: Source, config: RunningConfig = originalConfig) => fake.given(running, source, config);

const SAVE = '設定を保存して開始';
const musicPurpose = musicSource;

beforeEach(() => {
    vi.useFakeTimers({ toFake: ['Date'] });
    localStorage.clear();
    handlers.length = 0;
    inputs = [device('USB マイク', true, true), device('CABLE Output (VB-Audio Virtual Cable)', true)];
    outputs = [device('CABLE Input (VB-Audio Virtual Cable)'), device('Headphones'), device('Speakers', false, true)];
    givenEngine(false);
    vi.mocked(toast.success).mockClear();
    vi.mocked(toast.warning).mockClear();
    vi.mocked(toast.error).mockClear();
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
            default: {
                const handled = fake.handle(command, args as Record<string, unknown> | undefined);
                return handled === NOT_HANDLED ? undefined : handled;
            }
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
const beginCalls = () => commandCalls('begin_music_check');
const actions = () => within(screen.getByTestId('setup-actions'));
const ownGeneration = () => fake.own();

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
    expect(engine.saved).toEqual(originalConfig);
};
// 描画の更新を待つ。通知が画面に反映されないことを確かめるときも、反映される時間は待つ。
const settle = () => act(async () => { await new Promise(resolve => setTimeout(resolve, 60)); });
const waiting = () => screen.queryByText('音を待っています');
const arrived = () => screen.queryByText('音が届きました');
const answer = (name: string) => fireEvent.click(screen.getByRole('button', { name }));
const CONSENT = '実行中の音声を止めて確かめる';
const ENDED = () => message('ja', 'wizard.musicEnded');
const checkedAndAnswered = async () => {
    const callbacks = await toRunningCheck();
    stream(ownGeneration(), 0.2);
    await screen.findByText('音が届きました');
    answer('聞こえる');
    expect(actions().getByRole('button', { name: SAVE })).toBeEnabled();
    return callbacks;
};
// 別の経路で始まった音声（確認の音声ではない）。通知は流さない。
const otherAudioStarts = () => {
    engine.attempts += 1;
    engine.running = true; engine.failed = false; engine.process = true;
    engine.startedGeneration = fake.own();
    engine.active = { host: 'WASAPI', input: 'B-input', output: 'B-output', sample_rate: 48000, buffer_size: 512 };
    engine.saved = engine.active;
};

describe('音楽鑑賞の手順4：音を確かめる（#806）', () => {
    it('入ると、Rust の確認のセッションで確認の音声を始め、再生アプリの出力先を1文で案内して、音を待つ', async () => {
        await toRunningCheck();
        expect(beginCalls()).toHaveLength(1);
        expect(beginCalls()[0][1]).toMatchObject({ host: 'WASAPI', input: 'CABLE Output (VB-Audio Virtual Cable)', output: 'Headphones', stopRunning: false });
        // 入力元と保存設定の扱いは Rust が決める。フロントは音声の開始・停止を直接呼ばない。
        expect(commandCalls('start_audio')).toHaveLength(0);
        expect(commandCalls('stop_audio')).toHaveLength(0);
        expect(engine.ops).toEqual(['start:music']);
        expect(engine.active?.input_source).toEqual(musicPurpose);
        expect(engine.saved).toBeNull();
        expect(screen.getByText('再生アプリの出力先を「CABLE Input」にして、音楽を再生してください。')).toBeInTheDocument();
        expect(waiting()).toBeInTheDocument();
        expect(arrived()).not.toBeInTheDocument();
        expect(screen.queryByRole('button', { name: '聞こえる' })).not.toBeInTheDocument();
        expect(actions().getByRole('button', { name: SAVE })).toBeDisabled();
        expect(actions().getByText(message('ja', 'wizard.musicCheckToContinue'))).toBeInTheDocument();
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
        engine.beforeResponse = generation => { stream(generation, 0.2); };
        await toRunningCheck();
        expect(await screen.findByText('音が届きました')).toBeInTheDocument();
    });
    it('開始の応答より先に届いた、別の番号のレベルは、応答のあとも届いたことにしない', async () => {
        engine.beforeResponse = () => { stream('1:77', 0.2); stream(undefined, 0.2); };
        await toRunningCheck();
        await settle();
        expect(waiting()).toBeInTheDocument();
        expect(arrived()).not.toBeInTheDocument();
    });
    it('応答より先に、自分のレベルのあと、新しい番号の開始が届いたら、応答のあと古いレベルで「届いた」にならず、止まったことになる', async () => {
        engine.beforeResponse = generation => {
            stream(generation, 0.2);
            act(() => emit('audio-started', { stream_generation: label(Number(generation.split(':')[1]) + 1) }));
        };
        await toCheck();
        expect(await screen.findByText(ENDED())).toBeInTheDocument();
        expect(arrived()).not.toBeInTheDocument();
        expect(screen.queryByRole('button', { name: '聞こえる' })).not.toBeInTheDocument();
    });
    it('応答より先に、自分のレベルのあと、エンジンのプロセスの異常が届いたときも、止まったことになる', async () => {
        engine.beforeResponse = generation => {
            stream(generation, 0.2);
            act(() => emit('audio-engine-lost', { engine_generation: 1 }));
        };
        await toCheck();
        expect(await screen.findByText(ENDED())).toBeInTheDocument();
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
        expect(beginCalls()).toHaveLength(0);
        await act(async () => { release(); await gate; });
        await waitFor(() => expect(beginCalls()).toHaveLength(1));
        expect(subscribed).toEqual(expect.arrayContaining(['audio-level', 'audio-started', 'audio-stopped', 'audio-stream-error']));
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
    it('自分の番号の終了で「止まった」にし、答えを消して保存へ進めない。別の番号の終了と、失敗した試行の番号だけの停止は数えない', async () => {
        await checkedAndAnswered();
        act(() => emit('audio-stopped', { stream_generation: ownGeneration(), ended_stream_generation: '1:77' }));
        act(() => emit('audio-stopped', { stream_generation: ownGeneration() }));
        act(() => emit('audio-stopped', {}));
        expect(arrived()).toBeInTheDocument();
        expect(actions().getByRole('button', { name: SAVE })).toBeEnabled();
        act(() => emit('audio-stopped', { stream_generation: label(engine.attempts + 3), ended_stream_generation: ownGeneration() }));
        expect(await screen.findByText(ENDED())).toBeInTheDocument();
        expect(arrived()).not.toBeInTheDocument();
        expect(screen.queryByRole('button', { name: '聞こえる' })).not.toBeInTheDocument();
        expect(actions().getByRole('button', { name: SAVE })).toBeDisabled();
    });
    it('止まったあとに届いた古いレベルや、古い通知の順序では、状態が戻らない', async () => {
        await checkedAndAnswered();
        act(() => emit('audio-stopped', { ended_stream_generation: ownGeneration() }));
        await screen.findByText(ENDED());
        stream(ownGeneration(), 0.3, 20);
        act(() => emit('audio-started', { stream_generation: label(engine.attempts - 1) }));
        expect(arrived()).not.toBeInTheDocument();
        expect(screen.getByText(ENDED())).toBeInTheDocument();
        expect(actions().getByRole('button', { name: SAVE })).toBeDisabled();
    });
    it('自分より古い番号の開始の通知では、自分の音声を終わったことにしない。新しい番号の開始なら、終わっている', async () => {
        await checkedAndAnswered();
        act(() => emit('audio-started', { stream_generation: label(engine.attempts - 1) }));
        act(() => emit('audio-started', {}));
        expect(arrived()).toBeInTheDocument();
        act(() => emit('audio-started', { stream_generation: label(engine.attempts + 1) }));
        expect(await screen.findByText(ENDED())).toBeInTheDocument();
    });
    it('エンジンの番号つきの喪失だけで止まる。番号のない audio-error・audio-stream-error と、別のエンジンの喪失では止まらない', async () => {
        await checkedAndAnswered();
        act(() => emit('audio-error', '音声エンジンとの通信が切れました'));
        act(() => emit('audio-stream-error', 'transient'));
        act(() => emit('audio-engine-lost', { engine_generation: 2 }));
        expect(arrived()).toBeInTheDocument();
        act(() => emit('audio-engine-lost', { engine_generation: 1 }));
        expect(await screen.findByText(ENDED())).toBeInTheDocument();
    });
    it('出力側の障害（停止の通知なしの audio-stream-failed）でも、止まったことにし、保存へ進めない', async () => {
        await checkedAndAnswered();
        act(() => fake.failStream());
        expect(await screen.findByText(ENDED())).toBeInTheDocument();
        expect(actions().getByRole('button', { name: SAVE })).toBeDisabled();
        expect(commandCalls('commit_music_check')).toHaveLength(0);
    });
    it('「もう一度確かめる」で始め直し、前の答えと「届いた」を持ち越さない', async () => {
        await checkedAndAnswered();
        engine.running = false;
        act(() => emit('audio-stopped', { ended_stream_generation: ownGeneration() }));
        fireEvent.click(await screen.findByRole('button', { name: message('ja', 'wizard.musicRestartCheck') }));
        await waitFor(() => expect(beginCalls()).toHaveLength(2));
        await waitFor(() => expect(waiting()).toBeInTheDocument());
        expect(actions().getByRole('button', { name: SAVE })).toBeDisabled();
        expect(screen.queryByRole('button', { name: '聞こえる' })).not.toBeInTheDocument();
        // 前の音声のレベルでは、新しい確認は届いたことにならない。
        stream(label(engine.attempts - 1), 0.3, 20);
        await settle();
        expect(arrived()).not.toBeInTheDocument();
    });
    it('開始できなかったときは、保存の失敗と区別して知らせ、「もう一度確かめる」で試し直せる。失敗した試行も番号を使い切る', async () => {
        engine.startFailures = 1;
        await toCheck();
        const alert = await screen.findByRole('alert');
        expect(alert).toHaveTextContent(message('ja', 'wizard.musicStartFailed'));
        expect(screen.queryByText(message('ja', 'wizard.musicFailure'))).not.toBeInTheDocument();
        expect(screen.queryByRole('meter')).not.toBeInTheDocument();
        expect(actions().getByRole('button', { name: SAVE })).toBeDisabled();
        fireEvent.click(screen.getByRole('button', { name: message('ja', 'wizard.musicRestartCheck') }));
        await screen.findByRole('meter', { name: '入力レベル' });
        expect(screen.queryByRole('alert')).not.toBeInTheDocument();
        expect(beginCalls()).toHaveLength(2);
        expect(ownGeneration()).toBe('1:2');
        stream('1:1', 0.3, 20);
        await settle();
        expect(arrived()).not.toBeInTheDocument();
        stream('1:2', 0.3);
        expect(await screen.findByText('音が届きました')).toBeInTheDocument();
    });
    it('開始の応答に音声の番号がないときは、確かめられない音声を動かしたままにせず、開始できなかったことにする', async () => {
        const base = vi.mocked(invoke).getMockImplementation();
        vi.mocked(invoke).mockImplementation(async (command, args, options) => {
            const result = await base?.(command, args, options);
            const begun = result as { outcome?: string; config?: object };
            return command === 'begin_music_check' && begun.config ? { ...begun, config: { ...begun.config, stream_generation: undefined } } : result;
        });
        await toCheck();
        expect(await screen.findByRole('alert')).toHaveTextContent(message('ja', 'wizard.musicStartFailed'));
        expect(commandCalls('cancel_music_check')).toHaveLength(1);
        expect(engine.running).toBe(false);
    });
});

describe('別の用途で動いている音声があるとき（#806）', () => {
    it('利用者が操作するまで、動いている音声を止めず、確認も始めない。止めて確かめる操作で、止めてから確認を始める', async () => {
        givenEngine(true);
        await toCheck();
        const consent = await screen.findByRole('button', { name: CONSENT });
        expect(screen.getByText(message('ja', 'wizard.musicConsent'))).toBeInTheDocument();
        expect(beginCalls()).toHaveLength(1);
        expect(beginCalls()[0][1]).toMatchObject({ stopRunning: false });
        expect(engine.ops).toEqual([]);
        expect(engine.running).toBe(true);
        expect(actions().getByRole('button', { name: SAVE })).toBeDisabled();
        expect(actions().getByText(message('ja', 'wizard.musicRunToContinue'))).toBeInTheDocument();
        expect(screen.queryByRole('button', { name: 'あとで確かめる' })).not.toBeInTheDocument();
        fireEvent.click(consent);
        await screen.findByRole('meter', { name: '入力レベル' });
        expect(beginCalls()[1][1]).toMatchObject({ stopRunning: true });
        expect(engine.ops).toEqual(['stop', 'start:music']);
        expect(engine.saved).toEqual(originalConfig);
    });
    it('操作しないで戻る・閉じるときは、動いている音声に触れない', async () => {
        givenEngine(true);
        const { onClose } = await toCheck();
        await screen.findByRole('button', { name: CONSENT });
        fireEvent.click(actions().getByRole('button', { name: '戻る' }));
        await screen.findByRole('heading', { name: '聴く機器を選んでください' });
        closeSetup();
        await waitFor(() => expect(onClose).toHaveBeenCalledOnce());
        expect(engine.ops).toEqual([]);
        expect(engine.running).toBe(true);
        expectOriginalSaved();
    });
    it('音楽の入力で動いている音声も、同じ操作を待つ', async () => {
        givenEngine(true, musicSource, { host: 'WASAPI', input: 'CABLE Output (VB-Audio Virtual Cable)', output: 'Headphones' });
        await toCheck();
        await screen.findByRole('button', { name: CONSENT });
        expect(engine.ops).toEqual([]);
    });
    it('エンジンの子プロセスが無いときは、状態の取得を拒まれずに確認を始め、止めない', async () => {
        givenEngine(false);
        await toCheck();
        await screen.findByRole('meter', { name: '入力レベル' });
        expect(commandCalls('auto_gain')).toHaveLength(0);
        expect(engine.ops).toEqual(['start:music']);
    });
    it('止めて確かめる操作のあとで開始に失敗したら、元の音声は止まったままになるので、閉じると元の設定で戻す', async () => {
        givenEngine(true);
        const { onClose } = await toCheck();
        engine.startFailures = 1;
        fireEvent.click(await screen.findByRole('button', { name: CONSENT }));
        expect(await screen.findByRole('alert')).toHaveTextContent(message('ja', 'wizard.musicStartFailed'));
        expect(engine.running).toBe(false);
        closeSetup();
        await waitFor(() => expect(onClose).toHaveBeenCalledOnce());
        expect(engine.ops).toEqual(['stop', 'start:music', 'start:restore']);
        expect(engine.running).toBe(true);
        expect(engine.active).toMatchObject({ input: 'USB マイク', output: 'Speakers' });
        expectOriginalSaved();
    });
});

describe('やめたときの戻し（#806）', () => {
    it('動いていなかったなら、確認の音声だけを止めて閉じる。保存設定は書き換わらず、入力元は元に戻る', async () => {
        const { onClose } = await toRunningCheck();
        closeSetup();
        await waitFor(() => expect(onClose).toHaveBeenCalledOnce());
        expect(commandCalls('cancel_music_check')).toHaveLength(1);
        expect(commandCalls('stop_audio')).toHaveLength(0);
        expect(engine.ops).toEqual(['start:music', 'stop', 'reset-input-source']);
        expect(engine.running).toBe(false);
        expect(engine.saved).toBeNull();
        // 確認の入力元（音楽）が、Rust の active_config と入力元に残らない。
        expect(engine.active).toBeNull();
        expect(engine.selected).toBeNull();
        expect(engine.session).toBeNull();
        expect(localStorage.getItem('vst_host_setup_goal')).toBeNull();
        expect(localStorage.getItem('vst_host_wizard_done')).toBeNull();
        expect(commandCalls('commit_music_check')).toHaveLength(0);
    });
    it('元が停止中のときに閉じたあと、入力元を省いたホームの開始が通る', async () => {
        const { onClose } = await toRunningCheck();
        closeSetup();
        await waitFor(() => expect(onClose).toHaveBeenCalledOnce());
        await expect(invoke('start_audio', { host: 'WASAPI', input: 'USB マイク', output: 'Speakers' })).resolves.toMatchObject({ sample_rate: 48000 });
    });
    it('元の入力元が既定のとき、元の音声は、確認の音声を止めてから、元の接続・元の入力元で戻す。保存設定は元のまま', async () => {
        givenEngine(true);
        const { onClose } = await toCheck();
        fireEvent.click(await screen.findByRole('button', { name: CONSENT }));
        await screen.findByRole('meter', { name: '入力レベル' });
        closeSetup();
        await waitFor(() => expect(onClose).toHaveBeenCalledOnce());
        // 同意して止める→確認の開始→確認の音声を止める→元の開始。フロントは取り消しを1回呼ぶだけ。
        expect(engine.ops).toEqual(['stop', 'start:music', 'stop', 'start:restore']);
        expect(commandCalls('cancel_music_check')).toHaveLength(1);
        expect(commandCalls('start_audio')).toHaveLength(0);
        expect(engine.running).toBe(true);
        expect(engine.active).toMatchObject({ host: 'WASAPI', input: 'USB マイク', output: 'Speakers' });
        expect(engine.active?.input_source).toBeUndefined();
        expect(engine.selected).toBeNull();
        expectOriginalSaved();
    });
    it('動いていた音楽の音声は、元の音楽の入力元で戻す', async () => {
        const saved = { host: 'WASAPI', input: 'CABLE Output (VB-Audio Virtual Cable)', output: 'Speakers' };
        givenEngine(true, musicSource, saved);
        const { onClose } = await toCheck();
        fireEvent.click(await screen.findByRole('button', { name: CONSENT }));
        await screen.findByRole('meter', { name: '入力レベル' });
        closeSetup();
        await waitFor(() => expect(onClose).toHaveBeenCalledOnce());
        expect(engine.active).toMatchObject({ input: saved.input, output: 'Speakers', input_source: musicSource });
        expect(engine.saved).toEqual({ ...saved });
    });
    it('同意して確認を始めたあと、使い道を変えて閉じても、元の入力元で戻り、保存設定は変わらない', async () => {
        givenEngine(true);
        const { onClose } = await toCheck();
        fireEvent.click(await screen.findByRole('button', { name: CONSENT }));
        await screen.findByRole('meter', { name: '入力レベル' });
        fireEvent.click(screen.getByRole('button', { name: '使い道へ戻る' }));
        fireEvent.click(await screen.findByRole('radio', { name: 'OBSで配信' }));
        closeSetup();
        await waitFor(() => expect(onClose).toHaveBeenCalledOnce());
        // 最後に選んだ使い道（OBS）に関わらず、Rust が開始のときに記録した元の状態へ戻る。
        expect(engine.running).toBe(true);
        expect(engine.active).toMatchObject({ input: 'USB マイク', output: 'Speakers' });
        expect(engine.active?.input_source).toBeUndefined();
        expectOriginalSaved();
        expect(commandCalls('cancel_music_check')).toHaveLength(1);
    });
    it('音を確かめる途中に戻ると、確認を取り消して元の音声へ戻る', async () => {
        givenEngine(true);
        await toCheck();
        fireEvent.click(await screen.findByRole('button', { name: CONSENT }));
        await screen.findByRole('meter', { name: '入力レベル' });
        fireEvent.click(actions().getByRole('button', { name: '戻る' }));
        await screen.findByRole('heading', { name: '聴く機器を選んでください' });
        expect(engine.ops).toEqual(['stop', 'start:music', 'stop', 'start:restore']);
        expect(engine.running).toBe(true);
        expectOriginalSaved();
    });
    it('確認の音声が終わったあと、別の経路で別の音声が始まっていたら、閉じても、その音声は止めず上書きもしない（終了の通知が遅れても同じ）', async () => {
        const { onClose } = await toRunningCheck();
        // 確認の音声の終了の通知は、まだ届いていない。
        otherAudioStarts();
        const other = engine.active;
        closeSetup();
        await waitFor(() => expect(onClose).toHaveBeenCalledOnce());
        expect(engine.running).toBe(true);
        expect(engine.active).toEqual(other);
        expect(engine.saved).toEqual(other);
        expect(engine.ops).toEqual(['start:music']);
        expect(vi.mocked(toast.warning)).toHaveBeenCalled();
    });
    it('確認の音声の終了の通知が届いたあとに別の音声が始まっていても、閉じて別の音声を止めない', async () => {
        const { onClose } = await toRunningCheck();
        engine.running = false;
        act(() => emit('audio-stopped', { ended_stream_generation: ownGeneration() }));
        await screen.findByText(ENDED());
        otherAudioStarts();
        closeSetup();
        await waitFor(() => expect(onClose).toHaveBeenCalledOnce());
        expect(engine.running).toBe(true);
        expect(engine.active).toMatchObject({ input: 'B-input' });
        expect(engine.ops).toEqual(['start:music']);
    });
    it('戻しに失敗したときは、閉じずに残し、戻せなかった対象と、もう一度閉じる操作を画面に出す。やり直して閉じられる', async () => {
        givenEngine(true);
        const { onClose } = await toCheck();
        fireEvent.click(await screen.findByRole('button', { name: CONSENT }));
        await screen.findByRole('meter', { name: '入力レベル' });
        engine.restoreFails = true;
        closeSetup();
        const alert = await screen.findByText(/元に戻せなかったものがあります/);
        expect(alert).toHaveTextContent('音声の接続');
        expect(alert).toHaveTextContent('もう一度閉じる');
        expect(onClose).not.toHaveBeenCalled();
        expect(vi.mocked(toast.error)).toHaveBeenCalled();
        expect(engine.session).not.toBeNull();
        expectOriginalSaved();
        engine.restoreFails = false;
        closeSetup();
        await waitFor(() => expect(onClose).toHaveBeenCalledOnce());
        expect(engine.running).toBe(true);
        expect(engine.session).toBeNull();
        expect(screen.queryByText(/元に戻せなかったものがあります/)).not.toBeInTheDocument();
        expectOriginalSaved();
    });
    it('保存に失敗したときは、保存の失敗として知らせ、確かめた音声は取り消して、もう一度確かめられる。保存設定は書き換わらない', async () => {
        const { onApplyConfig } = await toRunningCheck();
        answer('あとで確かめる');
        onApplyConfig.mockImplementationOnce(() => { throw new Error('save failure'); });
        fireEvent.click(actions().getByRole('button', { name: SAVE }));
        await waitFor(() => expect(screen.getByText(message('ja', 'wizard.musicFailure'))).toBeInTheDocument());
        expect(screen.getByRole('heading', { name: '音を確かめる' })).toBeInTheDocument();
        expect(screen.queryByText(message('ja', 'wizard.musicStartFailed'))).not.toBeInTheDocument();
        expect(engine.running).toBe(false);
        expect(engine.saved).toBeNull();
        expect(actions().getByRole('button', { name: SAVE })).toBeDisabled();
        fireEvent.click(screen.getByRole('button', { name: message('ja', 'wizard.musicStartCheck') }));
        await screen.findByRole('meter', { name: '入力レベル' });
        expect(beginCalls()).toHaveLength(2);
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
    it('音声を止めず、開き直さず、確かめた音声の番号で、動いている音声の設定を保存設定へ書く（処理設定の適用は Rust の commit の中）', async () => {
        engine.noiseOn = true;
        engine.builtinOn = true;
        const { onApplyConfig } = await saveAfterCheck();
        await screen.findByRole('heading', { name: '音声設定を保存しました' });
        expect(engine.ops).toEqual(['start:music']);
        expect(beginCalls()).toHaveLength(1);
        expect(ownGeneration()).toBe('1:1');
        expect(commandCalls('commit_music_check')).toHaveLength(1);
        expect(commandCalls('commit_music_check')[0][1]).toEqual({ streamGeneration: '1:1' });
        for (const command of ['set_noise_control_config', 'builtin_effects', 'get_engine_runtime_stats', 'stop_audio', 'start_audio']) expect(commandCalls(command)).toHaveLength(0);
        expect(engine.noiseOn).toBe(false);
        expect(engine.builtinOn).toBe(false);
        expect(engine.running).toBe(true);
        expect(engine.session).toBeNull();
        expect(engine.saved).toMatchObject({ host: 'WASAPI', input: 'CABLE Output (VB-Audio Virtual Cable)', output: 'Headphones', input_source: musicSource });
        expect(onApplyConfig).toHaveBeenCalledOnce();
        expect(onApplyConfig.mock.calls[0][3]).toMatchObject({ sample_rate: 48000, buffer_size: 512 });
        expect(onApplyConfig.mock.calls[0][4]).toEqual(musicSource);
        expect(localStorage.getItem('vst_host_setup_goal')).toBe('music');
        expect(vi.mocked(toast.success)).toHaveBeenCalled();
    });
    it('同じ設定で別の経路から始まった、別の番号の音声は、保存しない。処理設定も変えず、その音声に触れない', async () => {
        engine.noiseOn = true;
        const { onApplyConfig } = await toRunningCheck();
        stream(ownGeneration(), 0.2);
        await screen.findByText('音が届きました');
        answer('聞こえる');
        // 通知のないまま、同じ接続・入力元で、番号の違う音声に入れ替わった。
        engine.attempts += 1;
        engine.startedGeneration = fake.own();
        engine.revision += 1;
        const swapped = engine.active;
        fireEvent.click(actions().getByRole('button', { name: SAVE }));
        await waitFor(() => expect(screen.getByText(message('ja', 'wizard.musicFailure'))).toBeInTheDocument());
        // Rust の照合が、処理設定を変える前に拒む。画面の保存値は戻す。
        expect(commandCalls('commit_music_check')).toHaveLength(1);
        expect(engine.noiseOn).toBe(true);
        expect(onApplyConfig).toHaveBeenCalledOnce();
        expect(localStorage.getItem('vst_host_wizard_done')).toBeNull();
        expect(engine.saved).toBeNull();
        // 取り消しは、別の音声を止めない。
        expect(engine.running).toBe(true);
        expect(engine.active).toEqual(swapped);
        expect(engine.ops).toEqual(['start:music']);
    });
    it('確かめた音声が終わったあとは、保存を求めない', async () => {
        await toRunningCheck();
        stream(ownGeneration(), 0.2);
        await screen.findByText('音が届きました');
        answer('聞こえる');
        engine.running = false;
        act(() => emit('audio-stopped', { ended_stream_generation: ownGeneration() }));
        await screen.findByText(ENDED());
        expect(actions().getByRole('button', { name: SAVE })).toBeDisabled();
        fireEvent.click(actions().getByRole('button', { name: SAVE }));
        expect(commandCalls('commit_music_check')).toHaveLength(0);
        expect(engine.saved).toBeNull();
    });
    it('通知が届く前に出力側が障害になっていても、Rust の照合で拒まれ、保存せず、処理設定も変えない', async () => {
        engine.noiseOn = true;
        await checkedAndAnswered();
        engine.failed = true;
        fireEvent.click(actions().getByRole('button', { name: SAVE }));
        await waitFor(() => expect(screen.getByText(message('ja', 'wizard.musicFailure'))).toBeInTheDocument());
        expect(engine.noiseOn).toBe(true);
        expect(engine.saved).toBeNull();
    });
    it('処理設定を変えているあいだに出力側が障害になっても、書く直前の照合で拒まれ、処理設定は元へ戻り、保存設定は書かれない', async () => {
        engine.noiseOn = true;
        engine.builtinOn = true;
        const { onApplyConfig } = await checkedAndAnswered();
        engine.duringProcessing = () => { engine.failed = true; };
        fireEvent.click(actions().getByRole('button', { name: SAVE }));
        await waitFor(() => expect(screen.getByText(message('ja', 'wizard.musicFailure'))).toBeInTheDocument());
        expect(commandCalls('commit_music_check')).toHaveLength(1);
        expect(engine.saved).toBeNull();
        expect(onApplyConfig).toHaveBeenCalledOnce();
        expect(engine.noiseOn).toBe(true);
        expect(engine.builtinOn).toBe(true);
        expect(localStorage.getItem('vst_host_wizard_done')).toBeNull();
    });
    it('保存設定の書き込みに失敗したら、保存の失敗として知らせ、処理設定・画面の保存値・音声を元へ戻す', async () => {
        givenEngine(true);
        engine.noiseOn = true;
        const { onApplyConfig } = await toCheck();
        fireEvent.click(await screen.findByRole('button', { name: CONSENT }));
        await screen.findByRole('meter', { name: '入力レベル' });
        stream(ownGeneration(), 0.2);
        await screen.findByText('音が届きました');
        answer('聞こえる');
        engine.commitFails = true;
        fireEvent.click(actions().getByRole('button', { name: SAVE }));
        await waitFor(() => expect(screen.getByText(message('ja', 'wizard.musicFailure'))).toBeInTheDocument());
        expect(onApplyConfig).toHaveBeenCalledOnce();
        expect(localStorage.getItem('vst_host_audio_config')).toBeNull();
        expect(localStorage.getItem('vst_host_wizard_done')).toBeNull();
        expect(localStorage.getItem('vst_host_setup_goal')).toBeNull();
        expect(engine.noiseOn).toBe(true);
        // 確かめた音声を取り消して、元の音声を元の設定で戻す。保存設定は元のまま。
        await waitFor(() => expect(engine.active).toMatchObject({ input: 'USB マイク', output: 'Speakers' }));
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
            'wizard.musicEnded', 'wizard.musicRestartCheck', 'wizard.musicKeptOther', 'wizard.rewindFailed'] as const;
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
        expect(beginCalls()).toHaveLength(0);
        expect(engine.ops).toEqual([]);
        expect(screen.queryByRole('button', { name: CONSENT })).not.toBeInTheDocument();
    });
});

describe('3回目のレビューの指摘（#806）', () => {
    it('声の確認を始めてから音楽鑑賞の確認へ移り、確認の音声が終わって別の音声が始まっても、閉じて別の音声を止めない', async () => {
        const { onClose } = await renderWizard();
        fireEvent.click(screen.getByRole('radio', { name: 'OBSで配信' }));
        await waitFor(() => expect(next()).toBeEnabled());
        fireEvent.click(next());
        await waitFor(() => expect(next()).toBeEnabled());
        fireEvent.click(next());
        await screen.findByRole('heading', { name: '設定と接続の確認' });
        fireEvent.click(await screen.findByRole('button', { name: 'マイクの音を流して確認' }));
        await waitFor(() => expect(commandCalls('start_audio')).toHaveLength(1));
        // 使い道へ戻り、音楽鑑賞を選んで、確認の手順まで進む。
        fireEvent.click(await screen.findByRole('button', { name: '使い道へ戻る' }));
        fireEvent.click(await screen.findByRole('radio', { name: message('ja', 'wizard.musicGoal') }));
        await screen.findByRole('heading', { name: message('ja', 'wizard.musicInput') });
        await waitFor(() => expect(next()).toBeEnabled());
        fireEvent.click(next());
        await screen.findByRole('heading', { name: message('ja', 'wizard.musicListenHeading') });
        fireEvent.change(screen.getByRole('combobox', { name: message('ja', 'wizard.musicListenLabel') }), { target: { value: 'Headphones' } });
        fireEvent.click(next());
        await screen.findByRole('meter', { name: '入力レベル' });
        const opsBefore = [...engine.ops];
        // 確認の音声が終わり、別の経路で B が始まった。
        engine.running = false;
        act(() => emit('audio-stopped', { ended_stream_generation: ownGeneration() }));
        otherAudioStarts();
        const other = engine.active;
        closeSetup();
        await waitFor(() => expect(commandCalls('cancel_music_check')).toHaveLength(1));
        await screen.findByText(message('ja', 'wizard.musicKeptOther'), {}, { timeout: 100 }).catch(() => undefined);
        // 声の確認の経路から、停止の権限を持ち込まない。閉じるときの音声の扱いは、取り消しの結果だけで決まる。
        expect(engine.ops).toEqual(opsBefore);
        expect(engine.running).toBe(true);
        expect(engine.active).toEqual(other);
        expect(vi.mocked(toast.warning)).toHaveBeenCalled();
        expect(onClose).toHaveBeenCalledOnce();
    });
    it('取り消しは、結果を画面に示す。元が動いていた・元が停止中・別の音声に触れなかった、で通知が違う', async () => {
        const noteIds = () => vi.mocked(toast.info).mock.calls.map(([node]) => (node as { props: { id: string } }).props.id);
        vi.mocked(toast.info).mockClear();
        let view = await toRunningCheck();
        closeSetup();
        await waitFor(() => expect(view.onClose).toHaveBeenCalledOnce());
        expect(noteIds()).toContain('wizard.restoredStopped');
        cleanup();
        givenEngine(true);
        vi.mocked(toast.info).mockClear();
        view = await toCheck();
        fireEvent.click(await screen.findByRole('button', { name: CONSENT }));
        await screen.findByRole('meter', { name: '入力レベル' });
        closeSetup();
        await waitFor(() => expect(view.onClose).toHaveBeenCalledOnce());
        expect(noteIds()).toContain('guide.copy.241');
        expect(noteIds()).not.toContain('wizard.restoredStopped');
    });
    it('出力側の障害でハンドルが残っていても、「もう一度確かめる」は同意なしで止めて始め直す', async () => {
        await checkedAndAnswered();
        act(() => fake.failStream());
        fireEvent.click(await screen.findByRole('button', { name: message('ja', 'wizard.musicRestartCheck') }));
        await waitFor(() => expect(beginCalls()).toHaveLength(2));
        await screen.findByRole('meter', { name: '入力レベル' });
        expect(screen.queryByRole('button', { name: CONSENT })).not.toBeInTheDocument();
        expect(engine.ops).toEqual(['start:music', 'stop', 'start:music']);
        expect(engine.failed).toBe(false);
        expect(engine.running).toBe(true);
    });
    it('障害でハンドルが残っているとき、別の音声のハンドルは、同意なしには止めない', async () => {
        givenEngine(true);
        engine.failed = true;
        await toCheck();
        await screen.findByRole('button', { name: CONSENT });
        expect(engine.ops).toEqual([]);
    });
    it('音声の状態を取得できないときは、何も変えず、記録を残す。取得できたら、もう一度試せる', async () => {
        givenEngine(true);
        const { onClose } = await toListening();
        fireEvent.change(screen.getByRole('combobox', { name: message('ja', 'wizard.musicListenLabel') }), { target: { value: 'Headphones' } });
        engine.unreadable = true;
        fireEvent.click(next());
        expect(await screen.findByRole('alert')).toHaveTextContent(message('ja', 'wizard.musicStartFailed'));
        expect(engine.ops).toEqual([]);
        expect(engine.running).toBe(true);
        engine.unreadable = false;
        fireEvent.click(screen.getByRole('button', { name: message('ja', 'wizard.musicRestartCheck') }));
        fireEvent.click(await screen.findByRole('button', { name: CONSENT }));
        await screen.findByRole('meter', { name: '入力レベル' });
        // 取り消しのときに状態を取得できなければ、別の音声の設定を上書きせず、失敗として示し、セッションを残す。
        const first = engine.active;
        engine.unreadable = true;
        closeSetup();
        expect(await screen.findByText(/元に戻せなかったものがあります/)).toHaveTextContent('もう一度閉じる');
        expect(engine.active).toEqual(first);
        expect(engine.session).not.toBeNull();
        engine.unreadable = false;
        closeSetup();
        await waitFor(() => expect(onClose).toHaveBeenCalledOnce());
        expect(engine.active).toMatchObject({ input: 'USB マイク', output: 'Speakers' });
    });
    it('最初の停止が一部だけ成功しても、戻すための記録は残り、閉じると元の音声を戻せる', async () => {
        givenEngine(true);
        const { onClose } = await toCheck();
        engine.partialStop = true;
        fireEvent.click(await screen.findByRole('button', { name: CONSENT }));
        expect(await screen.findByRole('alert')).toHaveTextContent(message('ja', 'wizard.musicStartFailed'));
        expect(engine.session).not.toBeNull();
        expect(engine.running).toBe(false);
        closeSetup();
        await waitFor(() => expect(onClose).toHaveBeenCalledOnce());
        expect(engine.running).toBe(true);
        expect(engine.active).toMatchObject({ input: 'USB マイク', output: 'Speakers' });
        expectOriginalSaved();
    });
    it('前の音声の障害・前のエンジンの喪失が、新しい確認の開始の応答を待つあいだに届いても、新しい確認は止まらない', async () => {
        engine.beforeResponse = generation => {
            act(() => emit('audio-stream-failed', { stream_generation: '1:0', message: 'previous' }));
            act(() => emit('audio-stream-error', 'previous'));
            act(() => emit('audio-engine-lost', { engine_generation: 0 }));
            stream(generation, 0.2);
        };
        await toRunningCheck();
        expect(await screen.findByText('音が届きました')).toBeInTheDocument();
        expect(screen.queryByText(ENDED())).not.toBeInTheDocument();
    });
    it('応答を待つあいだに、自分の番号のストリームの障害が届いたときは、止まったことになる', async () => {
        engine.beforeResponse = generation => { act(() => emit('audio-stream-failed', { stream_generation: generation, message: 'lost' })); };
        await toCheck();
        expect(await screen.findByText(ENDED())).toBeInTheDocument();
    });
    it('子プロセスを作り直したあと、前のエンジンの確認の音声は、保存できず、別の音声に触れずに取り消せる', async () => {
        await checkedAndAnswered();
        fake.restartEngine();
        await screen.findByText(ENDED());
        expect(actions().getByRole('button', { name: SAVE })).toBeDisabled();
        engine.running = true;
        engine.startedGeneration = fake.own();
        engine.attempts = 1;
        engine.active = { host: 'WASAPI', input: 'B-input', output: 'B-output' };
        closeSetup();
        await waitFor(() => expect(commandCalls('cancel_music_check')).toHaveLength(1));
        expect(engine.active).toMatchObject({ input: 'B-input' });
        expect(engine.running).toBe(true);
    });
});

describe('4回目のレビューの指摘（#806）', () => {
    const voiceCheckThenMusic = async () => {
        const view = await renderWizard();
        fireEvent.click(screen.getByRole('radio', { name: 'OBSで配信' }));
        await waitFor(() => expect(next()).toBeEnabled());
        fireEvent.click(next());
        await waitFor(() => expect(next()).toBeEnabled());
        fireEvent.click(next());
        await screen.findByRole('heading', { name: '設定と接続の確認' });
        fireEvent.click(await screen.findByRole('button', { name: 'マイクの音を流して確認' }));
        await waitFor(() => expect(commandCalls('start_audio')).toHaveLength(1));
        return view;
    };
    const toMusicListening = async () => {
        fireEvent.click(await screen.findByRole('button', { name: '使い道へ戻る' }));
        fireEvent.click(await screen.findByRole('radio', { name: message('ja', 'wizard.musicGoal') }));
        await screen.findByRole('heading', { name: message('ja', 'wizard.musicInput') });
        await waitFor(() => expect(next()).toBeEnabled());
        fireEvent.click(next());
        await screen.findByRole('heading', { name: message('ja', 'wizard.musicListenHeading') });
        fireEvent.change(screen.getByRole('combobox', { name: message('ja', 'wizard.musicListenLabel') }), { target: { value: 'Headphones' } });
    };
    it('声の確認のあと、別の経路で別の音声が始まっていたら、音楽の確認へ進んでも同意の前にその音声を止めない', async () => {
        await voiceCheckThenMusic();
        await toMusicListening();
        otherAudioStarts();
        const prior = [...engine.ops];
        fireEvent.click(next());
        await waitFor(() => expect(beginCalls()).toHaveLength(1));
        expect(engine.ops).toEqual(prior);
        expect(engine.running).toBe(true);
        expect(await screen.findByRole('button', { name: CONSENT })).toBeVisible();
    });
    it('声の確認の音声がすでに止まり、別の音声が始まっていたら、閉じても止める権限を手放していて、その音声に触れない', async () => {
        const { onClose } = await voiceCheckThenMusic();
        engine.running = false;
        act(() => emit('audio-stopped', { ended_stream_generation: engine.startedGeneration ?? fake.own() }));
        otherAudioStarts();
        const other = engine.active;
        const prior = [...engine.ops];
        closeSetup();
        await waitFor(() => expect(onClose).toHaveBeenCalledOnce());
        expect(engine.ops).toEqual(prior);
        expect(engine.running).toBe(true);
        expect(engine.active).toEqual(other);
    });
    it('入力側の障害（番号つきの audio-stream-failed と、番号のない文字列の通知）が、音が届いたあとに来たら、止まったことになる', async () => {
        await toRunningCheck();
        stream(ownGeneration(), 0.08);
        await screen.findByText('音が届きました');
        engine.failed = true;
        act(() => emit('audio-stream-failed', { stream_generation: ownGeneration(), message: 'input device invalidated' }));
        act(() => emit('audio-stream-error', 'Input Stream Error: device invalidated'));
        expect(await screen.findByText(ENDED())).toBeInTheDocument();
        expect(arrived()).not.toBeInTheDocument();
    });
    it('入力側の障害が、開始の応答より先に届いても、応答のあと止まったことになる', async () => {
        engine.beforeResponse = generation => {
            stream(generation, 0.08);
            act(() => emit('audio-stream-failed', { stream_generation: generation, message: 'input device invalidated' }));
        };
        await toCheck();
        expect(await screen.findByText(ENDED())).toBeInTheDocument();
        expect(arrived()).not.toBeInTheDocument();
    });
    it('確認の音声への停止が拒まれたあとに取り消し直しても、同じ音声を別の音声とは判定せず、元へ戻す', async () => {
        const { onClose } = await toRunningCheck();
        engine.rejectStop = true;
        closeSetup();
        expect(await screen.findByText(/元に戻せなかったものがあります/)).toHaveTextContent('もう一度閉じる');
        expect(engine.running).toBe(true);
        expect(engine.session).not.toBeNull();
        closeSetup();
        await waitFor(() => expect(onClose).toHaveBeenCalledOnce());
        expect(engine.running).toBe(false);
        expect(engine.session).toBeNull();
        expect(vi.mocked(toast.warning)).not.toHaveBeenCalled();
    });
    it('障害のあとに停止できたが障害のフラグが残り、元の音声の再開に失敗しても、次の取り消しで元の音声を再開する', async () => {
        givenEngine(true);
        const { onClose } = await toCheck();
        fireEvent.click(await screen.findByRole('button', { name: CONSENT }));
        await screen.findByRole('meter', { name: '入力レベル' });
        act(() => fake.failStream());
        await screen.findByText(ENDED());
        engine.restoreFails = true;
        closeSetup();
        expect(await screen.findByText(/元に戻せなかったものがあります/)).toBeInTheDocument();
        // 確認の音声は止まり、障害のフラグだけが残っている。
        expect(engine.running).toBe(false);
        expect(engine.failed).toBe(true);
        expect(engine.session).not.toBeNull();
        engine.restoreFails = false;
        closeSetup();
        await waitFor(() => expect(onClose).toHaveBeenCalledOnce());
        expect(engine.running).toBe(true);
        expect(engine.active).toMatchObject({ input: 'USB マイク', output: 'Speakers' });
        expect(vi.mocked(toast.warning)).not.toHaveBeenCalled();
    });
    it('内蔵エフェクトの取り消しの記録が失効していて、保存が失敗したときは、戻せなかった処理設定を画面に示す', async () => {
        engine.noiseOn = true;
        engine.builtinOn = true;
        engine.builtinUndoLost = true;
        await checkedAndAnswered();
        engine.duringProcessing = () => { engine.failed = true; };
        fireEvent.click(actions().getByRole('button', { name: SAVE }));
        const alert = await screen.findByText(/元に戻せなかったものがあります/);
        expect(alert).toHaveTextContent('処理設定（ノイズ低減・内蔵エフェクト）');
        expect(engine.noiseOn).toBe(true);
        expect(engine.builtinOn).toBe(false);
    });
    it('音声を開始できなかった案内は、画面の中だけに出し、通知を重ねない', async () => {
        engine.startFailures = 1;
        await toCheck();
        expect(await screen.findByRole('alert')).toHaveTextContent(message('ja', 'wizard.musicStartFailed'));
        expect(vi.mocked(toast.error)).not.toHaveBeenCalled();
    });
});

import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { invoke } from '@tauri-apps/api/core';
import { SetupWizardModal } from '../SetupWizardModal';
import type { SetupWizardModalProps } from '../wizardModel';
import type { AudioDevice } from '../../../../api/audio';
import type { MeterState } from '@/lib/model/meter';
import { LocaleProvider } from '@/i18n/LocaleProvider';
import { createLocaleStore, type Locale } from '@/i18n/locale';
import { message } from '@/i18n/messages';

vi.mock('sonner', () => ({ toast: { info: vi.fn(), success: vi.fn(), warning: vi.fn(), error: vi.fn() } }));

// 入力メーターの状態だけを差し替える。届いたかの判定は、ホームの #718 と同じ MeterState で行う。
const meter = vi.hoisted(() => {
    let state: MeterState = 'waiting';
    const listeners = new Set<() => void>();
    return {
        get state() { return state; },
        set(next: MeterState) { state = next; listeners.forEach(listener => listener()); },
        subscribe(listener: () => void) { listeners.add(listener); return () => { listeners.delete(listener); }; },
    };
});
vi.mock('../../LevelMeter/MeterContext', async () => {
    const { useSyncExternalStore } = await import('react');
    return {
        useSharedMeter: () => {
            const state = useSyncExternalStore(meter.subscribe, () => meter.state);
            return { levels: [0, 0], peak: [0, 0], clipped: false, state, resetClip: () => {} };
        },
    };
});

const device = (name: string, isInput = false, isDefault = false): AudioDevice => ({
    name, host: 'WASAPI', is_input: isInput, index: 0, channels: 2, is_default: isDefault,
});
let inputs: AudioDevice[];
let outputs: AudioDevice[];
let startFailures: number;
let initialState: unknown;

const SAVE = '設定を保存して開始';
const musicPurpose = { source: { kind: 'device', config: { purpose: 'music' } } };

beforeEach(() => {
    localStorage.clear();
    meter.set('waiting');
    inputs = [device('USB マイク', true, true), device('CABLE Output (VB-Audio Virtual Cable)', true)];
    outputs = [device('CABLE Input (VB-Audio Virtual Cable)'), device('Headphones'), device('Speakers', false, true)];
    startFailures = 0;
    initialState = { is_running: false, config: null };
    vi.mocked(invoke).mockReset();
    vi.mocked(invoke).mockImplementation(async (command) => {
        switch (command) {
            case 'get_audio_devices': return { inputs, outputs };
            case 'begin_display_locale_session': return 1;
            case 'set_display_locale': return true;
            case 'get_audio_state': return initialState;
            case 'auto_gain': return { running: true, streamFailed: false };
            case 'start_audio':
                if (startFailures > 0) { startFailures -= 1; throw new Error('起動失敗'); }
                return { sample_rate: 48000, buffer_size: 512, channels: 2 };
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
    render(<LocaleProvider store={store}><SetupWizardModal isOpen onClose={onClose} onSkip={vi.fn()} onApplyConfig={onApplyConfig} /></LocaleProvider>);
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
        initialState = { is_running: true, config: { host: 'WASAPI', input: 'CABLE Output (VB-Audio Virtual Cable)', output: 'Headphones' } };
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
            act(() => meter.set(state));
            expect(screen.getByRole('status')).toHaveTextContent('音を待っています');
            expect(screen.queryByText('音が届きました')).not.toBeInTheDocument();
            expect(screen.queryByRole('button', { name: '聞こえる' })).not.toBeInTheDocument();
        }
        expect(actions().getByRole('button', { name: SAVE })).toBeDisabled();
    });
    it('音が届くと「音が届きました」に変わり、「聞こえる」で完了へ進める', async () => {
        const { onApplyConfig } = await toCheck();
        await screen.findByRole('meter', { name: '入力レベル' });
        act(() => meter.set('live'));
        expect(screen.getByRole('status')).toHaveTextContent('音が届きました');
        expect(screen.getByText('ヘッドホンで聞こえますか？')).toBeInTheDocument();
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
        act(() => meter.set('live'));
        act(() => meter.set('silent'));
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
        act(() => meter.set('live'));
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
        act(() => meter.set('live'));
        fireEvent.click(screen.getByRole('button', { name: '聞こえる' }));
        fireEvent.click(actions().getByRole('button', { name: '戻る' }));
        await screen.findByRole('heading', { name: '聴く機器を選んでください' });
        expect(stopCalls()).toHaveLength(1);
        expect(screen.getByRole('combobox', { name: '聴く機器' })).toHaveValue('Headphones');
        meter.set('waiting');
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
        initialState = { is_running: true, config: { host: 'WASAPI', input: 'USB マイク', output: 'Speakers' } };
        const { onClose } = await toCheck();
        await screen.findByRole('meter', { name: '入力レベル' });
        fireEvent.click(screen.getByRole('button', { name: 'セットアップを閉じる' }));
        fireEvent.click(within(screen.getByRole('alertdialog', { name: 'セットアップを中断しますか？' })).getByRole('button', { name: '中断する' }));
        await waitFor(() => expect(onClose).toHaveBeenCalledOnce());
        expect(lastStart()).toMatchObject({ input: 'USB マイク', output: 'Speakers' });
    });
    it('音を確かめる途中に戻って閉じても、動いていた音声を元へ戻す', async () => {
        initialState = { is_running: true, config: { host: 'WASAPI', input: 'USB マイク', output: 'Speakers' } };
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

describe('日本語と英語（#806）', () => {
    it('英語でも、手順の名前・案内・状態・問いが同じ流れで出る', async () => {
        await toCheck('en');
        await screen.findByRole('meter', { name: 'Input level' });
        const steps = within(screen.getByRole('navigation', { name: 'Setup progress' })).getAllByRole('listitem').map(item => item.textContent);
        expect(steps).toEqual(['Use (completed)', 'PC audio (completed)', 'Listening device (completed)', '4Check the sound']);
        expect(screen.getByText("Set your player's output to “CABLE Input”, then play some music.")).toBeInTheDocument();
        expect(screen.getByRole('status')).toHaveTextContent('Waiting for sound');
        act(() => meter.set('live'));
        expect(screen.getByRole('status')).toHaveTextContent('Sound is arriving');
        expect(screen.getByText('Can you hear it in your headphones?')).toBeInTheDocument();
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

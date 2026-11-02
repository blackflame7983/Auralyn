import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { obsOutputApi, type ObsOutputStatus } from '@/api/obsOutput';
import { LocaleProvider } from '@/i18n/LocaleProvider';
import { createLocaleStore } from '@/i18n/locale';
import { ObsPcmOutputSettings } from '../ObsPcmOutputSettings';
import { ObsConnectionSettings } from '../ObsConnectionSettings';
import { invoke } from '@tauri-apps/api/core';
import { audioApi } from '@/api/audio';
import { message } from '@/i18n/messages';

vi.mock('@/api/obsOutput', () => ({ obsOutputApi: { request: vi.fn() } }));
vi.mock('@/api/audio', () => ({ audioApi: { stop: vi.fn() } }));
vi.mock('../ObsSafeSetup', () => ({ ObsSafeSetup: () => null }));
vi.mock('../ObsModeRoutingSettings', () => ({ ObsModeRoutingSettings: () => null }));

const initial: ObsOutputStatus = {
    supported: true,
    config: { schemaVersion: 1, enabled: false, endpoint: 'auralyn-example' },
    state: 'disabled', editable: true, error: null, writeFrame: 0,
};
const enabled: ObsOutputStatus = { ...initial, config: { ...initial.config, enabled: true }, state: 'waiting' };

beforeEach(() => {
    vi.resetAllMocks();
    vi.mocked(obsOutputApi.request).mockResolvedValue(initial);
    vi.mocked(audioApi.stop).mockResolvedValue(undefined);
});
afterEach(() => { cleanup(); vi.useRealTimers(); });

it('停止中にだけ送信設定を保存し、OBS接続の確認とは区別する', async () => {
    vi.mocked(obsOutputApi.request).mockResolvedValueOnce(initial).mockResolvedValueOnce(enabled);
    render(<ObsPcmOutputSettings />);
    const toggle = await screen.findByRole('switch', { name: 'OBSへの直接送信を使う' });
    expect(toggle).not.toBeChecked();
    expect(screen.getByRole('textbox', { name: '接続名' })).toHaveAttribute('readonly');
    fireEvent.click(toggle);
    await waitFor(() => expect(toggle).toBeChecked());
    expect(obsOutputApi.request).toHaveBeenLastCalledWith({ schemaVersion: 1, enabled: true, endpoint: 'auralyn-example' });
    expect(screen.getByText('音声の開始を待っています。')).toBeVisible();
    expect(screen.getByText('OBSでの受信は、メーターまたは録画で確認してください。')).toBeVisible();
});

it('送信中もOBS到達済みとは表示せず、稼働中の設定変更を無効にする', async () => {
    vi.mocked(obsOutputApi.request).mockResolvedValue({ ...enabled, state: 'sending', editable: false });
    render(<ObsPcmOutputSettings />);
    const toggle = await screen.findByRole('switch', { name: 'OBSへの直接送信を使う' });
    expect(toggle).toBeDisabled();
    expect(toggle).toHaveAccessibleDescription('音声を停止してから変更してください。');
    expect(screen.getByRole('status')).toHaveTextContent('本体から送信中です。');
    expect(screen.getByText('OBSでの受信は、メーターまたは録画で確認してください。')).toBeVisible();
    expect(screen.queryByText('OBSへ接続済み')).not.toBeInTheDocument();
});

it.each(['ja', 'en'] as const)('停止を明示確認し、キャンセルでは止めずに設定を保つ（%s）', async locale => {
    const running: ObsOutputStatus = { ...enabled, state: 'sending', editable: false };
    vi.mocked(obsOutputApi.request).mockResolvedValueOnce(running).mockResolvedValueOnce(enabled);
    let finish!: () => void;
    vi.mocked(audioApi.stop).mockImplementation(() => new Promise<void>(resolve => { finish = resolve; }));
    const store = createLocaleStore(() => locale, () => true);
    render(<LocaleProvider store={store}><ObsPcmOutputSettings /></LocaleProvider>);
    const stop = await screen.findByRole('button', { name: message(locale, 'obsOutput.stopForSettings') });
    fireEvent.click(stop);
    let dialog = screen.getByRole('dialog');
    expect(within(dialog).getByText(message(locale, 'obsOutput.stopWarning'))).toBeVisible();
    expect(audioApi.stop).not.toHaveBeenCalled();
    fireEvent.click(within(dialog).getByRole('button', { name: message(locale, 'commonDialog.cancel') }));
    expect(audioApi.stop).not.toHaveBeenCalled();
    expect(screen.getByRole('switch', { name: message(locale, 'obsOutput.toggle') })).toBeDisabled();
    fireEvent.click(stop);
    dialog = screen.getByRole('dialog');
    fireEvent.click(within(dialog).getByRole('button', { name: message(locale, 'obsOutput.stopForSettings') }));
    expect(audioApi.stop).toHaveBeenCalledOnce();
    expect(stop).toBeDisabled();
    expect(obsOutputApi.request).toHaveBeenCalledTimes(1);
    await act(async () => finish());
    const toggle = screen.getByRole('switch', { name: message(locale, 'obsOutput.toggle') });
    await waitFor(() => expect(toggle).toBeEnabled());
    expect(toggle).toBeChecked();
    expect(screen.getByRole('textbox', { name: message(locale, 'obsOutput.endpoint') })).toHaveValue('auralyn-example');
    expect(obsOutputApi.request).toHaveBeenLastCalledWith();
    expect(obsOutputApi.request).toHaveBeenCalledTimes(2);
    await waitFor(() => expect(toggle).toHaveFocus());
});

it('停止失敗時は設定を維持し、もう一度確認して再試行できる', async () => {
    const running: ObsOutputStatus = { ...enabled, state: 'sending', editable: false };
    vi.mocked(obsOutputApi.request).mockResolvedValueOnce(running).mockResolvedValueOnce(enabled);
    vi.mocked(audioApi.stop).mockRejectedValueOnce(new Error('private stop error')).mockResolvedValueOnce(undefined);
    render(<ObsPcmOutputSettings />);
    const stop = await screen.findByRole('button', { name: '音声を停止して設定する' });
    fireEvent.click(stop);
    fireEvent.click(within(screen.getByRole('dialog')).getByRole('button', { name: '音声を停止して設定する' }));
    expect(await screen.findByText('音声を停止できませんでした。状態を確認して、もう一度お試しください。')).toBeVisible();
    expect(screen.queryByText('private stop error')).not.toBeInTheDocument();
    expect(screen.getByRole('switch', { name: 'OBSへの直接送信を使う' })).toBeChecked();
    expect(screen.getByRole('switch', { name: 'OBSへの直接送信を使う' })).toBeDisabled();
    await waitFor(() => expect(stop).toHaveFocus());
    fireEvent.click(stop);
    expect(audioApi.stop).toHaveBeenCalledTimes(1);
    fireEvent.click(within(screen.getByRole('dialog')).getByRole('button', { name: '音声を停止して設定する' }));
    await waitFor(() => expect(screen.getByRole('switch', { name: 'OBSへの直接送信を使う' })).toBeEnabled());
    expect(audioApi.stop).toHaveBeenCalledTimes(2);
});

it('停止後の状態取得に失敗した場合は、再取得まで停止済みと推測しない', async () => {
    const running: ObsOutputStatus = { ...enabled, state: 'sending', editable: false };
    vi.mocked(obsOutputApi.request).mockResolvedValueOnce(running).mockRejectedValueOnce(new Error('read failed')).mockResolvedValueOnce(enabled);
    render(<ObsPcmOutputSettings />);
    fireEvent.click(await screen.findByRole('button', { name: '音声を停止して設定する' }));
    fireEvent.click(within(screen.getByRole('dialog')).getByRole('button', { name: '音声を停止して設定する' }));
    const retry = await screen.findByRole('button', { name: '送信設定を再取得' });
    expect(screen.getByRole('switch', { name: 'OBSへの直接送信を使う' })).toBeDisabled();
    expect(screen.getByRole('button', { name: '音声を停止して設定する' })).toBeDisabled();
    await waitFor(() => expect(retry).toHaveFocus());
    fireEvent.click(retry);
    await waitFor(() => expect(screen.getByRole('switch', { name: 'OBSへの直接送信を使う' })).toBeEnabled());
    expect(audioApi.stop).toHaveBeenCalledOnce();
});

it('停止前から進行中の古い取得応答が停止後の状態を上書きしない', async () => {
    vi.useFakeTimers();
    const running: ObsOutputStatus = { ...enabled, state: 'sending', editable: false };
    let resolveOld!: (value: ObsOutputStatus) => void;
    vi.mocked(obsOutputApi.request).mockResolvedValueOnce(running)
        .mockImplementationOnce(() => new Promise(resolve => { resolveOld = resolve; }))
        .mockResolvedValueOnce(enabled);
    render(<ObsPcmOutputSettings />);
    await act(async () => {});
    await act(async () => { await vi.advanceTimersByTimeAsync(1000); });
    fireEvent.click(screen.getByRole('button', { name: '音声を停止して設定する' }));
    await act(async () => { fireEvent.click(within(screen.getByRole('dialog')).getByRole('button', { name: '音声を停止して設定する' })); });
    const toggle = screen.getByRole('switch', { name: 'OBSへの直接送信を使う' });
    expect(toggle).toBeEnabled();
    await act(async () => { resolveOld(running); });
    expect(toggle).toBeEnabled();
    expect(toggle).toBeChecked();
});

it('古い取得が返らなくても停止後の取得失敗を再試行できる', async () => {
    vi.useFakeTimers();
    const running: ObsOutputStatus = { ...enabled, state: 'sending', editable: false };
    let resolveOld!: (value: ObsOutputStatus) => void;
    vi.mocked(obsOutputApi.request).mockResolvedValueOnce(running)
        .mockImplementationOnce(() => new Promise(resolve => { resolveOld = resolve; }))
        .mockRejectedValueOnce(new Error('read failed')).mockResolvedValueOnce(enabled);
    render(<ObsPcmOutputSettings />);
    await act(async () => {});
    await act(async () => { await vi.advanceTimersByTimeAsync(1000); });
    fireEvent.click(screen.getByRole('button', { name: '音声を停止して設定する' }));
    await act(async () => { fireEvent.click(within(screen.getByRole('dialog')).getByRole('button', { name: '音声を停止して設定する' })); });
    const retry = screen.getByRole('button', { name: '送信設定を再取得' });
    await act(async () => { fireEvent.click(retry); });
    const toggle = screen.getByRole('switch', { name: 'OBSへの直接送信を使う' });
    expect(toggle).toBeEnabled();
    await act(async () => { resolveOld(running); });
    expect(toggle).toBeEnabled();
    expect(obsOutputApi.request).toHaveBeenCalledTimes(4);
});

it('停止操作中に画面が閉じたら、終了後の再取得や表示更新を行わない', async () => {
    vi.useFakeTimers();
    const running: ObsOutputStatus = { ...enabled, state: 'sending', editable: false };
    vi.mocked(obsOutputApi.request).mockResolvedValue(running);
    let finish!: () => void;
    vi.mocked(audioApi.stop).mockImplementation(() => new Promise<void>(resolve => { finish = resolve; }));
    const view = render(<ObsPcmOutputSettings />);
    await act(async () => {});
    fireEvent.click(screen.getByRole('button', { name: '音声を停止して設定する' }));
    fireEvent.click(within(screen.getByRole('dialog')).getByRole('button', { name: '音声を停止して設定する' }));
    view.unmount();
    await act(async () => { finish(); await vi.advanceTimersByTimeAsync(3000); });
    expect(audioApi.stop).toHaveBeenCalledOnce();
    expect(obsOutputApi.request).toHaveBeenCalledTimes(1);
});

it('保存失敗時は現在の設定を保ち、同じ操作を再試行できる', async () => {
    vi.mocked(obsOutputApi.request).mockResolvedValueOnce(initial).mockRejectedValueOnce(new Error('private backend error')).mockResolvedValueOnce(enabled);
    render(<ObsPcmOutputSettings />);
    const toggle = await screen.findByRole('switch', { name: 'OBSへの直接送信を使う' });
    fireEvent.click(toggle);
    const retry = await screen.findByRole('button', { name: '保存を再試行' });
    expect(toggle).not.toBeChecked();
    expect(screen.queryByText('private backend error')).not.toBeInTheDocument();
    fireEvent.click(retry);
    await waitFor(() => expect(toggle).toBeChecked());
    expect(screen.queryByRole('button', { name: '保存を再試行' })).not.toBeInTheDocument();
});

it('取得失敗は再取得でき、未対応ビルドでは操作欄を出さない', async () => {
    vi.mocked(obsOutputApi.request).mockRejectedValueOnce(new Error('failure')).mockResolvedValueOnce({ ...initial, supported: false, state: 'unsupported' });
    render(<ObsPcmOutputSettings />);
    fireEvent.click(await screen.findByRole('button', { name: '送信設定を再取得' }));
    await waitFor(() => expect(screen.queryByRole('region', { name: 'OBSへ直接送信（試用）' })).not.toBeInTheDocument());
});

it('保存前の古い取得結果は、保存済みの表示を上書きしない', async () => {
    vi.useFakeTimers();
    let resolveOld!: (value: ObsOutputStatus) => void;
    vi.mocked(obsOutputApi.request).mockResolvedValueOnce(initial)
        .mockImplementationOnce(() => new Promise(resolve => { resolveOld = resolve; }))
        .mockResolvedValueOnce(enabled);
    render(<ObsPcmOutputSettings />);
    await act(async () => {});
    const toggle = screen.getByRole('switch', { name: 'OBSへの直接送信を使う' });
    await act(async () => { await vi.advanceTimersByTimeAsync(1000); });
    await act(async () => { fireEvent.click(toggle); });
    expect(toggle).toBeChecked();
    await act(async () => { resolveOld(initial); });
    expect(toggle).toBeChecked();
    expect(screen.getByText('音声の開始を待っています。')).toBeVisible();
});

it('画面を閉じた後は定期取得を行わず、遅れて返る結果を反映しない', async () => {
    vi.useFakeTimers();
    let resolve!: (value: ObsOutputStatus) => void;
    vi.mocked(obsOutputApi.request).mockImplementation(() => new Promise(done => { resolve = done; }));
    const view = render(<ObsPcmOutputSettings />);
    expect(obsOutputApi.request).toHaveBeenCalledTimes(1);
    view.unmount();
    await act(async () => { resolve(initial); await vi.advanceTimersByTimeAsync(3000); });
    expect(obsOutputApi.request).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole('switch')).not.toBeInTheDocument();
});

it('別画面が前面の間は定期取得を止め、再表示時に取得する', async () => {
    vi.useFakeTimers();
    let hidden = true;
    const hiddenProperty = vi.spyOn(document, 'hidden', 'get').mockImplementation(() => hidden);
    try {
        render(<ObsPcmOutputSettings />);
        await act(async () => { await vi.advanceTimersByTimeAsync(3000); });
        expect(obsOutputApi.request).not.toHaveBeenCalled();
        hidden = false;
        await act(async () => { document.dispatchEvent(new Event('visibilitychange')); });
        expect(obsOutputApi.request).toHaveBeenCalledTimes(1);
        expect(screen.getByRole('switch', { name: 'OBSへの直接送信を使う' })).toBeInTheDocument();
        hidden = true;
        await act(async () => { await vi.advanceTimersByTimeAsync(3000); });
        expect(obsOutputApi.request).toHaveBeenCalledTimes(1);
    } finally {
        hiddenProperty.mockRestore();
    }
});

it('既存のOBS接続設定から、WebSocket未接続でも直接送信を設定できる', async () => {
    vi.mocked(invoke).mockResolvedValue(false);
    render(<ObsConnectionSettings showConfirm={vi.fn()} onClose={vi.fn()} />);
    expect(await screen.findByRole('region', { name: 'OBSへ直接送信（試用）' })).toBeVisible();
    expect(await screen.findByRole('switch', { name: 'OBSへの直接送信を使う' })).toBeEnabled();
    expect(invoke).not.toHaveBeenCalledWith('connect_obs', expect.anything());
});

it('表示言語を変えても通信を再開始せず、操作と案内を英語へ切り替える', async () => {
    const store = createLocaleStore(() => 'ja', () => true);
    render(<LocaleProvider store={store}><ObsPcmOutputSettings /></LocaleProvider>);
    await screen.findByRole('switch', { name: 'OBSへの直接送信を使う' });
    const calls = vi.mocked(obsOutputApi.request).mock.calls.length;
    act(() => { store.setLocale('en'); });
    expect(screen.getByRole('switch', { name: 'Use direct OBS output' })).toBeInTheDocument();
    expect(screen.getByText('Installation and connection')).toBeVisible();
    expect(obsOutputApi.request).toHaveBeenCalledTimes(calls);
});

it('クリップボードが使えない場合、接続名を選択して手動コピーできる', async () => {
    render(<ObsPcmOutputSettings />);
    const name = await screen.findByRole('textbox', { name: '接続名' });
    fireEvent.click(screen.getByRole('button', { name: '接続名をコピー' }));
    expect(await screen.findByText('接続名を選択してコピーしてください。')).toBeVisible();
    expect(name).toHaveFocus();
    expect((name as HTMLInputElement).selectionEnd).toBe('auralyn-example'.length);
});

it('接続名をコピーできたことを通知する', async () => {
    const descriptor = Object.getOwnPropertyDescriptor(navigator, 'clipboard');
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText } });
    try {
        render(<ObsPcmOutputSettings />);
        fireEvent.click(await screen.findByRole('button', { name: '接続名をコピー' }));
        expect(await screen.findByText('接続名をコピーしました。')).toBeVisible();
        expect(writeText).toHaveBeenCalledExactlyOnceWith('auralyn-example');
    } finally {
        if (descriptor) Object.defineProperty(navigator, 'clipboard', descriptor);
        else Reflect.deleteProperty(navigator, 'clipboard');
    }
});

import { act, fireEvent, screen, waitFor } from '@testing-library/react';

// 用途から入出力を明示確認する。候補が未選択なら、その手順で止める。
export async function chooseObsRoute() {
    fireEvent.click(await screen.findByRole('radio', { name: 'OBSで配信' }));
    await act(async () => {});
    let next = screen.getByRole('button', { name: /次へ/ });
    if (next.hasAttribute('disabled')) return;
    fireEvent.click(next);
    await act(async () => {});
    next = screen.getByRole('button', { name: /次へ/ });
    if (next.hasAttribute('disabled')) return;
    fireEvent.click(next);
    await screen.findByRole('heading', { name: '設定と接続の確認' });
    const details = screen.queryByText('OBSで確認する');
    if (details) fireEvent.click(details);
}

// 音楽鑑賞の手順3で聴く機器を名前で選び、手順4（音を確かめる）へ進む（#806）。
export async function chooseListeningDevice(name = 'Headphones') {
    const select = await screen.findByRole('combobox', { name: '聴く機器' });
    fireEvent.change(select, { target: { value: name } });
    fireEvent.click(screen.getByRole('button', { name: /次へ/ }));
    await screen.findByRole('heading', { name: '音を確かめる' });
}

// 音が届くのを待たずに、保存して開始へ進める。別の音声が動いているときは、止めて確かめることに同意してから、確認の音声が動くのを待つ。
export async function deferMusicCheck() {
    const later = () => screen.queryByRole('button', { name: 'あとで確かめる' });
    const consent = () => screen.queryByRole('button', { name: '実行中の音声を止めて確かめる' });
    await waitFor(() => { if (!later() && !consent()) throw new Error('確認の音声も、同意の操作も、まだ出ていません'); });
    const stop = consent();
    if (stop) fireEvent.click(stop);
    fireEvent.click(await screen.findByRole('button', { name: 'あとで確かめる' }));
}

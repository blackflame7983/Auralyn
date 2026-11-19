import { act, fireEvent, screen } from '@testing-library/react';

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

// 音が届くのを待たずに、保存して開始へ進める。
export function deferMusicCheck() {
    fireEvent.click(screen.getByRole('button', { name: 'あとで確かめる' }));
}

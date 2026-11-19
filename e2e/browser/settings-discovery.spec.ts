import { test, expect } from './tauriFixture';
import { settleLayoutMotion } from './layoutMotion';
import { message } from '../../src/i18n/messages';

test.use({ liveHome: true, registeredModes: false });

for (const input of ['pointer', 'keyboard'] as const) test(`詳しく調整は選択イベントを移動先にせず、通常の音づくり欄を開く（${input}）`, async ({ page }) => {
    await page.setViewportSize({ width: 960, height: 640 });
    await page.addInitScript(() => {
        localStorage.setItem('vst_host_wizard_done', 'true');
        localStorage.setItem('auralyn_vst_panel_open', 'false');
        localStorage.setItem('vst_host_setup_goal', 'obs');
    });
    await page.goto('/');
    const more = page.getByRole('button', { name: 'その他の操作', exact: true });
    if (input === 'pointer') await more.click(); else await more.press('Enter');
    const adjust = page.getByRole('menuitem', { name: '詳しく調整', exact: true });
    if (input === 'pointer') await adjust.click(); else await adjust.press('Enter');
    const settings = page.locator('[data-settings-page]');
    await expect(settings).toHaveAttribute('data-settings-page', 'sound');
    await expect(settings.getByRole('heading', { name: 'ノイズ低減', exact: true })).toBeInViewport();
    await expect(settings.locator('#singing-settings')).toHaveCount(0);
});

test('未登録の入口から歌・雑談を登録し、ホームの切替と編集へ戻れる', async ({ page }, testInfo) => {
    await page.setViewportSize({ width: 960, height: 640 });
    await page.addInitScript(() => {
        localStorage.setItem('vst_host_wizard_done', 'true');
        localStorage.setItem('auralyn_vst_panel_open', 'false');
        localStorage.setItem('vst_host_setup_goal', 'listening');
        localStorage.setItem('vst_host_audio_config', JSON.stringify({ host: 'WASAPI', input: 'CABLE Output', output: 'スピーカー', sampleRate: 48000, bufferSize: 512 }));
    });
    await page.goto('/');
    const actions = page.getByRole('button', { name: '歌・雑談の設定', exact: true });
    const register = page.getByRole('button', { name: 'モードを登録', exact: true });
    await expect(actions).toBeVisible();
    // 背後のホームは初期化中も存在する。起動完了後の配置を待ってからhoverする。
    await expect(page.getByText(message('ja', 'app.initializing'), { exact: true })).toHaveCount(0);
    await settleLayoutMotion(page);
    await expect(page.getByRole('complementary', { name: '本番中の操作', exact: true }).getByRole('heading', { name: 'マイク', exact: true })).toBeVisible();
    await expect(page.getByRole('button', { name: '大型レベルメーターを開く', exact: true })).toHaveCount(0);
    await page.evaluate(() => {
        const host: Window & { __e2eEmit?: (event: string, payload: unknown) => void; __e2eStreamGeneration?: () => string | null } = window;
        const generation = host.__e2eStreamGeneration?.();
        host.__e2eEmit?.('audio-level', { input: [0.2, 0.16], output: [0.12, 0.1], ...(generation ? { stream_generation: generation } : {}) });
    });
    await page.getByRole('button', { name: '音量を測る', exact: true }).hover();
    await expect(page.getByRole('tooltip')).toContainText('音量を測る');
    await actions.click();
    await register.click();
    const dialog = page.locator('[data-settings-page]');
    await expect(dialog).toHaveAttribute('data-settings-page', 'sound');
    const section = dialog.locator('#live-mode-settings');
    // タブが区分の名前を持つので、見出しの繰り返しは説明の一文に変えた（#542）。
    await expect(dialog.getByRole('tab', { name: 'モードの登録', exact: true })).toHaveAttribute('aria-selected', 'true');
    await expect(dialog.locator('#sound-section-heading')).toHaveText('いま適用している音を、歌と雑談の切り替え先として登録します。');
    await expect(dialog.locator('#sound-section-heading')).toBeFocused();
    const saveSinging = section.getByRole('button', { name: '適用済み設定を歌モードへ登録', exact: true });
    const saveTalk = section.getByRole('button', { name: '適用済み設定を雑談モードへ登録', exact: true });
    await expect(saveSinging).toBeInViewport();
    await expect(saveTalk).toBeInViewport();
    await expect.poll(() => page.evaluate(() => {
        const host: Window & { __e2eModeWrites?: unknown[] } = window;
        return host.__e2eModeWrites?.length ?? 0;
    })).toBe(0);
    await section.getByRole('button', { name: 'モード登録と構成の保存の違い' }).click();
    const help = page.getByRole('dialog', { name: 'モード登録と構成の保存の違い' });
    await expect(help).toContainText('雑談では残響をOFFにします');
    await page.keyboard.press('Escape');
    await expect.poll(() => page.evaluate(() => {
        const host: Window & { __e2eModeWrites?: unknown[] } = window;
        return host.__e2eModeWrites?.length ?? 0;
    })).toBe(0);
    await page.screenshot({ path: testInfo.outputPath('live-registration.png') });
    await saveSinging.click();
    await expect(section.getByText('登録済み', { exact: true })).toHaveCount(1);
    await page.getByRole('navigation', { name: '行き先' }).getByRole('button', { name: 'ホーム', exact: true }).click();
    const modes = page.getByRole('region', { name: '状態の帯', exact: true }).getByRole('radiogroup', { name: 'モード切替', exact: true });
    await expect(modes.getByRole('radio', { name: '歌', exact: true })).toBeEnabled();
    await expect(modes.getByRole('radio', { name: '雑談', exact: true })).toBeDisabled();
    await expect(actions).toBeVisible();
    await expect(page.getByRole('navigation', { name: '行き先' }).getByRole('button', { name: 'ホーム', exact: true })).toBeFocused();
    await actions.click();
    await page.getByRole('button', { name: '歌・雑談の登録を編集', exact: true }).click();
    await expect(saveTalk).toBeInViewport();
    await saveTalk.click();
    await expect(section.getByText('登録済み', { exact: true })).toHaveCount(2);
    await page.getByRole('navigation', { name: '行き先' }).getByRole('button', { name: 'ホーム', exact: true }).click();
    await expect(modes.getByRole('radio', { name: '雑談', exact: true })).toBeEnabled();
    await expect.poll(() => page.evaluate(() => {
        const host: Window & { __e2eModeWrites?: unknown[] } = window;
        return host.__e2eModeWrites?.length ?? 0;
    })).toBe(2);
    await expect(register).toHaveCount(0);
    await actions.click();
    await expect(page.getByRole('button', { name: '歌・雑談の登録を編集', exact: true })).toBeVisible();
    await page.keyboard.press('Escape');
});

test('設定の通常操作を先に置き、アイコンと必要時の説明で意味を確認できる', async ({ page }, testInfo) => {
    await page.setViewportSize({ width: 960, height: 640 });
    await page.addInitScript(() => localStorage.setItem('vst_host_wizard_done', 'true'));
    await page.goto('/');
    await page.getByRole('button', { name: '接続（オーディオの設定）', exact: true }).click();
    const dialog = page.locator('[data-settings-page]');
    const rail = page.getByRole('navigation', { name: '行き先' });
    for (const name of ['ホーム', '音づくり', 'VST', '接続（オーディオの設定）', '設定']) {
        await expect(rail.getByRole('button', { name, exact: true }).locator('svg[aria-hidden=true]')).toHaveCount(1);
    }
    const driver = dialog.getByRole('combobox', { name: '接続方式', exact: true });
    const permissions = dialog.getByText('マイクのアクセス許可を確認する', { exact: true });
    const tuning = dialog.locator('details').filter({ has: page.locator('summary', { hasText: '接続方式・音切れの設定' }) }).first();
    await expect(tuning).not.toHaveAttribute('open', '');
    await tuning.locator('summary').filter({ hasText: '接続方式・音切れの設定' }).click();
    await driver.scrollIntoViewIfNeeded();
    await expect(driver).toBeInViewport();
    await expect(permissions).not.toBeInViewport();
    await rail.getByRole('button', { name: '音づくり', exact: true }).click();
    await expect(dialog.getByRole('heading', { name: '声を整える', exact: true })).toBeInViewport();
    await dialog.getByRole('button', { name: '声を整える機能の処理内容', exact: true }).click();
    const help = page.getByRole('dialog', { name: '声を整える機能の処理内容', exact: true });
    await expect(help).toContainText('低音の整理');
    await page.keyboard.press('Escape');
    await expect(dialog).toBeVisible();
    await page.screenshot({ path: testInfo.outputPath('sound-settings.png') });
});

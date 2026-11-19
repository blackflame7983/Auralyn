import { test, expect } from './tauriFixture';
import { message } from '../../src/i18n/messages';
import { setOutputMuted } from './e2eHooks';

test.use({ liveHome: true, builtinEnabled: true });

for (const theme of ['dark', 'light', 'gaming']) {
    test(`本番操作と正常時の1行表示 ${theme}`, async ({ page }, info) => {
        await page.setViewportSize({ width: 1280, height: 800 });
        await page.addInitScript(theme => {
            localStorage.setItem('vst_host_theme', theme);
            localStorage.setItem('vst_host_wizard_done', 'true');
            localStorage.setItem('vst_host_setup_goal', 'obs');
            localStorage.setItem('auralyn_vst_panel_open', 'false');
            localStorage.setItem('vst_host_audio_config', JSON.stringify({ host: 'WASAPI', input: 'CABLE Output', output: 'スピーカー', inputId: 'mic', outputId: 'headphones', sampleRate: 48000, bufferSize: 512 }));
        }, theme);
        await page.goto('/');
        await setOutputMuted(page, false);
        const prep = page.getByRole('region', { name: message('ja', 'prep.title'), exact: true });
        await expect(prep.getByRole('button', { name: message('ja', 'prep.steps') })).toHaveAttribute('aria-expanded', 'false');
        expect((await prep.boundingBox())?.height ?? Number.POSITIVE_INFINITY).toBeLessThan(55);
        await expect(prep.getByRole('radiogroup', { name: message('ja', 'prep.destinationPrompt'), exact: true })).toHaveCount(0);
        await expect(page.getByRole('button', { name: message('ja', 'header.setupOpen'), exact: true })).toHaveCount(0);
        for (const key of ['header.emergency', 'liveBar.actions'] as const) {
            await expect(page.getByRole('button', { name: message('ja', key), exact: true })).toBeInViewport();
        }
        const modes = page.getByRole('radiogroup', { name: message('ja', 'liveBar.mode'), exact: true });
        for (const key of ['liveBar.singing', 'liveBar.talk'] as const) {
            await expect(modes.getByRole('radio', { name: message('ja', key), exact: true })).toBeInViewport();
        }
        await expect(page.getByRole('button', { name: message('ja', 'home.voiceCheck'), exact: true })).toBeInViewport();
        await page.evaluate(() => {
            const emit = window.__e2eEmit;
            if (!emit) throw new Error('__e2eEmit がありません');
            const send = () => {
                const generation = window.__e2eStreamGeneration?.();
                emit('audio-level', { input: [0.2, 0.15], output: [0.15, 0.1], ...(generation ? { stream_generation: generation } : {}) });
            };
            send();
            window.setInterval(send, 100);
        });
        await expect(page.getByRole('meter', { name: message('ja', 'home.inputLevel'), exact: true })).toHaveAttribute('aria-valuenow', /.+/);
        await page.screenshot({ path: info.outputPath('home.png') });
        await prep.getByRole('button', { name: message('ja', 'prep.steps') }).click();
        await expect(prep.getByRole('region', { name: message('ja', 'flow.diagram') })).toContainText('CABLE Output');
        await expect(prep).toContainText(message('ja', 'flow.receiverCheckHint'));
        await expect(prep).not.toContainText(message('ja', 'flow.receiverUnknown'));
        await page.getByRole('button', { name: message('ja', 'liveBar.actions'), exact: true }).click();
        await page.getByRole('button', { name: message('ja', 'home.singingSetup'), exact: true }).click();
        await expect(page.locator('#mixing-settings')).toHaveAttribute('open', '');
        await expect(page.locator('#mixing-settings > summary')).toBeFocused();
    });
}

test('音楽鑑賞は送り先を変更せず、再生元と聴く機器を示す', async ({ page }, info) => {
    await page.setViewportSize({ width: 1280, height: 800 });
    await page.addInitScript(() => {
        localStorage.setItem('vst_host_wizard_done', 'true');
        localStorage.setItem('vst_host_setup_goal', 'obs');
        localStorage.setItem('auralyn_display_purpose', 'music');
        localStorage.setItem('auralyn_vst_panel_open', 'false');
        localStorage.setItem('vst_host_audio_config', JSON.stringify({ host: 'WASAPI', input: 'CABLE Output', output: 'スピーカー', sampleRate: 48000, bufferSize: 512 }));
    });
    await page.goto('/');
    await page.evaluate(() => {
        const host: Window & { __e2eSetOutputMuted?: (muted: boolean) => void } = window;
        host.__e2eSetOutputMuted?.(false);
    });
    await expect(page.getByRole('button', { name: message('ja', 'prep.steps') })).toHaveAttribute('aria-expanded', 'false');
    await expect(page.locator('main')).not.toContainText('OBS');
    await expect(page.locator('main')).not.toContainText('通話');
    await expect(page.locator('main')).not.toContainText('マイク');
    await expect(page.locator('main')).not.toContainText(message('ja', 'purpose.liveDetails'));
    await expect(page.getByRole('complementary', { name: '本番中の操作', exact: true })).toContainText('CABLE Output');
    await expect(page.getByRole('region', { name: '状態の帯', exact: true })).toContainText('CABLE Output → スピーカー');
    await expect(page.locator('main')).not.toContainText('CABLE Output → スピーカー');
    const prep = page.getByRole('region', { name: message('ja', 'prep.title'), exact: true });
    await prep.getByRole('button', { name: message('ja', 'prep.steps') }).click();
    await expect(prep.getByRole('radiogroup', { name: message('ja', 'prep.destinationPrompt'), exact: true })).toHaveCount(0);
    await expect(prep.getByRole('button', { name: message('ja', 'prep.changeDestinationLabel'), exact: true })).toHaveCount(0);
    await expect(prep.getByRole('region', { name: message('ja', 'flow.diagram') })).toContainText(message('ja', 'music.source'));
    expect(await page.evaluate(() => localStorage.getItem('vst_host_setup_goal'))).toBe('obs');
    await page.screenshot({ path: info.outputPath('music.png') });
});

test('音の流れは共有メーターで描き、動きを減らす設定では静止し、オーロラの切替は出さない', async ({ page }) => {
    await page.addInitScript(() => {
        localStorage.setItem('vst_host_wizard_done', 'true'); localStorage.setItem('vst_host_setup_goal', 'obs');
        localStorage.setItem('auralyn_vst_panel_open', 'false');
    });
    await page.goto('/');
    await page.evaluate(() => {
        const host: Window & { __e2eSetOutputMuted?: (muted: boolean) => void } = window;
        host.__e2eSetOutputMuted?.(false);
    });
    const graph = page.getByRole('img', { name: '加工前と加工後の音量', exact: true });
    const emitLevel = (level: { input: number[]; output: number[] }) => page.evaluate(payload => {
        const host: Window & { __e2eEmit?: (event: string, payload: unknown) => void; __e2eStreamGeneration?: () => string | null } = window;
        const generation = host.__e2eStreamGeneration?.();
        host.__e2eEmit?.('audio-level', generation ? { ...payload, stream_generation: generation } : payload);
    }, level);
    await emitLevel({ input: [0.1, 0.08], output: [0.05, 0.04] });
    await expect(graph).toHaveAttribute('data-flow', 'time');
    await page.emulateMedia({ reducedMotion: 'reduce' });
    // 値は送り直さない。音量が変わらないまま設定だけが変わっても、すぐ静止する。
    await expect(graph).toHaveAttribute('data-flow', 'still');
    await expect(page.locator('.live-aurora')).toHaveCount(0);
    await page.getByRole('button', { name: message('ja', 'rail.connectName'), exact: true }).click();
    await page.getByRole('navigation', { name: message('ja', 'rail.label') }).getByRole('button', { name: message('ja', 'rail.settings'), exact: true }).click();
    const leave = page.getByRole('alertdialog', { name: message('ja', 'settings.leave.title') });
    if (await leave.isVisible()) await leave.getByRole('button', { name: message('ja', 'settings.leave.discard'), exact: true }).click();
    await page.getByRole('tab', { name: message('ja', 'settings.appearance'), exact: true }).click();
    await expect(page.getByRole('switch', { name: /オーロラ/ })).toHaveCount(0);
});

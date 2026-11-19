import type { Locator } from '@playwright/test';
import { expect, test } from './tauriFixture';
import { mustBox } from './mustBox';
import { emitAudioLevel, setOutputMuted } from './e2eHooks';
import { SUBPIXEL, settleLayoutMotion } from './layoutMotion';
import { uiScale } from '../../src/lib/largeWindow';
import { message } from '../../src/i18n/messages';

test.use({ liveHome: true, builtinEnabled: true });

for (const theme of ['light', 'dark', 'gaming']) {
    for (const [width, height] of [[900, 600], [1024, 768], [1200, 1920], [1920, 1080]]) {
        test(`ホームの高さとVST併用 ${theme} ${width}×${height}`, async ({ page }, testInfo) => {
            await page.setViewportSize({ width, height });
            await page.addInitScript(theme => {
                localStorage.setItem('vst_host_theme', theme);
                localStorage.setItem('vst_host_wizard_done', 'true');
                localStorage.setItem('vst_host_setup_goal', 'obs');
                localStorage.setItem('auralyn_vst_panel_open', 'false');
                localStorage.setItem('vst_host_audio_config', JSON.stringify({ host: 'WASAPI', input: 'CABLE Output', output: 'スピーカー', sampleRate: 48000, bufferSize: 512 }));
            }, theme);
            await page.goto('/');
            await setOutputMuted(page, false);
            const live = page.getByRole('region', { name: 'いまの状態', exact: true });
            await expect(live).toBeVisible();
            const input = page.getByRole('meter', { name: 'マイクの入力レベル', exact: true });
            await expect(input).toBeVisible();
            await expect(page.locator('#home-builtin')).toHaveAttribute('data-on', 'true');
            if (height >= 900) expect((await mustBox(input)).height).toBeCloseTo(16 * uiScale(width, height), 1);
            await expect(page.locator('.large-meter-motion')).toHaveCount(0);
            // 合成通知で静止画にもレベルを残す。実音声やドライバーの試験ではない。
            await emitAudioLevel(page, { input: [0.35, 0.3], output: [0.3, 0.25] });
            await page.screenshot({ path: testInfo.outputPath('home.png') });
            await page.locator('#home-vst-open').click();
            const vstPage = page.locator('[data-vst-page]');
            await expect(vstPage).toBeVisible();
            await expect(page.locator('.home-content')).toHaveCount(0);
            const column = page.getByRole('complementary', { name: '本番中の操作', exact: true });
            const peak = column.locator('p', { hasText: /出力のピーク/ });
            await expect(peak).toBeVisible();
            await expect(column.getByRole('meter', { name: '出力', exact: true })).toHaveCount(0);
            await expect(page.locator('main')).not.toHaveAttribute('inert', '');
            await expect.poll(async () => {
                const p = await mustBox(vstPage), m = await mustBox(peak);
                // 出力の数字は右の列にあり、VSTのページとは重ならない。
                return m.x >= p.x + p.width - 1 || p.x >= m.x + m.width - 1;
            }).toBe(true);
            expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);
            await page.screenshot({ path: testInfo.outputPath('vst-page.png') });
        });
    }
}

test('接続のページは見出しへ移り、Escでは閉じず、未保存なら確認してからホームへ戻る', async ({ page }) => {
    await page.addInitScript(() => localStorage.setItem('vst_host_wizard_done', 'true'));
    await page.goto('/');
    const open = page.getByRole('button', { name: '接続（オーディオの設定）', exact: true });
    const surface = page.locator('[data-settings-page]');
    const heading = page.getByRole('heading', { level: 1, name: '接続', exact: true });
    await open.click();
    await expect(surface).toHaveAttribute('data-settings-page', 'connect');
    await expect(heading).toBeFocused();
    await page.keyboard.press('Escape');
    await expect(surface).toHaveAttribute('data-settings-page', 'connect');
    const tuning = surface.locator('details').filter({ has: page.locator('summary', { hasText: '接続方式・音切れの設定' }) }).first();
    await tuning.locator('summary').filter({ hasText: '接続方式・音切れの設定' }).click();
    await tuning.getByRole('radio', { name: /途切れにくく/ }).click();
    const home = page.getByRole('navigation', { name: '行き先' }).getByRole('button', { name: 'ホーム', exact: true });
    const leave = page.getByRole('alertdialog', { name: '保存していない変更があります' });
    await home.click();
    await expect(leave.getByRole('button', { name: 'このページに戻る', exact: true })).toBeFocused();
    await expect(leave).toHaveAccessibleDescription('保存せずに移動すると、このページで変えた内容は捨てられます。');
    await leave.getByRole('button', { name: 'このページに戻る', exact: true }).click();
    await expect(surface).toHaveAttribute('data-settings-page', 'connect');
    await home.click();
    await leave.getByRole('button', { name: '変更を捨てて移動', exact: true }).click();
    await expect(surface).toHaveCount(0);
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await open.click();
    await expect(heading).toBeFocused();
});

test('縦横を切り替えても右の列の出力の数字が残り、横メーターと大型メーターは出さない', async ({ page }) => {
    await page.setViewportSize({ width: 1200, height: 1600 });
    await page.addInitScript(() => {
        localStorage.setItem('vst_host_wizard_done', 'true');
        localStorage.setItem('auralyn_vst_panel_open', 'false');
        localStorage.setItem('vst_host_audio_config', JSON.stringify({ host: 'WASAPI', input: 'CABLE Output', output: 'スピーカー', sampleRate: 48000, bufferSize: 512 }));
    });
    await page.goto('/');
    await expect(page.locator('.large-meter-motion')).toHaveCount(0);
    const column = page.getByRole('complementary', { name: '本番中の操作', exact: true });
    const peak = column.locator('p', { hasText: /出力のピーク/ });
    const input = column.getByRole('meter', { name: 'マイクの入力レベル', exact: true });
    await expect(column.getByRole('meter', { name: '出力', exact: true })).toHaveCount(0);
    for (const size of [{ width: 1200, height: 1600 }, { width: 1920, height: 1080 }, { width: 1200, height: 1600 }]) {
        await page.setViewportSize(size);
        await expect(peak).toBeVisible();
        expect((await mustBox(input)).height).toBeCloseTo(16 * uiScale(size.width, size.height), 1);
    }
});

// 最小窓で日英の操作と音声チェックが収まり、装飾のON/OFFや減光も保持されることを確かめる。
for (const locale of ['ja', 'en']) {
    for (const theme of ['light', 'dark', 'gaming']) {
        test(`いまの状態と音の流れの最小窓 ${locale} ${theme}`, async ({ page }, testInfo) => {
            await page.setViewportSize({ width: 960, height: 640 });
            await page.addInitScript(({ locale, theme }) => {
                localStorage.setItem('vst_host_locale', locale);
                localStorage.setItem('vst_host_theme', theme);
                localStorage.setItem('vst_host_wizard_done', 'true');
                localStorage.setItem('vst_host_setup_goal', 'obs');
                localStorage.setItem('auralyn_vst_panel_open', 'false');
                localStorage.setItem('vst_host_audio_config', JSON.stringify({ host: 'WASAPI', input: 'CABLE Output', output: 'スピーカー', sampleRate: 48000, bufferSize: 512 }));
            }, { locale, theme });
            await page.goto('/');
            await setOutputMuted(page, false);
            const columnName = locale === 'ja' ? '本番中の操作' : 'Live controls';
            const live = page.getByRole('region', { name: locale === 'ja' ? 'いまの状態' : 'Current status', exact: true });
            const column = page.getByRole('complementary', { name: columnName, exact: true });
            await expect(live).toBeVisible();
            await settleLayoutMotion(page);
            const longName = 'Voicemeeter Insert Virtual ASIO (Virtual Audio Interface)';
            const devices = column.locator('p.truncate');
            await expect(devices).toHaveCount(2);
            await devices.evaluateAll((nodes, name) => nodes.forEach(node => { node.textContent = name; node.setAttribute('title', name); }), longName);
            await settleLayoutMotion(page);
            for (const device of await devices.all()) {
                await expect(device).toBeInViewport({ ratio: 1 });
                // 右の列では1行で省略し、全文は title に残す。
                expect(await device.evaluate(el => getComputedStyle(el).textOverflow === 'ellipsis' && el.scrollHeight <= el.clientHeight + 1 && el.getAttribute('title') === el.textContent)).toBe(true);
            }

            await expect(live.getByRole('heading', { name: locale === 'ja' ? 'いまの調整' : 'Custom sound' })).toBeVisible();
            expect(await page.locator('main').evaluate(e => e.scrollWidth <= e.clientWidth)).toBe(true);
            const cards = page.locator('.sound-module-item');
            await expect(cards).toHaveCount(3);
            await expect(page.locator('.sound-module-item h3[aria-expanded]')).toHaveCount(0);
            await expect(page.locator('#home-vst-open')).not.toHaveAttribute('aria-expanded');
            const switches = page.locator('.sound-module-item [role="switch"]');
            await expect(switches).toHaveCount(2);
            for (const control of await switches.all()) {
                await control.scrollIntoViewIfNeeded();
                await expect(control).toBeInViewport({ ratio: 1 });
                expect(await control.evaluate(el => {
                    const r = el.getBoundingClientRect();
                    return !el.closest('[inert]') && Boolean(el.parentElement && !el.parentElement.closest('button'))
                        && el.contains(document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2));
                })).toBe(true);
            }
            const tops = await cards.evaluateAll(nodes => nodes.map(node => node.getBoundingClientRect().top));
            // 高さ640では日英とも3枚を1行に並べる（#700）。英語でも、はみ出さず単語の途中で切れない。2列にするのは高さ800px以上（下の試験、#586）。
            expect(Math.max(...tops) - Math.min(...tops)).toBeLessThanOrEqual(1);
            if (locale === 'en') expect(await cards.evaluateAll(nodes => nodes.some(node => node.scrollWidth - node.clientWidth > 1))).toBe(false);
            const nowHeight = (await mustBox(live)).height;
            const builtin = page.locator('#home-builtin');
            // 高さ 640 は仮の境目 860 より低いので、2段目は残すが隠す。
            await expect(page.locator('#home-noise [data-home-tier="2"]')).toBeHidden();
            await expect(builtin.locator('[data-home-tier="2"]')).toBeHidden();
            await builtin.scrollIntoViewIfNeeded();
            expect((await mustBox(live)).height).toBeCloseTo(nowHeight, 1);
            expect(await column.locator('.meter-visual').first().evaluate(e => e.getBoundingClientRect().height)).toBeCloseTo(16, 1);
            const graph = page.getByRole('img', { name: locale === 'ja' ? '加工前と加工後の音量' : 'Level before and after processing', exact: true });
            await expect(graph).toHaveCount(0);
            await expect(page.locator('.live-aurora')).toHaveCount(0);
            await emitAudioLevel(page, { input: [0.2, 0.16], output: [0.12, 0.1] });
            await expect(graph).toBeVisible();
            await expect(graph).toHaveAttribute('data-flow', 'time');
            await page.emulateMedia({ reducedMotion: 'reduce' });
            await emitAudioLevel(page, { input: [0.2, 0.16], output: [0.12, 0.1] });
            await expect(graph).toHaveAttribute('data-flow', 'still');
            await page.screenshot({ path: testInfo.outputPath('stage.png') });
            await expect(column.getByRole('meter', { name: locale === 'ja' ? '出力' : 'Output', exact: true })).toHaveCount(0);
            await expect(column.locator('p', { hasText: locale === 'ja' ? /出力のピーク/ : /Output peak/ })).toBeVisible();
        });
    }
}

// 高さ800px以上では、英語の音調整は内側520〜650pxで2列にし、単語の途中では切らない（#586）。日本語は3列のまま。
for (const locale of ['ja', 'en'] as const) for (const theme of ['light', 'dark', 'gaming']) {
    test(`音調整のカードは高さ800pxで英語だけ2列にする ${locale} ${theme}`, async ({ page }) => {
        await page.setViewportSize({ width: 960, height: 800 });
        await page.addInitScript(({ locale, theme }) => {
            localStorage.setItem('vst_host_locale', locale);
            localStorage.setItem('vst_host_theme', theme);
            localStorage.setItem('vst_host_wizard_done', 'true');
            localStorage.setItem('vst_host_setup_goal', 'obs');
            localStorage.setItem('auralyn_vst_panel_open', 'false');
            localStorage.setItem('vst_host_audio_config', JSON.stringify({ host: 'WASAPI', input: 'CABLE Output', output: 'スピーカー', sampleRate: 48000, bufferSize: 512 }));
        }, { locale, theme });
        await page.goto('/');
        await setOutputMuted(page, false);
        const cards = page.locator('.sound-module-item');
        await expect(cards).toHaveCount(3);
        await settleLayoutMotion(page);
        const tops = new Set((await cards.evaluateAll(nodes => nodes.map(node => node.getBoundingClientRect().top))).map(top => Math.round(top)));
        expect(tops.size).toBe(locale === 'en' ? 2 : 1);
        expect(await cards.evaluateAll(nodes => nodes.some(node => node.scrollWidth - node.clientWidth > 1))).toBe(false);
    });
}
for (const theme of ['light', 'dark']) test(`音の流れはテーマにかかわらず描き、オーロラの帯は出さない ${theme}`, async ({ page }) => {
    await page.setViewportSize({ width: 1280, height: 800 });
    await page.addInitScript(theme => {
        localStorage.setItem('vst_host_theme', theme);
        localStorage.setItem('vst_host_wizard_done', 'true');
        localStorage.setItem('vst_host_setup_goal', 'obs');
        localStorage.setItem('auralyn_vst_panel_open', 'false');
        localStorage.setItem('vst_host_audio_config', JSON.stringify({ host: 'WASAPI', input: 'CABLE Output', output: 'スピーカー', sampleRate: 48000, bufferSize: 512 }));
    }, theme);
    await page.goto('/');
    await page.evaluate(() => {
        const host = window as Window & {
            __e2eEmit?: (event: string, payload: unknown) => void;
            __e2eStreamGeneration?: () => string | null;
        };
        const generation = host.__e2eStreamGeneration?.();
        host.__e2eEmit?.('audio-level', { input: [0.2, 0.16], output: [0.12, 0.1], ...(generation ? { stream_generation: generation } : {}) });
    });
    const graph = page.getByRole('img', { name: '加工前と加工後の音量', exact: true });
    await expect(graph).toHaveAttribute('data-flow', 'time');
    await expect(page.locator('.live-aurora')).toHaveCount(0);
    expect(await graph.evaluate(el => el.tagName)).toBe('CANVAS');
});

test('1200〜1411pxの音調整は3列で、1280×800の出力先名は縦に積まない', async ({ page }) => {
    await page.addInitScript(() => {
        localStorage.setItem('vst_host_wizard_done', 'true');
        localStorage.setItem('vst_host_setup_goal', 'obs');
        localStorage.setItem('vst_host_audio_config', JSON.stringify({ host: 'WASAPI', input: 'CABLE Output', output: 'スピーカー', sampleRate: 48000, bufferSize: 512 }));
    });
    await page.goto('/');
    const measured: { width: number; columns: number; name: { width: number; height: number; line: number; text: string } }[] = [];
    for (const width of [1200, 1280, 1411]) {
        await page.setViewportSize({ width, height: 800 });
        const row = await page.evaluate(() => {
            const list = document.querySelector('.sound-tool-list') as HTMLElement;
            const names = [...document.querySelectorAll('aside[aria-label="本番中の操作"] p.truncate')] as HTMLElement[];
            const name = names.find(el => (el.textContent ?? '').includes('スピーカー')) ?? names[names.length - 1];
            const box = name.getBoundingClientRect();
            const line = parseFloat(getComputedStyle(name).lineHeight);
            return {
                columns: getComputedStyle(list).gridTemplateColumns.split(' ').filter(Boolean).length,
                name: { width: Math.round(box.width), height: Math.round(box.height), line: Math.round(line), text: name.textContent ?? '' },
            };
        });
        measured.push({ width, ...row });
        expect(row.columns, `${width}px`).toBe(3);
        expect(row.name.height, row.name.text).toBeLessThanOrEqual(row.name.line + 2);
        expect(row.name.width).toBeGreaterThan(row.name.line * 2);
    }
    console.log(JSON.stringify(measured));
});

// 高さ700px以下では、診断への入口を最初の表示に入れるため目安を隠す（#700）。幅900pxの狭いカードで見せる高さは 768px。
test('幅900px・高さ768px で整え具合の目安が語の途中で折り返さない', async ({ page }) => {
    await page.setViewportSize({ width: 900, height: 768 });
    await page.addInitScript(() => {
        localStorage.setItem('vst_host_locale', 'ja');
        localStorage.setItem('vst_host_wizard_done', 'true');
        localStorage.setItem('vst_host_setup_goal', 'obs');
        localStorage.setItem('auralyn_vst_panel_open', 'false');
        localStorage.setItem('vst_host_audio_config', JSON.stringify({ host: 'WASAPI', input: 'CABLE Output', output: 'スピーカー', sampleRate: 48000, bufferSize: 512 }));
    });
    await page.goto('/');
    const caption = page.locator('#home-builtin figcaption');
    await caption.scrollIntoViewIfNeeded();
    await expect(caption).toHaveText('整え具合の目安');
    expect(await caption.evaluate(element => getComputedStyle(element).wordBreak)).toBe('keep-all');
    const lines = await caption.evaluate(element => {
        const text = element.firstChild;
        if (!text || text.nodeType !== Node.TEXT_NODE) return -1;
        const value = text.textContent ?? '';
        const range = document.createRange();
        const tops = new Set<number>();
        for (let index = 0; index < value.length; index += 1) {
            range.setStart(text, index);
            range.setEnd(text, index + 1);
            tops.add(Math.round(range.getBoundingClientRect().top));
        }
        return tops.size;
    });
    expect(lines).toBe(1);
});

test('高さ700px以下では整え具合の目安を隠し、スライダーで値を読める（#700）', async ({ page }) => {
    await page.setViewportSize({ width: 900, height: 600 });
    await page.addInitScript(() => {
        localStorage.setItem('vst_host_locale', 'ja');
        localStorage.setItem('vst_host_wizard_done', 'true');
        localStorage.setItem('vst_host_setup_goal', 'obs');
        localStorage.setItem('auralyn_vst_panel_open', 'false');
        localStorage.setItem('vst_host_audio_config', JSON.stringify({ host: 'WASAPI', input: 'CABLE Output', output: 'スピーカー', sampleRate: 48000, bufferSize: 512 }));
    });
    await page.goto('/');
    await expect(page.locator('#home-builtin')).toBeVisible();
    await expect(page.locator('#home-builtin figcaption')).toBeHidden();
    await expect(page.locator('#home-builtin').getByRole('slider', { name: '声の整え具合' })).toBeVisible();
});

// 英語の長いラベルでも、いまの状態のバーは 12rem より縮めない（#661）。日本語は同じ行のまま。
const nowMeterSizes = [{ width: 900, height: 600 }, { width: 1024, height: 768 }, { width: 1280, height: 800 }];
const boxOf = async (locator: Locator, where: string) => {
    const box = await locator.boundingBox();
    if (!box) throw new Error(`${where} の寸法が取れない`);
    return box;
};
for (const locale of ['ja', 'en'] as const) {
    for (const purpose of ['voice', 'music'] as const) {
        test(`いまの状態のメーターは 192px 以上 ${locale} ${purpose}`, async ({ page }) => {
            await page.addInitScript(({ locale, purpose }) => {
                localStorage.setItem('vst_host_locale', locale);
                localStorage.setItem('vst_host_wizard_done', 'true');
                localStorage.setItem('vst_host_setup_goal', purpose === 'music' ? 'listening' : 'obs');
                localStorage.setItem('auralyn_display_purpose', purpose === 'music' ? 'music' : 'voice');
                localStorage.setItem('auralyn_vst_panel_open', 'false');
                localStorage.setItem('vst_host_audio_config', JSON.stringify({ host: 'WASAPI', input: 'CABLE Output', output: 'スピーカー', sampleRate: 48000, bufferSize: 512 }));
            }, { locale, purpose });
            await page.setViewportSize(nowMeterSizes[0]);
            await page.goto('/');
            const now = page.getByRole('region', { name: message(locale, 'home.now'), exact: true });
            const meter = now.getByRole('meter', { name: message(locale, purpose === 'music' ? 'home.listenLevel' : 'home.sendLevel'), exact: true });
            await expect(meter).toBeVisible();
            for (const size of nowMeterSizes) {
                await page.setViewportSize(size);
                await settleLayoutMotion(page);
                const where = `${size.width}×${size.height}`;
                const box = await boxOf(meter, where);
                expect(box.width, where).toBeGreaterThanOrEqual(192 - SUBPIXEL);
                const card = await boxOf(now, where);
                expect(box.x + box.width, where).toBeLessThanOrEqual(card.x + card.width + 1);
                if (locale === 'ja') {
                    const incoming = await boxOf(now.locator('[data-now-incoming]'), where);
                    const meterMid = box.y + box.height / 2;
                    const incomingMid = incoming.y + incoming.height / 2;
                    expect(Math.abs(meterMid - incomingMid), where).toBeLessThanOrEqual(8);
                }
            }
        });
    }
}

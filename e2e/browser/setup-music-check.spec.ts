import type { Page } from '@playwright/test';
import { test, expect } from './tauriFixture';
import { realisticDeviceNames } from '../../src/dev/tauriMock';
import { message, type MessageKey } from '../../src/i18n/messages';

// 音楽鑑賞のセットアップの「音を確かめる」手順（#806）。
// 単体試験は通知を直接流す。ここでは、模擬のエンジンが開始の応答と通知に付ける音声の番号という実際の経路で、
// 自分の音声に届くまで待ち、無音では変わらず、届くと「聞こえますか」を聞いて、答えると保存へ進めることを確かめる。
// 確かめた音声は、保存の時点まで開き直さない（開始は1回だけ）。
for (const locale of ['ja', 'en'] as const) {
    test.use({ devices: 'realistic' });
    const t = (key: MessageKey) => message(locale, key);

    test.describe(`音楽鑑賞のセットアップ（${locale}）`, () => {
        test.beforeEach(async ({ page }) => {
            await page.setViewportSize({ width: 900, height: 600 });
            await page.addInitScript(locale => localStorage.setItem('vst_host_locale', locale), locale);
            await page.goto('/');
            await expect(page.getByText(locale === 'ja' ? '音声エンジンを起動しています…' : 'Starting the audio engine…', { exact: true })).toHaveCount(0);
        });

        const emitLevel = (page: Page, level: number) => page.evaluate(level => {
            const host = window as Window & { __e2eEmitLevel?: (level: number) => void };
            if (!host.__e2eEmitLevel) throw new Error('模擬の __e2eEmitLevel がありません');
            const emit = host.__e2eEmitLevel;
            return window.setInterval(() => emit(level), 50);
        }, level);
        const startCount = (page: Page) => page.evaluate(() => (window as Window & { __e2eStarts?: unknown[] }).__e2eStarts?.length ?? 0);

        const toCheck = async (page: Page) => {
            const dialog = page.getByRole('dialog').first();
            await dialog.getByText(t('wizard.musicGoal'), { exact: true }).dblclick({ force: true });
            await expect(dialog.getByRole('heading', { name: t('wizard.musicInput'), exact: true })).toBeVisible();
            await expect(dialog.getByRole('combobox', { name: t('guide.copy.188') }).locator('option:checked')).toHaveText(realisticDeviceNames.musicInput);
            await dialog.getByRole('button', { name: t('common.next') }).click();
            await expect(dialog.getByRole('heading', { name: t('wizard.musicListenHeading'), exact: true })).toBeVisible();
            await expect(dialog.getByRole('radio')).toHaveCount(0);
            await dialog.getByRole('combobox', { name: t('wizard.musicListenLabel') }).selectOption({ label: realisticDeviceNames.musicOutput });
            await dialog.getByRole('button', { name: t('common.next') }).click();
            await expect(dialog.getByRole('heading', { name: t('wizard.musicCheck'), exact: true })).toBeVisible();
            return dialog;
        };

        test('自分の音声に音が届くまで待ち、無音では変わらず、届くと聞こえるかを聞いて、答えると保存へ進める', async ({ page }) => {
            const dialog = await toCheck(page);
            const save = dialog.getByRole('button', { name: t('wizard.saveStart') });
            const waiting = dialog.getByText(t('wizard.musicWaiting'), { exact: true });
            await expect(waiting).toBeVisible();
            await expect(dialog.getByRole('button', { name: t('wizard.musicHeard'), exact: true })).toHaveCount(0);
            await expect(save).toBeDisabled();
            expect(await startCount(page)).toBe(1);

            const silent = await emitLevel(page, 0);
            await page.waitForTimeout(500);
            await expect(waiting).toBeVisible();
            await page.evaluate(timer => window.clearInterval(timer), silent);

            await emitLevel(page, 0.1);
            await expect(dialog.getByText(t('wizard.musicArrived'), { exact: true })).toBeVisible();
            await expect(dialog.getByText(t('wizard.musicHearQuestion'), { exact: true })).toBeVisible();
            // 狭い窓（900×600）でも、手順4の説明とボタンが窓からはみ出さない。
            const overflowing = await page.evaluate(() => [...document.querySelectorAll('[role=dialog] *')]
                .filter(element => { const box = element.getBoundingClientRect(); return box.width > 0 && box.right > window.innerWidth + 1; }).length);
            expect(overflowing).toBe(0);
            await expect(save).toBeDisabled();
            await dialog.getByRole('button', { name: t('wizard.musicHeard'), exact: true }).click();
            await expect(save).toBeEnabled();
            expect(await startCount(page)).toBe(1);
        });

        test('音が届かなくても「あとで確かめる」で保存へ進める', async ({ page }) => {
            const dialog = await toCheck(page);
            const save = dialog.getByRole('button', { name: t('wizard.saveStart') });
            await expect(save).toBeDisabled();
            await dialog.getByRole('button', { name: t('wizard.musicLater'), exact: true }).click();
            await expect(save).toBeEnabled();
        });
    });
}

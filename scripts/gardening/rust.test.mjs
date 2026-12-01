import { test } from 'node:test';
import assert from 'node:assert/strict';
import { bareIgnores, rustSuppressions, uiModelGpuiDeps } from './rust.mjs';

test('理由のない #[ignore] だけを検出する', () => {
    assert.deepEqual(bareIgnores('#[test]\n#[ignore]\nfn a() {}\n#[ignore = "実機が必要"]\nfn b() {}\n# [ ignore ]\nfn c() {}'), [2, 6]);
});

test('auralyn-ui-model から GPUI への直接・間接の依存を検出する', () => {
    const lock = (...deps) => [
        `[[package]]\nname = "auralyn-ui-model"\nversion = "0.1.0"${deps.length ? `\ndependencies = [\n${deps.map(dep => ` "${dep}",`).join('\n')}\n]` : ''}\n`,
        '[[package]]\nname = "helper"\nversion = "1.0.0"\ndependencies = [\n "gpui-kit 0.11.0",\n]\n',
        '[[package]]\nname = "serde"\nversion = "1.0.0"\n',
        '[[package]]\nname = "multi"\nversion = "1.0.0"\ndependencies = [\n "gpui-pre 0.3.14",\n]\n',
        '[[package]]\nname = "multi"\nversion = "2.0.0"\n',
    ].join('\n');
    assert.deepEqual(uiModelGpuiDeps(lock('multi 1.0.0')), ['gpui-pre']);
    assert.deepEqual(uiModelGpuiDeps(lock()), []);
    assert.deepEqual(uiModelGpuiDeps(lock('serde')), []);
    assert.deepEqual(uiModelGpuiDeps(lock('helper')), ['gpui-kit']);
});

test('通常属性と条件付き・ネストしたallow/expectを検出する', () => {
    for (const source of [
        '#[allow(clippy::disallowed_methods)] fn unsafe_rt() {}',
        '#![expect(clippy::disallowed_types, reason = "legacy")]',
        '#[cfg_attr(not(test), allow(clippy::disallowed_methods))] fn unsafe_rt() {}',
        '#[cfg_attr(windows, cfg_attr(not(test), expect(clippy::disallowed_types)))] fn unsafe_rt() {}',
    ]) assert.equal(rustSuppressions(source).length, 1, source);
    assert.equal(rustSuppressions('#![cfg_attr(not(test), deny(clippy::disallowed_methods))]').length, 0);
});

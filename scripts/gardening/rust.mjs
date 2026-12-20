import fs from 'node:fs';
import path from 'node:path';
import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { digest, reconcile } from './baseline.mjs';

const root = path.resolve(import.meta.dirname, '../..');
export function rustSuppressions(source) {
    return [...source.matchAll(/#\s*!?\[[\s\S]*?\]/g)].filter(match => /\b(?:allow|expect)\s*\(/.test(match[0]));
}
// 理由のない #[ignore] は、なぜ通常の試験から外したかが残らない。
export function bareIgnores(source) {
    return [...source.matchAll(/#\s*\[\s*ignore\s*\]/g)].map(match => source.slice(0, match.index).split('\n').length);
}
// Cargo.lock の依存をたどり、auralyn-ui-model が GPUI に依存していないかを見る。
export function uiModelGpuiDeps(lock) {
    // 同じ名前の複数の版は、依存を合わせて持つ。
    const packages = new Map();
    for (const block of lock.split(/\n(?=\[\[package\]\])/)) {
        const name = block.match(/^name = "([^"]+)"/m)?.[1];
        const deps = [...(block.match(/^dependencies = \[([\s\S]*?)\]/m)?.[1] ?? '').matchAll(/"([^" ]+)/g)].map(match => match[1]);
        packages.set(name, [...(packages.get(name) ?? []), ...deps]);
    }
    const seen = new Set();
    const queue = ['auralyn-ui-model'];
    while (queue.length) {
        const name = queue.pop();
        if (seen.has(name)) continue;
        seen.add(name);
        queue.push(...(packages.get(name) ?? []));
    }
    return [...seen].filter(name => /^gpui/.test(name));
}
export function rustFindings() {
    const files = execFileSync('git', ['ls-files', '--cached', '--others', '--exclude-standard', '-z', 'crates/vst-host/src', 'crates/auralyn-core', 'crates/auralyn-ui-model', 'src-gpui/src'], { cwd: root, encoding: 'utf8' }).split('\0').filter(file => file.endsWith('.rs'));
    const result = [];
    for (const file of [...new Set(files)]) {
        if (!fs.existsSync(path.join(root, file))) continue;
        const source = fs.readFileSync(path.join(root, file), 'utf8').replaceAll('\r\n', '\n');
        const suppressions = rustSuppressions(source);
        if (suppressions.length) result.push({ file, rule: 'rust/suppression', hash: digest(source), count: suppressions.length, line: 1, message: 'Rustの新規allow/expectは承認が必要です。対象の警告を修正し、既存例外は理由を維持してください。' });
    }
    return result;
}

export function checkRust() {
    const baseline = JSON.parse(fs.readFileSync(path.join(root, 'config/gardening-rust-baseline.json'), 'utf8'));
    const errors = reconcile(rustFindings(), baseline.entries);
    const rtGuard = '#![cfg_attr(not(test), deny(clippy::disallowed_methods, clippy::disallowed_types))]';
    for (const file of ['gain_ramp.rs', 'comparison.rs', 'pass_through_test.rs']) {
        if (!fs.readFileSync(path.join(root, 'crates/vst-host/src/audio_engine', file), 'utf8').includes(rtGuard)) errors.push(`${file}: RT用の禁止API/型検査を削除しないでください。`);
    }
    const native = fs.readFileSync(path.join(root, 'crates/vst-host/src/audio_engine/core/native_stream.rs'), 'utf8').replaceAll('\r\n', '\n');
    for (const callback of ['input_samples', 'output_samples']) if (!native.includes(`#[deny(clippy::disallowed_methods, clippy::disallowed_types)]\nfn ${callback}`)) errors.push(`${callback}: RT境界のClippy検査がありません。`);
    if (!fs.readFileSync(path.join(root, 'crates/vst-host/src/lib.rs'), 'utf8').includes('#![deny(clippy::await_holding_lock)]')) errors.push('Rustのawait_holding_lock検査を維持してください。');
    const sources = execFileSync('git', ['ls-files', '--cached', '--others', '--exclude-standard', '-z', 'crates', 'src-gpui'], { cwd: root, encoding: 'utf8' }).split('\0').filter(file => file.endsWith('.rs') && fs.existsSync(path.join(root, file)));
    for (const file of sources) {
        for (const line of bareIgnores(fs.readFileSync(path.join(root, file), 'utf8').replaceAll('\r\n', '\n'))) errors.push(`${file}:${line}: #[ignore = "理由"] の形で、通常の試験から外す理由を書いてください。`);
    }
    const gpui = uiModelGpuiDeps(fs.readFileSync(path.join(root, 'Cargo.lock'), 'utf8').replaceAll('\r\n', '\n'));
    if (gpui.length) errors.push(`auralyn-ui-model が GPUI に依存しています（${gpui.join('、')}）。振る舞いの規則は GPUI に依存させない（AGENTS.md）。`);
    if (errors.length) throw new Error(errors.join('\n'));
    console.log('Rust policy PASS (抑制・RT検査の適用範囲。コンパイルは--rustで実行)');
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
    try { checkRust(); } catch (error) { console.error(error instanceof Error ? error.message : error); process.exitCode = 1; }
}

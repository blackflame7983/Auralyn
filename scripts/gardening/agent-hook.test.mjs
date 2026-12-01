import { test } from 'node:test';
import assert from 'node:assert/strict';
import { decide } from './agent-hook.mjs';

const run = (command, tool = 'Bash') => decide({ tool_name: tool, tool_input: { command } })?.decision ?? null;

test('ローカルの npm ci・ツールチェーン切替・cargo clean・worktree remove を止める', () => {
    for (const command of ['npm ci', 'cd x && npm install', 'npm i', 'rustup default stable', 'cargo clean -p vst-host', 'git worktree remove ../wt']) assert.equal(run(command), 'deny', command);
    for (const command of ['npm run verify -- --changed', 'npm init', 'cargo build', 'git worktree add ../wt', 'grep -n "npm ci" docs', 'echo "then git push"']) assert.equal(run(command), null, command);
});

test('push・タグ・PR 作成・マージ・リリースは確認を挟む', () => {
    for (const command of ['git push -u origin topic', 'git tag v1', 'gh pr create --fill', 'gh pr merge 1 --merge', 'gh release create v1']) assert.equal(run(command), 'ask', command);
    for (const command of ['git status', 'gh pr view 1', 'git commit -F msg.txt']) assert.equal(run(command), null, command);
});

test('PowerShell のエイリアスと同名になりうる関数名を止める', () => {
    assert.equal(run('function R { 1 }', 'PowerShell'), 'deny');
    assert.equal(run('function rd($x) { $x }', 'PowerShell'), 'deny');
    assert.equal(run('function Read-Doc { 1 }', 'PowerShell'), null);
    assert.equal(run('function R { 1 }', 'Bash'), null);
    assert.equal(decide({ tool_name: 'Write', tool_input: { file_path: 'a.md' } }), null);
});

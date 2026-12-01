import { test } from 'node:test';
import assert from 'node:assert/strict';
import { agentDocErrors, policyErrors, policyHash } from './policy.mjs';

test('指示文書のモデル名・撤去済みの道具・旧い置き場所を検出する', () => {
    assert.equal(agentDocErrors('a.md', '実装は Sonnet 5、レビューは GPT-6 に頼む\nTauri の画面\n`.agent/skills` と `codex/` ブランチ').length, 5);
    assert.equal(agentDocErrors('a.md', '`.agents/skills/` と `.claude/skills/ponytail/SKILL.md`。worktree と GPUI').length, 0);
});

test('設定の緩和・削除・検査器の追加を検出する', () => {
    assert.deepEqual(policyErrors({ config: 'same' }, { config: 'same' }), []);
    assert.equal(policyErrors({ config: 'loose' }, { config: 'strict' }).length, 1);
    assert.equal(policyErrors({}, { config: 'strict' }).length, 1);
    assert.equal(policyErrors({ newChecker: 'hash' }, {}).length, 1);
    assert.equal(policyHash('one\r\ntwo'), policyHash('one\ntwo'));
});

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { isChecked, linkErrors, localLinks } from './links.mjs';

const check = (docs, others = []) => linkErrors([...Object.keys(docs), ...others], file => docs[file] ?? '');

test('無いファイル・フォルダーへのリンクを、行番号つきで失敗にする', () => {
    assert.deepEqual(check({ 'docs/a.md': '# 題\n\n[無い](gone.md)と[ある](../README.md)', 'README.md': '' }), ['docs/a.md:3: リンク先がありません: gone.md']);
    for (const link of [
        '![図](img/none.png)', '[深い](<none file.md>)', '[題つき](none.md "説明")', '[見出し](none.md#x)', '[名前]: none.md',
        '<img src="none.png">', '<a class="x" href="none/">', '[`コード`](none.rs)', '[行](a.md:12)', '[ドライブ](C:/a.md)', '[大文字](A.md)', '[外](../../out.md)', '[括弧](none(1).md)',
        '> [名前]: none.md', '- [名前]: none.md', '<img src=none.png>', '[文字][定義なし]',
    ]) assert.equal(check({ 'docs/a.md': link }).length, 1, link);
});

test('あるファイル・フォルダーと、外部 URL・ページ内の見出しは通す', () => {
    const text = [
        '[同じ場所](b.md#題)', '[上](../README.md)', '[フォルダー](archive/)', '[根](/README.md)', '[空白](my%20file.md)', '[括弧](c(1).md)', '[ここ](.)',
        '[外部](https://example.com/none.md)', '[メール](mailto:a@example.com)', '[見出し](#題)', '<a href="https://example.com">', '[^1]: 注の文',
        '[文字][ B  c ]', '> [b C]: b.md', '<img src=b.md>', '配列の a[0][1]', '[注][^1]',
    ].join('\n');
    assert.deepEqual(check({ 'docs/a.md': text, 'docs/b.md': '', 'README.md': '', 'docs/archive/x.md': '' }, ['docs/my file.md', 'docs/c(1).md']), []);
});

test('コードの中は見ず、コードの後のリンクは見る', () => {
    const text = ['```md', '[例](none1.md)', '```', '~~~', '```', '[例](none2.md)', '~~~', '`[例](none3.md)`', '- 項目', '  ```', '  [例](none4.md)', '  ```', '[本物](none5.md)'].join('\r\n');
    assert.deepEqual(localLinks('docs/a.md', text), [{ line: 13, link: 'none5.md', target: 'docs/none5.md' }]);
    assert.deepEqual(localLinks('docs/a.md', '閉じない ` の後の[本物](none.md)').map(({ target }) => target), ['docs/none.md']);
});

test('引用の中で閉じていない囲いは、引用の終わりで閉じる', () => {
    const lines = text => localLinks('docs/a.md', text).map(({ line }) => line);
    assert.deepEqual(lines('> ```\n> [例](none1.md)\n[本物](none2.md)'), [3]);
    assert.deepEqual(lines('> > ~~~\n> > [例](none1.md)\n> [本物](none2.md)'), [3]);
    assert.deepEqual(lines('> ```\n> [例](none1.md)\n> ```\n> [本物](none2.md)'), [4]);
    assert.deepEqual(lines('```\n> ```\n[例](none1.md)\n```\n[本物](none2.md)'), [5]);
});

test('自分たちの文書だけを対象にする', () => {
    for (const file of ['README.md', 'docs/archive/plans/x.md', 'src-gpui/README.md', '.agents/skills/user-docs/SKILL.md', 'user-docs/ja/home.md', '.claude/skills/PROVENANCE.md', '.claude/skills/phase-delegation/SKILL.md']) assert.ok(isChecked(file), file);
    for (const file of ['.claude/skills/x/SKILL.md', 'third_party/cpal/README.md', 'docs/x.json', 'crates/x/README.md']) assert.ok(!isChecked(file), file);
});

// Claude Code のフック（.claude/settings.json）。文書の「しない」を、実行の前後で機械的に止める。
import fs from 'node:fs';
import path from 'node:path';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';

const root = path.resolve(import.meta.dirname, '../..');
// コマンドの先頭か区切り（; & | ( { 改行）の直後だけを見る。引用符の中でも区切りの直後なら止まるので、コミット文は -F でファイルから渡す。
const head = String.raw`(?:^|[;&|({\n])\s*`;
const DENY = [
    [new RegExp(`${head}npm\\s+(?:ci|install|i)\\b`), 'ローカルで npm ci・npm install をしない（node_modules の Ruff と worktree のジャンクションが消える）。docs/GARDENING.md'],
    [new RegExp(`${head}rustup\\s+default\\b`), '既定のツールチェーンを変えない（rust-toolchain.toml が版を選ぶ）。docs/BUILD_GUIDE.md'],
    [new RegExp(`${head}cargo\\s+clean\\b`), 'cargo clean を通常の解決手順にしない。docs/BUILD_GUIDE.md の「ファイルロックと古いバイナリ」'],
    [new RegExp(`${head}git\\s+worktree\\s+remove\\b`), 'git worktree remove は node_modules のジャンクション先まで消すことがある。ジャンクションを rmdir で外してから消す'],
];
const ASK = [
    [new RegExp(`${head}git\\s+(?:push|tag)\\b`), 'push・タグは、差分と検証結果を示して明示の承認を得てから（AGENTS.md の安全境界）'],
    [new RegExp(`${head}gh\\s+(?:pr\\s+(?:create|merge)|release)\\b`), 'PR 作成・マージ・リリースは、差分と検証結果を示して明示の承認を得てから（AGENTS.md の安全境界）'],
];

// PowerShell では同名のエイリアス（R、rd、rm、sc など）が関数より先に動く。Verb-Noun の形だけを許す。
const aliasLikeFunctions = command => [...command.matchAll(/\bfunction\s+(?:global:|script:)?([A-Za-z_]\w*)\s*[({]/gi)].map(match => match[1]).filter(name => !name.includes('-'));

export function decide(event) {
    const tool = event?.tool_name;
    const command = event?.tool_input?.command;
    if ((tool !== 'Bash' && tool !== 'PowerShell') || typeof command !== 'string') return null;
    for (const [pattern, reason] of DENY) if (pattern.test(command)) return { decision: 'deny', reason };
    if (tool === 'PowerShell') {
        const names = aliasLikeFunctions(command);
        if (names.length) return { decision: 'deny', reason: `PowerShell の関数名は Verb-Noun にする（${names.join('、')} はエイリアスに負けることがある）。docs/BUILD_GUIDE.md` };
    }
    for (const [pattern, reason] of ASK) if (pattern.test(command)) return { decision: 'ask', reason };
    return null;
}

export function controlCharErrors(event) {
    const file = event?.tool_input?.file_path;
    if (typeof file !== 'string') return [];
    const relative = path.relative(root, path.resolve(file));
    if (!relative || relative.startsWith('..') || path.isAbsolute(relative)) return [];
    const { runControlCharsCheck } = createRequire(import.meta.url)('../check-control-chars.cjs');
    try { runControlCharsCheck([relative.split(path.sep).join('/')], root); return []; }
    catch (error) { return Array.isArray(error?.errors) ? error.errors : [String(error)]; }
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
    const event = JSON.parse(fs.readFileSync(0, 'utf8') || '{}');
    if (process.argv[2] === 'post') {
        const errors = controlCharErrors(event);
        if (errors.length) { console.error(errors.join('\n')); process.exitCode = 2; }
    } else {
        const result = decide(event);
        if (result) console.log(JSON.stringify({ hookSpecificOutput: { hookEventName: 'PreToolUse', permissionDecision: result.decision, permissionDecisionReason: result.reason } }));
    }
}

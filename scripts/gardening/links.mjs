import fs from 'node:fs';
import path from 'node:path';
import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

// 自分たちで書く文書だけを見る。外から写した `.claude/skills/`・`third_party/` は対象外（理由は docs/GARDENING.md）。
export const isChecked = file => file.endsWith('.md')
    && (!file.includes('/') || file === 'src-gpui/README.md' || /^(?:docs|\.agents|user-docs)\//.test(file));

/** コードブロックとコードの中を、行と桁を保ったまま空白にする。閉じていない囲いは末尾までコードとして扱う。 */
export function withoutCode(text) {
    let fence = null;
    const lines = text.split(/\r?\n/).map(line => {
        const mark = line.match(/^(?:\s|>|[-*+]\s|\d+[.)]\s)*(`{3,}|~{3,})(.*)$/);
        if (fence) {
            if (mark && mark[1][0] === fence[0] && mark[1].length >= fence.length && !mark[2].trim()) fence = null;
            return '';
        }
        if (mark && !(mark[1][0] === '`' && mark[2].includes('`'))) {
            fence = mark[1];
            return '';
        }
        return line;
    });
    return lines.join('\n').replace(/(?<!`)(`+)(?!`)((?:(?!\n[ \t]*\n)[\s\S])*?[^`])\1(?!`)/g, code => code.replace(/[^\n]/g, ' '));
}

const LINKS = [
    /\]\(\s*(?:<([^>\n]*)>|((?:[^\s()\\]|\\.|\((?:[^\s()\\]|\\.)*\))+))/g, // [文字](先)・![画像](先)
    /^ {0,3}\[(?!\^)[^\]\n]+\]:\s*(?:<([^>\n]*)>|(\S+))/gm, // [名前]: 先
    /<(?:a|img|source)\b[^>]*?\s(?:href|src|srcset)\s*=\s*["']([^"']*)["']/gi,
];

/** リポジトリの中を指すリンクを、行番号とリポジトリからのパスにして返す。外部 URL とページ内の見出しは返さない。 */
export function localLinks(file, text) {
    const body = withoutCode(text);
    return LINKS.flatMap(pattern => [...body.matchAll(pattern)].flatMap(match => {
        const link = match[1] ?? match[2];
        // `a.rs:12` や `C:/x` は URL ではなく、開けないパスとして扱う。
        if (!link || /^(?:[a-z][a-z0-9+-]+:|\/\/|#)/i.test(link)) return [];
        let target = link.split(/[#?]/)[0].replace(/\\(?=[!-/:-@[-`{-~])/g, '');
        try { target = decodeURIComponent(target); } catch { /* `%` をそのまま名前に使ったパス */ }
        const joined = target.startsWith('/') ? target.slice(1) : path.posix.join(path.posix.dirname(file), target);
        return [{ line: body.slice(0, match.index).split('\n').length, link, target: path.posix.normalize(joined || '.').replace(/\/$/, '') }];
    }));
}

/** `files` は、ある文書とリンク先になれるファイル（リポジトリからのパス）。大文字と小文字も区別する。 */
export function linkErrors(files, read) {
    const known = new Set(['.', ...files]);
    for (const file of files) for (let dir = path.posix.dirname(file); dir !== '.'; dir = path.posix.dirname(dir)) known.add(dir);
    return files.filter(isChecked).flatMap(file => localLinks(file, read(file))
        .filter(({ target }) => !known.has(target))
        .map(({ line, link }) => `${file}:${line}: リンク先がありません: ${link}`));
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
    const root = path.resolve(import.meta.dirname, '../..');
    // Git が無視するファイルは、ほかの人の手元に無いのでリンク先に数えない。
    const files = [...new Set(execFileSync('git', ['ls-files', '--cached', '--others', '--exclude-standard', '-z'], { cwd: root, encoding: 'utf8', maxBuffer: 1 << 28 }).split('\0'))]
        .filter(file => file && fs.existsSync(path.join(root, file)));
    const errors = linkErrors(files, file => fs.readFileSync(path.join(root, file), 'utf8'));
    if (errors.length) {
        console.error(`${errors.join('\n')}\n文書のリンク切れ: ${errors.length}件。移り先へ直すか、無ければリンクをやめて文字だけにしてください。`);
        process.exitCode = 1;
    } else console.log(`Links PASS (${files.filter(isChecked).length}文書)`);
}

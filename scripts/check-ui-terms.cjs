const fs = require('fs');
const path = require('path');

const ROOT = path.resolve(__dirname, '..');

// かぎかっこ（「」『』）と空白だけを、同じ語句のあいだに挟める。
const JA_BRACKETS = new Set(['「', '」', '『', '』']);

function isJaSeparator(char) {
  return JA_BRACKETS.has(char) || /\s/u.test(char);
}

function readMessages(texts) {
  const messages = { ja: {}, en: {} };
  const errors = [];
  for (const locale of ['ja', 'en']) {
    let parsed;
    try {
      parsed = JSON.parse(texts[locale]);
    } catch (error) {
      errors.push(`読めない文言: ${locale}: ${error instanceof Error ? error.message : String(error)}`);
      continue;
    }
    if (parsed === null || typeof parsed !== 'object' || Array.isArray(parsed)) {
      errors.push(`読めない文言: ${locale} がキーと文字列の表ではありません`);
      continue;
    }
    for (const [key, value] of Object.entries(parsed)) {
      if (typeof value === 'string') messages[locale][key] = value;
      else errors.push(`読めない文言: ${locale} ${key} が文字列ではありません`);
    }
  }
  return { messages, errors };
}

function glossaryUseNames(design) {
  const parts = design.split(/^## 4\. 用語集\s*$/m);
  if (parts.length < 2) return { uses: [], errors: ['用語集: 4章が見つかりません'] };
  const section = parts[1].split(/^## /m)[0];
  const uses = [];
  let sawTable = false;
  for (const line of section.split(/\r?\n/)) {
    if (!line.startsWith('|')) continue;
    sawTable = true;
    if (/^\|\s*:?-+/.test(line)) continue;
    const cells = line.replace(/^\|/, '').replace(/\|\s*$/, '').split('|').map(cell => cell.trim());
    if (cells[0] === '概念') continue;
    if (!cells[1]) return { uses, errors: [`用語集: 使う語が空の行があります: ${line.trim()}`] };
    uses.push(cells[1]);
  }
  if (!sawTable) return { uses, errors: ['用語集: 4章の表が見つかりません'] };
  return { uses, errors: [] };
}

function validateTermsConfig(config) {
  if (!config || typeof config !== 'object' || Array.isArray(config)) {
    return ['用語定義: オブジェクトではありません'];
  }
  if (!Array.isArray(config.terms)) return ['用語定義: terms が配列ではありません'];
  if (!Array.isArray(config.allow)) return ['用語定義: allow が配列ではありません'];
  const errors = [];
  config.terms.forEach((term, index) => {
    if (!term || typeof term.use !== 'string' || term.use.trim() === '') {
      errors.push(`用語定義: terms[${index}].use が空です`);
    }
    if (!Array.isArray(term.avoid) || term.avoid.some(item => typeof item !== 'string' || item.trim() === '')) {
      errors.push(`用語定義: terms[${index}].avoid が空でない文字列の配列ではありません`);
    }
    if (!term || (term.locale !== 'ja' && term.locale !== 'en')) {
      errors.push(`用語定義: terms[${index}].locale が ja または en ではありません`);
    }
    if (term && term.ref !== undefined && typeof term.ref !== 'string') {
      errors.push(`用語定義: terms[${index}].ref が文字列ではありません`);
    }
  });
  config.allow.forEach((item, index) => {
    if (!item
      || typeof item.key !== 'string' || item.key.trim() === ''
      || typeof item.term !== 'string' || item.term.trim() === ''
      || typeof item.reason !== 'string' || item.reason.trim() === '') {
      errors.push(`用語定義: allow[${index}] には key、term、reason が必要です`);
    }
  });
  if (config.distinct !== undefined) {
    if (!Array.isArray(config.distinct)) return [...errors, '用語定義: distinct が配列ではありません'];
    config.distinct.forEach((pair, index) => {
      if (!pair || (pair.locale !== 'ja' && pair.locale !== 'en')
        || !Array.isArray(pair.keys) || pair.keys.length < 2
        || pair.keys.some(key => typeof key !== 'string' || key.trim() === '')) {
        errors.push(`用語定義: distinct[${index}] には locale と、2つ以上の key が必要です`);
      }
      if (pair && pair.reason !== undefined && typeof pair.reason !== 'string') {
        errors.push(`用語定義: distinct[${index}].reason が文字列ではありません`);
      }
    });
  }
  return errors;
}

function isAllowed(allow, key, term) {
  return allow.some(item => item.key === key && item.term === term);
}

function sourceSuffix(ref) {
  return ref ? `、出どころ: ${ref}` : '';
}

function findAvoidViolations(messages, terms, allow) {
  const errors = [];
  for (const term of terms) {
    const values = messages[term.locale] || {};
    for (const banned of term.avoid) {
      for (const [key, value] of Object.entries(values)) {
        if (typeof value !== 'string' || !value.includes(banned)) continue;
        if (isAllowed(allow, key, banned)) continue;
        errors.push(`使わない語: ${term.locale} ${key} に「${banned}」（使う語: 「${term.use}」${sourceSuffix(term.ref)}）`);
      }
    }
  }
  return errors;
}

function findJaRepeats(text) {
  const chars = Array.from(text);
  const found = [];
  for (let start = 0; start < chars.length; start += 1) {
    let longest = 0;
    for (let length = 3; start + length < chars.length; length += 1) {
      if (!isJaSeparator(chars[start + length])) continue;
      let next = start + length;
      while (next < chars.length && isJaSeparator(chars[next])) next += 1;
      if (next + length > chars.length) continue;
      let same = true;
      for (let offset = 0; offset < length; offset += 1) {
        if (chars[start + offset] !== chars[next + offset]) {
          same = false;
          break;
        }
      }
      if (same) longest = length;
    }
    if (longest > 0) found.push(chars.slice(start, start + longest).join(''));
  }
  const maximal = found.filter(phrase => !found.some(other => other.length > phrase.length && other.includes(phrase)));
  return [...new Set(maximal)];
}

function findEnRepeats(text) {
  const words = [];
  const pattern = /[A-Za-z]+(?:['’-][A-Za-z]+)*/g;
  let match = pattern.exec(text);
  while (match) {
    words.push({ word: match[0], index: match.index, end: match.index + match[0].length });
    match = pattern.exec(text);
  }
  const found = [];
  for (let index = 1; index < words.length; index += 1) {
    const gap = text.slice(words[index - 1].end, words[index].index);
    if (!/^\s+$/u.test(gap)) continue;
    if (words[index - 1].word.toLowerCase() !== words[index].word.toLowerCase()) continue;
    found.push(words[index - 1].word.toLowerCase());
  }
  return [...new Set(found)];
}

function findRepeatViolations(messages, allow) {
  const errors = [];
  for (const [key, value] of Object.entries(messages.ja || {})) {
    if (typeof value !== 'string') continue;
    for (const phrase of findJaRepeats(value)) {
      if (isAllowed(allow, key, phrase)) continue;
      errors.push(`語句の重なり: ja ${key} に「${phrase}」`);
    }
  }
  for (const [key, value] of Object.entries(messages.en || {})) {
    if (typeof value !== 'string') continue;
    for (const word of findEnRepeats(value)) {
      if (isAllowed(allow, key, word)) continue;
      errors.push(`語句の重なり: en ${key} に「${word}」`);
    }
  }
  return errors;
}

function foldLabel(value) {
  return String(value)
    .toLowerCase()
    .replace(/[’']/g, '')
    .replace(/\b(a|an|the|your)\b/g, ' ')
    .replace(/[^a-z0-9\u3040-\u30ff\u4e00-\u9faf]+/g, ' ')
    .replace(/\s+/g, ' ')
    .trim();
}

function findDistinctCollisions(messages, distinct) {
  if (!Array.isArray(distinct)) return [];
  const errors = [];
  distinct.forEach(pair => {
    const values = messages[pair.locale] || {};
    const folded = pair.keys.map(key => ({ key, text: foldLabel(values[key] ?? '') }));
    for (let left = 0; left < folded.length; left += 1) {
      for (let right = left + 1; right < folded.length; right += 1) {
        if (folded[left].text === '' || folded[left].text !== folded[right].text) continue;
        const reason = pair.reason ? `（${pair.reason}）` : '';
        errors.push(`同じ名前: ${pair.locale} ${folded[left].key} と ${folded[right].key} が「${values[folded[left].key]}」と「${values[folded[right].key]}」で重なる${reason}`);
      }
    }
  });
  return errors;
}

function findUseMismatches(terms, uses) {
  const errors = [];
  for (const term of terms) {
    if (typeof term.use !== 'string' || term.use === '') continue;
    if (uses.some(name => name.includes(term.use))) continue;
    errors.push(`用語集に無い使う語: ${term.locale} 「${term.use}」が4章の使う語にありません${sourceSuffix(term.ref)}`);
  }
  return errors;
}

// 数と英字の単位の間には半角空白を入れる（COPY_GUIDELINES「単位と選択欄の表記」）。
// 数は全角の数字・先頭の小数点（.5）・文言の差し込み（{ms}）も含む。間の全角空白と改行しない空白も半角空白ではないので拾う。
// 英字や数の続き（VST3・x64・v1.2）の中の数と、単位名だけの dBFS などは見ない。4桁の数に続く s は年代（1980s）とみなす。
const UNIT_WITHOUT_SPACE = /(?<![A-Za-z0-9０-９_.{])(\.?[0-9０-９]+(?:[.,][0-9０-９]+)*|\{[A-Za-z_][A-Za-z0-9_]*\})([\u00A0\u202F\u3000]?)(ms|sec|s|dBFS|dBTP|dBu|dB|LUFS|LU|kHz|MHz|Hz|px|bits?|fps|[KMG]B)(?![A-Za-z0-9_])/g;

function findUnitsWithoutSpace(text) {
  return [...text.matchAll(UNIT_WITHOUT_SPACE)]
    .filter(([, number, , unit]) => !(unit === 's' && /^\d{4}$/.test(number)))
    // 見えない空白は、どの字かを書いて示す。
    .map(([found]) => found.replace(/[\u00A0\u202F\u3000]/, space => `<U+${space.codePointAt(0).toString(16).toUpperCase().padStart(4, '0')}>`));
}

// 原稿のうち、利用者が読む文だけを残す。コードの塊・コードの書式・リンク先・HTML のコメントは文言ではない。
function proseOf(markdown) {
  return markdown
    .replace(/^(```|~~~)[^\n]*\n[\s\S]*?^\1[^\n]*$/gm, match => match.replace(/[^\n]/g, ''))
    .replace(/<!--[\s\S]*?-->/g, match => match.replace(/[^\n]/g, ''))
    .replace(/`[^`\n]*`/g, '')
    .replace(/\]\([^)\n]*\)/g, ']')
    .replace(/<https?:[^>\n]*>/g, '');
}

function findUnitSpacingViolations(messages, docs) {
  const errors = [];
  for (const locale of ['ja', 'en']) {
    for (const [key, value] of Object.entries(messages[locale] || {})) {
      for (const found of findUnitsWithoutSpace(value)) {
        errors.push(`数と単位の間の空白: ${locale} ${key} に「${found}」（数と英字の単位の間に半角空白を入れる。COPY_GUIDELINES）`);
      }
    }
  }
  for (const [file, text] of Object.entries(docs || {})) {
    proseOf(text).split(/\r?\n/).forEach((line, index) => {
      for (const found of findUnitsWithoutSpace(line)) {
        errors.push(`数と単位の間の空白: ${file}:${index + 1} に「${found}」（数と英字の単位の間に半角空白を入れる。COPY_GUIDELINES）`);
      }
    });
  }
  return errors;
}

function checkUiTerms({ messagesJson, designSource, termsConfig, docs }) {
  const parsed = readMessages(messagesJson);
  const glossary = glossaryUseNames(designSource);
  const configErrors = validateTermsConfig(termsConfig);
  const errors = [...parsed.errors, ...glossary.errors, ...configErrors];
  if (configErrors.length > 0) return errors;
  errors.push(...findUnitSpacingViolations(parsed.messages, docs));
  errors.push(...findAvoidViolations(parsed.messages, termsConfig.terms, termsConfig.allow));
  errors.push(...findRepeatViolations(parsed.messages, termsConfig.allow));
  errors.push(...findDistinctCollisions(parsed.messages, termsConfig.distinct));
  if (glossary.errors.length === 0) {
    errors.push(...findUseMismatches(termsConfig.terms, glossary.uses));
  }
  return errors;
}

const USER_DOCS_DIR = path.join(ROOT, 'user-docs');

// 利用者向けの原稿（user-docs/{ja,en}/*.md）。キーはリポジトリからの相対パス。
function readUserDocs() {
  const docs = {};
  for (const locale of ['ja', 'en']) {
    const dir = path.join(USER_DOCS_DIR, locale);
    for (const name of fs.readdirSync(dir).filter(file => file.endsWith('.md')).sort()) {
      docs[`user-docs/${locale}/${name}`] = fs.readFileSync(path.join(dir, name), 'utf8');
    }
  }
  return docs;
}

const LOCALES_DIR = path.join(ROOT, 'crates', 'auralyn-core', 'locales');

function readMessageFiles() {
  return {
    ja: fs.readFileSync(path.join(LOCALES_DIR, 'ja.json'), 'utf8'),
    en: fs.readFileSync(path.join(LOCALES_DIR, 'en.json'), 'utf8'),
  };
}

function runUiTermsCheck() {
  let termsConfig;
  try {
    termsConfig = JSON.parse(fs.readFileSync(path.join(ROOT, 'config', 'ui-terms.json'), 'utf8'));
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    throw new Error(`用語定義を読めません: ${message}`);
  }
  const messagesJson = readMessageFiles();
  const designSource = fs.readFileSync(path.join(ROOT, 'docs', 'DESIGN.md'), 'utf8');
  const errors = checkUiTerms({ messagesJson, designSource, termsConfig, docs: readUserDocs() });
  if (errors.length > 0) {
    const failure = new Error(`UI用語の検査に失敗しました (${errors.length}件)`);
    failure.errors = errors;
    throw failure;
  }
  return errors;
}

if (require.main === module) {
  try {
    runUiTermsCheck();
    console.log('UI terms: PASS');
  } catch (error) {
    if (error && Array.isArray(error.errors)) {
      for (const line of error.errors) console.error(line);
    }
    console.error(error instanceof Error ? error.message : String(error));
    process.exit(1);
  }
}

module.exports = {
  readMessages,
  readMessageFiles,
  glossaryUseNames,
  validateTermsConfig,
  findAvoidViolations,
  findJaRepeats,
  findEnRepeats,
  findRepeatViolations,
  findUseMismatches,
  foldLabel,
  findDistinctCollisions,
  findUnitsWithoutSpace,
  findUnitSpacingViolations,
  readUserDocs,
  checkUiTerms,
  runUiTermsCheck,
};

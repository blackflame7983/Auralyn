//! 利用者向けの原稿（`user-docs/`）の UI 名を文言カタログと照合する（docs/USER_DOCS.md 4章）。
//! 原稿の引用括弧（日本語は「」、英語は “ ”）は UI 名だけに使い、front matter の `uiLabels` に同じ集合を並べる。
//! `uiLabels` の名前は、その言語の文言カタログのどれかの値と完全に一致させる。
//! 照合を入れたときに一致しなかった名前は `config/user-docs-labels-baseline.json` に固定し、増やさない。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use auralyn_core::i18n::{catalog, Locale};

struct Doc {
    /// リポジトリからの相対パス（`user-docs/ja/home.md`）。
    path: String,
    locale: Locale,
    labels: Vec<String>,
    quoted: BTreeSet<String>,
}

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn quotes(locale: Locale) -> (char, char) {
    match locale {
        Locale::Ja => ('「', '」'),
        Locale::En => ('“', '”'),
    }
}

/// front matter（先頭の `---` で挟んだ行）と本文に分ける。
fn split_front_matter(text: &str) -> (Vec<&str>, String) {
    let mut lines = text.lines();
    if lines.next() != Some("---") {
        return (Vec::new(), text.to_owned());
    }
    let mut front = Vec::new();
    for line in lines.by_ref() {
        if line == "---" {
            return (front, lines.collect::<Vec<_>>().join("\n"));
        }
        front.push(line);
    }
    panic!("front matter の終わりの --- がありません");
}

/// 本文の引用括弧の中身。
fn quoted(body: &str, (open, close): (char, char)) -> BTreeSet<String> {
    body.split(open)
        .skip(1)
        .filter_map(|rest| rest.split_once(close).map(|(inside, _)| inside.to_owned()))
        .collect()
}

fn docs() -> Vec<Doc> {
    let mut docs = Vec::new();
    for (dir, locale) in [("ja", Locale::Ja), ("en", Locale::En)] {
        let mut names: Vec<_> = fs::read_dir(repo().join("user-docs").join(dir))
            .expect("user-docs を読めません")
            .map(|entry| entry.expect("user-docs を読めません").file_name())
            .filter_map(|name| name.into_string().ok())
            .filter(|name| name.ends_with(".md"))
            .collect();
        names.sort();
        for name in names {
            let path = format!("user-docs/{dir}/{name}");
            let text = fs::read_to_string(repo().join(&path)).expect("原稿を読めません");
            let (front, body) = split_front_matter(&text);
            let labels = front
                .iter()
                .find_map(|line| line.strip_prefix("uiLabels:"))
                .map(|list| {
                    serde_json::from_str(list.trim())
                        .unwrap_or_else(|error| panic!("{path} の uiLabels を読めません: {error}"))
                })
                .unwrap_or_default();
            docs.push(Doc {
                quoted: quoted(&body, quotes(locale)),
                path,
                locale,
                labels,
            });
        }
    }
    assert!(!docs.is_empty(), "user-docs に原稿がありません");
    docs
}

#[test]
fn quoted_names_in_user_docs_are_exactly_the_ui_labels() {
    let mut errors = Vec::new();
    for doc in docs() {
        let labels: BTreeSet<String> = doc.labels.iter().cloned().collect();
        if labels.len() != doc.labels.len() {
            errors.push(format!("{}: uiLabels に同じ名前が2回あります", doc.path));
        }
        for name in doc.quoted.difference(&labels) {
            errors.push(format!(
                "{}: 本文で引用した「{name}」が uiLabels にありません（引用括弧は UI 名だけに使う）",
                doc.path
            ));
        }
        for name in labels.difference(&doc.quoted) {
            errors.push(format!(
                "{}: uiLabels の「{name}」を本文で引用していません",
                doc.path
            ));
        }
    }
    assert!(errors.is_empty(), "\n{}", errors.join("\n"));
}

#[test]
fn ui_labels_in_user_docs_are_catalog_values_except_the_baseline() {
    let baseline: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(repo().join("config/user-docs-labels-baseline.json"))
            .expect("台帳を読めません"),
    )
    .expect("台帳の JSON を読めません");
    let mut known: BTreeMap<String, BTreeSet<String>> = baseline["missing"]
        .as_object()
        .expect("台帳の missing が表ではありません")
        .iter()
        .map(|(path, names)| {
            let names = names
                .as_array()
                .expect("台帳の名前が配列ではありません")
                .iter()
                .map(|name| {
                    name.as_str()
                        .expect("台帳の名前が文字列ではありません")
                        .to_owned()
                })
                .collect();
            (path.clone(), names)
        })
        .collect();
    let mut errors = Vec::new();
    for doc in docs() {
        let messages = catalog().messages(doc.locale);
        let values: BTreeSet<&str> = messages
            .keys()
            .filter_map(|key| messages.get(key))
            .collect();
        let missing: BTreeSet<String> = doc
            .labels
            .iter()
            .filter(|name| !values.contains(name.as_str()))
            .cloned()
            .collect();
        let known = known.remove(&doc.path).unwrap_or_default();
        for name in missing.difference(&known) {
            errors.push(format!(
                "{}: uiLabels の「{name}」が文言カタログ（{:?}）のどの値とも一致しません",
                doc.path, doc.locale
            ));
        }
        for name in known.difference(&missing) {
            errors.push(format!(
                "{}: 台帳の「{name}」はもう食い違っていません。config/user-docs-labels-baseline.json から消してください",
                doc.path
            ));
        }
    }
    for path in known.keys() {
        errors.push(format!(
            "台帳の {path} は user-docs にありません。config/user-docs-labels-baseline.json から消してください"
        ));
    }
    assert!(errors.is_empty(), "\n{}", errors.join("\n"));
}

#[test]
fn quoted_takes_each_bracketed_name() {
    assert_eq!(
        quoted(
            "「開始」を押し、“Stop” と「設定」。「閉じない",
            quotes(Locale::Ja)
        ),
        BTreeSet::from(["開始".to_owned(), "設定".to_owned()])
    );
    assert_eq!(
        quoted("Press “Start”, then “Stop”.", quotes(Locale::En)),
        BTreeSet::from(["Start".to_owned(), "Stop".to_owned()])
    );
}

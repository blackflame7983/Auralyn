//! 画面のソースの書き方の決まりを、試験で守る。

use std::fs;
use std::path::{Path, PathBuf};

fn sources(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).expect("src を読めません") {
        let path = entry.expect("src を読めません").path();
        if path.is_dir() {
            sources(&path, found);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            found.push(path);
        }
    }
}

/// `ButtonGroup` の `on_click` は子のボタンを Enter・Space で押しても呼ばれないので、
/// 切り替えは子に処理を付ける `part::segment_when` だけが作る（#1008、decisions.md 2026-11-28）。
#[test]
fn only_part_builds_button_groups() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    sources(&src, &mut files);
    let offenders: Vec<_> = files
        .iter()
        .filter(|path| !path.ends_with("part.rs") && !path.ends_with("source_rules.rs"))
        .filter(|path| fs::read_to_string(path).is_ok_and(|text| text.contains("ButtonGroup")))
        .collect();
    assert!(
        offenders.is_empty(),
        "part::segment_when を使ってください: {offenders:?}"
    );
}

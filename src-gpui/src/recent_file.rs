//! 最近足した VST の場所（新しい順）。追加の候補で先頭に出す。GPUI 版は自分のファイル（`gpui_recent_plugins.json`）に書く。

use std::path::Path;

const FILE: &str = "gpui_recent_plugins.json";

/// 保存した並び。無い・読めないときは空。
pub fn load(config_dir: &Path) -> Vec<String> {
    std::fs::read_to_string(config_dir.join(FILE))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

pub fn save(config_dir: &Path, recent: &[String]) -> std::io::Result<()> {
    let text = serde_json::to_string(recent)?;
    crate::store::write_atomic(&config_dir.join(FILE), text.as_bytes())
}

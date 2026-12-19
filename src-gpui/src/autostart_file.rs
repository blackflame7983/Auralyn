//! 音楽鑑賞で開いたときに音声を自動で始めるかの保存。GPUI 版は自分のファイル（`gpui_autostart.json`）に書く。
//! 無い・読めないときは自動で始めない。

use std::path::Path;

const FILE: &str = "gpui_autostart.json";
const VERSION: u64 = 1;

/// 保存した設定。無い・読めない・版が違うときは `false`。
pub fn load(config_dir: &Path) -> bool {
    std::fs::read_to_string(config_dir.join(FILE))
        .ok()
        .and_then(|text| parse(&text))
        .unwrap_or(false)
}

pub fn save(config_dir: &Path, enabled: bool) -> std::io::Result<()> {
    let text = serde_json::json!({ "version": VERSION, "music": enabled }).to_string();
    crate::store::write_atomic(&config_dir.join(FILE), text.as_bytes())
}

fn parse(text: &str) -> Option<bool> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    if value.get("version")?.as_u64()? != VERSION {
        return None;
    }
    value.get("music")?.as_bool()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    /// 試験ごとの空のフォルダ。
    fn temp(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("auralyn-autostart-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn does_not_auto_start_when_nothing_is_saved() {
        assert!(!load(&temp("missing")));
    }

    #[test]
    fn reads_what_it_writes() {
        let dir = temp("round-trip");
        for enabled in [true, false, true] {
            save(&dir, enabled).unwrap();
            assert_eq!(load(&dir), enabled);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn invalid_files_do_not_auto_start() {
        let dir = temp("invalid");
        std::fs::create_dir_all(&dir).unwrap();
        for text in [
            "{",
            "true",
            r#"{"music":true}"#,
            r#"{"version":2,"music":true}"#,
            r#"{"version":1,"music":"true"}"#,
        ] {
            std::fs::write(dir.join(FILE), text).unwrap();
            assert!(!load(&dir), "{text}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

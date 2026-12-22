//! お気に入りの VST の場所（選んだ順）。追加の候補で先頭に出す。
//! 使い道で分けず、設定のフォルダの直下（`gpui_favorite_plugins.json`）に置く。

use std::path::Path;

use auralyn_ui_model::rack::{same_path, FAVORITES};

const FILE: &str = "gpui_favorite_plugins.json";

/// 大文字・小文字だけが違う重複を除き、[`FAVORITES`] 個までにする。
fn tidy(favorites: &[String]) -> Vec<String> {
    let mut kept: Vec<String> = Vec::new();
    for path in favorites {
        if kept.len() < FAVORITES && !kept.iter().any(|other| same_path(other, path)) {
            kept.push(path.clone());
        }
    }
    kept
}

/// 保存したお気に入り。無い・読めないときは空。
pub fn load(root: &Path) -> Vec<String> {
    std::fs::read_to_string(root.join(FILE))
        .ok()
        .and_then(|text| serde_json::from_str::<Vec<String>>(&text).ok())
        .map(|saved| tidy(&saved))
        .unwrap_or_default()
}

pub fn save(root: &Path, favorites: &[String]) -> std::io::Result<()> {
    let text = serde_json::to_string(&tidy(favorites))?;
    crate::store::write_atomic(&root.join(FILE), text.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> std::path::PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "auralyn-favorite-{}-{stamp}-{name}",
            std::process::id()
        ));
        std::fs::create_dir(&dir).unwrap();
        dir
    }

    #[test]
    fn saved_favorites_come_back_in_order() {
        let dir = temp("order");
        assert!(load(&dir).is_empty());
        let favorites = vec!["C:/VST3/B.vst3".to_owned(), "C:/VST3/A.vst3".to_owned()];
        save(&dir, &favorites).unwrap();
        assert_eq!(load(&dir), favorites);
        std::fs::write(dir.join(FILE), "{").unwrap();
        assert!(load(&dir).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn duplicates_and_extras_are_dropped() {
        let dir = temp("tidy");
        let mut many = vec!["A".to_owned(), "a".to_owned()];
        many.extend((0..FAVORITES + 5).map(|i| format!("p{i}")));
        save(&dir, &many).unwrap();
        let saved = load(&dir);
        assert_eq!(saved.len(), FAVORITES);
        assert_eq!(saved[..2], ["A", "p0"]);
        // 手で書き換えたファイルも、読むときに同じ形にそろえる。
        std::fs::write(dir.join(FILE), r#"["x","X","y"]"#).unwrap();
        assert_eq!(load(&dir), ["x", "y"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

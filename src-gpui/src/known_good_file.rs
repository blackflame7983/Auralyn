//! 用途別の前回正常時スナップショット（`gpui_known_good.json`）の原子的保存と破損退避。
//!
//! - 読取権限エラー・共有違反や退避失敗時は `writable = false` とし、後続の自動保存で既存履歴を上書き消失させない。
//! - 退避先は既存の `.bad` ファイルを削除せず、空いている連番（`.bad`, `.bad.1`, ...）へ移動する。

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use auralyn_core::known_good::{KnownGoodStore, KNOWN_GOOD_VERSION};
use auralyn_ui_model::connect::Purpose;

const FILE: &str = "gpui_known_good.json";

/// 読み込み結果。
pub struct Loaded {
    pub store: KnownGoodStore,
    /// 破損・版違いが見つかって `.bad` へ退避したか。
    pub quarantined: bool,
    /// 既存履歴を安全に読み込めた（または未作成／退避成功した）ため保存してよいか。
    /// 読取エラー・退避失敗時は `false` とし、上書きによる履歴消失を防ぐ。
    pub writable: bool,
}

/// 指定用途の `gpui_known_good.json` を読む。無ければ空ストア（保存可）を返す。
pub fn load(root: &Path, purpose: Purpose) -> Loaded {
    let path = crate::workspace::dir(root, purpose).join(FILE);
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == ErrorKind::NotFound => {
            return Loaded {
                store: KnownGoodStore::default(),
                quarantined: false,
                writable: true,
            };
        }
        Err(err) => {
            log::warn!("gpui_known_good.json を読めないため保存を保留します: {err}");
            return Loaded {
                store: KnownGoodStore::default(),
                quarantined: false,
                writable: false,
            };
        }
    };

    match serde_json::from_slice::<KnownGoodStore>(&bytes) {
        Ok(store) if store.version == KNOWN_GOOD_VERSION => Loaded {
            store,
            quarantined: false,
            writable: true,
        },
        _ => {
            let quarantined = quarantine(&path);
            Loaded {
                store: KnownGoodStore::default(),
                quarantined,
                // 退避できなかった壊れファイルは上書きしない。
                writable: quarantined,
            }
        }
    }
}

/// 指定用途の `gpui_known_good.json` を原子的に保存する。
pub fn save(root: &Path, purpose: Purpose, store: &KnownGoodStore) -> std::io::Result<()> {
    let dir = crate::workspace::dir(root, purpose);
    let text = serde_json::to_string_pretty(store)
        .map_err(|err| std::io::Error::new(ErrorKind::InvalidData, err))?;
    crate::store::write_atomic(&dir.join(FILE), text.as_bytes())
}

/// 既存の `.bad` を消さずに、空いている退避先（`.bad`, `.bad.1`, ...）へ移動する。
fn quarantine(path: &Path) -> bool {
    for suffix in 0u32..100 {
        let candidate = bad_path(path, suffix);
        if candidate.exists() {
            continue;
        }
        if std::fs::rename(path, &candidate).is_ok() {
            return true;
        }
    }
    false
}

fn bad_path(path: &Path, index: u32) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    if index == 0 {
        name.push(".bad");
    } else {
        name.push(format!(".bad.{index}"));
    }
    PathBuf::from(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use auralyn_core::known_good::KnownGoodRecord;
    use auralyn_core::routing::EndpointId;

    fn temp(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("auralyn-known-good-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn rec() -> KnownGoodRecord {
        KnownGoodRecord {
            recorded_at_unix_ms: 42,
            host: "ASIO".to_string(),
            input_id: Some(EndpointId::Asio("Voicemeeter Insert Virtual ASIO".into())),
            input_name: Some("Voicemeeter Insert Virtual ASIO".into()),
            output_id: Some(EndpointId::Asio("Voicemeeter Insert Virtual ASIO".into())),
            output_name: Some("Voicemeeter Insert Virtual ASIO".into()),
            input_pair: Some([7, 8]),
            sample_rate_hz: Some(48_000),
            buffer_size: Some(64),
            default_render_id: None,
            default_render_name: None,
            active_app_name: Some("Amazon Music.exe".into()),
            active_app_endpoint_id: None,
            active_app_endpoint_name: None,
        }
    }

    #[test]
    fn missing_and_round_trip_work_per_workspace() {
        let root = temp("roundtrip");
        let empty = load(&root, Purpose::Music);
        assert!(empty.store.preferred().is_none());
        assert!(!empty.quarantined);
        assert!(empty.writable);

        let mut store = KnownGoodStore::default();
        store.record_verified(rec());
        save(&root, Purpose::Music, &store).unwrap();

        let loaded = load(&root, Purpose::Music);
        assert!(!loaded.quarantined);
        assert!(loaded.writable);
        assert_eq!(loaded.store, store);
        assert!(load(&root, Purpose::Voice).store.preferred().is_none());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn corrupt_quarantine_preserves_existing_bad_files_and_read_error_disables_writing() {
        let root = temp("corrupt");
        let dir = crate::workspace::dir(&root, Purpose::Music);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(FILE);

        std::fs::write(&file, "{broken 1").unwrap();
        let loaded = load(&root, Purpose::Music);
        assert!(loaded.quarantined);
        assert!(loaded.writable);
        assert!(dir.join("gpui_known_good.json.bad").exists());

        // 2 回目の破損では既存の .bad を消さずに .bad.1 へ退避する。
        std::fs::write(&file, r#"{"version":99}"#).unwrap();
        let loaded2 = load(&root, Purpose::Music);
        assert!(loaded2.quarantined);
        assert!(loaded2.writable);
        assert_eq!(
            std::fs::read_to_string(dir.join("gpui_known_good.json.bad")).unwrap(),
            "{broken 1"
        );
        assert!(dir.join("gpui_known_good.json.bad.1").exists());

        // ファイルの代わりにディレクトリがあると読取エラーになり、writable == false になる。
        std::fs::create_dir_all(&file).unwrap();
        let unreadable = load(&root, Purpose::Music);
        assert!(!unreadable.quarantined);
        assert!(!unreadable.writable);

        let _ = std::fs::remove_dir_all(&root);
    }
}

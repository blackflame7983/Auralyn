//! プリセットの並びと、歌・雑談の役目の保存（`gpui_presets.json`）。プリセットの中身は `presets/` のファイル。
//! このファイルがあれば、歌・雑談はもうプリセットへ移してある。

use std::io::ErrorKind;
use std::path::Path;

use anyhow::Context as _;
use auralyn_ui_model::profile::Order;

pub const FILE: &str = "gpui_presets.json";

/// まだ無ければ `None`（歌・雑談をまだ移していない）。壊れたファイルは並びも役目も無いものとして読む。
pub fn load(config_dir: &Path) -> Option<Order> {
    let text = std::fs::read_to_string(config_dir.join(FILE)).ok()?;
    Some(parse(&text).unwrap_or_default())
}

/// [`load`] と違い、読めない・壊れた・版の違うファイルは `Err`（ファイルは書き換えない）。まだ無ければ `Ok(None)`。
pub fn load_strict(config_dir: &Path) -> anyhow::Result<Option<Order>> {
    let path = config_dir.join(FILE);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e).with_context(|| format!("読めません: {}", path.display())),
    };
    parse(&text)
        .map(Some)
        .with_context(|| format!("記録が壊れています: {}", path.display()))
}

pub fn save(config_dir: &Path, order: &Order) -> std::io::Result<()> {
    crate::store::write_atomic(
        &config_dir.join(FILE),
        to_json(order).to_string().as_bytes(),
    )
}

fn to_json(order: &Order) -> serde_json::Value {
    serde_json::json!({
        "version": 1,
        "order": order.names,
        "singing": order.singing,
        "talk": order.talk,
    })
}

fn parse(text: &str) -> Option<Order> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    if value.get("version")?.as_u64()? != 1 {
        return None;
    }
    let name = |key: &str| value.get(key)?.as_str().map(str::to_owned);
    Some(Order {
        names: value
            .get("order")?
            .as_array()?
            .iter()
            .filter_map(|name| name.as_str().map(str::to_owned))
            .collect(),
        singing: name("singing"),
        talk: name("talk"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_order_and_roles_survive_a_round_trip() {
        let order = Order {
            names: vec!["バラード".into(), "雑談".into()],
            singing: Some("バラード".into()),
            talk: None,
        };
        assert_eq!(parse(&to_json(&order).to_string()), Some(order));
        assert_eq!(parse(r#"{"version":2,"order":[]}"#), None);
        assert_eq!(parse("not json"), None);
    }

    #[test]
    fn strict_loading_tells_missing_from_broken_and_keeps_the_file() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "auralyn-preset-file-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir(&dir).unwrap();
        assert_eq!(load_strict(&dir).unwrap(), None);

        let order = Order {
            names: vec!["バラード".into()],
            singing: Some("バラード".into()),
            talk: None,
        };
        save(&dir, &order).unwrap();
        assert_eq!(load_strict(&dir).unwrap(), Some(order));

        for broken in ["{", r#"{"version":2,"order":[]}"#] {
            std::fs::write(dir.join(FILE), broken).unwrap();
            assert!(load_strict(&dir).is_err(), "{broken}");
            assert_eq!(std::fs::read_to_string(dir.join(FILE)).unwrap(), broken);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

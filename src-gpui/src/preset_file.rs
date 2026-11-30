//! プリセットの並びと、歌・雑談の役目の保存（`gpui_presets.json`）。プリセットの中身は `presets/` のファイル。
//! このファイルがあれば、歌・雑談はもうプリセットへ移してある。

use std::path::Path;

use auralyn_ui_model::profile::Order;

const FILE: &str = "gpui_presets.json";

/// まだ無ければ `None`（歌・雑談をまだ移していない）。壊れたファイルは並びも役目も無いものとして読む。
pub fn load(config_dir: &Path) -> Option<Order> {
    let text = std::fs::read_to_string(config_dir.join(FILE)).ok()?;
    Some(parse(&text).unwrap_or_default())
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
}

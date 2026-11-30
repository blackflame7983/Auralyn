//! シーンの連動の保存。GPUI 版は自分のファイル（`gpui_scene_routing.json`）に書く

use std::path::Path;

use auralyn_ui_model::scene_routing::{Routing, Strategy};

const FILE: &str = "gpui_scene_routing.json";

pub fn load(config_dir: &Path) -> Routing {
    let roles = crate::preset_file::load(config_dir);
    let (singing, talk) = match &roles {
        Some(order) => (order.singing.clone(), order.talk.clone()),
        None => (Some("歌".to_string()), Some("雑談".to_string())),
    };
    std::fs::read_to_string(config_dir.join(FILE))
        .ok()
        .and_then(|text| {
            parse(&text, &|mode| match mode {
                "singing" => singing.clone(),
                "talk" => talk.clone(),
                _ => None,
            })
        })
        .unwrap_or_default()
}

pub fn save(config_dir: &Path, routing: &Routing) -> std::io::Result<()> {
    crate::store::write_atomic(
        &config_dir.join(FILE),
        to_json(routing).to_string().as_bytes(),
    )
}

fn to_json(routing: &Routing) -> serde_json::Value {
    let scenes: Vec<serde_json::Value> = routing
        .scenes
        .iter()
        .map(|(scene, preset)| serde_json::json!({ "scene": scene, "preset": preset }))
        .collect();
    serde_json::json!({
        "version": 1,
        "strategy": routing.strategy.key(),
        "enabled": routing.enabled,
        "scenes": scenes,
    })
}

/// 読めない・壊れたファイルは連動なしとして扱う（勝手に切り替えない）。
/// 以前の版の歌・雑談への割り当て（`mode`）は `role` でその役目のプリセットへ読み替え、役目の無い行は外す。
fn parse(text: &str, role: &dyn Fn(&str) -> Option<String>) -> Option<Routing> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    if value.get("version")?.as_u64()? != 1 {
        return None;
    }
    let strategy = Strategy::from_key(value.get("strategy")?.as_str()?)?;
    let enabled = value.get("enabled")?.as_bool()?;
    let mut rows = Vec::new();
    for row in value.get("scenes")?.as_array()? {
        let scene = row.get("scene")?.as_str()?.to_string();
        let preset = match row.get("preset") {
            Some(preset) => Some(preset.as_str()?.to_string()),
            None => role(row.get("mode")?.as_str()?),
        };
        if let Some(preset) = preset {
            rows.push((scene, preset));
        }
    }
    Routing::checked(strategy, enabled, &rows).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roles(mode: &str) -> Option<String> {
        (mode == "singing").then(|| "バラード".to_string())
    }

    #[test]
    fn reads_what_it_writes_and_refuses_broken_files() {
        let routing = Routing::checked(
            Strategy::Mode,
            true,
            &[
                ("歌".into(), "バラード".into()),
                ("雑談".into(), "雑談".into()),
            ],
        )
        .unwrap();
        assert_eq!(parse(&to_json(&routing).to_string(), &roles), Some(routing));
        assert_eq!(parse("{", &roles), None);
        assert_eq!(
            parse(
                r#"{"version":1,"strategy":"mode","enabled":true,"scenes":[{"scene":"a","preset":"x"},{"scene":"a","preset":"y"}]}"#,
                &roles
            ),
            None
        );
    }

    #[test]
    fn old_mode_rows_become_the_preset_with_that_role() {
        let routing = parse(
            r#"{"version":1,"strategy":"mode","enabled":true,"scenes":[{"scene":"a","mode":"singing"},{"scene":"b","mode":"talk"}]}"#,
            &roles,
        )
        .unwrap();
        assert_eq!(routing.scenes, vec![("a".into(), "バラード".into())]);
    }
}

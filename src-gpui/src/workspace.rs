//! 使い道（声・音楽）ごとの設定のフォルダ。旧版の共通の設定は、原本を残したまま1回だけ写す。
//! 画面の共通設定・VST の検索と検出・OBS・ショートカット・`gpui_usage_devices.json` は元のフォルダのまま。

use std::ffi::OsString;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::Context as _;
use auralyn_ui_model::connect::Purpose;
use serde_json::{json, Value};

/// 最後に使った用途。
const POINTER: &str = "gpui_workspace.json";
/// 旧版の設定をどちらへ写すか・写し終えたか。
const MIGRATION: &str = "gpui_workspace_migration.json";
const WORKSPACES: &str = "workspaces";
/// 旧版の接続。用途が明示されているときだけ写す。
const CONNECTION: &str = "last_audio_config.json";
const PRESETS: &str = "presets";
/// プリセットの並びと歌・雑談の役目。
const PRESET_ORDER: &str = "gpui_presets.json";
/// どちらか一方の用途が引き継ぐもの（`presets/` も同じ）。並びとプリセットは、声が使う分を声にも写す。
const SHARED: [&str; 2] = ["gpui_rack.json", PRESET_ORDER];
/// 声だけが引き継ぐもの。音作り（`gpui_sound.json`）は音楽では読まないので、ここに入れる。
const VOICE_ONLY: [&str; 9] = [
    "gpui_sound.json",
    "mixing.json",
    "post-mix.json",
    "live_output.json",
    "live_modes.json",
    "live_modes.v1.json",
    "live-mode-vst-journal.json",
    "gpui_preparation.json",
    "gpui_scene_routing.json",
];

struct Migration {
    owner: Purpose,
    shared_done: bool,
    voice_done: bool,
}

fn key(purpose: Purpose) -> &'static str {
    match purpose {
        Purpose::Voice => "voice",
        Purpose::Music => "music",
    }
}

fn from_key(key: &str) -> Option<Purpose> {
    match key {
        "voice" => Some(Purpose::Voice),
        "music" => Some(Purpose::Music),
        _ => None,
    }
}

/// その用途の設定のフォルダ（作るのは [`prepare`]）。
pub fn dir(root: &Path, purpose: Purpose) -> PathBuf {
    root.join(WORKSPACES).join(key(purpose))
}

/// まだ無ければ `None`。
fn read(path: &Path) -> anyhow::Result<Option<Vec<u8>>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("読めません: {}", path.display())),
    }
}

/// この画面の記録の中身。壊れていれば `None`。
fn parse_record<T>(bytes: &[u8], parse: fn(&Value) -> Option<T>) -> Option<T> {
    serde_json::from_slice::<Value>(bytes)
        .ok()
        .filter(|value| value["version"] == 1)
        .and_then(|value| parse(&value))
}

/// この画面の記録を読む。壊れていたら `Err`（上書きしないように）。
fn read_record<T>(path: &Path, parse: fn(&Value) -> Option<T>) -> anyhow::Result<Option<T>> {
    let Some(bytes) = read(path)? else {
        return Ok(None);
    };
    parse_record(&bytes, parse)
        .map(Some)
        .with_context(|| format!("記録が壊れています: {}", path.display()))
}

fn parse_pointer(value: &Value) -> Option<Purpose> {
    from_key(value["purpose"].as_str()?)
}

fn parse_migration(value: &Value) -> Option<Migration> {
    Some(Migration {
        owner: from_key(value["owner"].as_str()?)?,
        shared_done: value["shared"].as_bool()?,
        voice_done: value["voice"].as_bool()?,
    })
}

fn pointer(root: &Path) -> anyhow::Result<Option<Purpose>> {
    read_record(&root.join(POINTER), parse_pointer)
}

/// 旧版の接続に書いてある用途。書いていない・読み取れない接続は用途不明。
fn connection_purpose(root: &Path) -> anyhow::Result<Option<Purpose>> {
    Ok(read(&root.join(CONNECTION))?.and_then(|bytes| {
        let value: Value = serde_json::from_slice(&bytes).ok()?;
        from_key(value["input_source"]["config"]["purpose"].as_str()?)
    }))
}

fn any_exists(root: &Path, names: &[&str]) -> std::io::Result<bool> {
    for name in names {
        if root.join(name).try_exists()? {
            return Ok(true);
        }
    }
    Ok(false)
}

fn preset_files(root: &Path) -> std::io::Result<Vec<OsString>> {
    let entries = match std::fs::read_dir(root.join(PRESETS)) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut names = Vec::new();
    for entry in entries {
        let path = entry?.path();
        if path.extension().is_some_and(|ext| ext == "json") && path.is_file() {
            names.extend(path.file_name().map(OsString::from));
        }
    }
    Ok(names)
}

/// 旧版の JSON を読む。無いか JSON でなければ `None`（原本は残るので、写す判断にだけ使う）。
fn legacy_json(path: &Path) -> anyhow::Result<Option<Value>> {
    Ok(read(path)?.and_then(|bytes| serde_json::from_slice(&bytes).ok()))
}

/// 旧版で、声の側が名前で指しているプリセット（歌・雑談の役目、シーンの連動、ショートカット）。
fn referenced_presets(root: &Path) -> anyhow::Result<Vec<String>> {
    let mut names = Vec::new();
    if let Some(order) = legacy_json(&root.join(PRESET_ORDER))? {
        names.extend(
            ["singing", "talk"]
                .into_iter()
                .filter_map(|role| order[role].as_str().map(str::to_owned)),
        );
    }
    if let Some(routing) = legacy_json(&root.join("gpui_scene_routing.json"))? {
        names.extend(
            routing["scenes"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|row| row["preset"].as_str().map(str::to_owned)),
        );
    }
    if let Some(shortcuts) = legacy_json(&root.join("shortcuts.json"))? {
        names.extend(
            shortcuts
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|row| row["action"].as_str()?.strip_prefix("preset:"))
                .map(str::to_owned),
        );
    }
    Ok(names)
}

/// 旧版のプリセットのうち、声の側が使うもの（音作り・ノイズ対策を持つか、名前で指されている）。
fn voice_presets(root: &Path) -> anyhow::Result<Vec<OsString>> {
    let referenced = referenced_presets(root)?;
    let mut names = Vec::new();
    for file in preset_files(root)? {
        let Some(preset) = legacy_json(&root.join(PRESETS).join(&file))? else {
            continue;
        };
        if !preset["builtinFx"].is_null()
            || !preset["noiseControl"].is_null()
            || preset["name"]
                .as_str()
                .is_some_and(|name| referenced.iter().any(|r| r == name))
        {
            names.push(file);
        }
    }
    Ok(names)
}

/// VST を含めないと明示したプリセットか。音楽の側へは写さない。
fn excludes_plugins(path: &Path) -> anyhow::Result<bool> {
    Ok(legacy_json(path)?.is_some_and(|preset| preset["pluginsIncluded"] == false))
}

/// `gpui_usage_devices.json` に残る使い道ごとの接続を、まだ接続の無い側へ引き継ぐ。
/// 使い道が書かれていない接続は、どちらのものか分からないので写さない。
fn seed_connections(root: &Path) -> anyhow::Result<()> {
    use vst_host_lib::input_source::Purpose as InputPurpose;
    for config in crate::usage_file::load(root) {
        if config.input_source.is_none() {
            continue;
        }
        let purpose = match crate::usage_file::purpose_of(&config) {
            InputPurpose::Voice => Purpose::Voice,
            InputPurpose::Music => Purpose::Music,
        };
        let to = dir(root, purpose).join(CONNECTION);
        if !to.try_exists()? {
            crate::store::write_atomic(&to, &serde_json::to_vec(&config)?)
                .with_context(|| format!("写せません: {}", to.display()))?;
        }
    }
    Ok(())
}

/// 起動時に開く用途。`None` は、旧版の設定があって用途が分からないので利用者が選ぶ。
pub fn initial(root: &Path) -> anyhow::Result<Option<Purpose>> {
    if let Some(purpose) = pointer(root)? {
        return Ok(Some(purpose));
    }
    if let Some(purpose) = connection_purpose(root)? {
        return Ok(Some(purpose));
    }
    let used = any_exists(root, &[CONNECTION, "gpui_usage_devices.json"])?
        || any_exists(root, &SHARED)?
        || any_exists(root, &VOICE_ONLY)?
        || !preset_files(root)?.is_empty();
    Ok((!used).then_some(Purpose::Voice))
}

/// 写し先に無いときだけ写す。一時ファイルから置き換えるので、途中で落ちても半端なファイルは残らない。
fn copy_once(from: &Path, to: &Path) -> anyhow::Result<()> {
    if to.try_exists()? {
        return Ok(());
    }
    if let Some(bytes) = read(from)? {
        crate::store::write_atomic(to, &bytes)
            .with_context(|| format!("写せません: {}", to.display()))?;
    }
    Ok(())
}

fn save_migration(path: &Path, migration: &Migration) -> anyhow::Result<()> {
    let value = json!({
        "version": 1,
        "owner": key(migration.owner),
        "shared": migration.shared_done,
        "voice": migration.voice_done,
    });
    crate::store::write_atomic(path, value.to_string().as_bytes())?;
    Ok(())
}

/// その用途の設定のフォルダを用意して返す。
///
/// 旧版の設定は1回だけ写す。共通のものは接続に書いてある用途へ、不明なら最初に選ばれた用途へ写す。
/// 行き先は写す前に記録するので、途中で失敗して別の用途を選び直しても、同じ行き先へ写し直す。
/// 声が使うもの（声だけの設定と、共通のものを音楽へ写した場合の声のプリセット）は、声を最初に開くときに写す。
pub fn prepare(root: &Path, purpose: Purpose) -> anyhow::Result<PathBuf> {
    let record = root.join(MIGRATION);
    let saved = read_record(&record, parse_migration)?;
    let mut migration = match saved {
        Some(migration) => migration,
        None => {
            let owner = connection_purpose(root)?.unwrap_or(purpose);
            let voice_pending = any_exists(root, &VOICE_ONLY)?
                || (owner == Purpose::Music
                    && (any_exists(root, &[PRESET_ORDER])? || !voice_presets(root)?.is_empty()));
            let migration = Migration {
                owner,
                shared_done: false,
                voice_done: !voice_pending,
            };
            save_migration(&record, &migration)?;
            migration
        }
    };
    if !migration.shared_done {
        let to = dir(root, migration.owner);
        for name in SHARED {
            copy_once(&root.join(name), &to.join(name))?;
        }
        for name in preset_files(root)? {
            let from = root.join(PRESETS).join(&name);
            if migration.owner == Purpose::Music && excludes_plugins(&from)? {
                continue;
            }
            copy_once(&from, &to.join(PRESETS).join(&name))?;
        }
        if connection_purpose(root)? == Some(migration.owner) {
            copy_once(&root.join(CONNECTION), &to.join(CONNECTION))?;
        }
        // 旧版の接続を先に写し、接続の無い側だけを使い道ごとの記録で補う。
        seed_connections(root)?;
        migration.shared_done = true;
        save_migration(&record, &migration)?;
    }
    if !migration.voice_done && purpose == Purpose::Voice {
        let to = dir(root, Purpose::Voice);
        for name in VOICE_ONLY {
            copy_once(&root.join(name), &to.join(name))?;
        }
        copy_once(&root.join(PRESET_ORDER), &to.join(PRESET_ORDER))?;
        if migration.owner == Purpose::Music {
            for name in voice_presets(root)? {
                copy_once(
                    &root.join(PRESETS).join(&name),
                    &to.join(PRESETS).join(&name),
                )?;
            }
        }
        migration.voice_done = true;
        save_migration(&record, &migration)?;
    }
    let dir = dir(root, purpose);
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// 最後に使った用途を残す。壊れた記録は上書きしない。
pub fn remember(root: &Path, purpose: Purpose) -> anyhow::Result<()> {
    pointer(root)?;
    let value = json!({ "version": 1, "purpose": key(purpose) });
    crate::store::write_atomic(&root.join(POINTER), value.to_string().as_bytes())?;
    Ok(())
}

/// 壊れた記録を消さずに `<名前>.bad` へ退ける。すでにあれば `.bad.1`、`.bad.2`… にして、前の退避は上書きしない。
pub fn move_to_bad(path: &Path) -> anyhow::Result<PathBuf> {
    let name = path
        .file_name()
        .with_context(|| format!("ファイル名がありません: {}", path.display()))?;
    let mut number = 0_u32;
    loop {
        let mut bad = name.to_os_string();
        bad.push(".bad");
        if number > 0 {
            bad.push(format!(".{number}"));
        }
        let to = path.with_file_name(bad);
        if !to.try_exists()? {
            std::fs::rename(path, &to)
                .with_context(|| format!("退けられません: {}", path.display()))?;
            return Ok(to);
        }
        number += 1;
    }
}

/// 記録の中身が読めるかを確かめる。
type IsValid = fn(&[u8]) -> bool;

/// この画面の記録のうち、壊れているものだけを退けて、退けた先を返す。
/// 読めない（権限などの）ものは中身が分からないので動かさず、`Err` を返す。
pub fn quarantine_records(root: &Path) -> anyhow::Result<Vec<PathBuf>> {
    let records: [(&str, IsValid); 2] = [
        (POINTER, |bytes| {
            parse_record(bytes, parse_pointer).is_some()
        }),
        (MIGRATION, |bytes| {
            parse_record(bytes, parse_migration).is_some()
        }),
    ];
    let mut moved = Vec::new();
    for (name, is_valid) in records {
        let path = root.join(name);
        if read(&path)?.is_some_and(|bytes| !is_valid(&bytes)) {
            moved.push(move_to_bad(&path)?);
        }
    }
    Ok(moved)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Root(PathBuf);

    impl Root {
        fn new(name: &str) -> Self {
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = std::env::temp_dir().join(format!(
                "auralyn-workspace-{}-{stamp}-{name}",
                std::process::id()
            ));
            std::fs::create_dir(&path).unwrap();
            Self(path)
        }

        fn write(&self, name: &str, text: &str) {
            let path = self.0.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }

        fn text(&self, name: &str) -> Option<String> {
            std::fs::read_to_string(self.0.join(name)).ok()
        }
    }

    impl Drop for Root {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn connection(purpose: &str) -> String {
        format!(
            r#"{{"host":"WASAPI","input_source":{{"kind":"device","config":{{"purpose":"{purpose}"}}}}}}"#
        )
    }

    #[test]
    fn a_new_install_starts_with_voice_and_the_pointer_wins() {
        let root = Root::new("new");
        assert_eq!(initial(&root.0).unwrap(), Some(Purpose::Voice));
        let dir = prepare(&root.0, Purpose::Voice).unwrap();
        assert_eq!(dir, root.0.join("workspaces").join("voice"));
        root.write(CONNECTION, &connection("voice"));
        remember(&root.0, Purpose::Music).unwrap();
        assert_eq!(initial(&root.0).unwrap(), Some(Purpose::Music));
    }

    #[test]
    fn unknown_old_settings_go_only_to_the_chosen_side() {
        let root = Root::new("unknown");
        let old = r#"{"host":"WASAPI"}"#;
        root.write(CONNECTION, old);
        root.write("gpui_rack.json", "rack");
        root.write("presets/a.v2.json", "preset");
        root.write("mixing.json", "mix");
        assert_eq!(initial(&root.0).unwrap(), None);

        prepare(&root.0, Purpose::Music).unwrap();
        let rack = "workspaces/music/gpui_rack.json";
        assert_eq!(root.text(rack).as_deref(), Some("rack"));
        assert!(root.text("workspaces/music/presets/a.v2.json").is_some());
        assert_eq!(root.text("workspaces/music/last_audio_config.json"), None);
        assert_eq!(root.text("workspaces/music/mixing.json"), None);

        root.write(rack, "edited");
        prepare(&root.0, Purpose::Voice).unwrap();
        prepare(&root.0, Purpose::Music).unwrap();
        assert_eq!(root.text("workspaces/voice/gpui_rack.json"), None);
        assert_eq!(
            root.text("workspaces/voice/mixing.json").as_deref(),
            Some("mix")
        );
        assert_eq!(root.text(rack).as_deref(), Some("edited"));
        assert_eq!(root.text("gpui_rack.json").as_deref(), Some("rack"));
        assert_eq!(root.text(CONNECTION).as_deref(), Some(old));
    }

    #[test]
    fn an_explicit_connection_decides_the_side_whatever_is_asked_first() {
        let root = Root::new("explicit");
        root.write(CONNECTION, &connection("music"));
        root.write("gpui_rack.json", "rack");
        assert_eq!(initial(&root.0).unwrap(), Some(Purpose::Music));
        prepare(&root.0, Purpose::Voice).unwrap();
        assert_eq!(root.text("workspaces/voice/gpui_rack.json"), None);
        assert_eq!(root.text("workspaces/voice/last_audio_config.json"), None);
        assert_eq!(
            root.text("workspaces/music/last_audio_config.json"),
            Some(connection("music"))
        );
    }

    #[test]
    fn an_interrupted_copy_resumes_to_the_same_side() {
        let root = Root::new("retry");
        root.write("gpui_rack.json", "rack");
        root.write("gpui_presets.json", "order");
        // 一時ファイルの場所にフォルダを置いて、2つ目の書き込みを失敗させる。
        let blocker = root.0.join("workspaces/voice/gpui_presets.json.tmp");
        std::fs::create_dir_all(&blocker).unwrap();
        assert!(prepare(&root.0, Purpose::Voice).is_err());
        std::fs::remove_dir(&blocker).unwrap();

        prepare(&root.0, Purpose::Music).unwrap();
        assert_eq!(
            root.text("workspaces/voice/gpui_presets.json").as_deref(),
            Some("order")
        );
        assert_eq!(root.text("workspaces/music/gpui_rack.json"), None);
    }

    #[test]
    fn broken_records_are_not_overwritten() {
        let root = Root::new("broken");
        root.write(POINTER, "{");
        assert!(initial(&root.0).is_err());
        assert!(remember(&root.0, Purpose::Voice).is_err());
        assert_eq!(root.text(POINTER).as_deref(), Some("{"));

        root.write(MIGRATION, "{");
        assert!(prepare(&root.0, Purpose::Voice).is_err());
        assert_eq!(root.text(MIGRATION).as_deref(), Some("{"));
    }

    #[test]
    fn same_named_presets_and_levels_survive_round_trips_without_crossing() {
        use crate::engine::Workspace;
        use vst_host_lib::vst_host::presets;
        let root = Root::new("roundtrip");
        for (purpose, gain, included) in [(Purpose::Music, 0.0, true), (Purpose::Voice, 0.5, false)]
        {
            let w = Workspace::load(&root.0, purpose).unwrap();
            let preset =
                serde_json::from_value(json!({"name":"A","pluginsIncluded":included})).unwrap();
            presets::save_preset(&w.dir, "A", &preset).unwrap();
            let peak = json!({"enabled":false,"ceilingDb":-1.0,"releaseMs":100.0});
            let data = json!({"version":1,"input":1.0,"output":gain,"muted":included,"sample":peak,"truePeak":peak});
            std::fs::write(w.dir.join("gpui_levels.json"), data.to_string()).unwrap();
            remember(&root.0, purpose).unwrap();
        }
        let reopen = |purpose| {
            remember(&root.0, purpose).unwrap();
            Workspace::load(&root.0, initial(&root.0).unwrap().unwrap()).unwrap()
        };
        let music = reopen(Purpose::Music);
        assert!(music.levels.muted && music.levels.output == 0.0);
        assert!(presets::load_preset(&music.dir, "A")
            .unwrap()
            .includes_plugin_category());
        presets::delete_preset(&music.dir, "A").unwrap();
        let voice = reopen(Purpose::Voice);
        assert!(!voice.levels.muted && voice.levels.output == 0.5);
        assert!(!presets::load_preset(&voice.dir, "A")
            .unwrap()
            .includes_plugin_category());
        assert!(presets::load_preset(&reopen(Purpose::Music).dir, "A").is_err());
    }

    #[test]
    fn damaged_destination_is_not_selected_or_overwritten() {
        let root = Root::new("invalid");
        remember(&root.0, Purpose::Music).unwrap();
        root.write("workspaces/voice/gpui_rack.json", "{");
        assert!(crate::engine::Workspace::load(&root.0, Purpose::Voice).is_err());
        assert_eq!(initial(&root.0).unwrap(), Some(Purpose::Music));
        assert_eq!(
            root.text("workspaces/voice/gpui_rack.json").as_deref(),
            Some("{")
        );
    }

    #[test]
    fn voice_settings_and_presets_survive_when_the_last_connection_was_music() {
        let root = Root::new("voice-assets");
        root.write(CONNECTION, &connection("music"));
        root.write("gpui_sound.json", "sound");
        let order = r#"{"version":1,"order":[],"singing":"歌モード","talk":null}"#;
        root.write(PRESET_ORDER, order);
        root.write(
            "gpui_scene_routing.json",
            r#"{"scenes":[{"scene":"a","preset":"シーン"}]}"#,
        );
        root.write(
            "shortcuts.json",
            r#"[{"action":"preset:キー","shortcut":"Alt+KeyK"}]"#,
        );
        for (name, mut preset) in [
            ("歌モード", json!({"pluginsIncluded":false})),
            ("響き", json!({"pluginsIncluded":false,"builtinFx":{}})),
            ("雑音", json!({"pluginsIncluded":false,"noiseControl":{}})),
            ("シーン", json!({"pluginsIncluded":true})),
            ("キー", json!({})),
            ("音楽だけ", json!({"pluginsIncluded":true,"builtinFx":null})),
        ] {
            preset["name"] = name.into();
            root.write(&format!("presets/{name}.json"), &preset.to_string());
        }
        let has = |side: &str, name: &str| {
            root.text(&format!("workspaces/{side}/presets/{name}.json"))
                .is_some()
        };

        prepare(&root.0, Purpose::Music).unwrap();
        assert_eq!(root.text("workspaces/music/gpui_sound.json"), None);
        for name in ["シーン", "キー", "音楽だけ"] {
            assert!(has("music", name), "{name}");
        }
        for name in ["歌モード", "響き", "雑音"] {
            assert!(!has("music", name), "{name}");
        }

        prepare(&root.0, Purpose::Voice).unwrap();
        assert_eq!(
            root.text("workspaces/voice/gpui_sound.json").as_deref(),
            Some("sound")
        );
        assert_eq!(
            root.text("workspaces/voice/gpui_presets.json").as_deref(),
            Some(order)
        );
        for name in ["歌モード", "響き", "雑音", "シーン", "キー"] {
            assert!(has("voice", name), "{name}");
        }
        assert!(!has("voice", "音楽だけ"));
    }

    #[test]
    fn a_voice_preset_alone_is_still_copied_later() {
        let root = Root::new("voice-preset");
        root.write(CONNECTION, &connection("music"));
        root.write("presets/n.json", r#"{"name":"n","noiseControl":{}}"#);
        prepare(&root.0, Purpose::Music).unwrap();
        prepare(&root.0, Purpose::Voice).unwrap();
        assert!(root.text("workspaces/voice/presets/n.json").is_some());
    }

    #[test]
    fn each_side_inherits_its_remembered_connection() {
        use vst_host_lib::audio::ActiveAudioConfig;
        use vst_host_lib::input_source::{Config as InputSource, Purpose as InputPurpose};
        let config = |host: &str, purpose| ActiveAudioConfig {
            host: host.into(),
            input_source: Some(InputSource::Device { purpose }),
            ..ActiveAudioConfig::default()
        };
        let root = Root::new("usage");
        root.write(CONNECTION, &connection("music"));
        for remembered in [
            config("ASIO", InputPurpose::Voice),
            config("別の音楽", InputPurpose::Music),
        ] {
            crate::usage_file::remember(&root.0, &remembered).unwrap();
        }
        prepare(&root.0, Purpose::Music).unwrap();
        // 持ち主の側は旧版の接続が先。
        assert_eq!(
            root.text("workspaces/music/last_audio_config.json"),
            Some(connection("music"))
        );
        let seeded = root
            .text("workspaces/voice/last_audio_config.json")
            .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&seeded).unwrap(),
            serde_json::to_value(config("ASIO", InputPurpose::Voice)).unwrap()
        );
        crate::engine::Workspace::load(&root.0, Purpose::Voice).unwrap();

        // 使い道の書かれていない接続は写さない。
        let unknown = Root::new("usage-unknown");
        let mut old = config("WASAPI", InputPurpose::Voice);
        old.input_source = None;
        crate::usage_file::remember(&unknown.0, &old).unwrap();
        prepare(&unknown.0, Purpose::Voice).unwrap();
        assert_eq!(
            unknown.text("workspaces/voice/last_audio_config.json"),
            None
        );
    }

    #[test]
    fn moving_aside_never_overwrites_an_earlier_backup() {
        let root = Root::new("bad");
        for (text, expected) in [
            ("1", "a.json.bad"),
            ("2", "a.json.bad.1"),
            ("3", "a.json.bad.2"),
        ] {
            root.write("a.json", text);
            let moved = move_to_bad(&root.0.join("a.json")).unwrap();
            assert_eq!(moved, root.0.join(expected));
        }
        assert_eq!(root.text("a.json"), None);
        assert_eq!(root.text("a.json.bad").as_deref(), Some("1"));
        assert_eq!(root.text("a.json.bad.1").as_deref(), Some("2"));
        assert_eq!(root.text("a.json.bad.2").as_deref(), Some("3"));
    }

    #[test]
    fn only_broken_records_are_quarantined() {
        let root = Root::new("quarantine");
        assert!(quarantine_records(&root.0).unwrap().is_empty());
        remember(&root.0, Purpose::Music).unwrap();
        let pointer_text = root.text(POINTER);
        let earlier = "gpui_workspace_migration.json.bad";
        let backup = "gpui_workspace_migration.json.bad.1";
        root.write(MIGRATION, "{");
        root.write(earlier, "earlier");
        root.write("gpui_rack.json", "rack");
        assert_eq!(
            quarantine_records(&root.0).unwrap(),
            vec![root.0.join(backup)]
        );
        assert_eq!(root.text(POINTER), pointer_text);
        assert_eq!(root.text("gpui_rack.json").as_deref(), Some("rack"));
        assert_eq!(root.text(earlier).as_deref(), Some("earlier"));
        assert_eq!(root.text(backup).as_deref(), Some("{"));
        prepare(&root.0, Purpose::Music).unwrap();

        root.write(POINTER, "{");
        assert_eq!(
            quarantine_records(&root.0).unwrap(),
            vec![root.0.join("gpui_workspace.json.bad")]
        );
        assert_eq!(root.text("gpui_workspace.json.bad").as_deref(), Some("{"));
        assert!(root.text(MIGRATION).is_some());
        assert!(initial(&root.0).is_ok());
        remember(&root.0, Purpose::Voice).unwrap();
    }
}

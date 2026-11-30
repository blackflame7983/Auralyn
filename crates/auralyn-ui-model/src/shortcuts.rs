//! グローバルショートカット。保存は `shortcuts.json`（`[{"action": "muteToggle", "shortcut": "Alt+KeyM"}]`）。

/// 登録できる数の上限。
pub const MAX: usize = 8;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    MuteToggle,
    MuteOn,
    MuteOff,
    BypassToggle,
    BypassOn,
    BypassOff,
    GainUp,
    GainDown,
    NoiseToggle,
    /// そのプリセットへ切り替える（保存は `preset:<名前>`）。
    Preset(String),
}

/// 保存の名前の、プリセットへの切り替えの前置き。
const PRESET_PREFIX: &str = "preset:";

impl Action {
    /// プリセットのほかの操作（設定の画面に並べる順。プリセットの行は `rows` が間に入れる）。
    pub const FIXED: [Self; 9] = [
        Self::MuteToggle,
        Self::BypassToggle,
        Self::NoiseToggle,
        Self::GainUp,
        Self::GainDown,
        Self::MuteOn,
        Self::MuteOff,
        Self::BypassOn,
        Self::BypassOff,
    ];

    /// 保存の名前（camelCase、プリセットは `preset:<名前>`）。
    pub fn name(&self) -> String {
        match self {
            Self::MuteToggle => "muteToggle".into(),
            Self::MuteOn => "muteOn".into(),
            Self::MuteOff => "muteOff".into(),
            Self::BypassToggle => "bypassToggle".into(),
            Self::BypassOn => "bypassOn".into(),
            Self::BypassOff => "bypassOff".into(),
            Self::GainUp => "gainUp".into(),
            Self::GainDown => "gainDown".into(),
            Self::NoiseToggle => "noiseToggle".into(),
            Self::Preset(name) => format!("{PRESET_PREFIX}{name}"),
        }
    }

    /// 保存の名前から読む。知らない名前は `None`。
    pub fn parse(name: &str) -> Option<Self> {
        if let Some(preset) = name.strip_prefix(PRESET_PREFIX) {
            return (!preset.trim().is_empty()).then(|| Self::Preset(preset.to_owned()));
        }
        Self::FIXED.into_iter().find(|action| action.name() == name)
    }
}

/// 設定の画面の行：緊急ミュートと比較のあとに、プリセットごとの切り替え（一覧の順）、そのあとにほかの操作。
pub fn rows(presets: &[String]) -> Vec<Action> {
    let (first, rest) = Action::FIXED.split_at(2);
    first
        .iter()
        .cloned()
        .chain(presets.iter().cloned().map(Action::Preset))
        .chain(rest.iter().cloned())
        .collect()
}

/// 以前の版の歌・雑談への切り替え（`singingOn`・`talkOn`）を、その役目のプリセットへの切り替えに読み替える。
/// 役目のプリセットが無ければ外す。読み替えたら `true`（保存し直す）。
pub fn upgrade(
    pairs: Vec<(String, String)>,
    singing: Option<&str>,
    talk: Option<&str>,
) -> (Vec<(String, String)>, bool) {
    let mut changed = false;
    let pairs = pairs
        .into_iter()
        .filter_map(|(name, shortcut)| {
            let role = match name.as_str() {
                "singingOn" => singing,
                "talkOn" => talk,
                _ => return Some((name, shortcut)),
            };
            changed = true;
            role.map(|preset| (Action::Preset(preset.to_owned()).name(), shortcut))
        })
        .collect();
    (pairs, changed)
}

/// プリセットの名前を変えたら、そのキーも新しい名前へ付け替える。
pub fn rename_preset(bindings: &[Binding], from: &str, to: &str) -> Vec<Binding> {
    bindings
        .iter()
        .cloned()
        .map(|mut binding| {
            if binding.action == Action::Preset(from.to_owned()) {
                binding.action = Action::Preset(to.to_owned());
            }
            binding
        })
        .collect()
}

/// 消したプリセットのキーを外す。
pub fn drop_preset(bindings: &[Binding], name: &str) -> Vec<Binding> {
    bindings
        .iter()
        .filter(|binding| binding.action != Action::Preset(name.to_owned()))
        .cloned()
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Binding {
    pub action: Action,
    pub shortcut: String,
}

/// 読めなかった理由と、そのもとの値。どれでも1つも登録しない。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Issue {
    TooMany(usize),
    UnknownAction(String),
    InvalidShortcut(String),
    ModifierRequired(String),
    Duplicate(String),
}

impl Issue {
    /// 断った値（画面で理由のあとに添える）。
    pub fn detail(&self) -> String {
        match self {
            Self::TooMany(count) => format!("{count} > {MAX}"),
            Self::UnknownAction(text)
            | Self::InvalidShortcut(text)
            | Self::ModifierRequired(text)
            | Self::Duplicate(text) => text.clone(),
        }
    }
}

/// ファイルが無いときの既定。
pub fn defaults() -> Vec<Binding> {
    vec![
        Binding {
            action: Action::MuteToggle,
            shortcut: "Alt+KeyM".into(),
        },
        Binding {
            action: Action::BypassToggle,
            shortcut: "Alt+KeyP".into(),
        },
    ]
}

/// 保存から読んだ組（操作の名前・キー）を確かめる。
/// `key` はキーを読み、同じ組合せなら同じ値を返す（書き方の違う `Alt+M` と `Alt+KeyM` も同じにする）。読めなければ `None`。
/// GPUI 版で使わない操作のキーも確かめる。
pub fn check<K: PartialEq>(
    pairs: Vec<(String, String)>,
    key: impl Fn(&str) -> Option<K>,
) -> Result<Vec<Binding>, Issue> {
    if pairs.len() > MAX {
        return Err(Issue::TooMany(pairs.len()));
    }
    let mut bindings: Vec<(Binding, K)> = Vec::new();
    for (name, shortcut) in pairs {
        let action = Action::parse(&name).ok_or(Issue::UnknownAction(name))?;
        let id = key(&shortcut).ok_or_else(|| Issue::InvalidShortcut(shortcut.clone()))?;
        if shortcut.len() > 80 || !shortcut.contains('+') {
            return Err(Issue::ModifierRequired(shortcut));
        }
        if bindings
            .iter()
            .any(|(b, other)| b.action == action || *other == id)
        {
            return Err(Issue::Duplicate(shortcut));
        }
        bindings.push((Binding { action, shortcut }, id));
    }
    Ok(bindings.into_iter().map(|(binding, _)| binding).collect())
}

/// 保存値（`Control+Alt+KeyM`）を、キーボードの刻印に近い表記（`Ctrl + Alt + M`）にする。
pub fn label(shortcut: &str) -> String {
    let mut parts: Vec<&str> = shortcut.split('+').collect();
    let key = parts.pop().unwrap_or_default();
    let key = match key {
        "ArrowUp" => "↑",
        "ArrowDown" => "↓",
        "ArrowLeft" => "←",
        "ArrowRight" => "→",
        _ => key
            .strip_prefix("Key")
            .filter(|k| k.len() == 1)
            .or_else(|| key.strip_prefix("Digit").filter(|k| k.len() == 1))
            .unwrap_or(key),
    };
    parts
        .into_iter()
        .map(|part| match part.to_lowercase().as_str() {
            "control" | "ctrl" => "Ctrl",
            "alt" => "Alt",
            "shift" => "Shift",
            "super" | "meta" => "Windows",
            _ => part,
        })
        .chain([key])
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" + ")
}

/// 画面で押したキー。`key` は GPUI のキーの名前（`a`・`1`・`f5`・`up`・`pageup` など）。
#[derive(Clone, Copy, Debug, Default)]
pub struct Pressed<'a> {
    pub control: bool,
    pub alt: bool,
    pub shift: bool,
    pub windows: bool,
    pub key: &'a str,
}

/// キーを割り当てられない理由。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// 修飾キーだけを押している（続きのキーを待つ）。
    Incomplete,
    /// Ctrl・Alt・Windows のどれかと一緒に押していない（Shift だけでは字の入力とぶつかる）。
    NeedsModifier,
    /// 記号・Enter・Tab など、登録できないキー。
    Unsupported,
    /// Windows が使う組合せ（Alt+F4・Windows+L・Windows+D）。
    Reserved,
    /// 画面の中のキー（Ctrl+1〜5）と同じ。
    AppKey,
    /// ほかの操作がもう使っている。
    Taken(Action),
    /// 登録できる数（[`MAX`]）を超える。
    TooMany,
}

/// 押したキーを保存の書き方（`Control+Alt+KeyM`）にする。
pub fn shortcut(pressed: Pressed) -> Result<String, Refusal> {
    let code = code(pressed.key)?;
    if !(pressed.control || pressed.alt || pressed.windows) {
        return Err(Refusal::NeedsModifier);
    }
    let parts = [
        (pressed.control, "Control"),
        (pressed.alt, "Alt"),
        (pressed.shift, "Shift"),
        (pressed.windows, "Super"),
    ];
    let text = parts
        .iter()
        .filter(|(on, _)| *on)
        .map(|(_, name)| *name)
        .chain([code.as_str()])
        .collect::<Vec<_>>()
        .join("+");
    let normal = normalized(&text);
    if ["alt+f4", "super+keyl", "super+keyd"].contains(&normal.as_str()) {
        return Err(Refusal::Reserved);
    }
    if (1..=5).any(|n| normal == format!("control+digit{n}")) {
        return Err(Refusal::AppKey);
    }
    Ok(text)
}

/// GPUI のキーの名前を、保存の書き方のキー（`KeyM`・`F5`・`ArrowUp`）にする。
fn code(key: &str) -> Result<String, Refusal> {
    if matches!(key, "control" | "alt" | "shift" | "platform" | "function") {
        return Err(Refusal::Incomplete);
    }
    Ok(match key {
        "up" => "ArrowUp".to_owned(),
        "down" => "ArrowDown".to_owned(),
        "left" => "ArrowLeft".to_owned(),
        "right" => "ArrowRight".to_owned(),
        "space" => "Space".to_owned(),
        "home" => "Home".to_owned(),
        "end" => "End".to_owned(),
        "pageup" => "PageUp".to_owned(),
        "pagedown" => "PageDown".to_owned(),
        "insert" => "Insert".to_owned(),
        _ => match key.as_bytes() {
            [c @ b'a'..=b'z'] => format!("Key{}", c.to_ascii_uppercase() as char),
            [c @ b'0'..=b'9'] => format!("Digit{}", *c as char),
            [b'f', rest @ ..] => match std::str::from_utf8(rest)
                .ok()
                .and_then(|n| n.parse::<u8>().ok())
            {
                Some(n @ 1..=24) if !rest.starts_with(b"0") => format!("F{n}"),
                _ => return Err(Refusal::Unsupported),
            },
            _ => return Err(Refusal::Unsupported),
        },
    })
}

/// 一覧から選ぶときのキー（GPUI のキーの名前）。押して取れないキー（配列で記号になる Shift+数字など）の代わり。
pub const LIST_KEYS: [&str; 70] = [
    "a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l", "m", "n", "o", "p", "q", "r", "s",
    "t", "u", "v", "w", "x", "y", "z", "0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "f1",
    "f2", "f3", "f4", "f5", "f6", "f7", "f8", "f9", "f10", "f11", "f12", "f13", "f14", "f15",
    "f16", "f17", "f18", "f19", "f20", "f21", "f22", "f23", "f24", "up", "down", "left", "right",
    "space", "home", "end", "pageup", "pagedown", "insert",
];

const fn modifiers(control: bool, alt: bool, shift: bool, windows: bool) -> Pressed<'static> {
    Pressed {
        control,
        alt,
        shift,
        windows,
        key: "",
    }
}

/// 一覧から選ぶときの修飾キーの組。
pub const LIST_MODIFIERS: [Pressed<'static>; 9] = [
    modifiers(false, true, false, false),
    modifiers(true, false, false, false),
    modifiers(true, true, false, false),
    modifiers(true, false, true, false),
    modifiers(false, true, true, false),
    modifiers(true, true, true, false),
    modifiers(false, false, false, true),
    modifiers(false, false, true, true),
    modifiers(true, false, false, true),
];

/// 修飾キーの組の表記（`Ctrl + Alt`）。
pub fn modifiers_label(pressed: Pressed) -> String {
    [
        (pressed.control, "Ctrl"),
        (pressed.alt, "Alt"),
        (pressed.shift, "Shift"),
        (pressed.windows, "Windows"),
    ]
    .iter()
    .filter(|(on, _)| *on)
    .map(|(_, name)| *name)
    .collect::<Vec<_>>()
    .join(" + ")
}

/// キーの表記（`M`・`F5`・`↑`）。読めないキーはそのまま。
pub fn key_label(key: &str) -> String {
    code(key).map_or_else(|_| key.to_owned(), |code| label(&code))
}

/// 書き方の違う同じ組合せ（`Ctrl+Alt+M` と `Alt+Control+KeyM`）を同じ文字列にする。
fn normalized(shortcut: &str) -> String {
    let lower = shortcut.to_lowercase();
    let mut parts: Vec<&str> = lower.split('+').map(str::trim).collect();
    let key = parts.pop().unwrap_or_default();
    let key = match key {
        "up" | "down" | "left" | "right" => format!("arrow{key}"),
        _ if key.len() == 1 && key.as_bytes()[0].is_ascii_lowercase() => format!("key{key}"),
        _ if key.len() == 1 && key.as_bytes()[0].is_ascii_digit() => format!("digit{key}"),
        _ => key.to_owned(),
    };
    let mut modifiers: Vec<&str> = parts
        .into_iter()
        .map(|part| match part {
            "ctrl" => "control",
            "meta" | "cmd" | "command" => "super",
            "option" => "alt",
            other => other,
        })
        .collect();
    modifiers.sort_unstable();
    modifiers.dedup();
    modifiers
        .into_iter()
        .chain([key.as_str()])
        .collect::<Vec<_>>()
        .join("+")
}

/// `action` のキーを替える（`None` で外す）。ほかの操作と重なる・数を超えるなら断る。並びは保つ。
pub fn assign(
    bindings: &[Binding],
    action: &Action,
    shortcut: Option<String>,
) -> Result<Vec<Binding>, Refusal> {
    let mut next: Vec<Binding> = bindings.to_vec();
    let at = next.iter().position(|b| b.action == *action);
    let Some(shortcut) = shortcut else {
        if let Some(at) = at {
            next.remove(at);
        }
        return Ok(next);
    };
    let normal = normalized(&shortcut);
    if let Some(other) = next
        .iter()
        .find(|b| b.action != *action && normalized(&b.shortcut) == normal)
    {
        return Err(Refusal::Taken(other.action.clone()));
    }
    match at {
        Some(at) => next[at].shortcut = shortcut,
        None if next.len() >= MAX => return Err(Refusal::TooMany),
        None => next.push(Binding {
            action: action.clone(),
            shortcut,
        }),
    }
    Ok(next)
}

/// 出力音量を 1% 上げ下げした値（0〜2 に収める）。
pub fn gain_step(current: f32, up: bool) -> f32 {
    (current + if up { 0.01 } else { -0.01 }).clamp(0.0, 2.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair(action: &str, shortcut: &str) -> (String, String) {
        (action.into(), shortcut.into())
    }

    /// 試験用のキーの読み方：`Ctrl` を `Control` と同じにし、修飾キーの順を問わない。`?` を含むと読めない。
    fn key(shortcut: &str) -> Option<Vec<String>> {
        if shortcut.contains('?') {
            return None;
        }
        let mut parts: Vec<String> = shortcut
            .to_lowercase()
            .replace("ctrl", "control")
            .split('+')
            .map(str::to_owned)
            .collect();
        parts.sort();
        Some(parts)
    }

    #[test]
    fn saved_bindings_are_checked() {
        assert_eq!(
            check(vec![pair("muteOn", "Control+Alt+KeyM")], key),
            Ok(vec![Binding {
                action: Action::MuteOn,
                shortcut: "Control+Alt+KeyM".into()
            }])
        );
        assert_eq!(
            check(vec![pair("x", "Alt+KeyM")], key),
            Err(Issue::UnknownAction("x".into()))
        );
        assert_eq!(
            check(vec![pair("muteOn", "KeyM")], key),
            Err(Issue::ModifierRequired("KeyM".into()))
        );
        assert_eq!(
            check(
                vec![
                    pair("muteOn", "Ctrl+Alt+KeyM"),
                    pair("muteOff", "Alt+Control+KeyM")
                ],
                key
            ),
            Err(Issue::Duplicate("Alt+Control+KeyM".into()))
        );
        assert_eq!(
            check(
                vec![pair("muteOn", "Alt+KeyA"), pair("muteOn", "Alt+KeyB")],
                key
            ),
            Err(Issue::Duplicate("Alt+KeyB".into()))
        );
        // GPUI 版で使わない操作でも、読めないキーがあれば全部断る。
        assert_eq!(
            check(
                vec![pair("muteOn", "Alt+KeyM"), pair("gainUp", "Alt+?")],
                key
            ),
            Err(Issue::InvalidShortcut("Alt+?".into()))
        );
        assert_eq!(
            check(
                (0..9)
                    .map(|i| pair("muteOn", &format!("Alt+Digit{i}")))
                    .collect(),
                key
            ),
            Err(Issue::TooMany(9))
        );
    }

    #[test]
    fn labels_read_like_the_keyboard() {
        assert_eq!(label("Control+Alt+KeyM"), "Ctrl + Alt + M");
        assert_eq!(label("Super+Shift+Digit1"), "Windows + Shift + 1");
        assert_eq!(label("Alt+ArrowUp"), "Alt + ↑");
        assert_eq!(label("Alt+F12"), "Alt + F12");
    }

    fn press(key: &str) -> Pressed<'_> {
        Pressed {
            key,
            ..Pressed::default()
        }
    }

    #[test]
    fn pressed_keys_become_the_saved_form() {
        let ctrl_alt = |key| Pressed {
            control: true,
            alt: true,
            ..press(key)
        };
        assert_eq!(shortcut(ctrl_alt("m")), Ok("Control+Alt+KeyM".into()));
        assert_eq!(shortcut(ctrl_alt("7")), Ok("Control+Alt+Digit7".into()));
        assert_eq!(shortcut(ctrl_alt("f12")), Ok("Control+Alt+F12".into()));
        assert_eq!(shortcut(ctrl_alt("up")), Ok("Control+Alt+ArrowUp".into()));
        assert_eq!(
            shortcut(Pressed {
                shift: true,
                windows: true,
                ..press("a")
            }),
            Ok("Shift+Super+KeyA".into())
        );
        assert_eq!(shortcut(ctrl_alt("f0")), Err(Refusal::Unsupported));
        assert_eq!(shortcut(ctrl_alt("f25")), Err(Refusal::Unsupported));
        assert_eq!(shortcut(ctrl_alt("!")), Err(Refusal::Unsupported));
        assert_eq!(shortcut(ctrl_alt("enter")), Err(Refusal::Unsupported));
        assert_eq!(shortcut(press("m")), Err(Refusal::NeedsModifier));
        assert_eq!(shortcut(ctrl_alt("shift")), Err(Refusal::Incomplete));
        assert_eq!(
            shortcut(Pressed {
                shift: true,
                ..press("m")
            }),
            Err(Refusal::NeedsModifier)
        );
        assert_eq!(
            shortcut(Pressed {
                alt: true,
                ..press("f4")
            }),
            Err(Refusal::Reserved)
        );
        assert_eq!(
            shortcut(Pressed {
                control: true,
                ..press("3")
            }),
            Err(Refusal::AppKey)
        );
        assert!(shortcut(Pressed {
            control: true,
            shift: true,
            ..press("3")
        })
        .is_ok());
    }

    #[test]
    fn assigning_keeps_order_and_refuses_overlaps() {
        let saved = defaults();
        let next = assign(&saved, &Action::MuteToggle, Some("Control+Alt+KeyM".into())).unwrap();
        assert_eq!(next[0].shortcut, "Control+Alt+KeyM");
        assert_eq!(next[1], saved[1]);
        assert_eq!(
            assign(&saved, &Action::Preset("雑談".into()), Some("Alt+P".into())),
            Err(Refusal::Taken(Action::BypassToggle))
        );
        assert_eq!(
            assign(&saved, &Action::MuteToggle, Some("Alt+KeyM".into())),
            Ok(saved.clone())
        );
        assert_eq!(
            assign(&saved, &Action::BypassToggle, None).unwrap().len(),
            1
        );
        assert_eq!(
            assign(&saved, &Action::Preset("雑談".into()), None),
            Ok(saved.clone())
        );
        let full: Vec<Binding> = Action::FIXED[..MAX]
            .iter()
            .enumerate()
            .map(|(i, action)| Binding {
                action: action.clone(),
                shortcut: format!("Alt+Digit{i}"),
            })
            .collect();
        assert_eq!(
            assign(&full, &Action::FIXED[MAX], Some("Alt+KeyZ".into())),
            Err(Refusal::TooMany)
        );
        assert!(assign(&full, &Action::FIXED[0], Some("Alt+KeyZ".into())).is_ok());
    }

    #[test]
    fn every_listed_key_and_modifier_set_can_be_chosen() {
        for key in LIST_KEYS {
            assert!(code(key).is_ok(), "{key}");
        }
        for modifiers in LIST_MODIFIERS {
            assert!(shortcut(Pressed {
                key: "m",
                ..modifiers
            })
            .is_ok());
        }
        assert_eq!(modifiers_label(LIST_MODIFIERS[5]), "Ctrl + Alt + Shift");
        assert_eq!(key_label("pageup"), "PageUp");
        assert_eq!(key_label("up"), "↑");
        assert_eq!(key_label("q"), "Q");
    }

    #[test]
    fn every_action_round_trips_its_saved_name() {
        for action in Action::FIXED
            .into_iter()
            .chain([Action::Preset("バラード: ロック".into())])
        {
            assert_eq!(Action::parse(&action.name()), Some(action));
        }
    }

    #[test]
    fn presets_get_their_rows_and_follow_renames() {
        let presets = ["歌".to_owned(), "雑談".to_owned()];
        let rows = rows(&presets);
        assert_eq!(rows.len(), Action::FIXED.len() + 2);
        assert_eq!(rows[2], Action::Preset("歌".into()));
        assert_eq!(rows[4], Action::NoiseToggle);
        assert_eq!(Action::parse("preset: "), None);
        assert_eq!(Action::parse("singingOn"), None);
        let (pairs, changed) = upgrade(
            vec![
                pair("singingOn", "Alt+KeyS"),
                pair("talkOn", "Alt+KeyT"),
                pair("muteOn", "Alt+KeyM"),
            ],
            Some("歌"),
            None,
        );
        assert!(changed);
        assert_eq!(
            pairs,
            vec![pair("preset:歌", "Alt+KeyS"), pair("muteOn", "Alt+KeyM")]
        );
        assert!(!upgrade(vec![pair("muteOn", "Alt+KeyM")], None, None).1);
        let saved = vec![Binding {
            action: Action::Preset("歌".into()),
            shortcut: "Alt+KeyS".into(),
        }];
        assert_eq!(
            rename_preset(&saved, "歌", "バラード")[0].action,
            Action::Preset("バラード".into())
        );
        assert!(drop_preset(&saved, "歌").is_empty());
        assert_eq!(drop_preset(&saved, "雑談"), saved);
    }

    #[test]
    fn gain_steps_by_one_percent_within_range() {
        assert!((gain_step(1.0, true) - 1.01).abs() < 1e-6);
        assert_eq!(gain_step(0.0, false), 0.0);
        assert_eq!(gain_step(2.0, true), 2.0);
    }
}

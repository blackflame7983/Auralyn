//! OBS のシーン連動。
//! シーンが替わったら、同じ名前のプリセットか、シーンごとに選んだプリセットへ切り替える。方式は1つだけ。
//! 接続・再接続のときは切り替えず、OBS で実際にシーンが替わったときだけ動く。

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Strategy {
    #[default]
    None,
    /// シーンと同じ名前のプリセットへ切り替える。
    Profile,
    /// シーンごとに選んだプリセットへ切り替える。
    Mode,
}

impl Strategy {
    pub const ALL: [Strategy; 3] = [Strategy::None, Strategy::Profile, Strategy::Mode];

    /// 保存するときの名前。
    pub fn key(self) -> &'static str {
        match self {
            Strategy::None => "none",
            Strategy::Profile => "preset",
            Strategy::Mode => "mode",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.key() == key)
    }
}

/// 保存した連動。無ければ連動しない。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Routing {
    pub strategy: Strategy,
    pub enabled: bool,
    /// シーン名と切り替え先のプリセット名。シーンごとに選ぶ方式だけが使う。
    pub scenes: Vec<(String, String)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Issue {
    /// シーン名が空か、同じ名前が2つある。
    Names,
    /// プリセットを選んでいない行がある。
    Preset,
}

impl Routing {
    /// 入力から保存する形を作る。シーン名は前後の空白を除く。「連動なし」なら有効にしない。
    /// 割り当てはシーンごとに選ぶ方式でだけ確かめる（ほかの方式では見えないので、空・重複・未選択の行は黙って外す）。
    pub fn checked(
        strategy: Strategy,
        enabled: bool,
        rows: &[(String, String)],
    ) -> Result<Routing, Issue> {
        let mut scenes: Vec<(String, String)> = rows
            .iter()
            .map(|(name, preset)| (name.trim().to_string(), preset.clone()))
            .collect();
        if strategy != Strategy::Mode {
            let mut kept: Vec<(String, String)> = Vec::new();
            for (name, preset) in scenes {
                if !name.is_empty()
                    && !preset.is_empty()
                    && kept.iter().all(|(other, _)| *other != name)
                {
                    kept.push((name, preset));
                }
            }
            scenes = kept;
        }
        let blank = scenes.iter().any(|(name, _)| name.is_empty());
        let repeated = scenes
            .iter()
            .enumerate()
            .any(|(i, (name, _))| scenes[..i].iter().any(|(other, _)| other == name));
        if blank || repeated {
            return Err(Issue::Names);
        }
        if scenes.iter().any(|(_, preset)| preset.is_empty()) {
            return Err(Issue::Preset);
        }
        Ok(Routing {
            strategy,
            enabled: enabled && strategy != Strategy::None,
            scenes,
        })
    }

    /// シーンが替わったときの切り替え先のプリセット名。割り当ての無いシーンでは何もしない。
    /// 同じ名前の方式では、そのプリセットがあるかは呼ぶ側が確かめる（無ければ何もしない）。
    pub fn action(&self, scene: &str) -> Option<String> {
        if !self.enabled {
            return None;
        }
        match self.strategy {
            Strategy::None => None,
            Strategy::Profile => Some(scene.to_string()),
            Strategy::Mode => self
                .scenes
                .iter()
                .find(|(name, _)| name == scene)
                .map(|(_, preset)| preset.clone()),
        }
    }

    /// プリセットの名前を変えたら、そこへの割り当ても付け替える。変えたら `true`。
    pub fn rename_preset(&mut self, from: &str, to: &str) -> bool {
        let mut changed = false;
        for (_, preset) in &mut self.scenes {
            if preset == from {
                *preset = to.to_string();
                changed = true;
            }
        }
        changed
    }

    /// プリセットを消したら、そこへの割り当ても外す。変えたら `true`。
    pub fn drop_preset(&mut self, name: &str) -> bool {
        let before = self.scenes.len();
        self.scenes.retain(|(_, preset)| preset != name);
        self.scenes.len() != before
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(scene: &str, preset: &str) -> (String, String) {
        (scene.to_string(), preset.to_string())
    }

    #[test]
    fn keys_round_trip_and_match_the_saved_names() {
        for strategy in Strategy::ALL {
            assert_eq!(Strategy::from_key(strategy.key()), Some(strategy));
        }
        assert_eq!(Strategy::Profile.key(), "preset");
        assert_eq!(Strategy::from_key("other"), None);
    }

    #[test]
    fn blank_or_repeated_scene_names_and_unchosen_presets_are_refused() {
        assert_eq!(
            Routing::checked(Strategy::Mode, true, &[row(" ", "歌")]),
            Err(Issue::Names)
        );
        assert_eq!(
            Routing::checked(Strategy::Mode, true, &[row("歌", "歌"), row(" 歌 ", "歌")]),
            Err(Issue::Names)
        );
        assert_eq!(
            Routing::checked(Strategy::Mode, true, &[row("歌", "")]),
            Err(Issue::Preset)
        );
        let ok = Routing::checked(Strategy::Mode, true, &[row(" 歌 ", "バラード")]).unwrap();
        assert_eq!(ok.scenes, vec![row("歌", "バラード")]);
    }

    #[test]
    fn hidden_rows_do_not_block_saving_other_strategies() {
        let rows = [
            row("", "歌"),
            row("歌", "歌"),
            row("歌", "雑談"),
            row("雑談", ""),
        ];
        let saved = Routing::checked(Strategy::Profile, true, &rows).unwrap();
        assert_eq!(saved.scenes, vec![row("歌", "歌")]);
        assert_eq!(
            Routing::checked(Strategy::Mode, true, &rows),
            Err(Issue::Names)
        );
    }

    #[test]
    fn only_enabled_routing_acts_and_none_is_never_enabled() {
        let rows = [row("Talk", "雑談")];
        let off = Routing::checked(Strategy::Mode, false, &rows).unwrap();
        assert_eq!(off.action("Talk"), None);
        let none = Routing::checked(Strategy::None, true, &rows).unwrap();
        assert!(!none.enabled);
        let chosen = Routing::checked(Strategy::Mode, true, &rows).unwrap();
        assert_eq!(chosen.action("Talk"), Some("雑談".into()));
        assert_eq!(chosen.action("Other"), None);
        let same = Routing::checked(Strategy::Profile, true, &[]).unwrap();
        assert_eq!(same.action("Live"), Some("Live".into()));
    }

    #[test]
    fn renaming_or_deleting_a_preset_follows_the_assignments() {
        let mut routing =
            Routing::checked(Strategy::Mode, true, &[row("A", "歌"), row("B", "雑談")]).unwrap();
        assert!(routing.rename_preset("歌", "バラード"));
        assert!(!routing.rename_preset("無い", "x"));
        assert!(routing.drop_preset("雑談"));
        assert!(!routing.drop_preset("雑談"));
        assert_eq!(routing.scenes, vec![row("A", "バラード")]);
    }
}

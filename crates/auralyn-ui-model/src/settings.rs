//! 設定の画面の区切りと、使い道ごとの並び。

/// 設定の区切り。1つずつ画面に出す。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    /// 音楽鑑賞だけ：表示・起動・Windows との連携をまとめた、はじめのタブ。
    General,
    /// 声だけ。音楽鑑賞では `General` に入る。
    Appearance,
    /// 声だけ。
    Obs,
    /// 声だけ。
    Shortcuts,
    /// 音楽鑑賞だけ。声は左のレールの「接続」と「VST」が受け持つ。
    Connect,
    Plugins,
    System,
    /// 左のレールの「ヘルプ」（F1）で開く。
    Help,
}

impl Section {
    /// 声の子の列。
    pub const VOICE: [Section; 5] = [
        Section::Appearance,
        Section::Obs,
        Section::Shortcuts,
        Section::System,
        Section::Help,
    ];

    /// 音楽鑑賞の上部のタブ。
    pub const MUSIC_TABS: [Section; 4] = [
        Section::General,
        Section::Connect,
        Section::Plugins,
        Section::System,
    ];

    /// はじめに開く区切り。
    pub fn first(music: bool) -> Section {
        if music {
            Self::MUSIC_TABS[0]
        } else {
            Self::VOICE[0]
        }
    }

    /// 音楽鑑賞のタブか。ヘルプはタブに入れないので、開いている間はタブを出さず題名で示す。
    pub fn is_music_tab(self) -> bool {
        Self::MUSIC_TABS.contains(&self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listening_settings_open_on_general_and_keep_help_out_of_the_tabs() {
        assert_eq!(
            Section::MUSIC_TABS,
            [
                Section::General,
                Section::Connect,
                Section::Plugins,
                Section::System
            ]
        );
        assert_eq!(Section::first(true), Section::General);
        assert!(!Section::Help.is_music_tab());
    }

    #[test]
    fn voice_settings_keep_their_list_and_open_on_appearance() {
        assert_eq!(
            Section::VOICE,
            [
                Section::Appearance,
                Section::Obs,
                Section::Shortcuts,
                Section::System,
                Section::Help
            ]
        );
        assert_eq!(Section::first(false), Section::Appearance);
    }
}

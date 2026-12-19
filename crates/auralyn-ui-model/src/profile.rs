//! プリセット（`presets/` のファイル）：一覧に出すもの、並び、保存する名前。
//! 以前の「構成」と「歌・雑談」は、ここにまとめた（歌・雑談は役目を持つプリセットとして残る）。
//!
//! GPUI 版が読み書きするのは、VST の並び・ノイズ低減・声を整える設定だけ（接続は変えない）。
//! そのどれも持たない構成（接続だけの構成）は、適用しても何も変わらないので一覧に出さない。

use crate::live_modes::Mode;

/// 適用の前に自動で取る退避の名前。
pub const BACKUP_NAME: &str = "__backup_previous";
/// 保存できるプリセットの数。移行や読み込みで超えたものは消さず、減るまで新しく保存させない。
pub const MAX_PRESETS: usize = 10;
/// 名前の長さ（文字数）。帯の札に収まる長さ。
pub const MAX_NAME_CHARS: usize = 16;

/// 構成の一覧の1行。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub has_plugins: bool,
    pub has_noise: bool,
    pub has_effects: bool,
    /// 適用の前に自動で取った退避（「直前の状態に戻す」）。
    pub is_backup: bool,
}

impl Entry {
    fn applicable(&self) -> bool {
        self.has_plugins || self.has_noise || self.has_effects
    }

    /// 一覧に出す。退避と、接続だけの構成は出さない。
    pub fn listed(&self) -> bool {
        !self.is_backup && self.applicable()
    }
}

/// プリセットの並びと、歌・雑談の役目（ショートカットと OBS のシーン連動が切り替える先）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Order {
    pub names: Vec<String>,
    pub singing: Option<String>,
    pub talk: Option<String>,
}

impl Order {
    /// その役目のプリセットの名前。
    pub fn role(&self, mode: Mode) -> Option<&str> {
        match mode {
            Mode::Singing => self.singing.as_deref(),
            Mode::Talk => self.talk.as_deref(),
        }
    }

    pub fn set_role(&mut self, mode: Mode, name: String) {
        self.add(name.clone());
        match mode {
            Mode::Singing => self.singing = Some(name),
            Mode::Talk => self.talk = Some(name),
        }
    }

    /// 並びの末尾に足す（もうあれば動かさない）。
    pub fn add(&mut self, name: String) {
        if !self.names.contains(&name) {
            self.names.push(name);
        }
    }

    /// 消したプリセットを並びと役目から外す。
    pub fn remove(&mut self, name: &str) {
        self.names.retain(|known| known != name);
        for role in [&mut self.singing, &mut self.talk] {
            if role.as_deref() == Some(name) {
                *role = None;
            }
        }
    }

    /// 名前を変えたプリセットを、並びと役目でも置き換える。
    pub fn rename(&mut self, from: &str, to: &str) {
        for name in self
            .names
            .iter_mut()
            .chain(self.singing.as_mut())
            .chain(self.talk.as_mut())
        {
            if name == from {
                *name = to.to_owned();
            }
        }
    }

    /// 見えている並び（`shown`）で、そのプリセットを1つ上か下へ動かす。並びはこのとき見えている順で書き直す。
    pub fn shift(&mut self, shown: &[String], name: &str, up: bool) {
        let mut names = shown.to_vec();
        let Some(at) = names.iter().position(|known| known == name) else {
            return;
        };
        let to = if up { at.checked_sub(1) } else { Some(at + 1) };
        if let Some(to) = to.filter(|&to| to < names.len()) {
            names.swap(at, to);
        }
        self.names = names;
    }

    /// 一覧を並びの順にする。並びに無いものは、元の順のまま末尾に置く。
    pub fn sort(&self, mut entries: Vec<Entry>) -> Vec<Entry> {
        entries.sort_by_key(|entry| {
            self.names
                .iter()
                .position(|name| *name == entry.name)
                .unwrap_or(usize::MAX)
        });
        entries
    }
}

/// 選べるプリセットの名前。退避と、接続だけの構成は出さない。
pub fn choices(entries: &[Entry]) -> Vec<String> {
    entries
        .iter()
        .filter(|entry| entry.listed())
        .map(|entry| entry.name.clone())
        .collect()
}

/// 直前の状態に戻すときに読む退避の名前。無ければ戻せない。
pub fn backup_name(entries: &[Entry]) -> Option<&str> {
    entries
        .iter()
        .find(|entry| entry.is_backup && entry.applicable())
        .map(|entry| entry.name.as_str())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameIssue {
    Empty,
    /// `MAX_NAME_CHARS` より長い。
    TooLong,
    /// もう `MAX_PRESETS` 個ある。
    Full,
    /// 同じ名前がある（上書きはさせない。退避の名前は、まだ退避が無くても使わせない）。Windows のファイル名と同じく、大文字・小文字は区別しない。
    Exists,
}

/// 入力から保存する名前を作る。前後の空白は除く。使えない文字は保存のときにエンジンが断る。
pub fn save_name(input: &str, entries: &[Entry]) -> Result<String, NameIssue> {
    let name = input.trim();
    if name.is_empty() {
        Err(NameIssue::Empty)
    } else if taken(name, entries) {
        Err(NameIssue::Exists)
    } else if name.chars().count() > MAX_NAME_CHARS {
        Err(NameIssue::TooLong)
    } else if choices(entries).len() >= MAX_PRESETS {
        Err(NameIssue::Full)
    } else {
        Ok(name.to_owned())
    }
}

fn taken(name: &str, entries: &[Entry]) -> bool {
    name.to_lowercase() == BACKUP_NAME
        || entries
            .iter()
            .any(|entry| entry.name.to_lowercase() == name.to_lowercase())
}

/// 名前を変えるときの名前。自分の今の名前とは比べない。数の上限は見ない（増えないので）。
pub fn rename_name(input: &str, from: &str, entries: &[Entry]) -> Result<String, NameIssue> {
    let others: Vec<Entry> = entries
        .iter()
        .filter(|entry| entry.name != from)
        .cloned()
        .collect();
    match save_name(input, &others) {
        Err(NameIssue::Full) => Ok(input.trim().to_owned()),
        result => result,
    }
}

/// 複製の名前（「元の名前 (2)」から順に空きを探す）。長さの上限に収まるように元の名前を縮める。
pub fn duplicate_name(source: &str, entries: &[Entry]) -> Result<String, NameIssue> {
    if choices(entries).len() >= MAX_PRESETS {
        return Err(NameIssue::Full);
    }
    let mut number = 2usize;
    loop {
        let suffix = format!(" ({number})");
        let base: String = source
            .chars()
            .take(MAX_NAME_CHARS.saturating_sub(suffix.len()))
            .collect();
        match save_name(&format!("{}{suffix}", base.trim_end()), entries) {
            Err(NameIssue::Exists) => number += 1,
            result => return result,
        }
    }
}

/// 歌・雑談を移すときの名前。候補の先頭から空いている名前を使い、どれも埋まっていれば最後の候補に番号を付ける。
/// 数の上限は見ない（移行では何も捨てない）。
pub fn free_name(candidates: &[&str], entries: &[Entry]) -> String {
    candidates
        .iter()
        .find(|name| !taken(name, entries))
        .map(|name| (*name).to_owned())
        .unwrap_or_else(|| {
            let last = candidates.last().copied().unwrap_or("Preset");
            (2..)
                .map(|n| format!("{last}{n}"))
                .find(|name| !taken(name, entries))
                .unwrap_or_default()
        })
}

/// ファイルから読み込まなかった理由。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImportIssue {
    /// 構成のファイルとして読めない（名前が無いときも）。
    Invalid,
    /// 同じ名前の構成がある（上書きしない）。
    Exists(String),
    /// 接続だけの構成。GPUI 版では一覧に出ず、適用しても何も変わらない。
    NothingToApply,
    /// 名前が `MAX_NAME_CHARS` より長い。
    TooLong,
    /// もう `MAX_PRESETS` 個ある。
    Full,
}

/// ファイルの中の構成を取り込む名前。名前の規則は保存と同じ。
pub fn import_name(file: &Entry, entries: &[Entry]) -> Result<String, ImportIssue> {
    if !file.applicable() {
        return Err(ImportIssue::NothingToApply);
    }
    save_name(&file.name, entries).map_err(|issue| match issue {
        NameIssue::Empty => ImportIssue::Invalid,
        NameIssue::Exists => ImportIssue::Exists(file.name.trim().to_owned()),
        NameIssue::TooLong => ImportIssue::TooLong,
        NameIssue::Full => ImportIssue::Full,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, plugins: bool, is_backup: bool) -> Entry {
        Entry {
            name: name.into(),
            has_plugins: plugins,
            has_noise: false,
            has_effects: false,
            is_backup,
        }
    }

    #[test]
    fn backups_and_device_only_setups_are_not_offered() {
        let entries = [
            entry("Talk", true, false),
            entry("Devices only", false, false),
            entry("__backup_previous", true, true),
        ];
        assert_eq!(choices(&entries), ["Talk"]);
        assert_eq!(backup_name(&entries), Some("__backup_previous"));
        assert_eq!(backup_name(&entries[..2]), None);
    }

    #[test]
    fn names_are_trimmed_and_never_overwrite() {
        let entries = [
            entry("Talk", true, false),
            entry("__backup_previous", true, true),
        ];
        assert_eq!(save_name("  Sing ", &entries), Ok("Sing".into()));
        assert_eq!(save_name("   ", &entries), Err(NameIssue::Empty));
        assert_eq!(save_name("Talk ", &entries), Err(NameIssue::Exists));
        assert_eq!(save_name("talk", &entries), Err(NameIssue::Exists));
        assert_eq!(
            save_name("__backup_previous", &entries),
            Err(NameIssue::Exists)
        );
        assert_eq!(save_name("__Backup_Previous", &[]), Err(NameIssue::Exists));
    }

    #[test]
    fn names_are_limited_in_length_and_count() {
        assert_eq!(save_name(&"あ".repeat(16), &[]), Ok("あ".repeat(16)));
        assert_eq!(save_name(&"あ".repeat(17), &[]), Err(NameIssue::TooLong));
        let full: Vec<Entry> = (0..MAX_PRESETS)
            .map(|n| entry(&format!("P{n}"), true, false))
            .collect();
        assert_eq!(save_name("New", &full), Err(NameIssue::Full));
        assert_eq!(save_name("New", &full[1..]), Ok("New".into()));
        assert_eq!(
            import_name(&entry("New", true, false), &full),
            Err(ImportIssue::Full)
        );
        // 退避と接続だけの構成は数えない。
        let mut with_backup = full[1..].to_vec();
        with_backup.push(entry("__backup_previous", true, true));
        with_backup.push(entry("Devices only", false, false));
        assert_eq!(save_name("New", &with_backup), Ok("New".into()));
    }

    #[test]
    fn renaming_ignores_the_own_name_and_the_count() {
        let full: Vec<Entry> = (0..MAX_PRESETS)
            .map(|n| entry(&format!("P{n}"), true, false))
            .collect();
        assert_eq!(rename_name(" p0 ", "P0", &full), Ok("p0".into()));
        assert_eq!(rename_name("New", "P0", &full), Ok("New".into()));
        assert_eq!(rename_name("P1", "P0", &full), Err(NameIssue::Exists));
        assert_eq!(rename_name("", "P0", &full), Err(NameIssue::Empty));
    }

    #[test]
    fn duplicates_are_numbered_from_two() {
        let mut entries = vec![entry("Talk", true, false)];
        assert_eq!(duplicate_name("Talk", &entries), Ok("Talk (2)".into()));
        entries.push(entry("Talk (2)", true, false));
        assert_eq!(duplicate_name("Talk", &entries), Ok("Talk (3)".into()));
        // Windows のファイル名と同じく、大文字・小文字は区別しない。
        entries.push(entry("TALK (3)", true, false));
        assert_eq!(duplicate_name("talk", &entries), Ok("talk (4)".into()));
        // 一覧に出ない構成の名前も使わない。
        entries.push(entry("Talk (4)", false, false));
        assert_eq!(duplicate_name("Talk", &entries), Ok("Talk (5)".into()));
    }

    #[test]
    fn long_names_are_shortened_on_character_boundaries() {
        for source in ["あ".repeat(16), "a".repeat(16), "🎤".repeat(16)] {
            let mut entries = vec![entry(&source, true, false)];
            for number in 2..4 {
                let name = duplicate_name(&source, &entries).unwrap();
                let base: String = source.chars().take(12).collect();
                assert_eq!(name, format!("{base} ({number})"));
                assert_eq!(name.chars().count(), MAX_NAME_CHARS);
                entries.push(entry(&name, true, false));
            }
        }
        // 縮めた末尾の空白は詰める。
        assert_eq!(
            duplicate_name("abcdefghijk lmnop", &[]),
            Ok("abcdefghijk (2)".into())
        );
    }

    #[test]
    fn duplicating_needs_room_for_one_more() {
        let mut full: Vec<Entry> = (0..MAX_PRESETS)
            .map(|n| entry(&format!("P{n}"), true, false))
            .collect();
        assert_eq!(duplicate_name("P0", &full), Err(NameIssue::Full));
        full.pop();
        full.push(entry("__backup_previous", true, true));
        assert_eq!(duplicate_name("P0", &full), Ok("P0 (2)".into()));
    }

    #[test]
    fn renames_and_moves_rewrite_the_order() {
        let mut order = Order {
            names: vec!["A".into()],
            singing: Some("A".into()),
            talk: None,
        };
        order.rename("A", "Z");
        assert_eq!(order.names, ["Z"]);
        assert_eq!(order.singing.as_deref(), Some("Z"));
        let shown: Vec<String> = ["Z", "B", "C"].map(String::from).to_vec();
        order.shift(&shown, "B", true);
        assert_eq!(order.names, ["B", "Z", "C"]);
        order.shift(&shown, "C", false);
        assert_eq!(order.names, ["Z", "B", "C"]);
    }

    #[test]
    fn migrated_names_avoid_existing_presets() {
        let entries = [entry("歌", true, false), entry("歌モード", true, false)];
        assert_eq!(free_name(&["雑談", "雑談モード"], &entries), "雑談");
        assert_eq!(free_name(&["歌", "歌モード"], &entries[..1]), "歌モード");
        assert_eq!(free_name(&["歌", "歌モード"], &entries), "歌モード2");
    }

    #[test]
    fn the_order_puts_listed_presets_first_and_drops_removed_roles() {
        let mut order = Order::default();
        order.add("B".into());
        order.set_role(Mode::Talk, "C".into());
        order.add("B".into());
        assert_eq!(order.names, ["B", "C"]);
        assert_eq!(order.role(Mode::Talk), Some("C"));
        let sorted = order.sort(vec![
            entry("A", true, false),
            entry("C", true, false),
            entry("B", true, false),
        ]);
        let names: Vec<&str> = sorted.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["B", "C", "A"]);
        order.remove("C");
        assert_eq!(order.names, ["B"]);
        assert_eq!(order.role(Mode::Talk), None);
    }

    #[test]
    fn imports_keep_the_file_name_but_never_overwrite() {
        let entries = [entry("Talk", true, false)];
        assert_eq!(
            import_name(&entry(" Sing ", true, false), &entries),
            Ok("Sing".into())
        );
        assert_eq!(
            import_name(&entry("talk", true, false), &entries),
            Err(ImportIssue::Exists("talk".into()))
        );
        assert_eq!(
            import_name(&entry("__backup_previous", true, true), &[]),
            Err(ImportIssue::Exists("__backup_previous".into()))
        );
        assert_eq!(
            import_name(&entry("", true, false), &entries),
            Err(ImportIssue::Invalid)
        );
        assert_eq!(
            import_name(&entry("Devices only", false, false), &entries),
            Err(ImportIssue::NothingToApply)
        );
    }
}

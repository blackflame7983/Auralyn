//! VST の画面：追加の候補と、並びの入れ替え。
//!
//! 音は並びの上から順に通る。候補はエンジンのスキャン結果（名前・メーカー・カテゴリ・パス）。

/// スキャンで見つかった VST の1クラス。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub name: String,
    /// 空はメーカー不明。
    pub vendor: String,
    pub category: Option<String>,
    pub path: String,
    pub class_id: Option<String>,
    /// 空はバージョン不明。
    pub version: String,
}

/// スキャンで読み込めなかった VST。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScanFailure {
    pub path: String,
    pub name: String,
    pub reason: String,
}

/// 画面に出す VST の並び。エンジンが保存した並びを読み終えて届けるまでは、空でなく「まだ読んでいない」。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Rack<T> {
    Loading,
    Listed(Vec<T>),
}

/// 並びに枠が無い理由。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Vacant {
    Loading,
    Empty,
}

impl<T> Rack<T> {
    /// 届いている枠。まだ読んでいない間は空なので、「無い」と伝える前に [`Rack::vacant`] を見る。
    pub fn slots(&self) -> &[T] {
        match self {
            Rack::Loading => &[],
            Rack::Listed(slots) => slots,
        }
    }

    /// 枠が無ければ、その理由。
    pub fn vacant(&self) -> Option<Vacant> {
        match self {
            Rack::Loading => Some(Vacant::Loading),
            Rack::Listed(slots) => slots.is_empty().then_some(Vacant::Empty),
        }
    }
}

/// VST を探した様子。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Scan {
    /// まだ一度も探していない。
    #[default]
    NotYet,
    Scanning,
    /// 探している間に、もう一度頼まれた（探すフォルダーを変えたなど）。
    Queued,
    Finished,
    /// 最後まで探せなかった。
    Failed,
}

impl Scan {
    /// 探すよう頼む。今すぐ始めるなら `true`。
    /// ホストは同時に1つしか探せないので、探している間に頼まれた分は、終わったあとの1回にまとめる。
    pub fn request(&mut self) -> bool {
        let start = !self.scanning();
        *self = if start { Scan::Scanning } else { Scan::Queued };
        start
    }

    /// 結果が届いた。頼まれていた探し直しを始めるなら `true`（届いたのは変える前の構成の結果なので、出さない）。
    pub fn restart(&mut self) -> bool {
        let queued = *self == Scan::Queued;
        if queued {
            *self = Scan::Scanning;
        }
        queued
    }

    pub fn scanning(self) -> bool {
        matches!(self, Scan::Scanning | Scan::Queued)
    }
}

/// 探し終えたあとに出す、次の1手。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScanResult {
    /// 見つかった件数。エフェクトで追加できる。
    Found(usize),
    /// 1件も無い。VST3 を入れるか、入れた場所を足す必要がある。
    NoneInstalled,
    /// 1件も無いが、探せなかったフォルダーがある。入っていないとは言えない。
    CheckFolders,
}

/// 探し終えたあとに出すこと。探せなかったときは、前の一覧の件数を今の結果のように出さない。
/// 見つかったものがすべて読み込めなかったときは、無いとは言わない（理由は「読み込めなかった VST」に出る）。
/// `skipped` は、見つからない・使えないために探さなかったフォルダーの数。
pub fn scan_result(
    scan: Scan,
    found: usize,
    failures: usize,
    skipped: usize,
) -> Option<ScanResult> {
    match (scan, found, failures) {
        (Scan::Finished, 0, 0) if skipped > 0 => Some(ScanResult::CheckFolders),
        (Scan::Finished, 0, 0) => Some(ScanResult::NoneInstalled),
        (Scan::Finished, 1.., _) => Some(ScanResult::Found(found)),
        _ => None,
    }
}

/// 読み込めなかった VST の呼び名。パスのファイル名から拡張子を除き、取れなければパスのまま。
pub fn failure_name(path: &str) -> String {
    let file = path
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default();
    let stem = file.rsplit_once('.').map_or(file, |(stem, _)| stem);
    if stem.is_empty() {
        path.to_owned()
    } else {
        stem.to_owned()
    }
}

/// 種類の表示から外す、VST3 の大きな区分と声の数。
const BROAD: [&str; 4] = ["Fx", "Instrument", "Mono", "Stereo"];

impl Candidate {
    /// 一覧に出す名前。同じ名前の VST を見分けられるよう、メーカーと種類を添える。
    pub fn title(&self) -> String {
        let mut title = self.name.clone();
        if !self.vendor.is_empty() {
            title = format!("{title} — {}", self.vendor);
        }
        match self.kind() {
            Some(kind) => format!("{title} · {kind}"),
            None => title,
        }
    }

    /// 種類（VST3 の分類「Fx|Dynamics」の「Dynamics」）。大きな区分と声の数（[`BROAD`]）は外し、それしか無ければ `None`。
    pub fn kind(&self) -> Option<String> {
        let parts: Vec<&str> = self
            .category
            .as_deref()?
            .split('|')
            .map(str::trim)
            .filter(|part| !part.is_empty() && !BROAD.contains(part))
            .collect();
        (!parts.is_empty()).then(|| parts.join(" / "))
    }

    /// 検索：名前・メーカー・カテゴリのどれかに、大文字小文字を区別せずに含まれる。空の検索はすべてに合う。
    pub fn matches(&self, query: &str) -> bool {
        let query = query.trim().to_lowercase();
        [
            Some(self.name.as_str()),
            Some(self.vendor.as_str()),
            self.category.as_deref(),
        ]
        .into_iter()
        .flatten()
        .any(|field| field.to_lowercase().contains(&query))
    }
}

/// `from` の項目を `to` の位置へ動かす（間の項目は1つずつずれる）。同じ位置・範囲の外なら動かさず `false`。
/// 上へ・下へのボタンは隣の位置、ドラッグは落とした枠の位置を `to` にする。
pub fn place<T>(items: &mut Vec<T>, from: usize, to: usize) -> bool {
    if from == to || from >= items.len() || to >= items.len() {
        return false;
    }
    let item = items.remove(from);
    items.insert(to, item);
    true
}

/// ドラッグで `from` の項目を `to` の枠へ落とすと、その枠の下に入るか（[`place`] の結果）。
/// 下へ動かすと落とした枠の下に、上へ動かすと上に入る。差し込む線はこの側の縁に引く。
pub fn lands_below(from: usize, to: usize) -> bool {
    from < to
}

/// ドラッグ中の `dragged` を、今の並び `items` の `to` の枠へ落とすと、その枠の下に入るか（[`lands_below`]）。
/// 持ち上げたあとに並びが変わっても、落としたときにエンジンが ID から引き直す今の位置で決める。
/// 並びに無い・自分の枠なら `None`（落とせない）。
pub fn drops_below<T: PartialEq>(items: &[T], dragged: &T, to: usize) -> Option<bool> {
    let from = items.iter().position(|item| item == dragged)?;
    (from != to && to < items.len()).then(|| lands_below(from, to))
}

/// 動かしたあとに子へ送る順。`items` は（ID, 子に読めているか）で、読めていない項目は並びには残すが、子へ送る順には入れない。
/// 動かせないなら `None`。
pub fn reordered<T: Clone>(items: &[(T, bool)], from: usize, to: usize) -> Option<Vec<T>> {
    let mut moved = items.to_vec();
    place(&mut moved, from, to).then(|| {
        moved
            .into_iter()
            .filter(|(_, loaded)| *loaded)
            .map(|(id, _)| id)
            .collect()
    })
}

/// 最近足した VST を覚えておく数。
pub const RECENT: usize = 8;

/// 足した VST の場所を、最近の並び（新しい順）の先頭へ置く。
pub fn remember(recent: &mut Vec<String>, path: &str) {
    recent.retain(|other| other != path);
    recent.insert(0, path.to_owned());
    recent.truncate(RECENT);
}

/// 最近足したものを新しい順に先頭へ。ほかは元の順のまま。
pub fn recent_first(candidates: &mut [Candidate], recent: &[String]) {
    candidates.sort_by_key(|c| {
        recent
            .iter()
            .position(|path| *path == c.path)
            .unwrap_or(RECENT)
    });
}

/// お気に入りにできる数。
pub const FAVORITES: usize = 64;

/// 同じファイルを指すか。Windows のパスなので、大文字・小文字は区別しない。
pub fn same_path(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

pub fn is_favorite(favorites: &[String], path: &str) -> bool {
    favorites.iter().any(|other| same_path(other, path))
}

/// お気に入りに足す・外す。返すのは切り替えたあとの状態。
/// [`FAVORITES`] 個あるときは足さずに `false`（前に選んだものは押し出さない）。
pub fn toggle_favorite(favorites: &mut Vec<String>, path: &str) -> bool {
    if is_favorite(favorites, path) {
        favorites.retain(|other| !same_path(other, path));
        false
    } else if favorites.len() >= FAVORITES {
        false
    } else {
        favorites.push(path.to_owned());
        true
    }
}

/// お気に入り（お気に入りの順）、最近足したもの（新しい順）、ほか（元の順）に並べる。
pub fn order_candidates(candidates: &mut [Candidate], favorites: &[String], recent: &[String]) {
    let at = |list: &[String], path: &str| list.iter().position(|other| same_path(other, path));
    candidates.sort_by_key(|c| match (at(favorites, &c.path), at(recent, &c.path)) {
        (Some(index), _) => (0, index),
        (None, Some(index)) => (1, index),
        (None, None) => (2, 0),
    });
}

/// 一覧に出す名前。お気に入りには印を付ける。
pub fn candidate_title(candidate: &Candidate, favorite: bool) -> String {
    if favorite {
        format!("★ {}", candidate.title())
    } else {
        candidate.title()
    }
}

/// 候補の一覧の幅。中身（`content`）に合わせ、入力欄（`field`）より狭くせず、欄を置いた行（`row`）より広げない。
/// 欄をまだ測っていなければ `None`（部品に任せる）。
pub fn menu_width(content: f32, field: f32, row: f32) -> Option<f32> {
    (field > 0.0).then(|| content.min(row).max(field))
}

/// VST ごとの音量の上限（200%）。
pub const MAX_GAIN: f32 = 2.0;

/// 音量の百分率（スライダーの値）を、エンジンへ送る倍率にする。0〜200% に収める。
pub fn gain_from_percent(percent: f32) -> f32 {
    (percent / 100.0).clamp(0.0, MAX_GAIN)
}

/// 倍率を、画面に出す整数の百分率にする。
pub fn gain_percent(gain: f32) -> f32 {
    (gain.clamp(0.0, MAX_GAIN) * 100.0).round()
}

/// その枠が音を消しているか。読めていない枠と、通していない（外した）枠は音に関わらない。
pub fn silences(loaded: bool, enabled: bool, muted: bool) -> bool {
    loaded && enabled && muted
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_menu_widens_to_its_names_within_the_row() {
        assert_eq!(menu_width(300.0, 200.0, 400.0), Some(300.0));
        // 短い名前だけなら欄と同じ幅、長すぎる名前は行の幅で止める。
        assert_eq!(menu_width(120.0, 200.0, 400.0), Some(200.0));
        assert_eq!(menu_width(900.0, 200.0, 400.0), Some(400.0));
        // 欄を測る前は部品に任せる。
        assert_eq!(menu_width(300.0, 0.0, 0.0), None);
    }

    #[test]
    fn only_a_loaded_enabled_muted_slot_silences() {
        assert!(silences(true, true, true));
        assert!(!silences(false, true, true));
        assert!(!silences(true, false, true));
        assert!(!silences(true, true, false));
    }

    fn candidate(name: &str, vendor: &str, category: Option<&str>) -> Candidate {
        Candidate {
            name: name.into(),
            vendor: vendor.into(),
            category: category.map(Into::into),
            path: format!("C:/VST3/{name}.vst3"),
            class_id: None,
            version: String::new(),
        }
    }

    fn paths(candidates: &[Candidate]) -> Vec<&str> {
        candidates.iter().map(|c| c.path.as_str()).collect()
    }

    #[test]
    fn favorites_toggle_ignoring_case_and_stop_at_the_limit() {
        let mut favorites = Vec::new();
        assert!(toggle_favorite(&mut favorites, "C:/VST3/A.vst3"));
        assert!(toggle_favorite(&mut favorites, "C:/VST3/B.vst3"));
        assert_eq!(favorites, ["C:/VST3/A.vst3", "C:/VST3/B.vst3"]);
        assert!(is_favorite(&favorites, "c:/vst3/a.VST3"));
        assert!(!is_favorite(&favorites, "C:/VST3/C.vst3"));
        assert!(!toggle_favorite(&mut favorites, "c:/vst3/a.vst3"));
        assert_eq!(favorites, ["C:/VST3/B.vst3"]);
        for i in 1..FAVORITES {
            assert!(toggle_favorite(&mut favorites, &format!("p{i}")));
        }
        assert!(!toggle_favorite(&mut favorites, "over"));
        assert_eq!(favorites.len(), FAVORITES);
        assert!(!is_favorite(&favorites, "over"));
        // いっぱいでも外せる。
        assert!(!toggle_favorite(&mut favorites, "p1"));
        assert_eq!(favorites.len(), FAVORITES - 1);
    }

    #[test]
    fn favorites_come_first_then_recent_and_the_rest_keep_their_order() {
        let mut candidates: Vec<Candidate> = ["x", "r2", "f2", "y", "r1", "f1"]
            .map(|path| Candidate {
                path: path.into(),
                ..candidate(path, "", None)
            })
            .to_vec();
        // お気に入りと最近の両方にあるものは、お気に入りの位置に出す。
        order_candidates(
            &mut candidates,
            &["F1".into(), "f2".into()],
            &["R1".into(), "f2".into(), "r2".into()],
        );
        assert_eq!(paths(&candidates), ["f1", "f2", "r1", "r2", "x", "y"]);
        // 1つのファイルに複数の VST があるときは、元の順のまま並ぶ。
        let mut shell: Vec<Candidate> = ["A", "B", "C"]
            .map(|name| Candidate {
                path: if name == "B" { "other" } else { "shell" }.into(),
                ..candidate(name, "", None)
            })
            .to_vec();
        order_candidates(&mut shell, &["shell".into()], &[]);
        let names: Vec<&str> = shell.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["A", "C", "B"]);
    }

    #[test]
    fn a_favorite_title_is_marked() {
        let c = candidate("Comp", "Acme", None);
        assert_eq!(candidate_title(&c, true), "★ Comp — Acme");
        assert_eq!(candidate_title(&c, false), c.title());
    }

    #[test]
    fn requests_during_a_scan_run_once_after_it_ends() {
        let mut scan = Scan::default();
        assert!(scan.request());
        assert!(!scan.restart(), "頼まれていなければ、届いた結果を出す");
        // 探している間に、探すフォルダーを2回変えた。
        assert!(!scan.request());
        assert!(!scan.request());
        assert!(scan.scanning());
        assert_eq!(scan_result(scan, 3, 0, 0), None);
        assert!(scan.restart());
        assert!(scan.scanning());
        assert!(!scan.restart());
        scan = Scan::Finished;
        assert!(scan.request());
    }

    #[test]
    fn an_unusable_folder_is_checked_before_installing_anything() {
        assert_eq!(
            scan_result(Scan::Finished, 0, 0, 1),
            Some(ScanResult::CheckFolders)
        );
        assert_eq!(
            scan_result(Scan::Finished, 3, 0, 1),
            Some(ScanResult::Found(3))
        );
    }

    #[test]
    fn only_a_finished_scan_says_what_it_found() {
        assert_eq!(
            scan_result(Scan::Finished, 3, 1, 0),
            Some(ScanResult::Found(3))
        );
        assert_eq!(
            scan_result(Scan::Finished, 0, 0, 0),
            Some(ScanResult::NoneInstalled)
        );
        // 見つかったが読み込めなかっただけなら、入れるようには勧めない。
        assert_eq!(scan_result(Scan::Finished, 0, 2, 0), None);
        for scan in [Scan::NotYet, Scan::Scanning, Scan::Failed] {
            assert_eq!(scan_result(scan, 3, 0, 0), None, "{scan:?}");
            assert_eq!(scan_result(scan, 0, 0, 0), None, "{scan:?}");
        }
    }

    #[test]
    fn a_failure_is_named_by_the_file_stem() {
        assert_eq!(failure_name(r"C:\VST3\Broken Verb.vst3"), "Broken Verb");
        assert_eq!(failure_name("C:/VST3/My.Comp.vst3"), "My.Comp");
        assert_eq!(failure_name("C:/VST3/Bundle.vst3/"), "Bundle");
        assert_eq!(failure_name("plain"), "plain");
        assert_eq!(failure_name("C:/VST3/.vst3"), "C:/VST3/.vst3");
        assert_eq!(failure_name(""), "");
    }

    #[test]
    fn title_adds_vendor_and_kind_only_when_known() {
        assert_eq!(candidate("Comp", "Acme", None).title(), "Comp — Acme");
        assert_eq!(candidate("Comp", "", None).title(), "Comp");
        assert_eq!(
            candidate("Comp", "Acme", Some("Fx|Dynamics")).title(),
            "Comp — Acme · Dynamics"
        );
        assert_eq!(candidate("Comp", "", Some("Fx")).title(), "Comp");
        assert_eq!(
            candidate("Verb", "", Some("Fx|Reverb|Spatial"))
                .kind()
                .as_deref(),
            Some("Reverb / Spatial")
        );
        assert_eq!(
            candidate("D", "", Some("Delay|Fx")).kind().as_deref(),
            Some("Delay")
        );
        assert_eq!(
            candidate("S", "", Some("Instrument|Synth|Stereo"))
                .kind()
                .as_deref(),
            Some("Synth")
        );
    }

    #[test]
    fn recent_adds_go_first_newest_first() {
        let mut recent = Vec::new();
        for path in ["a", "b", "a"] {
            remember(&mut recent, path);
        }
        assert_eq!(recent, ["a", "b"]);
        for i in 0..RECENT + 2 {
            remember(&mut recent, &format!("p{i}"));
        }
        assert_eq!(recent.len(), RECENT);
        let with_path = |path: &str| Candidate {
            path: path.into(),
            ..candidate(path, "", None)
        };
        let mut candidates = vec![
            with_path("x"),
            with_path("b"),
            with_path("y"),
            with_path("a"),
        ];
        recent_first(&mut candidates, &["a".into(), "b".into()]);
        let order: Vec<&str> = candidates.iter().map(|c| c.path.as_str()).collect();
        assert_eq!(order, ["a", "b", "x", "y"]);
    }

    #[test]
    fn search_looks_at_name_vendor_and_category_ignoring_case() {
        let c = candidate("ReaComp", "Cockos", Some("Fx|Dynamics"));
        assert!(c.matches("reacomp"));
        assert!(c.matches("COCKOS"));
        assert!(c.matches("dynamics"));
        assert!(c.matches("  "));
        assert!(!c.matches("reverb"));
    }

    #[test]
    fn place_moves_one_item_and_shifts_the_rest() {
        let mut items = vec!["a", "b", "c", "d"];
        assert!(place(&mut items, 0, 2));
        assert_eq!(items, ["b", "c", "a", "d"]);
        assert!(place(&mut items, 3, 0));
        assert_eq!(items, ["d", "b", "c", "a"]);
        assert!(!place(&mut items, 1, 1));
        assert!(!place(&mut items, 4, 0));
        assert!(!place(&mut items, 0, 4));
        assert_eq!(items, ["d", "b", "c", "a"]);
    }

    #[test]
    fn the_insertion_line_is_on_the_side_where_the_item_lands() {
        let items = ["a", "b", "c", "d"];
        for from in 0..items.len() {
            for to in (0..items.len()).filter(|to| *to != from) {
                let mut moved = items.to_vec();
                assert!(place(&mut moved, from, to));
                // 落とした枠は、動かした項目の線の側の隣に残る。
                let beside = if lands_below(from, to) {
                    moved[to - 1]
                } else {
                    moved[to + 1]
                };
                assert_eq!(beside, items[to], "{from} → {to}");
            }
        }
    }

    #[test]
    fn the_insertion_line_follows_the_list_when_it_changes_mid_drag() {
        // B を持ち上げたあとに、並びが [A, B, C] から [B, A, C] に変わった。持ち上げた位置（1）で決めると
        // A の上に線を引くが、エンジンは今の位置（0）から動かすので、B は A の下に入る。
        let now = ["b", "a", "c"];
        assert_eq!(drops_below(&now, &"b", 1), Some(true));
        let mut moved = now.to_vec();
        assert!(place(&mut moved, 0, 1));
        assert_eq!(moved, ["a", "b", "c"]);
        // 自分の枠と、並びから消えた項目は落とせない。
        assert_eq!(drops_below(&now, &"b", 0), None);
        assert_eq!(drops_below(&now, &"d", 1), None);
    }

    #[test]
    fn gain_stays_between_silence_and_double() {
        assert_eq!(gain_from_percent(100.0), 1.0);
        assert_eq!(gain_from_percent(-5.0), 0.0);
        assert_eq!(gain_from_percent(250.0), MAX_GAIN);
        assert_eq!(gain_percent(0.506), 51.0);
        assert_eq!(gain_percent(3.0), 200.0);
    }

    #[test]
    fn reordered_skips_items_the_engine_does_not_have() {
        let items = [("a", true), ("m", false), ("b", true)];
        assert_eq!(reordered(&items, 2, 1), Some(vec!["a", "b"]));
        assert_eq!(reordered(&items, 2, 0), Some(vec!["b", "a"]));
        assert_eq!(reordered(&items, 0, 2), Some(vec!["b", "a"]));
        assert_eq!(reordered(&items, 0, 0), None);
    }

    #[test]
    fn a_rack_that_has_not_arrived_is_not_called_empty() {
        let loading = Rack::<u8>::Loading;
        assert_eq!(loading.vacant(), Some(Vacant::Loading));
        assert!(loading.slots().is_empty());
        assert_eq!(Rack::<u8>::Listed(vec![]).vacant(), Some(Vacant::Empty));
        let listed = Rack::Listed(vec![1, 2]);
        assert_eq!(listed.vacant(), None);
        assert_eq!(listed.slots(), [1, 2]);
    }
}

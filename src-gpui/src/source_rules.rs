//! 画面のソースの書き方の決まりを、試験で守る。

use std::fs;
use std::path::{Path, PathBuf};

fn sources(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).expect("src を読めません") {
        let path = entry.expect("src を読めません").path();
        if path.is_dir() {
            sources(&path, found);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            found.push(path);
        }
    }
}

/// `ButtonGroup` の `on_click` は子のボタンを Enter・Space で押しても呼ばれないので、
/// 切り替えは子に処理を付ける `part::segment_when` だけが作る（#1008、decisions.md 2026-11-28）。
#[test]
fn only_part_builds_button_groups() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    sources(&src, &mut files);
    let offenders: Vec<_> = files
        .iter()
        .filter(|path| !path.ends_with("part.rs") && !path.ends_with("source_rules.rs"))
        .filter(|path| fs::read_to_string(path).is_ok_and(|text| text.contains("ButtonGroup")))
        .collect();
    assert!(
        offenders.is_empty(),
        "part::segment_when を使ってください: {offenders:?}"
    );
}

/// `part.rs` と、この試験のほかで `found` が真になるファイル（`src` からの相対の名前）。
fn outside_part(found: impl Fn(&str) -> bool) -> Vec<String> {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    sources(&src, &mut files);
    files
        .iter()
        .filter(|path| !path.ends_with("part.rs") && !path.ends_with("source_rules.rs"))
        .filter(|path| fs::read_to_string(path).is_ok_and(|text| found(&text)))
        .map(|path| {
            path.strip_prefix(&src)
                .unwrap_or(path)
                .display()
                .to_string()
        })
        .collect()
}

/// 自前で作る押せる部品（`role(Role::Button)` の `div`）は、どれも `part::focus_ring` でフォーカスの位置を見せる。
/// 地を薄く塗るだけだと、Tab で移った先が見えない（#1071、DESIGN 7）。
#[test]
fn every_custom_button_shows_its_focus() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    sources(&src, &mut files);
    let (mut buttons, mut marks) = (0, 0);
    for path in files
        .iter()
        .filter(|path| !path.ends_with("source_rules.rs"))
    {
        let text = fs::read_to_string(path).expect("src を読めません");
        // 部品ごとの組み立て（`role` から次の `role(Role::Button)` の手前まで）に、印がちょうど1つあること。
        for part in text.split("role(Role::Button)").skip(1) {
            buttons += 1;
            assert_eq!(
                part.matches(".focus_visible(").count(),
                1,
                "{}: 押せる部品に .focus_visible(|style| part::focus_ring(style, ..)) を1つ付けてください",
                path.display()
            );
        }
        // 後から付けた `focus_visible` は前の印を丸ごと置き換えるので、使う側での上書きも許さない。
        for mark in text.split(".focus_visible(").skip(1) {
            marks += 1;
            assert!(
                mark.lines()
                    .next()
                    .unwrap_or_default()
                    .contains("focus_ring("),
                "{}: focus_visible には part::focus_ring を使ってください",
                path.display()
            );
        }
    }
    assert!(buttons >= 4, "押せる部品を見つけられません（{buttons}）");
    assert_eq!(
        marks, buttons,
        "focus_visible は部品の定義に1つだけ付けてください"
    );
}

/// 押せる部品は `control` の型を使う。gpui-kit の部品を直に置くと、キーで隠れた部品へ移ってもページが送られない（#1093）。
#[test]
fn controls_come_from_the_control_module() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    sources(&src, &mut files);
    let controls = [
        ("button", "Button"),
        ("switch", "Switch"),
        ("checkbox", "Checkbox"),
        ("input", "Input"),
        ("select", "Select"),
    ];
    for path in files
        .iter()
        .filter(|path| !path.ends_with("control.rs") && !path.ends_with("source_rules.rs"))
    {
        let text = fs::read_to_string(path).expect("src を読めません");
        for (module, name) in controls {
            for used in text.split(&format!("{module}::")).skip(1) {
                // `button::Button` なら名前1つ、`button::{Button, …}` なら波かっこの中。
                let items = match used.strip_prefix('{') {
                    Some(list) => list.split('}').next(),
                    None => used.split(|c: char| !c.is_alphanumeric()).next(),
                }
                .unwrap_or_default();
                let direct = items
                    .split(|c: char| !c.is_alphanumeric() && c != '_')
                    .any(|item| item == name);
                assert!(
                    !direct,
                    "{}: {name} は crate::control から使ってください",
                    path.display()
                );
            }
        }
        // 自前の押せる部品は `div` を `revealed` で包んでから組み立てる。
        for (before, _) in text
            .match_indices("Role::Button)")
            .map(|(at, _)| text.split_at(at))
        {
            let start = before.rfind("div()").unwrap_or_default();
            assert!(
                before[..start].ends_with("revealed("),
                "{}: 押せる部品は control::revealed で包んでください",
                path.display()
            );
        }
    }
}

/// 緊急ミュートの字の色は1か所で決め、子の行で上書きしない。ミュート中は `color::emergency_ink` にする。
/// 比は `color` の試験 `the_muted_button_text_reads_in_every_theme` が守る（#1094）。
#[test]
fn the_emergency_mute_sets_its_text_color_once() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/view/safety.rs");
    let text = fs::read_to_string(path).expect("safety.rs を読めません");
    let (_, rest) = text
        .split_once("fn render_mute(")
        .expect("render_mute がありません");
    let (body, _) = rest
        .split_once("fn render_input(")
        .expect("render_input がありません");
    assert_eq!(body.matches(".text_color(").count(), 1);
    assert!(body.contains(".text_color(text)"));
    assert!(body.contains("(color::emergency_ink(), color::emergency_ink())"));
}

/// 帯の文字を半分に薄めない（#1072）。薄めてよいのは、読ませない経過時間の印だけ。
/// 切り替えに失敗した札は、外側の文字色でなくボタンの種類で注意の色にする（#1073）。
#[test]
fn the_band_keeps_its_text_readable() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/shell.rs");
    let text = fs::read_to_string(path).expect("shell.rs を読めません");
    let (_, rest) = text
        .split_once(".id(\"band-route\")")
        .expect("経路がありません");
    let (route, _) = rest.split_once("}),").expect("経路の終わりがありません");
    assert!(
        !route.contains("opacity("),
        "経路の文字を薄めないでください"
    );
    assert_eq!(text.matches("opacity(\"half\")").count(), 1);
    assert!(text.contains(".when(failed, |this| this.warning())"));
}

/// 量を変える操作は `part::Level` だけが作る。数を打つ欄・ダブルクリックで既定へ戻す・
/// 動かしている間はエンジンの値でつまみを動かさない、を画面ごとに作り分けない（G4、#1014）。
#[test]
fn only_part_builds_sliders() {
    let offenders =
        outside_part(|text| text.contains("Slider::new") || text.contains("SliderState::new"));
    assert!(
        offenders.is_empty(),
        "part::Level を使ってください: {offenders:?}"
    );
}

/// 開閉の山形（∨/∧）は `part` の開閉の行だけが出す。畳む操作の形を画面ごとに作らない（G5、#1014）。
/// `part::scroll_y` の続きの印も `part.rs` にある。
#[test]
fn only_part_draws_fold_chevrons() {
    let offenders = outside_part(|text| {
        text.contains("IconName::ChevronDown") || text.contains("IconName::ChevronUp")
    });
    assert!(
        offenders.is_empty(),
        "part::Card::fold か part::disclosure を使ってください: {offenders:?}"
    );
}

/// エンジンや OS の原文は訳さないので、画面の文へつなげず `part::failed` の ⓘ に置く（#833）。
/// 字句で見る：`format!(` から次の `;` か 6 行までに、原文らしい差し込み（`{error}` など）と `core(` があれば、つなげているとみなす。
#[test]
fn raw_errors_are_not_joined_to_translated_text() {
    const RAW: [&str; 7] = [
        "{e}",
        "{e:#}",
        "{error}",
        "{error:#}",
        "{message}",
        "{reason}",
        "{raw}",
    ];
    let offenders = outside_part(|text| {
        text.split("format!(").skip(1).any(|rest| {
            let near: String = rest
                .split(';')
                .next()
                .unwrap_or_default()
                .lines()
                .take(6)
                .collect();
            near.contains("core(") && RAW.iter().any(|raw| near.contains(raw))
        })
    });
    assert!(
        offenders.is_empty(),
        "原文は part::failed に渡してください: {offenders:?}"
    );
}

/// ミュートの切り替えは `part::mute` だけが作る（G5、#1014）。
/// 字句で見る：`Switch`・`Checkbox`・`Button` を作る所から、最初の `.on_click(`・`;` か 15 行までに
/// `mute` の語（ID・文言の鍵・状態）があれば、ミュートの切り替えとみなす。
/// 状態や ID を変数で渡すと見逃すので、ミュートを作るときは `part::mute` を呼ぶ。
/// 例外：保存と組になる印（5.2、自分用の「自分だけ聴かない」）と、OBS の設定を変える提案のボタン（切り替えではない）。
#[test]
fn only_part_builds_mute_toggles() {
    const ALLOWED: [&str; 2] = ["\"live-monitor-muted\"", "\"obs-mute-{i}\""];
    let mutes = |text: &str| {
        ["Switch::new(", "Checkbox::new(", "Button::new("]
            .iter()
            .flat_map(|start| text.match_indices(start).map(|(at, _)| at))
            .map(|at| {
                let rest = &text[at..];
                let end = [rest.find(".on_click("), rest.find(';')]
                    .into_iter()
                    .flatten()
                    .chain(rest.match_indices('\n').nth(14).map(|(at, _)| at))
                    .min()
                    .unwrap_or(rest.len());
                rest[..end].to_owned()
            })
            .filter(|built| built.to_lowercase().contains("mute"))
            .filter(|built| !ALLOWED.iter().any(|allowed| built.contains(allowed)))
            .count()
    };
    let offenders = outside_part(|text| mutes(text) > 0);
    assert!(
        offenders.is_empty(),
        "part::mute を使ってください: {offenders:?}"
    );
}

/// ミュートの切り替えの文言（「ミュート」と、何を消すかの読み上げの名前）は `part::mute` だけが読む（`part::Muting`）。
/// ID・文言・状態を変数で渡して別に作っても、この鍵を読めば見つかる（上の字句の試験の穴を埋める）。
/// 例外：VST の右クリックのメニューの印つきの項目（DESIGN 5.8）。
#[test]
fn only_part_names_mute_toggles() {
    const NAMES: [&str; 4] = [
        "VST_MUTE",
        "VST_MUTE_NAMED",
        "MIX_VOICE_MUTE",
        "MIX_MUSIC_MUTE",
    ];
    const ALLOWED: &str = "item(keys::VST_MUTE,";
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    let mentions = |text: &str, name: &str| {
        text.match_indices(name).any(|(at, _)| {
            !text[..at].ends_with(ident) && !text[at + name.len()..].starts_with(ident)
        })
    };
    let offenders: Vec<_> = outside_part(|text| {
        let text = text.replace(ALLOWED, "");
        NAMES.iter().any(|name| mentions(&text, name))
    })
    .into_iter()
    .filter(|file| file != "i18n.rs")
    .collect();
    assert!(
        offenders.is_empty(),
        "part::mute に何を消すか（part::Muting）を渡してください: {offenders:?}"
    );
}

/// 動きは `part` だけが作り、時間はトークン（`color::motion`）から取る。本番中に目を引く動き（実行中の点・緊急ミュートの脈）を
/// 画面ごとに足させない（DESIGN 5.6、ui-ux-100 の原則5）。gpui の `with_animation` に加え、`part` が使う gpui-base の
/// 動き（`transition`・`Presence`・`MotionReveal`・`pulsating_between`）も字句で見る。繰り返す脈（`part::pulse`）は
/// 声の確認の「REC」（`voice.rs`）だけが使う。
#[test]
fn only_part_animates() {
    const MOTION: [&str; 7] = [
        "with_animation(",
        "Animation::new(",
        "transition(",
        "transition_with_status(",
        "MotionReveal",
        "Presence",
        "pulsating_between",
    ];
    let offenders = outside_part(|text| MOTION.iter().any(|api| text.contains(api)));
    assert!(
        offenders.is_empty(),
        "part::fade・part::shift など part の動きを使ってください: {offenders:?}"
    );
    let pulses: Vec<_> = outside_part(|text| text.contains("pulse("))
        .into_iter()
        .filter(|file| file != "voice.rs")
        .collect();
    assert!(
        pulses.is_empty(),
        "part::pulse は声の確認の REC だけに使います（DESIGN 5.6）: {pulses:?}"
    );
}

/// ページの幅の上限は、トークンの名前（`color::width`）から `part` が決める。画面に px の最大幅を書かない（G3、監査 S3）。
#[test]
fn only_part_sets_max_widths_in_px() {
    let offenders = outside_part(|text| text.contains("max_w(px("));
    assert!(
        offenders.is_empty(),
        "color::width の名前か part::columns を使ってください: {offenders:?}"
    );
}

/// GPUI のプリセット保存は接続設定（`audio_config`）を含めないため、接続込み検査を行う
/// `capture_current_profile` を直接呼ばない（音楽用途の保存が拒否される再発を防ぐ）。
#[test]
fn gpui_does_not_call_capture_current_profile() {
    let offenders = outside_part(|text| text.contains("capture_current_profile("));
    assert!(
        offenders.is_empty(),
        "src-gpui から capture_current_profile を呼ばないでください: {offenders:?}"
    );
}

/// `Level::new` の第3引数は既定位置（目印・ダブルクリック・↶ で戻る先）であり、保存済みの現在値ではない。
/// 保存済みの音量（`levels.`）を渡すと再起動のたびに 100% に戻らなくなるため、`.set` / `.sync` で反映する。
#[test]
fn level_default_is_not_saved_levels() {
    let offenders = outside_part(|text| {
        text.lines()
            .any(|line| line.contains("Level::new(") && line.contains("levels."))
    });
    assert!(
        offenders.is_empty(),
        "Level::new には既定値（100.0 等）を渡し、保存済みの値は .set() で反映してください: {offenders:?}"
    );
}

/// エンジン開始経路は `start_with_asio_recycle` 経由に統一し、ASIO ドライバー側のバッファ変更後に
/// 古い子プロセスのまま開始失敗する再発を防ぐ。
#[test]
fn engine_start_paths_go_through_asio_recycle() {
    let text =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/engine/mod.rs"))
            .expect("src/engine/mod.rs を読めません");
    let direct_calls: Vec<_> = text
        .lines()
        .enumerate()
        .filter(|(_, line)| {
            let trimmed = line.trim();
            !trimmed.starts_with("//")
                && (trimmed.contains("input::start(") || trimmed.contains("input::start_trial("))
        })
        .map(|(idx, line)| (idx + 1, line.trim().to_string()))
        .collect();
    assert_eq!(
        direct_calls.len(),
        2,
        "input::start / input::start_trial は start_with_asio_recycle 内の 2 箇所だけにしてください: {direct_calls:?}"
    );
}

/// 接続マップのノードに丸バッジ（`rounded_full`）を増やさないこと、およびホームで正常時非表示
/// （`HomeMapMode::Hidden => None`）を保つことを静的に検証する。
#[test]
fn connection_map_stays_slim_and_hides_healthy_home_banner() {
    let map_rs =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/connect_map.rs"))
            .expect("src/connect_map.rs を読めません");
    assert!(
        !map_rs.contains("rounded_full"),
        "接続マップに丸バッジ（rounded_full）を並べないでください"
    );
    let view_rs =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/view.rs"))
            .expect("src/view.rs を読めません");
    assert!(
        view_rs.contains("HomeMapMode::Hidden => None"),
        "ホーム画面では HomeMapMode::Hidden のときに None を返して非表示を維持してください"
    );
}

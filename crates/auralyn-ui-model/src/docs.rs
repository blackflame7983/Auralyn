//! 公式サイトの利用者向けドキュメントへのリンク（`docs/USER_DOCS.md` の約束）。
//! 行き先は `user-docs/links.json` にあるものだけを使い、試験で確かめる。

/// 困ったときの症状。並びは使い方の順。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trouble {
    Silent,
    NotReceived,
    Dropouts,
    KeepsRunning,
}

impl Trouble {
    pub const ALL: [Trouble; 4] = [
        Trouble::Silent,
        Trouble::NotReceived,
        Trouble::Dropouts,
        Trouble::KeepsRunning,
    ];

    /// この場面で出すか。音楽鑑賞には音を送る相手がいない。
    /// `tray` は通知領域のアイコンがあるか。無ければ × で終わるので「閉じても音が続く」は起きない。
    pub fn applies(self, music: bool, tray: bool) -> bool {
        match self {
            Trouble::NotReceived => !music,
            Trouble::KeepsRunning => tray,
            Trouble::Silent | Trouble::Dropouts => true,
        }
    }

    /// 行き先（ページ名#印）。`links.json` の troubleshooting.* と同じ。
    pub fn target(self) -> &'static str {
        match self {
            Trouble::Silent => "troubleshooting#no-sound",
            Trouble::NotReceived => "troubleshooting#not-received",
            Trouble::Dropouts => "troubleshooting#dropouts",
            Trouble::KeepsRunning => "troubleshooting#still-running",
        }
    }
}

/// 送り先ごとのつなぎ方。相手に届かないときに出す。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Guide {
    Obs,
    Call,
}

impl Guide {
    pub const ALL: [Guide; 2] = [Guide::Obs, Guide::Call];

    /// 行き先（ページ名#印）。`links.json` の guide.* と同じ。
    pub fn target(self) -> &'static str {
        match self {
            Guide::Obs => "obs#connect",
            Guide::Call => "discord#connect",
        }
    }
}

/// ドキュメントの入口（はじめに）。
pub const INDEX: &str = "index";

/// 外観（テーマ）の説明。`links.json` の help.appearance と同じ。
pub const APPEARANCE: &str = "settings#appearance";

/// 行き先（ページ名#印）の URL。英語は `/en/` の下。利用者の情報は付けない。
pub fn url(target: &str, english: bool) -> String {
    let (page, anchor) = target.split_once('#').unwrap_or((target, ""));
    let mut url = format!(
        "https://www.kuro7983.com/{}apps/auralyn/docs",
        if english { "en/" } else { "" }
    );
    if page != INDEX {
        url.push('/');
        url.push_str(page);
    }
    if !anchor.is_empty() {
        url.push('#');
        url.push_str(anchor);
    }
    url
}

/// 用語集の1語：見出し・印（`term-…`）・最初の段落。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Term {
    pub title: String,
    pub anchor: String,
    pub summary: String,
}

/// 声（配信・通話）の画面にしか出ない言葉の印。音楽鑑賞の用語集には出さない。
const VOICE_ONLY_TERMS: [&str; 9] = [
    "term-destination",
    "term-noise",
    "term-voice",
    "term-voice-type",
    "term-current",
    "term-singing",
    "term-talking",
    "term-monitor",
    "term-lock",
];

impl Term {
    /// この使い道の用語集に出すか。
    pub fn applies(&self, music: bool) -> bool {
        !(music && VOICE_ONLY_TERMS.contains(&self.anchor.as_str()))
    }
}

/// `user-docs/{ja,en}/glossary.md` から各用語の見出しと直後の段落だけを取り出す。補足はサイトで読む。
pub fn glossary(source: &str) -> Vec<Term> {
    let lines: Vec<&str> = source.lines().collect();
    let mut terms = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let Some((title, anchor)) = line
            .strip_prefix("### ")
            .and_then(|rest| rest.strip_suffix('}'))
            .and_then(|rest| rest.rsplit_once(" {#"))
        else {
            continue;
        };
        let valid = anchor.strip_prefix("term-").is_some_and(|name| {
            !name.is_empty() && name.chars().all(|c| c.is_ascii_lowercase() || c == '-')
        });
        if !valid {
            continue;
        }
        let summary: Vec<&str> = lines[i + 1..]
            .iter()
            .skip_while(|l| l.is_empty())
            .take_while(|l| !l.is_empty() && !l.starts_with('#'))
            .copied()
            .collect();
        if !summary.is_empty() {
            terms.push(Term {
                title: title.to_owned(),
                anchor: anchor.to_owned(),
                summary: summary.join(" "),
            });
        }
    }
    terms
}

/// 「はじめの設定」のくわしい手順。`links.json` の help.setup と同じ。
pub const SETUP: &str = "setup#first-steps";

/// `user-docs/{ja,en}/setup.md` の「まず何をするか」から、この使い道の番号付きの手順を取り出す。
/// 1つの手順は `1. ` から順に始まる1行で書く。字下げした補足はサイトで読む。
pub fn first_steps(source: &str, music: bool) -> Vec<String> {
    let anchor = if music {
        "{#first-steps-music}"
    } else {
        "{#first-steps-voice}"
    };
    let section = source
        .lines()
        .skip_while(|line| !(line.starts_with('#') && line.ends_with(anchor)))
        .skip(1)
        .take_while(|line| !line.starts_with('#'));
    let mut steps = Vec::new();
    for line in section {
        let next = format!("{}. ", steps.len() + 1);
        if let Some(text) = line.strip_prefix(&next).filter(|text| !text.is_empty()) {
            steps.push(text.to_owned());
        }
    }
    steps
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_have_the_documented_shape() {
        assert_eq!(
            url("troubleshooting#no-sound", false),
            "https://www.kuro7983.com/apps/auralyn/docs/troubleshooting#no-sound"
        );
        assert_eq!(
            url(INDEX, true),
            "https://www.kuro7983.com/en/apps/auralyn/docs"
        );
    }

    #[test]
    fn listening_help_leaves_out_sending_to_others() {
        let shown = |music, tray| {
            Trouble::ALL
                .into_iter()
                .filter(|trouble| trouble.applies(music, tray))
                .collect::<Vec<_>>()
        };
        assert_eq!(shown(false, true), Trouble::ALL);
        assert_eq!(
            shown(true, true),
            [Trouble::Silent, Trouble::Dropouts, Trouble::KeepsRunning]
        );
        assert_eq!(shown(true, false), [Trouble::Silent, Trouble::Dropouts]);
    }

    #[test]
    fn links_are_listed_in_links_json() {
        let links = include_str!("../../../user-docs/links.json");
        for trouble in Trouble::ALL {
            let target = trouble.target();
            assert!(links.contains(&format!(": \"{target}\"")), "{target}");
        }
        for target in Guide::ALL
            .map(Guide::target)
            .into_iter()
            .chain([APPEARANCE, SETUP])
        {
            assert!(links.contains(&format!(": \"{target}\"")), "{target}");
        }
        for term in glossary(include_str!("../../../user-docs/ja/glossary.md")) {
            let target = format!("glossary#{}", term.anchor);
            assert!(links.contains(&format!(": \"{target}\"")), "{target}");
        }
    }

    #[test]
    fn first_steps_take_the_numbered_lines_of_one_use() {
        let source = "### 声 {#first-steps-voice}\n\n前置き。\n\n1. 選ぶ。\n\n   補足。\n   2. 字下げした番号。\n2. 始める。\n\n### 音楽 {#first-steps-music}\n\n1. 流す。\n\n## 次 {#next}\n\n1. 別の手順。\n";
        assert_eq!(first_steps(source, false), ["選ぶ。", "始める。"]);
        assert_eq!(first_steps(source, true), ["流す。"]);
        let crlf = source.replace('\n', "\r\n");
        assert_eq!(first_steps(&crlf, false), ["選ぶ。", "始める。"]);
        // 番号が飛ぶ・重なる・空の行は手順にしない（原稿の試験が数の不足として見つける）。
        let broken =
            "### 声 {#first-steps-voice}\n\n0. 零。\n1. 選ぶ。\n1. 重複。\n3. 飛び。\n2. \n";
        assert_eq!(first_steps(broken, false), ["選ぶ。"]);
    }

    #[test]
    fn setup_guide_has_three_first_steps_for_each_use_and_language() {
        for source in [
            include_str!("../../../user-docs/ja/setup.md"),
            include_str!("../../../user-docs/en/setup.md"),
        ] {
            for music in [false, true] {
                let steps = first_steps(source, music);
                assert_eq!(steps.len(), 3, "{steps:?}");
                // アプリは文字のまま出すので、リンクなどの記法を入れない。
                for step in steps {
                    assert!(!step.contains(['[', '*', '`']), "{step}");
                }
            }
        }
    }

    #[test]
    fn glossary_takes_the_first_paragraph_of_each_term() {
        let source = "## 言葉の意味 {#terms}\n\n### 送り先 {#term-destination}\n\n配信や通話など、\n音を使う目的です。\n\n補足。\n\n### 見出しだけ {#other}\n\n本文\n\n### 大文字 {#term-Foo}\n\n本文\n";
        assert_eq!(
            glossary(source),
            vec![Term {
                title: "送り先".to_owned(),
                anchor: "term-destination".to_owned(),
                summary: "配信や通話など、 音を使う目的です。".to_owned(),
            }]
        );
    }

    #[test]
    fn listening_glossary_leaves_out_voice_words() {
        let terms = glossary(include_str!("../../../user-docs/ja/glossary.md"));
        let shown = |music| {
            terms
                .iter()
                .filter(|term| term.applies(music))
                .map(|term| term.anchor.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            shown(true),
            [
                "term-cable",
                "term-vst",
                "term-modes",
                "term-clip",
                "term-buffer",
                "term-drivers",
                "term-asio",
                "term-wasapi",
                "term-dbfs",
            ]
        );
        assert_eq!(shown(false).len(), terms.len());
        for anchor in VOICE_ONLY_TERMS {
            assert!(terms.iter().any(|term| term.anchor == anchor), "{anchor}");
        }
    }

    #[test]
    fn every_glossary_term_has_a_summary_in_both_languages() {
        let ja = glossary(include_str!("../../../user-docs/ja/glossary.md"));
        let en = glossary(include_str!("../../../user-docs/en/glossary.md"));
        assert!(!ja.is_empty());
        let anchors = |terms: &[Term]| terms.iter().map(|t| t.anchor.clone()).collect::<Vec<_>>();
        assert_eq!(anchors(&ja), anchors(&en));
    }
}

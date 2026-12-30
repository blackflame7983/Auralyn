//! 音声の開始に失敗した原因の分類。
//! エンジンは失敗を文で返す（種類のコードは無い）ので、文の中の目印で見分ける。文そのものは画面の ⓘ に残す。

/// 開始に失敗した原因。画面がその言語の1文にする。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartFailure {
    /// 選んだ機器が見つからない。
    NotFound,
    /// 機器はあるはずだが開けない（外れた・ほかのアプリが使っているなど）。
    CannotOpen,
    /// サンプルレート・バッファ・形式が機器に合わない。
    Unsupported,
    /// ASIO の音声形式に対応していない。接続方式を WASAPI に変えると使える。
    AsioFormat,
    /// Windows か、ほかのアプリの排他で拒否された。
    Denied,
    /// 入力機器から音が届かない。
    NoInput,
    /// 選んだアプリの音を取り込めない。
    App,
    /// アプリの元の音の出力先が使えない（自分用と同じ・ミュートしていない）。
    AppRoute,
    /// 音声エンジンが応えない・落ちた。始め直せる。
    EngineSilent,
    /// 音声エンジンを終了できない。アプリの再起動が要る。
    EngineStuck,
    /// 操作ロック中なので受けなかった。
    Locked,
    /// 見分けられない。
    Other,
}

/// エンジンの文の目印（`crates/vst-host/src`）。上から順に見て、最初に合ったものにする。
/// 文が変わって目印が無くなると `Other` になるので、試験 `engine_markers_still_exist_in_the_engine_source` で守る。
const ENGINE: &[(StartFailure, &[&str])] = &[
    (
        StartFailure::EngineStuck,
        &["音声エンジンを終了できません。Auralyn を終了して"],
    ),
    (
        StartFailure::EngineSilent,
        &[
            "音声エンジンが応答しないため、終了しました",
            "音声エンジンの終了を確認できません",
            "音声エンジンの起動を完了できませんでした",
            "Engine Crashed/Exited",
            "前の音声操作の応答待ちです",
            "開始準備中に音声エンジンが変わりました",
        ],
    ),
    (StartFailure::Locked, &["本番保護を解除してから"]),
    (StartFailure::NoInput, &["入力音声の到着を確認できません"]),
    (
        StartFailure::App,
        &[
            "アプリの一覧を更新して選び直してください",
            "選んだアプリの情報が一致しません",
            "音声設定で起動中のアプリを選び直してください",
            "選んだアプリの音声を確認できません",
            "アプリの識別情報が変わりました",
            "アプリの識別情報が不正です",
            "アプリの実行状態を確認できません",
            "アプリ音声の取得を準備できません",
            "アプリ取得の開始待ちが期限を超えました",
            "取得の開始が期限を超えました",
            "取得の開始中に対象が終了しました",
            "取得の開始完了時に取消または対象終了を検出しました",
        ],
    ),
    (
        StartFailure::NotFound,
        &[
            "No default input device",
            "No default output device",
            "機器のIDを確認できません",
            "機器の識別情報が不正です",
        ],
    ),
    (
        StartFailure::AppRoute,
        &[
            "原音の出力先を本人用とは別にし",
            "原音用と本人用の出力先を分けてください",
            "原音の出力先が再生機器ではありません",
            "原音用の出力先が使えないか、ミュートが解除されました",
        ],
    ),
    (
        StartFailure::AsioFormat,
        &["は未対応です。接続方式をWASAPIに変更してください"],
    ),
    (
        StartFailure::Unsupported,
        &[
            "指定された設定（サンプルレート/バッファ）はこのデバイスでサポートされていません",
            "無効なパラメータが指定されました",
            "Hz は範囲外です",
            "サンプルは範囲外です",
            "の対応を確認できません",
        ],
    ),
    (
        StartFailure::CannotOpen,
        &[
            "Stream Build Failed",
            "Stream play() failed",
            "Failed to init host",
            "入力の準備中に音声機器が停止しました",
        ],
    ),
];

/// 機器の名前が後ろに付く文。名前がほかの目印と同じ語を含んでも取り違えないよう、最初に見る。
const NAMED: &[&str] = &["Input device not found: ", "Output device not found: "];

/// Windows と音声ライブラリの文の目印（エンジンのソースには無い）。小文字にして比べる。
/// 機器を開けない文に包まれて届くので、`ENGINE` より先に見る。
const PLATFORM: &[(StartFailure, &[&str])] = &[
    (
        StartFailure::Denied,
        &[
            "access is denied",
            "access denied",
            "0x80070005",
            "アクセスが拒否",
        ],
    ),
    (
        StartFailure::Unsupported,
        &["stream configuration is not supported"],
    ),
    (
        StartFailure::CannotOpen,
        &["sample clock or rate cannot be determined"],
    ),
];

/// 保存した接続のファイルを読めないときの文。ファイルの拒否を、機器の拒否と取り違えないように付ける。
const SAVED_UNREADABLE: &str = "保存した接続を読めません: ";

/// 保存した接続のファイルを読めないことを伝える文。
pub fn saved_unreadable(error: &str) -> String {
    format!("{SAVED_UNREADABLE}{error}")
}

/// Windows のマイクの許可を確かめると直ることがあるか。出力側で拒否されたと分かるときは除く。
pub fn may_need_microphone_access(raw: &str) -> bool {
    StartFailure::of(raw) == StartFailure::Denied && !raw.contains("Output Stream")
}

impl StartFailure {
    /// エンジンの文から見分ける。
    pub fn of(raw: &str) -> Self {
        if raw.starts_with(SAVED_UNREADABLE) {
            return Self::Other;
        }
        if NAMED.iter().any(|start| raw.contains(start)) {
            return Self::NotFound;
        }
        let lower = raw.to_lowercase();
        let found = |table: &[(Self, &[&str])], text: &str| {
            table
                .iter()
                .find(|(_, markers)| markers.iter().any(|marker| text.contains(marker)))
                .map(|(kind, _)| *kind)
        };
        found(PLATFORM, &lower)
            .or_else(|| found(ENGINE, raw))
            .unwrap_or(Self::Other)
    }

    /// 接続の画面で直せるか（お知らせに「接続の画面へ」を添えるか）。
    pub fn fixed_in_connect(self) -> bool {
        match self {
            Self::NotFound
            | Self::CannotOpen
            | Self::Unsupported
            | Self::AsioFormat
            | Self::NoInput
            | Self::App
            | Self::AppRoute
            | Self::Other => true,
            Self::Denied | Self::EngineSilent | Self::EngineStuck | Self::Locked => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    /// 実際に返す文だけを見るため、`tests` フォルダー・ファイルの末尾の試験・コメントの行を除いて、1つの文字列にする。
    fn read(dir: &Path, all: &mut String) {
        for entry in std::fs::read_dir(dir).expect("エンジンのソースを読めません") {
            let path = entry.expect("エンジンのソースを読めません").path();
            if path.is_dir() {
                if !path.ends_with("tests") {
                    read(&path, all);
                }
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                let text = std::fs::read_to_string(&path).expect("ソースを読めません");
                let text = text.replace('\r', "");
                let code = text.split("#[cfg(test)]\nmod tests {").next().unwrap_or("");
                for line in code.lines().filter(|l| !l.trim_start().starts_with("//")) {
                    all.push_str(line);
                    all.push('\n');
                }
            }
        }
    }

    #[test]
    fn engine_markers_still_exist_in_the_engine_source() {
        let mut source = String::new();
        read(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("../vst-host/src"),
            &mut source,
        );
        for start in NAMED {
            assert!(
                source.contains(start),
                "エンジンの文が変わりました: {start}"
            );
        }
        for (kind, markers) in ENGINE {
            for marker in *markers {
                assert!(
                    source.contains(marker),
                    "エンジンの文が変わりました。{kind:?} の目印を直してください: {marker}"
                );
            }
        }
    }

    #[test]
    fn engine_text_is_read_as_a_cause() {
        for (raw, kind) in [
            ("Input device not found: マイク", StartFailure::NotFound),
            (
                "入力機器のIDを確認できません。機器を選び直してください",
                StartFailure::NotFound,
            ),
            (
                "Stream Build Failed (Fallback exhausted): バックエンドエラー (Original: 0x8889000A)",
                StartFailure::CannotOpen,
            ),
            (
                "Input Stream Build Failed: デバイスが見つかりません。切断されたか、他アプリが排他制御している可能性があります。 (Original: x)",
                StartFailure::CannotOpen,
            ),
            (
                "機器「スピーカー」のサンプルレート 384000 Hz は範囲外です（8,000～192,000 Hz）。別の機器・接続方式を選んでください。",
                StartFailure::Unsupported,
            ),
            (
                "入力音声の到着を確認できません。入力機器の接続を確認してください",
                StartFailure::NoInput,
            ),
            (
                "音声設定で起動中のアプリを選び直してください",
                StartFailure::App,
            ),
            (
                "Output device not found: Access Denied",
                StartFailure::NotFound,
            ),
            (
                "ASIO出力の音声形式 I24 は未対応です。接続方式をWASAPIに変更してください。",
                StartFailure::AsioFormat,
            ),
            (
                "原音の出力先を本人用とは別にし、その出力デバイスをミュートしてください。使えない場合は仮想ケーブルを選んでください",
                StartFailure::AppRoute,
            ),
            ("Engine Crashed/Exited", StartFailure::EngineSilent),
            (
                "音声エンジンを終了できません。Auralyn を終了して、起動し直してください",
                StartFailure::EngineStuck,
            ),
            (
                "本番保護を解除してから入力を変更してください",
                StartFailure::Locked,
            ),
            ("buffer allocation failed", StartFailure::Other),
            ("", StartFailure::Other),
        ] {
            assert_eq!(StartFailure::of(raw), kind, "{raw}");
        }
    }

    /// 機器を開けない文に包まれて届いても、直し方の分かる中の理由を採る。
    #[test]
    fn a_wrapped_reason_wins_over_the_wrapper() {
        for (inner, kind) in [
            (
                "指定された設定（サンプルレート/バッファ）はこのデバイスでサポートされていません。 (Original: x)",
                StartFailure::Unsupported,
            ),
            (
                "バックエンドエラー (Original: Access is denied.)",
                StartFailure::Denied,
            ),
            (
                "バックエンドエラー (Original: アクセスが拒否されました。 (0x80070005))",
                StartFailure::Denied,
            ),
        ] {
            let raw = format!("Input Stream Build Failed: {inner}");
            assert_eq!(StartFailure::of(&raw), kind, "{raw}");
        }
    }

    #[test]
    fn microphone_settings_are_offered_only_for_a_denied_input() {
        for raw in [
            "Input Stream Build Failed: バックエンドエラー (Original: Access is denied.)",
            "マイクのアクセスが許可されていません。(0x80070005)",
            // 機器の能力を調べる段階では、どちら側かが文に無い。
            "アクセスが拒否されました。 (0x80070005)",
        ] {
            assert!(may_need_microphone_access(raw), "{raw}");
        }
        let file = saved_unreadable("アクセスが拒否されました。 (os error 5)");
        assert_eq!(StartFailure::of(&file), StartFailure::Other);
        for raw in [
            file.as_str(),
            "Output Stream play() failed: Access is denied. (0x80070005)",
            "Input device not found: Access Denied",
            "Stream Build Failed",
        ] {
            assert!(!may_need_microphone_access(raw), "{raw}");
        }
    }

    #[test]
    fn connect_is_offered_only_where_it_helps() {
        assert!(StartFailure::NotFound.fixed_in_connect());
        assert!(StartFailure::Other.fixed_in_connect());
        assert!(!StartFailure::EngineStuck.fixed_in_connect());
        assert!(!StartFailure::Denied.fixed_in_connect());
        assert!(!StartFailure::Locked.fixed_in_connect());
    }
}

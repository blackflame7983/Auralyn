//! 接続診断・環境観測・経路判定で共有する UI 非依存モデルと純粋判定。
//!
//! `vst-host`・`auralyn-ui-model`・`src-gpui` および将来の MCP アダプタが
//! 同じ構造化契約と安全判定を使うための単一の正本。

use serde::{Deserialize, Serialize};

/// 名前の末尾の「 [48kHz]」「 [44/48/96kHz]」のような周波数の札を除く（札のあとに空白があれば除かない）。
pub fn without_rate(name: &str) -> &str {
    let Some(body) = name
        .len()
        .checked_sub(4)
        .filter(|&end| name.is_char_boundary(end) && name[end..].eq_ignore_ascii_case("kHz]"))
        .map(|end| &name[..end])
    else {
        return name;
    };
    let Some(open) = body.rfind('[') else {
        return name;
    };
    let inner = &body[open + 1..];
    if inner.is_empty()
        || !inner
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, '/' | '.' | ',') || c.is_whitespace())
    {
        return name;
    }
    body[..open].trim_end()
}

/// VB-CABLE（CABLE / CABLE-A / CABLE-B）の組の印（"" / "-A" / "-B"）。ほかの機器は推測しない。
fn cable_family(name: &str, side: &str) -> Option<String> {
    let name = without_rate(name).trim();
    let rest = name
        .get(..5)
        .filter(|head| head.eq_ignore_ascii_case("CABLE"))
        .map(|_| &name[5..])?;
    let (family, rest) = match rest.get(..2) {
        Some(tag) if tag.eq_ignore_ascii_case("-A") || tag.eq_ignore_ascii_case("-B") => {
            (tag.to_ascii_uppercase(), &rest[2..])
        }
        _ => (String::new(), rest),
    };
    let rest = rest.strip_prefix(char::is_whitespace)?.trim_start();
    let rest = rest
        .get(..side.len())
        .filter(|word| word.eq_ignore_ascii_case(side))
        .map(|_| &rest[side.len()..])?
        .trim_start();
    let tail_ok = rest.is_empty()
        || (rest.starts_with('(') && rest.ends_with(')') && !rest[1..rest.len() - 1].contains(')'));
    tail_ok.then_some(family)
}

/// 録音側（CABLE Output）を再生元にしているとき、再生アプリが出力する先（CABLE Input）。
pub fn cable_playback_name(input: &str) -> Option<String> {
    cable_family(input, "Output").map(|family| format!("CABLE{family} Input"))
}

/// 出力先が VB-CABLE の再生側（CABLE Input）のとき、受け側のアプリが入力に選ぶ録音側（CABLE Output）。
pub fn cable_capture_name(output: &str) -> Option<String> {
    ["Input", "In 16ch"]
        .iter()
        .find_map(|side| cable_family(output, side))
        .map(|family| format!("CABLE{family} Output"))
}

/// 再生元の録音側と出力先が同じ VB-CABLE か（音が回り続ける）。名前で分かる組だけを判定する。
pub fn cable_loops(input: &str, output: &str) -> bool {
    cable_family(input, "Output").is_some_and(|family| {
        ["Input", "In 16ch"]
            .iter()
            .any(|side| cable_family(output, side).as_ref() == Some(&family))
    })
}

/// 外部由来の機器名・アプリ名から制御文字を除き、安全に扱える表示名へ整える。
pub fn sanitize_external_label(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_space = false;
    for ch in raw.chars() {
        if ch.is_control() {
            if matches!(ch, '\n' | '\r' | '\t') && !prev_space && !out.is_empty() {
                out.push(' ');
                prev_space = true;
            }
            continue;
        }
        if ch.is_whitespace() {
            if !prev_space && !out.is_empty() {
                out.push(' ');
                prev_space = true;
            }
            continue;
        }
        out.push(ch);
        prev_space = false;
    }
    out.trim_end().to_string()
}

/// 実行ファイルのパスからファイル名だけを抽出し、フルパスを一切外へ出さない。
pub fn sanitized_app_display_name(image_path: &str) -> String {
    let file_name = image_path.rsplit(['\\', '/']).next().unwrap_or(image_path);
    sanitize_external_label(file_name)
}

/// アプリの表示名。末尾の `.exe` を外す。
pub fn app_label(name: &str) -> &str {
    let name = name.trim();
    name.len()
        .checked_sub(4)
        .filter(|&end| {
            end > 0 && name.is_char_boundary(end) && name[end..].eq_ignore_ascii_case(".exe")
        })
        .map_or(name, |end| &name[..end])
}

/// 聴くために開いたのではない常駐アプリ（動く壁紙）。候補から外さず、後回しにするために使う。
pub fn is_ambient_app(name: &str) -> bool {
    [
        "wallpaper32",
        "wallpaper64",
        "webwallpaper64",
        "edgewallpaper64",
    ]
    .iter()
    .any(|known| app_label(name).eq_ignore_ascii_case(known))
}

/// CPAL の `DeviceInfo.id` と Windows MMDevice ID・ASIO ドライバー識別子を統一表現する正規化 ID。
/// WASAPI 生 ID は生成時・デシリアライズ時に小文字正規化し、`Eq`・`Hash`・`matches_raw_mmdevice_id` の等価性を一致させる。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(tag = "kind", content = "value", rename_all = "camelCase")]
pub enum EndpointId {
    /// Windows WASAPI / MMDevice の生エンドポイント ID（`wasapi:` 接頭辞なし・小文字正規化済み）。
    Wasapi(String),
    /// ASIO ドライバー識別子（MMDevice ID を持たない）。
    Asio(String),
    /// その他のホスト識別子。
    Other(String),
}

impl<'de> Deserialize<'de> for EndpointId {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(tag = "kind", content = "value", rename_all = "camelCase")]
        enum RawEndpointId {
            Wasapi(String),
            Asio(String),
            Other(String),
        }
        Ok(match RawEndpointId::deserialize(deserializer)? {
            RawEndpointId::Wasapi(raw) => Self::from_raw_mmdevice_id(&raw),
            RawEndpointId::Asio(raw) => Self::Asio(raw.trim().to_string()),
            RawEndpointId::Other(raw) => Self::Other(raw.trim().to_string()),
        })
    }
}

impl EndpointId {
    /// CPAL 由来のデバイス ID（例: `wasapi:{0.0...}`、`asio:...`）を正規化する。
    pub fn from_device_id(id: &str, host_hint: Option<&str>) -> Self {
        let trimmed = id.trim();
        if let Some(rest) = strip_ascii_prefix(trimmed, "wasapi:") {
            return Self::Wasapi(rest.trim().to_ascii_lowercase());
        }
        if let Some(rest) = strip_ascii_prefix(trimmed, "asio:") {
            return Self::Asio(rest.trim().to_string());
        }
        if let Some(host) = host_hint {
            if host.eq_ignore_ascii_case("wasapi") {
                return Self::Wasapi(trimmed.to_ascii_lowercase());
            }
            if host.eq_ignore_ascii_case("asio") {
                return Self::Asio(trimmed.to_string());
            }
        }
        if trimmed.starts_with('{') && trimmed.contains("}.{") {
            return Self::Wasapi(trimmed.to_ascii_lowercase());
        }
        Self::Other(trimmed.to_string())
    }

    /// Windows `IMMDevice::GetId()` の生 ID から WASAPI `EndpointId` を作る。
    pub fn from_raw_mmdevice_id(raw: &str) -> Self {
        let trimmed = raw.trim();
        let normalized = strip_ascii_prefix(trimmed, "wasapi:").unwrap_or(trimmed);
        Self::Wasapi(normalized.trim().to_ascii_lowercase())
    }

    /// WASAPI / MMDevice の生 ID（小文字正規化済み）を返す。ASIO 等では `None`。
    pub fn as_raw_mmdevice_id(&self) -> Option<&str> {
        match self {
            Self::Wasapi(raw) => Some(raw.as_str()),
            Self::Asio(_) | Self::Other(_) => None,
        }
    }

    /// 生 MMDevice ID と大文字小文字を無視して一致するか判定する。
    pub fn matches_raw_mmdevice_id(&self, raw: &str) -> bool {
        let target = strip_ascii_prefix(raw.trim(), "wasapi:").unwrap_or(raw.trim());
        self.as_raw_mmdevice_id()
            .is_some_and(|mine| mine.eq_ignore_ascii_case(target))
    }
}

fn strip_ascii_prefix<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    text.get(..prefix.len())
        .filter(|head| head.eq_ignore_ascii_case(prefix))
        .map(|_| &text[prefix.len()..])
}

/// 診断・経路評価の確度軸（どこまで実測・確認できたか）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Confidence {
    /// 実測ピーク・OS 設定・通過確認テストで事実を確認した。
    Verified,
    /// 機器構成や命名規則から合理的に推定した。
    Inferred,
    /// 外部ソフト内部・ASIO/排他出力先・物理機器の先など直接観測できない。
    Unverified,
}

/// 診断・経路評価の健全性軸（正常か、確認や対処が必要か）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HealthStatus {
    /// 期待どおりの信号・設定が確認されている、または異常兆候なし。
    Ok,
    /// 外部設定の確認・通過テスト・チャンネル探索など利用者の確認が必要。
    ActionNeeded,
    /// 機器抜去・無効化・周波数不一致・循環・無音継続・通過テスト不一致などの異常あり。
    Problem,
}

/// エンドポイントの方向。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum EndpointDirection {
    Render,
    Capture,
}

/// Windows Core Audio のエンドポイント状態（`DEVICE_STATEMASK_ALL` に対応）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum EndpointState {
    Active,
    /// 端子（ジャック等）が抜けている状態。
    Unplugged,
    /// USB DAC 抜去などで現在システムに接続されていない状態。
    NotPresent,
    /// Windows のサウンド設定で無効化されている状態。
    Disabled,
    Unknown,
}

/// 非 `ACTIVE` 端点へ COM `Activate()` を呼ばないための純粋ガード。
pub fn should_activate_endpoint(state: EndpointState) -> bool {
    matches!(state, EndpointState::Active)
}

/// 機器の分類（目的別接続提案で物理機器と仮想機器を区別する）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DeviceKind {
    Physical,
    VirtualCable,
    Voicemeeter,
    Unknown,
}

/// 機器名と説明文から物理・仮想ケーブル・Voicemeeter を分類する。
pub fn classify_device_kind(name: &str, description: Option<&str>) -> DeviceKind {
    let combined = match description {
        Some(desc) if !desc.trim().is_empty() => format!("{name} {desc}").to_lowercase(),
        _ => name.to_lowercase(),
    };
    if combined.contains("voicemeeter") {
        return DeviceKind::Voicemeeter;
    }
    if cable_family(name, "Output").is_some()
        || cable_family(name, "Input").is_some()
        || cable_family(name, "In 16ch").is_some()
        || combined.contains("vb-audio virtual cable")
        || combined.contains("vb-cable")
        || combined.contains("virtual audio cable")
        || combined.contains("hi-fi cable")
        || combined.contains("blackhole")
    {
        return DeviceKind::VirtualCable;
    }
    if name.trim().is_empty() {
        return DeviceKind::Unknown;
    }
    DeviceKind::Physical
}

/// ASIO ドライバー名が Voicemeeter 系か判定する。
pub fn is_asio_driver_voicemeeter(driver_name: &str) -> bool {
    driver_name.to_lowercase().contains("voicemeeter")
}

/// 実行中プロセス名一覧から Voicemeeter の起動有無とエディション推定を返す。
pub fn detect_voicemeeter_edition<'a>(
    process_names: impl IntoIterator<Item = &'a str>,
) -> (bool, Option<String>) {
    let mut running = false;
    let mut edition: Option<&'static str> = None;
    for raw in process_names {
        let name = sanitized_app_display_name(raw).to_ascii_lowercase();
        let found = match name.as_str() {
            "voicemeeter8x64.exe" | "voicemeeter8.exe" => Some("Potato"),
            "voicemeeterpro_x64.exe" | "voicemeeterpro.exe" => Some("Banana"),
            "voicemeeter_x64.exe" | "voicemeeter.exe" => Some("Standard"),
            _ => None,
        };
        if let Some(label) = found {
            running = true;
            // Potato > Banana > Standard の優先順で最も多機能なものを採用する。
            let rank = |ed: &str| match ed {
                "Potato" => 3,
                "Banana" => 2,
                _ => 1,
            };
            if edition.is_none_or(|cur| rank(label) > rank(cur)) {
                edition = Some(label);
            }
        }
    }
    (running, edition.map(str::to_string))
}

/// ピーク観測の結果（取得不能・未オープン Capture・排他出力では `Unverified` を明示する）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum PeakReading {
    Measured { peak: f32 },
    Unverified,
}

impl PeakReading {
    /// 実測ピーク値が閾値以上か判定する（`Unverified` は常に `false`）。
    pub fn is_above(&self, threshold: f32) -> bool {
        match *self {
            Self::Measured { peak } => peak.is_finite() && peak >= threshold,
            Self::Unverified => false,
        }
    }
}

/// 観測された Windows オーディオエンドポイント情報（フルパス等の機微情報を含まない）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvironmentEndpoint {
    pub id: EndpointId,
    pub name: String,
    pub direction: EndpointDirection,
    pub state: EndpointState,
    pub kind: DeviceKind,
    pub mix_format_sample_rate_hz: Option<u32>,
    pub is_default: bool,
    pub is_default_communications: bool,
    /// エンドポイント自体のミュート状態（非 `ACTIVE` や取得失敗時は `None`）。
    pub endpoint_muted: Option<bool>,
    pub peak: PeakReading,
}

/// 観測された再生中アプリのセッション情報（フルパスは出力せず `app_key` とファイル名のみ）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveAppSession {
    pub app_key: String,
    pub name: String,
    pub endpoint_id: EndpointId,
    pub endpoint_name: String,
    /// 出力先エンドポイントのミュート状態（`IAudioEndpointVolume::GetMute`。取得失敗時は `None`）。
    pub endpoint_muted: Option<bool>,
    /// アプリ個別のセッションミュート状態（`ISimpleAudioVolume::GetMute`。未確認時は `None`）。
    pub session_muted: Option<bool>,
    pub peak: PeakReading,
}

/// Voicemeeter の導入・起動状態。
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VoicemeeterStatus {
    pub installed_driver: bool,
    pub running: bool,
    pub edition_hint: Option<String>,
}

/// 読み取り専用の環境観測スナップショット（GPUI・診断エンジン・将来 MCP の共通契約）。
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvironmentSnapshot {
    pub collected_at_unix_ms: u64,
    pub endpoints: Vec<EnvironmentEndpoint>,
    pub sessions: Vec<ActiveAppSession>,
    pub asio_drivers: Vec<String>,
    pub voicemeeter: VoicemeeterStatus,
    pub warnings: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_rate_suffix_only_for_valid_rate_tags() {
        assert_eq!(without_rate("CABLE Output [48kHz]"), "CABLE Output");
        assert_eq!(without_rate("CABLE Output [44/48/96kHz]"), "CABLE Output");
        assert_eq!(without_rate("CABLE Output [foo]"), "CABLE Output [foo]");
        assert_eq!(
            without_rate("CABLE Output [48kHz] "),
            "CABLE Output [48kHz] "
        );
    }

    #[test]
    fn a_cable_output_device_names_the_side_the_receiver_picks() {
        let capture = |name| cable_capture_name(name);
        assert_eq!(
            capture("CABLE Input (VB-Audio Virtual Cable)").as_deref(),
            Some("CABLE Output")
        );
        assert_eq!(
            capture("CABLE-A Input (VB-Audio Cable A)").as_deref(),
            Some("CABLE-A Output")
        );
        assert_eq!(
            capture("CABLE In 16ch (VB-Audio Virtual Cable)").as_deref(),
            Some("CABLE Output")
        );
        assert_eq!(
            capture("CABLE-B In 16ch (VB-Audio Cable B)").as_deref(),
            Some("CABLE-B Output")
        );
        // 録音側と、対の分からない機器は推測しない。
        assert_eq!(capture("CABLE Output (VB-Audio Virtual Cable)"), None);
        assert_eq!(
            capture("VoiceMeeter Input (VB-Audio VoiceMeeter VAIO)"),
            None
        );
        assert_eq!(capture("Speakers (Realtek(R) Audio)"), None);
    }

    #[test]
    fn vb_cable_playback_and_loop_detection() {
        assert_eq!(
            cable_playback_name("CABLE Output (VB-Audio Virtual Cable) [48kHz]"),
            Some("CABLE Input".to_string())
        );
        assert_eq!(
            cable_playback_name("CABLE-A Output (VB-Audio Cable A)"),
            Some("CABLE-A Input".to_string())
        );
        assert!(cable_loops(
            "CABLE Output (VB-Audio Virtual Cable) [48kHz]",
            "CABLE Input (VB-Audio Virtual Cable)"
        ));
        assert!(cable_loops(
            "CABLE-A Output (VB-Audio Cable A)",
            "CABLE-A In 16ch (VB-Audio Cable A)"
        ));
        assert!(!cable_loops(
            "CABLE-A Output (VB-Audio Cable A)",
            "CABLE-B Input (VB-Audio Cable B)"
        ));
        assert!(!cable_loops(
            "CABLE Output (VB-Audio Virtual Cable)",
            "TOPPING USB Audio Device"
        ));
    }

    #[test]
    fn endpoint_id_normalizes_wasapi_and_asio() {
        use std::collections::HashSet;

        let raw_lower = "{0.0.0.00000000}.{11111111-2222-3333-4444-555555555555}";
        let raw_upper = "{0.0.0.00000000}.{11111111-2222-3333-4444-AAAAAAAAAAAA}";
        let from_cpal = EndpointId::from_device_id(&format!("wasapi:{raw_upper}"), Some("wasapi"));
        let from_mm = EndpointId::from_raw_mmdevice_id(&raw_upper.to_lowercase());
        assert_eq!(from_cpal, from_mm);
        assert!(from_cpal.matches_raw_mmdevice_id(raw_upper));
        assert_eq!(
            from_cpal.as_raw_mmdevice_id(),
            Some(raw_upper.to_lowercase().as_str())
        );

        // 大文字の JSON から復元しても Eq / Hash が一致する。
        let deserialized: EndpointId =
            serde_json::from_str(&format!(r#"{{"kind":"wasapi","value":"{raw_upper}"}}"#))
                .expect("deserialize uppercase wasapi id");
        assert_eq!(deserialized, from_mm);
        let mut set = HashSet::new();
        set.insert(from_mm);
        assert!(set.contains(&deserialized));

        let asio = EndpointId::from_device_id("Voicemeeter Insert Virtual ASIO", Some("asio"));
        assert_eq!(
            asio,
            EndpointId::Asio("Voicemeeter Insert Virtual ASIO".to_string())
        );
        assert_eq!(asio.as_raw_mmdevice_id(), None);
        assert!(!asio.matches_raw_mmdevice_id(raw_lower));
    }

    #[test]
    fn only_active_endpoints_may_be_activated() {
        assert!(should_activate_endpoint(EndpointState::Active));
        assert!(!should_activate_endpoint(EndpointState::Unplugged));
        assert!(!should_activate_endpoint(EndpointState::NotPresent));
        assert!(!should_activate_endpoint(EndpointState::Disabled));
        assert!(!should_activate_endpoint(EndpointState::Unknown));
    }

    #[test]
    fn app_display_name_strips_full_paths_and_control_chars() {
        assert_eq!(
            sanitized_app_display_name(
                r"C:\Users\alice\AppData\Local\Amazon Music\Amazon Music.exe"
            ),
            "Amazon Music.exe"
        );
        assert_eq!(
            sanitized_app_display_name("/opt/player/app\u{0000}\n\r\tname.exe"),
            "app name.exe"
        );
    }

    #[test]
    fn app_label_drops_only_a_trailing_exe() {
        assert_eq!(app_label("Amazon Music.exe"), "Amazon Music");
        assert_eq!(app_label("CHROME.EXE"), "CHROME");
        assert_eq!(app_label("音楽"), "音楽");
        assert_eq!(app_label("setup.exe.old"), "setup.exe.old");
        assert_eq!(app_label(".exe"), ".exe");
        assert_eq!(app_label(""), "");
    }

    #[test]
    fn only_known_wallpaper_apps_are_ambient() {
        for name in ["wallpaper64.exe", "Wallpaper32.exe", "webwallpaper64"] {
            assert!(is_ambient_app(name), "{name}");
        }
        for name in ["Amazon Music.exe", "wallpaper.exe", "mywallpaper64.exe", ""] {
            assert!(!is_ambient_app(name), "{name}");
        }
    }

    #[test]
    fn device_kind_and_voicemeeter_detection() {
        assert_eq!(
            classify_device_kind("Voicemeeter Input (VB-Audio Voicemeeter VAIO)", None),
            DeviceKind::Voicemeeter
        );
        assert_eq!(
            classify_device_kind("CABLE Output (VB-Audio Virtual Cable)", None),
            DeviceKind::VirtualCable
        );
        assert_eq!(
            classify_device_kind("TOPPING USB Audio Device", Some("Headphones")),
            DeviceKind::Physical
        );
        assert_eq!(
            detect_voicemeeter_edition(["explorer.exe", "voicemeeterpro.exe"]),
            (true, Some("Banana".to_string()))
        );
        assert_eq!(
            detect_voicemeeter_edition(["voicemeeter.exe", "voicemeeter8x64.exe"]),
            (true, Some("Potato".to_string()))
        );
        assert_eq!(detect_voicemeeter_edition(["chrome.exe"]), (false, None));
    }

    #[test]
    fn snapshot_dto_round_trips_json_with_two_axis_types() {
        let snapshot = EnvironmentSnapshot {
            collected_at_unix_ms: 1_700_000_000_000,
            endpoints: vec![EnvironmentEndpoint {
                id: EndpointId::from_raw_mmdevice_id("{0.0.0.00000000}.{abc}"),
                name: "TOPPING USB DAC".to_string(),
                direction: EndpointDirection::Render,
                state: EndpointState::NotPresent,
                kind: DeviceKind::Physical,
                mix_format_sample_rate_hz: None,
                is_default: false,
                is_default_communications: false,
                endpoint_muted: None,
                peak: PeakReading::Unverified,
            }],
            sessions: vec![ActiveAppSession {
                app_key: "deadbeef".to_string(),
                name: "Amazon Music.exe".to_string(),
                endpoint_id: EndpointId::from_raw_mmdevice_id("{0.0.0.00000000}.{def}"),
                endpoint_name: "Voicemeeter Input".to_string(),
                endpoint_muted: Some(false),
                session_muted: Some(false),
                peak: PeakReading::Measured { peak: 0.42 },
            }],
            asio_drivers: vec!["Voicemeeter Insert Virtual ASIO".to_string()],
            voicemeeter: VoicemeeterStatus {
                installed_driver: true,
                running: true,
                edition_hint: Some("Banana".to_string()),
            },
            warnings: Vec::new(),
        };
        let json = serde_json::to_string(&snapshot).expect("serialize snapshot");
        let parsed: EnvironmentSnapshot = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(parsed, snapshot);
        assert!(!json.contains("C:\\"));

        let pair = (Confidence::Verified, HealthStatus::Problem);
        let pair_json = serde_json::to_string(&pair).expect("serialize axes");
        assert_eq!(pair_json, r#"["verified","problem"]"#);
    }
}

//! デザイントークン。正本は `tokens.json`（このクレートの直下。色の値はここで直す）。
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    Light,
    Dark,
    Gaming,
}

impl Theme {
    pub const ALL: [Theme; 3] = [Theme::Light, Theme::Dark, Theme::Gaming];
}

/// 不透明な sRGB の色。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    /// `#rrggbb` を読む。
    pub fn parse_hex(text: &str) -> Option<Self> {
        let hex = text.strip_prefix('#')?;
        if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let channel = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
        Some(Self {
            r: channel(0)?,
            g: channel(2)?,
            b: channel(4)?,
        })
    }
}

impl fmt::Display for Rgb {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
    }
}

impl<'de> Deserialize<'de> for Rgb {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Rgb::parse_hex(&text)
            .ok_or_else(|| serde::de::Error::custom(format!("#rrggbb ではない色です: {text}")))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThemedColor {
    pub light: Rgb,
    pub dark: Rgb,
    pub gaming: Rgb,
}

impl ThemedColor {
    pub fn get(&self, theme: Theme) -> Rgb {
        match theme {
            Theme::Light => self.light,
            Theme::Dark => self.dark,
            Theme::Gaming => self.gaming,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tokens {
    pub source: String,
    pub themes: Vec<Theme>,
    /// 名前は役割で付ける（例：`primary`、`muted-foreground`）。
    pub colors: BTreeMap<String, ThemedColor>,
    /// 角丸（px）。
    pub radius: BTreeMap<String, f32>,
    /// 幅（px）：`content` は1列の中身の最大幅、`column` と `column-max` は2列の各列の最小幅と最大幅、`flex-min` は伸びる欄の最小幅、`field` は短い欄の幅。
    pub width: BTreeMap<String, f32>,
    /// 余白（px）：`page` ページの外周、`page-narrow` 2列が並ばない狭いページの外周、`section` 題名の下・カードの間・列の間、`inset` カードの内側、`item` カードの中の要素の間。
    pub space: BTreeMap<String, f32>,
    /// 不透明度の段：`wash` 薄い地、`tint` 選んだ・乗せた地、`selection` 文字の選択、`edge` 縁、`half` 押せない・OFF、`press` 押している、`hover` 乗せている。
    pub opacity: BTreeMap<String, f32>,
    /// 動きの時間（ms）：`page` ページと子の列の切り替え、`shift` 画面の中で切り替わる欄、`open`・`close` 畳む区画の開閉、
    /// `enter`・`exit` お知らせの出入り、`slide` 切り替えの選んだ印、`pulse` 録音中の印の脈の周期（DESIGN 5.6）。
    pub motion: BTreeMap<String, f32>,
}

impl Tokens {
    pub fn from_json(text: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(text)
    }

    pub fn color(&self, name: &str, theme: Theme) -> Option<Rgb> {
        self.colors.get(name).map(|color| color.get(theme))
    }

    pub fn radius(&self, name: &str) -> Option<f32> {
        self.radius.get(name).copied()
    }

    pub fn width(&self, name: &str) -> Option<f32> {
        self.width.get(name).copied()
    }

    pub fn space(&self, name: &str) -> Option<f32> {
        self.space.get(name).copied()
    }

    pub fn opacity(&self, name: &str) -> Option<f32> {
        self.opacity.get(name).copied()
    }

    pub fn motion(&self, name: &str) -> Option<f32> {
        self.motion.get(name).copied()
    }
}

const TOKENS_JSON: &str = include_str!("../tokens.json");

/// アプリに埋め込んだトークン。形の誤りは試験 `builtin_tokens_load` で止める。
pub fn tokens() -> &'static Tokens {
    static TOKENS: OnceLock<Tokens> = OnceLock::new();
    TOKENS.get_or_init(|| {
        Tokens::from_json(TOKENS_JSON)
            .expect("埋め込んだ crates/auralyn-core/tokens.json が読めません")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_tokens_load() {
        let tokens = tokens();
        assert_eq!(tokens.themes, Theme::ALL);
        assert!(!tokens.colors.is_empty());
        for name in ["background", "foreground", "primary", "card"] {
            for theme in Theme::ALL {
                assert!(tokens.color(name, theme).is_some(), "{name} {theme:?}");
            }
        }
        assert_eq!(tokens.radius("card"), Some(12.0));
        assert_eq!(tokens.width("content"), Some(560.0));
        assert!(tokens.space.values().all(|v| *v > 0.0));
        assert!(tokens.opacity.values().all(|v| (0.0..1.0).contains(v)));
    }

    /// 動きは 300ms 以内（繰り返す脈の周期を除く）、消える・閉じる方を出る・開く方より短くする（DESIGN 5.6）。
    #[test]
    fn motion_is_short_and_leaving_is_shorter() {
        let tokens = tokens();
        let ms = |name| tokens.motion(name).expect(name);
        for (name, value) in &tokens.motion {
            if name != "pulse" {
                assert!(*value > 0.0 && *value <= 300.0, "{name} {value}");
            }
        }
        assert!(ms("exit") < ms("enter"));
        assert!(ms("close") < ms("open"));
    }

    /// WCAG の相対輝度。
    fn luminance(c: Rgb) -> f64 {
        let lin = |v: u8| {
            let v = f64::from(v) / 255.0;
            if v <= 0.03928 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b)
    }

    fn ratio(a: &str, b: &str, theme: Theme) -> f64 {
        let [a, b] = [a, b].map(|name| luminance(tokens().color(name, theme).unwrap()));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn cards_stand_above_the_background_in_every_theme() {
        // 区画は面の明るさで分ける（2026-12-03 本人が選んだ）。カードは地より明るく、計器の溝は地より沈める。
        for theme in Theme::ALL {
            let [well, background, card] = ["well", "background", "card"]
                .map(|name| luminance(tokens().color(name, theme).unwrap()));
            assert!(well < background && background < card, "{theme:?}");
            let ratio = ratio("card", "background", theme);
            assert!(ratio >= 1.1, "{theme:?}: {ratio:.2}");
        }
    }

    #[test]
    fn card_borders_are_faint_in_every_theme() {
        // 枠は見えるが罫線にならない薄さにする（11-29 の「枠とカード 2:1 以上」を 2026-12-03 に置き換えた）。
        for theme in Theme::ALL {
            let ratio = ratio("border", "card", theme);
            assert!((1.15..=1.6).contains(&ratio), "{theme:?}: {ratio:.2}");
        }
    }

    #[test]
    fn control_edges_stand_out_in_every_theme() {
        // 面の枠を薄くしても、入力欄・枠線のボタン・押せる行の縁はカードと 2:1 以上に保つ。
        for theme in Theme::ALL {
            let ratio = ratio("control-border", "card", theme);
            assert!(ratio >= 2.0, "{theme:?}: {ratio:.2}");
        }
    }

    #[test]
    fn meter_fills_stand_off_the_well_in_every_theme() {
        // メーターとゲージの塗りは、計器の溝と 3:1 以上離す（WCAG 1.4.11、#1079）。
        for theme in Theme::ALL {
            for fill in [
                "aurora-green",
                "aurora-teal",
                "meter-warning",
                "meter-danger",
            ] {
                let ratio = ratio(fill, "well", theme);
                assert!(ratio >= 3.0, "{theme:?} {fill}: {ratio:.2}");
            }
        }
    }

    #[test]
    fn hex_colors_round_trip() {
        let color = Rgb::parse_hex("#0b6f65").unwrap();
        assert_eq!(
            color,
            Rgb {
                r: 0x0b,
                g: 0x6f,
                b: 0x65
            }
        );
        assert_eq!(color.to_string(), "#0b6f65");
        for bad in ["0b6f65", "#0b6f6", "#0b6f65ff", "#zz6f65"] {
            assert_eq!(Rgb::parse_hex(bad), None, "{bad}");
        }
    }

    #[test]
    fn unknown_color_names_and_bad_values_are_errors() {
        assert!(Tokens::from_json(
            r##"{"source":"x","themes":[],"colors":{"a":{"light":"#000000","dark":"#000000","gaming":"red"}},"radius":{}}"##
        )
        .is_err());
        assert!(tokens().color("no-such-color", Theme::Dark).is_none());
    }
}

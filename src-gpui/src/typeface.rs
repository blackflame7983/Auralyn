//! 画面の書体。Noto Sans JP（Google Fonts の可変フォント、SIL OFL 1.1。全文は `assets/fonts/OFL.txt`）を実行ファイルに入れて使う。
//! Yu Gothic UI は小さい字で線が細く、文の多い所で読み疲れたので替えた（docs/gpui/decisions.md 2026-11-27）。

use std::borrow::Cow;

use gpui_kit::component::Theme;
use gpui_kit::App;

pub const FAMILY: &str = "Noto Sans JP";
static NOTO_SANS_JP: &[u8] = include_bytes!("../assets/fonts/NotoSansJP-Variable.ttf");

/// 書体を読み込み、部品（ポップオーバー・ツールチップも）の書体にする。読めなければ GPUI の既定の書体のまま。
pub fn install(cx: &mut App) {
    if let Err(error) = cx
        .text_system()
        .add_fonts(vec![Cow::Borrowed(NOTO_SANS_JP)])
    {
        log::warn!("書体 {FAMILY} を読み込めません: {error}");
        return;
    }
    Theme::update(cx, |theme| theme.font_family = FAMILY.into());
}

/// 同梱の書体で1行に並べたときの幅（px）。字の送り幅を足す。太さは可変フォントの wght 軸で選ぶ
/// （GPUI は DirectWrite で同じ太さの名前付きインスタンスを選ぶ）。カーニングは足さない。同梱の書体には
/// 字送りを詰める組も広げる組（`(j` など）もあるので、実際の描画より狭くも広くも出うる。境界に近い名前は実機で確かめる。
#[cfg(test)]
pub(crate) fn width(text: &str, size: f32, weight: gpui_kit::FontWeight) -> f32 {
    let mut face = ttf_parser::Face::parse(NOTO_SANS_JP, 0).expect("同梱の書体を読めません");
    face.set_variation(ttf_parser::Tag::from_bytes(b"wght"), weight.0)
        .expect("同梱の書体に wght 軸がありません");
    let units: u32 = text
        .chars()
        .map(|c| {
            let glyph = face
                .glyph_index(c)
                .unwrap_or_else(|| panic!("{FAMILY} に「{c}」の字がありません"));
            u32::from(face.glyph_hor_advance(glyph).expect("送り幅がありません"))
        })
        .sum();
    units as f32 * size / f32::from(face.units_per_em())
}

#[cfg(test)]
mod tests {
    use super::width;
    use gpui_kit::FontWeight;

    /// 測り方の確かめ：全角の字は 1em、太字は細字より広い。
    #[test]
    fn a_full_width_character_is_one_em_and_bold_is_wider() {
        assert_eq!(width("音", 12., FontWeight::NORMAL), 12.);
        assert!(
            width("Connection", 12., FontWeight::BOLD)
                > width("Connection", 12., FontWeight::NORMAL)
        );
    }
}

//! 送れる領域の続きの印（DESIGN 10.3、#1001）。

/// 下に続きがあるか。`offset_y` は送った量（下へ送るほど負）、`max_y` は送れる最大量。
/// 1px 未満の残りは端とみなす（小数の丸めで印が残らないように）。
pub fn more_below(offset_y: f32, max_y: f32) -> bool {
    max_y + offset_y >= 1.0
}

/// 下に続きがあるとき、下端のフェードが隠す高さ（px）。
pub const FADE: f32 = 40.0;
/// 送った先で、部品の端と領域の端の間に残す量（px）。フォーカスの輪（3px）が切れないようにする。
const EDGE: f32 = 8.0;

/// 部品を見える所へ出す `offset_y`。もう見えていれば `None`（ページを動かさない）。
/// `view` は見えている範囲の上端と下端（上に重なる面があれば、その下から）、`item` は部品の上端と下端で、
/// どちらも窓の中の位置。範囲より高い部品は上端を見せる。送れる端で止まる。
pub fn reveal(offset_y: f32, max_y: f32, view: (f32, f32), item: (f32, f32)) -> Option<f32> {
    let below = if more_below(offset_y, max_y) {
        FADE
    } else {
        EDGE
    };
    let above = view.0 + EDGE - item.0;
    let shift = if above > 0.0 {
        above
    } else if item.1 > view.1 - below {
        // 送った先が下の端ならフェードは消えるが、端で止まる（下の `clamp`）ので分けない。
        (view.1 - FADE - item.1).max(above)
    } else {
        return None;
    };
    let to = (offset_y + shift).clamp(-max_y.max(0.0), 0.0);
    ((to - offset_y).abs() >= 1.0).then_some(to)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 領域は窓の 50〜650、送れる量は 1000。
    const VIEW: (f32, f32) = (50.0, 650.0);

    #[test]
    fn a_visible_item_does_not_move_the_page() {
        assert_eq!(reveal(-300.0, 1000.0, VIEW, (100.0, 132.0)), None);
        assert_eq!(reveal(-300.0, 1000.0, VIEW, (578.0, 610.0)), None);
        // 送り切った下端にはフェードが無いので、端の近くでも動かさない。
        assert_eq!(reveal(-1000.0, 1000.0, VIEW, (600.0, 632.0)), None);
        // 送れないページは動かさない。
        assert_eq!(reveal(0.0, 0.0, VIEW, (700.0, 732.0)), None);
    }

    #[test]
    fn a_hidden_item_comes_out_from_under_the_edges() {
        // 下に隠れた部品は、フェードの上まで。
        assert_eq!(reveal(0.0, 1000.0, VIEW, (700.0, 732.0)), Some(-122.0));
        // 見えていてもフェードの下なら、そこから出す。
        assert_eq!(reveal(0.0, 1000.0, VIEW, (600.0, 632.0)), Some(-22.0));
        // 上に隠れた部品は、上端（重なる面があればその下）から EDGE だけ離す。
        assert_eq!(reveal(-300.0, 1000.0, VIEW, (10.0, 42.0)), Some(-252.0));
        assert_eq!(
            reveal(-300.0, 1000.0, (110.0, 650.0), (80.0, 112.0)),
            Some(-262.0)
        );
    }

    #[test]
    fn the_page_stops_at_its_ends_and_a_tall_item_shows_its_top() {
        assert_eq!(reveal(-10.0, 1000.0, VIEW, (10.0, 42.0)), Some(0.0));
        assert_eq!(reveal(-900.0, 1000.0, VIEW, (720.0, 752.0)), Some(-1000.0));
        assert_eq!(reveal(0.0, 1000.0, VIEW, (300.0, 1300.0)), Some(-242.0));
    }

    #[test]
    fn mark_shows_until_the_end() {
        assert!(more_below(0.0, 120.0));
        assert!(more_below(-100.0, 120.0));
        assert!(!more_below(-119.5, 120.0));
        assert!(!more_below(-120.0, 120.0));
        assert!(!more_below(0.0, 0.0));
    }
}

//! 送れる領域の続きの印（DESIGN 10.3、#1001）。

/// 下に続きがあるか。`offset_y` は送った量（下へ送るほど負）、`max_y` は送れる最大量。
/// 1px 未満の残りは端とみなす（小数の丸めで印が残らないように）。
pub fn more_below(offset_y: f32, max_y: f32) -> bool {
    max_y + offset_y >= 1.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mark_shows_until_the_end() {
        assert!(more_below(0.0, 120.0));
        assert!(more_below(-100.0, 120.0));
        assert!(!more_below(-119.5, 120.0));
        assert!(!more_below(-120.0, 120.0));
        assert!(!more_below(0.0, 0.0));
    }
}

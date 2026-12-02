//! 画面に出す数の書き方。負の数は欧文の「-」ではなく負号「−」（U+2212）で書く。
//! 同梱の Noto Sans JP では「−」が数字・「+」と同じ送り幅（521/1000）で、「-」（324）だと桁がずれる（DESIGN 5.3）。
//! 入力欄の中身など、利用者が書き換える文字には使わない。

/// 小数 `decimals` 桁で書く。丸めて 0 になる負の数は「0」と書く（「−0.0」としない）。
pub fn fixed(value: f32, decimals: usize) -> String {
    signed(format!("{value:.decimals$}"))
}

/// 整数を書く。
pub fn whole(value: i64) -> String {
    signed(value.to_string())
}

/// 先頭の「-」を負号にする。ほかの所で書いた数（OBS の値など）にも使う。
pub fn signed(text: String) -> String {
    match text.strip_prefix('-') {
        Some(rest) if rest.chars().all(|c| matches!(c, '0' | '.')) => rest.to_owned(),
        Some(rest) => format!("−{rest}"),
        None => text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn negatives_use_the_minus_sign() {
        assert_eq!(fixed(-1.0, 1), "−1.0");
        assert_eq!(fixed(-1.04, 1), "−1.0");
        assert_eq!(fixed(1.5, 1), "1.5");
        assert_eq!(fixed(-12.0, 0), "−12");
        assert_eq!(whole(-200), "−200");
        assert_eq!(whole(35), "35");
        assert_eq!(signed("-0.25".into()), "−0.25");
    }

    #[test]
    fn rounding_to_zero_drops_the_sign() {
        assert_eq!(fixed(-0.04, 1), "0.0");
        assert_eq!(fixed(-0.0, 0), "0");
        assert_eq!(whole(0), "0");
    }
}

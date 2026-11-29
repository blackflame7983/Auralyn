//! スライダーの値を数で入れる（#988）。

/// 入れた文字を値にする。数で始まらなければ `None`。
/// 全角の数字・記号を読み、桁区切りの「,」と後ろの単位（%・dB・ms・Hz・s）は読み飛ばす。範囲に収め、刻みに合わせる。
pub fn typed(text: &str, min: f32, max: f32, step: f32) -> Option<f32> {
    let ascii: String = text
        .trim()
        .chars()
        .map(|c| match c {
            '０'..='９' => char::from(b'0' + (c as u32 - '０' as u32) as u8),
            '－' | '−' | 'ー' => '-',
            '＋' => '+',
            '．' => '.',
            _ => c,
        })
        .filter(|c| !matches!(c, ',' | '，'))
        .collect();
    let number: String = ascii
        .chars()
        .enumerate()
        .take_while(|(i, c)| {
            c.is_ascii_digit() || *c == '.' || (*i == 0 && (*c == '-' || *c == '+'))
        })
        .map(|(_, c)| c)
        .collect();
    let value: f32 = number.parse().ok().filter(|v: &f32| v.is_finite())?;
    let value = value.clamp(min, max);
    if step <= 0.0 {
        return Some(value);
    }
    let snapped = min + ((value - min) / step).round() * step;
    // 刻みの小数の桁に丸める（0.1 刻みで -0.99999 のような端数を残さない）。
    let digits = (-step.log10().floor()).max(0.0) as i32;
    let scale = 10f32.powi(digits);
    Some(((snapped * scale).round() / scale).clamp(min, max))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_numbers_with_units_and_full_width() {
        assert_eq!(typed("-1", -12.0, -0.1, 0.1), Some(-1.0));
        assert_eq!(typed(" −１．５ dB", -12.0, -0.1, 0.1), Some(-1.5));
        assert_eq!(typed("80%", 25.0, 125.0, 5.0), Some(80.0));
        assert_eq!(typed("82", 25.0, 125.0, 5.0), Some(80.0));
        assert_eq!(typed("1,000", 20.0, 1000.0, 10.0), Some(1000.0));
        assert_eq!(typed("＋５", 0.0, 100.0, 1.0), Some(5.0));
    }

    #[test]
    fn clamps_and_refuses_non_numbers() {
        assert_eq!(typed("5", -12.0, -0.1, 0.1), Some(-0.1));
        assert_eq!(typed("9999", 20.0, 1000.0, 10.0), Some(1000.0));
        assert_eq!(typed("", 0.0, 100.0, 1.0), None);
        assert_eq!(typed("abc", 0.0, 100.0, 1.0), None);
        assert_eq!(typed("-", 0.0, 100.0, 1.0), None);
    }
}

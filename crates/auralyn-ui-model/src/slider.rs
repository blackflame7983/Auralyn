//! スライダーの塗りと基準の目印の位置（#988）。位置は溝の左端を 0、右端を 1 とした割合。

/// 塗りの起点の値。0 をまたぐ範囲（−3〜+3 dB など）は 0 から、ほかは左端から塗る。
pub fn origin(min: f32, max: f32) -> f32 {
    if min < 0.0 && max > 0.0 {
        0.0
    } else {
        min
    }
}

/// `value` の溝の上の位置。範囲の外は端に収める。
pub fn fraction(min: f32, max: f32, value: f32) -> f32 {
    if max <= min {
        return 0.0;
    }
    ((value - min) / (max - min)).clamp(0.0, 1.0)
}

/// 塗る区間（左の位置、右の位置）。起点から今の値まで。
pub fn fill(min: f32, max: f32, value: f32) -> (f32, f32) {
    let from = fraction(min, max, origin(min, max));
    let to = fraction(min, max, value);
    (from.min(to), from.max(to))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signed_ranges_fill_from_zero_and_others_from_the_left() {
        assert_eq!(fill(-3.0, 3.0, 1.5), (0.5, 0.75));
        assert_eq!(fill(-3.0, 3.0, -3.0), (0.0, 0.5));
        assert_eq!(fill(0.0, 200.0, 100.0), (0.0, 0.5));
        assert_eq!(fill(-60.0, 0.0, -30.0), (0.0, 0.5));
        assert_eq!(fill(0.0, 100.0, 150.0), (0.0, 1.0));
    }

    #[test]
    fn marks_sit_where_the_value_is() {
        assert_eq!(fraction(0.0, 200.0, 100.0), 0.5);
        assert_eq!(fraction(-3.0, 3.0, 0.0), 0.5);
        assert_eq!(fraction(1.0, 1.0, 1.0), 0.0);
    }
}

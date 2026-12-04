//! スライダーの塗りと基準の目印の位置（#988）。位置は溝の左端を 0、右端を 1 とした割合。
//! 動かしている途中のつまみが描かれなくなったときに、離したことにするかの決まり（`Gesture`）。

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

/// 動かしている途中のつまみ（1つ）と、それを最後の描画で使える状態で描いたか。
/// 離したこと（`Release`）は、使える状態で描かれているスライダーにしか届かない。描かれなくなった途中のつまみは、
/// 使う側が今の値で離したことにする（`begin_pass`・`lost`・`take` が返す。1つの操作につき1回だけ）。
/// 持ち主は最初に値を変えたつまみ。キー・数の入力・ダブルクリックは変えてすぐ離すので、ほかのつまみを
/// 動かしている間に来ても持ち主を替えない。`T` はつまみを見分けるもの（画面では `WeakEntity<SliderState>`）。
#[derive(Debug)]
pub struct Gesture<T> {
    owner: Option<T>,
    /// 最後の描画で持ち主を描いたか。描画の始めに下ろし、描いたら立てる。
    drawn: bool,
}

impl<T> Gesture<T> {
    pub const fn new() -> Self {
        Self {
            owner: None,
            drawn: false,
        }
    }

    /// 値が変わった（`Change`）。持ち主がいなければ、これが持ち主になる。値を変えたつまみは描かれている。
    pub fn changed(&mut self, slider: T) {
        if self.owner.is_none() {
            self.owner = Some(slider);
            self.drawn = true;
        }
    }

    /// 離した（`Release`）。持ち主なら操作は終わり。
    pub fn released<U: ?Sized>(&mut self, slider: &U)
    where
        T: PartialEq<U>,
    {
        if self.owns(slider) {
            self.owner = None;
        }
    }

    /// `slider` が動かしている途中か。
    pub fn owns<U: ?Sized>(&self, slider: &U) -> bool
    where
        T: PartialEq<U>,
    {
        self.owner.as_ref().is_some_and(|owner| owner == slider)
    }

    /// `slider` を使える状態で描いた。
    pub fn drawn<U: ?Sized>(&mut self, slider: &U)
    where
        T: PartialEq<U>,
    {
        if self.owns(slider) {
            self.drawn = true;
        }
    }

    /// 描画の始め。前の描画で持ち主を描かなかったら、それを返して操作を終える。
    pub fn begin_pass(&mut self) -> Option<T> {
        let lost = self.lost();
        self.drawn = false;
        lost
    }

    /// 描画の合間。最後の描画で持ち主を描かなかったら、それを返して操作を終える（描き直しを待たない）。
    pub fn lost(&mut self) -> Option<T> {
        if self.drawn {
            None
        } else {
            self.owner.take()
        }
    }

    /// 描画が止まる（窓を隠す）とき。描いたかに関わらず、持ち主を返して操作を終える。
    pub fn take(&mut self) -> Option<T> {
        self.owner.take()
    }
}

impl<T> Default for Gesture<T> {
    fn default() -> Self {
        Self::new()
    }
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

    /// つまみ 1 を動かし始め、1回描いたところ。
    fn dragging_one() -> Gesture<u32> {
        let mut gesture = Gesture::new();
        gesture.changed(1);
        assert_eq!(gesture.begin_pass(), None);
        gesture.drawn(&1);
        gesture
    }

    /// 同じ画面で区画を畳む（ページは替わらない）：描かれなくなった次の描画の始めに、1回だけ終える。
    #[test]
    fn a_slider_folded_away_mid_drag_is_finished_once_at_the_next_pass() {
        let mut gesture = dragging_one();
        assert_eq!(gesture.begin_pass(), None);
        // この描画では畳まれていて描かない。
        assert_eq!(gesture.begin_pass(), Some(1));
        assert_eq!(gesture.begin_pass(), None);
        assert_eq!(gesture.lost(), None);
        assert!(!gesture.owns(&1));
    }

    /// 描き直しが来なくても（音声が止まっていて描き直さないなど）、描画の合間に終える。次の描画で2回目は無い。
    #[test]
    fn a_slider_not_drawn_in_the_last_pass_is_finished_between_passes() {
        let mut gesture = dragging_one();
        assert_eq!(gesture.lost(), None);
        assert_eq!(gesture.begin_pass(), None);
        assert_eq!(gesture.lost(), Some(1));
        assert_eq!(gesture.begin_pass(), None);
    }

    /// ふつうに離したら、描かれなくなっても何もしない。
    #[test]
    fn a_released_slider_is_never_finished() {
        let mut gesture = dragging_one();
        gesture.released(&1);
        assert!(!gesture.owns(&1));
        assert_eq!(gesture.begin_pass(), None);
        assert_eq!(gesture.lost(), None);
        assert_eq!(gesture.take(), None);
    }

    /// 1 を動かしている間に、2 をキーで変える（変えてすぐ離す）：持ち主は 1 のまま。1 を畳んだら 1 を終える。
    #[test]
    fn keys_on_another_slider_while_dragging_keep_the_dragged_one() {
        let mut gesture = dragging_one();
        gesture.changed(2);
        gesture.released(&2);
        assert!(gesture.owns(&1));
        assert!(!gesture.owns(&2));
        assert_eq!(gesture.begin_pass(), None);
        // 1 は畳まれ、2 だけを描く。
        gesture.drawn(&2);
        assert_eq!(gesture.begin_pass(), Some(1));
    }

    /// 終えたあと押したまま戻って描かれても、2回目は終えない。次に動かせば、また持ち主になる。
    #[test]
    fn a_finished_slider_drawn_again_is_not_finished_again() {
        let mut gesture = dragging_one();
        assert_eq!(gesture.begin_pass(), None);
        assert_eq!(gesture.begin_pass(), Some(1));
        gesture.drawn(&1);
        assert_eq!(gesture.begin_pass(), None);
        gesture.released(&1);
        assert_eq!(gesture.lost(), None);
        gesture.changed(1);
        assert!(gesture.owns(&1));
    }

    /// 動かし始めたのが描画の合間でも、それまでの描画で描かれていたので終えない。
    #[test]
    fn a_drag_started_between_passes_is_not_lost_before_the_next_pass() {
        let mut gesture = Gesture::new();
        assert_eq!(gesture.begin_pass(), None);
        gesture.drawn(&1);
        gesture.changed(1);
        assert_eq!(gesture.lost(), None);
        assert!(gesture.owns(&1));
    }

    /// 窓を隠すと描画が止まるので、描いていても終える。1回だけ。
    #[test]
    fn hiding_the_window_finishes_a_drawn_drag_once() {
        let mut gesture = dragging_one();
        assert_eq!(gesture.take(), Some(1));
        assert_eq!(gesture.take(), None);
        assert_eq!(gesture.begin_pass(), None);
    }
}

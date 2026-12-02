//! 描画の回数と時間を数える（監査 M3・合格の条件 G7 の計測）。環境変数 `AURALYN_FRAME_STATS=1` のときだけ数え、
//! 1秒ごとにログ（target `frame`）へ1行出す。無いときは起動時に環境変数を1回読むだけで、ほかに何もしない。

use std::time::{Duration, Instant};

/// 1行にまとめる長さ。
const WINDOW: Duration = Duration::from_secs(1);

pub struct FrameStats {
    since: Instant,
    /// `MainView::render` を組んだ回数と、組むのにかかった時間の合計・最長。
    renders: u32,
    total: Duration,
    longest: Duration,
    /// 周期（`MainView::tick`）が `cx.notify()` した回数。
    notifies: u32,
}

impl FrameStats {
    /// `AURALYN_FRAME_STATS=1` なら数え始める。
    pub fn from_env(now: Instant) -> Option<Self> {
        (std::env::var("AURALYN_FRAME_STATS").as_deref() == Ok("1")).then(|| Self::new(now))
    }

    fn new(now: Instant) -> Self {
        Self {
            since: now,
            renders: 0,
            total: Duration::ZERO,
            longest: Duration::ZERO,
            notifies: 0,
        }
    }

    pub fn rendered(&mut self, took: Duration) {
        self.renders += 1;
        self.total += took;
        self.longest = self.longest.max(took);
    }

    pub fn notified(&mut self) {
        self.notifies += 1;
    }

    /// 1秒たったら、その間の数をまとめた1行を返して数え直す。
    pub fn take(&mut self, now: Instant) -> Option<String> {
        let window = now.saturating_duration_since(self.since);
        if window < WINDOW {
            return None;
        }
        let average = self
            .total
            .checked_div(self.renders)
            .unwrap_or(Duration::ZERO);
        let line = format!(
            "window_ms={} renders={} render_avg_us={} render_max_us={} tick_notifies={}",
            window.as_millis(),
            self.renders,
            average.as_micros(),
            self.longest.as_micros(),
            self.notifies,
        );
        *self = Self::new(now);
        Some(line)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_line_per_second_with_counts_and_render_times() {
        let start = Instant::now();
        let mut stats = FrameStats::new(start);
        stats.rendered(Duration::from_micros(1000));
        stats.rendered(Duration::from_micros(3000));
        stats.notified();
        assert_eq!(stats.take(start + Duration::from_millis(999)), None);
        let later = start + Duration::from_millis(1004);
        assert_eq!(
            stats.take(later).as_deref(),
            Some("window_ms=1004 renders=2 render_avg_us=2000 render_max_us=3000 tick_notifies=1")
        );
        assert_eq!(
            stats.take(later + WINDOW).as_deref(),
            Some("window_ms=1000 renders=0 render_avg_us=0 render_max_us=0 tick_notifies=0"),
            "1行出したら数え直す"
        );
    }
}

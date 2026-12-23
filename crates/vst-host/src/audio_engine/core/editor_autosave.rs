//! VST の窓の表示中に、その VST の設定を一定間隔で親へ送る（親が並びの保存に残す）。
//! 異常終了で失う調整を、おおよそこの間隔の分までにする。
//! 親から問い合わせず子から送るのは、自動保存の応答待ちで親を塞がず、その期限切れで子を止めないため。
//! 取得の間、子がほかの命令に応えられないのは変わらない（`REST_PER_CAPTURE`）。
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// 前の取得が終わってから数える。
pub(super) const INTERVAL: Duration = Duration::from_secs(10);
/// 取得の間は子が命令（緊急ミュートなど）に応えられないので、遅い VST ほど間隔を延ばし、取得を時間の1%以下にする。
const REST_PER_CAPTURE: u32 = 100;

/// 窓を開いている VST ごとの、次に取る時刻。1つの遅い VST が、ほかの VST の間隔を延ばさない。
#[derive(Default)]
pub(super) struct EditorAutosave {
    due: HashMap<String, Instant>,
}

impl EditorAutosave {
    /// 窓を開いている VST のうち、時刻が来ているもの。閉じた VST は忘れ、開き直したら数え直す。
    pub(super) fn due(&mut self, open: Vec<String>, now: Instant) -> Vec<String> {
        self.due.retain(|id, _| open.contains(id));
        open.into_iter()
            .filter(|id| now >= *self.due.entry(id.clone()).or_insert(now + INTERVAL))
            .collect()
    }

    pub(super) fn finished(&mut self, id: String, started: Instant, now: Instant) {
        let took = now.saturating_duration_since(started);
        self.due
            .insert(id, now + INTERVAL.max(took * REST_PER_CAPTURE));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);

    fn open(ids: &[&str]) -> Vec<String> {
        ids.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn an_open_editor_is_due_once_per_interval_after_its_last_capture_ends() {
        let start = Instant::now();
        let mut autosave = EditorAutosave::default();
        assert!(autosave.due(open(&["a"]), start).is_empty());
        assert!(autosave.due(open(&["a"]), start + INTERVAL - MS).is_empty());
        assert_eq!(autosave.due(open(&["a"]), start + INTERVAL), ["a"]);
        let ended = start + INTERVAL + MS * 50;
        autosave.finished("a".into(), start + INTERVAL, ended);
        assert!(autosave.due(open(&["a"]), ended + INTERVAL - MS).is_empty());
        assert_eq!(autosave.due(open(&["a"]), ended + INTERVAL), ["a"]);
    }

    #[test]
    fn a_slow_capture_stretches_only_its_own_interval() {
        let start = Instant::now();
        let mut autosave = EditorAutosave::default();
        let ended = start + Duration::from_secs(2);
        autosave.finished("slow".into(), start, ended);
        autosave.finished("fast".into(), ended, ended);
        let both = || open(&["slow", "fast"]);
        assert_eq!(autosave.due(both(), ended + INTERVAL), ["fast"]);
        assert_eq!(
            autosave.due(open(&["slow"]), ended + INTERVAL * 20),
            ["slow"]
        );
        assert!(autosave
            .due(open(&["slow"]), ended + INTERVAL * 20 - MS)
            .is_empty());
    }

    #[test]
    fn a_closed_editor_is_never_due_and_reopening_counts_from_zero() {
        let start = Instant::now();
        let mut autosave = EditorAutosave::default();
        assert!(autosave.due(open(&["a"]), start).is_empty());
        assert!(autosave.due(Vec::new(), start + INTERVAL).is_empty());
        assert!(autosave.due(open(&["a"]), start + INTERVAL).is_empty());
        assert_eq!(autosave.due(open(&["a"]), start + INTERVAL * 2), ["a"]);
    }
}

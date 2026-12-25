//! ミックス後の VST（配信音だけを仕上げる、声用とは別の並び）。`AudioHost::post_mix` を使い、保存も同じ。
//! 変える操作には、画面が最後に見た世代（epoch・revision）を付ける。見た後に変わっていれば断られる（二度押しや古い行への操作を通さない）。
//! ただし値を決める操作は、見た後にこの画面の操作だけで進んでいれば、今の世代で頼む（`Trail`）。
//! どの操作のあとも読み直して画面へ送る。ただし動かしている間の音量（`PreviewGain`）は送るだけで、世代を進めず読み直さない。

use super::*;
use auralyn_ui_model::post_mix::PostMix;
use vst_host_lib::post_mix::{Request as PostRequest, Snapshot as PostSnapshot};

/// 画面が最後に見た世代（epoch・revision）。変える操作に付けて、見た後に変わっていれば断らせる。
pub type Witness = (String, String);

/// ミックス後の VST の操作。
#[derive(Debug, Clone)]
pub enum PostAction {
    Read,
    Enable(bool),
    /// 保存した並びを読み込む（起動し直したあと、有効にする前に要る）。
    Restore,
    Add(Candidate),
    Remove(String),
    /// その位置へ動かす。
    Move {
        id: String,
        to: usize,
    },
    Enabled {
        id: String,
        enabled: bool,
    },
    Muted {
        id: String,
        muted: bool,
    },
    Gain {
        id: String,
        gain: f32,
    },
    /// スライダーを動かしている間の音量。子へ送るだけで、世代を進めず、確定のあとの読み直しも知らせもしない（離したときの `Gain` で行う）。
    PreviewGain {
        id: String,
        gain: f32,
    },
    Editor(String),
    Save,
    /// 保存していない変更を捨てて、保存した並びに戻す。
    Reload,
    /// 保存が読めないときの復旧：今の保存を脇へ保管し、無効にする。
    Reset,
}

/// この画面の操作だけで続けて進めた世代（古い順、最後が最後に読んだ世代）。
/// 画面は前の操作の結果を読む前に次を送ることがある（キーで続けて動かす、溝のダブルクリックで既定へ戻す）。
/// 値を決める操作は繰り返しても同じ結果になるので、ここにある世代を見て送っていれば、今の世代で頼む。
/// ほかで変わった世代はここに無いのでそのまま頼み、ホストが断る。足す・外す・並べ替えなどは、二度押しを通さないようそのまま頼む。
#[derive(Default)]
pub(super) struct Trail(Vec<Witness>);

impl Trail {
    /// 頼むときに付ける世代。
    fn expected(&mut self, action: &PostAction, seen: Witness) -> Witness {
        let Some(at) = self.0.iter().position(|witness| *witness == seen) else {
            return seen;
        };
        // 画面が見る世代は届く順に新しくなり、命令も送った順に届くので、これより前の世代を見た命令はもう来ない。
        self.0.drain(..at);
        let sets_value = matches!(
            action,
            PostAction::Gain { .. }
                | PostAction::PreviewGain { .. }
                | PostAction::Muted { .. }
                | PostAction::Enabled { .. }
                | PostAction::Enable(_)
        );
        match self.0.last() {
            Some(now) if sets_value => now.clone(),
            _ => seen,
        }
    }

    /// 読んだ今の世代。`from` は、通ったこの画面の操作を頼んだ世代。
    fn read(&mut self, from: Option<&Witness>, now: Witness) {
        let start = from.unwrap_or(&now);
        if self.0.last() != Some(start) {
            self.0 = vec![start.clone()];
        }
        if self.0.last() != Some(&now) {
            self.0.push(now);
        }
    }
}

impl Control {
    /// 読むだけなら状態を送る。変える操作なら、画面が見た世代を付けて頼み、その結果（`PostMixDone`）を送ってから、今の状態を送る。
    pub(super) fn post_mix(&mut self, action: PostAction, seen: Option<Witness>) {
        let mut from = None;
        let request = match (action, seen) {
            (PostAction::Read, _) => None,
            (_, None) => Some(Err(anyhow::anyhow!("post-mix state has not been read yet"))),
            (action, Some(seen)) => {
                let (epoch, revision) = self.trail.expected(&action, seen);
                if let PostAction::PreviewGain { id, gain } = action {
                    // 動かしている間に何度も知らせないよう、断られたら記録だけ残す。離したときの `Gain` が知らせる。
                    if let Err(e) = self.host.preview_post_mix_gain(epoch, revision, id, gain) {
                        log::warn!("preview_post_mix_gain: {e}");
                    }
                    return;
                }
                from = Some((epoch.clone(), revision.clone()));
                request(action, epoch, revision, self.posted.as_ref()).map(Ok)
            }
        };
        let mut advanced = None;
        if let Some(request) = request {
            let result = request.and_then(|request| self.host.post_mix(request));
            let done = result.as_ref().map(|_| ()).map_err(|e| e.to_string());
            if done.is_ok() {
                advanced = from;
            }
            let _ = self.notices.send(Notice::PostMixDone(done));
        }
        let result = self.host.post_mix(PostRequest::Snapshot);
        let notice = match result {
            Ok(snapshot) => {
                let view = view(&snapshot);
                self.trail.read(advanced.as_ref(), view.0.seen.clone());
                self.posted = Some(snapshot);
                Ok(view)
            }
            Err(e) => Err(e.to_string()),
        };
        let _ = self.notices.send(Notice::PostMix(notice));
    }

    /// 診断に出す配信ミックスの値。読めない部分は空のまま。
    pub(super) fn mix_stats(&mut self) -> diagnostics::Mix {
        let mut stats = diagnostics::Mix::default();
        if let Ok(snapshot) = self.host.mixing(vst_host_lib::mixing::Request::Snapshot) {
            let engine = snapshot.engine;
            if let Some(a) = engine.accompaniment {
                stats.captured = Some((a.captured_frames, a.nonzero_frames));
                stats.queued = Some(a.queued_frames);
                stats.correction_ppm = Some(a.correction_ppm);
                stats.discontinuities = Some(a.discontinuities);
                stats.timestamp_errors = Some(a.timestamp_errors);
                stats.nonfinite = Some(a.nonfinite_samples);
                stats.discarded = Some(a.waiting_discarded_frames);
            }
            if let Some(clock) = engine.primary_clock {
                stats.primary_queued = Some(clock.queued_frames);
                stats.primary_correction_ppm = Some(clock.correction_ppm);
                stats.underruns = clock.underruns;
            }
            stats.voice_frames = engine.known_voice_processing_frames;
        }
        if let Ok(post) = self.host.post_mix(PostRequest::Snapshot) {
            stats.attached = post.attached;
            stats.ready = post.ready;
            stats.failed = post.failed;
            stats.packets = post.processed_packets;
            stats.sample_rate = post.sample_rate;
            stats.transport_frames = Some(post.transport_latency_frames);
            stats.declared_frames = post.declared_plugin_latency_frames;
        }
        stats
    }
}

/// 画面が見た世代を付けた頼みごと。読むだけ・送るだけ（`PreviewGain`）・動かせない（端）なら `None`。
/// 並べ替えの順は最後に読んだ並びから作る（画面が見た世代と違えば、ホストが断る）。
fn request(
    action: PostAction,
    expected_epoch: String,
    expected_revision: String,
    posted: Option<&PostSnapshot>,
) -> Option<PostRequest> {
    Some(match action {
        PostAction::Read | PostAction::PreviewGain { .. } => return None,
        PostAction::Move { id, to } => PostRequest::Reorder {
            expected_epoch,
            expected_revision,
            ids: moved(posted?, &id, to)?,
        },
        PostAction::Enable(enabled) => PostRequest::Enable {
            expected_epoch,
            expected_revision,
            enabled,
        },
        PostAction::Restore => PostRequest::RestoreSaved {
            expected_epoch,
            expected_revision,
        },
        PostAction::Add(candidate) => PostRequest::Add {
            expected_epoch,
            expected_revision,
            path: candidate.path,
            class_id: candidate.class_id,
        },
        PostAction::Remove(id) => PostRequest::Remove {
            expected_epoch,
            expected_revision,
            id,
        },
        PostAction::Enabled { id, enabled } => PostRequest::Bypass {
            expected_epoch,
            expected_revision,
            id,
            active: !enabled,
        },
        PostAction::Muted { id, muted } => PostRequest::Mute {
            expected_epoch,
            expected_revision,
            id,
            active: muted,
        },
        PostAction::Gain { id, gain } => PostRequest::Gain {
            expected_epoch,
            expected_revision,
            id,
            value: gain,
        },
        PostAction::Editor(id) => PostRequest::Editor {
            expected_epoch,
            expected_revision,
            id,
        },
        PostAction::Save => PostRequest::Save {
            expected_epoch,
            expected_revision,
        },
        PostAction::Reload => PostRequest::Reload {
            expected_epoch,
            expected_revision,
        },
        PostAction::Reset => PostRequest::Reset {
            expected_epoch,
            expected_revision,
        },
    })
}

/// `to` の位置へ動かしたあとの順。動かせないなら `None`。
fn moved(snapshot: &PostSnapshot, id: &str, to: usize) -> Option<Vec<String>> {
    let mut ids: Vec<String> = snapshot.plugins.iter().map(|p| p.id.clone()).collect();
    let index = ids.iter().position(|other| other == id)?;
    rack::place(&mut ids, index, to).then_some(ids)
}

fn view(snapshot: &PostSnapshot) -> (PostMix, Vec<Slot>) {
    let slots = snapshot
        .plugins
        .iter()
        .map(|p| Slot {
            id: p.id.clone(),
            name: p.name.clone(),
            enabled: p.enabled,
            muted: p.muted,
            gain: p.gain,
            loaded: true,
            child: 0,
            path: p.path.clone(),
            class_id: p.class_id.clone(),
            state: None,
        })
        .collect();
    let post = PostMix {
        seen: (snapshot.epoch.clone(), snapshot.revision.clone()),
        enabled: snapshot.enabled,
        running: snapshot.running,
        saved: snapshot
            .saved_plugins
            .iter()
            .map(|p| p.name.clone())
            .collect(),
        restored: snapshot.restored,
        failed: snapshot.failed == Some(true),
        error: snapshot.error.clone(),
    };
    (post, slots)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(revision: u64) -> Witness {
        ("epoch".into(), revision.to_string())
    }

    fn gain(gain: f32) -> PostAction {
        PostAction::Gain {
            id: "a".into(),
            gain,
        }
    }

    /// 溝のダブルクリックで既定へ戻すと、画面は同じ世代を見たまま音量を3回続けて送る（キーで続けて動かしても同じ）。
    #[test]
    fn value_changes_sent_before_their_own_results_arrive_are_applied_in_order() {
        let mut trail = Trail::default();
        trail.read(None, at(0));
        let first = trail.expected(&gain(1.5), at(0));
        assert_eq!(first, at(0));
        trail.read(Some(&first), at(1));
        let second = trail.expected(&gain(1.5), at(0));
        assert_eq!(second, at(1));
        trail.read(Some(&second), at(2));
        assert_eq!(trail.expected(&gain(1.0), at(0)), at(2));
        // 途中の結果を読んでから送っても、今の世代で頼む。
        assert_eq!(trail.expected(&gain(1.0), at(1)), at(2));
    }

    /// 離した直後（確定の結果を読む前）にまた動かすと、試しは画面が見た古い世代のまま届く。
    #[test]
    fn previews_sent_before_the_last_result_arrives_use_the_current_generation() {
        let mut trail = Trail::default();
        trail.read(None, at(0));
        let first = trail.expected(&gain(1.5), at(0));
        trail.read(Some(&first), at(1));
        let preview = PostAction::PreviewGain {
            id: "a".into(),
            gain: 1.2,
        };
        assert_eq!(trail.expected(&preview, at(0)), at(1));
        // 試しは世代を進めないので、続く確定も同じ世代で頼む。
        assert_eq!(trail.expected(&gain(1.2), at(0)), at(1));
    }

    #[test]
    fn changes_made_elsewhere_and_repeated_removals_are_still_refused() {
        let mut trail = Trail::default();
        trail.read(None, at(0));
        // 画面の操作でなく変わった。
        trail.read(None, at(5));
        assert_eq!(trail.expected(&gain(1.0), at(0)), at(0));

        let mut trail = Trail::default();
        trail.read(None, at(0));
        let first = trail.expected(&PostAction::Remove("a".into()), at(0));
        trail.read(Some(&first), at(1));
        // 二度押し：見た世代のまま頼み、ホストに断らせる。
        assert_eq!(
            trail.expected(&PostAction::Remove("a".into()), at(0)),
            at(0)
        );
    }
}

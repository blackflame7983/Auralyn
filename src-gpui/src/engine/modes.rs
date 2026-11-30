//! プリセットの切り替えの様子・ショートカットと OBS のシーンからの切り替え・本番保護・復旧。
//! 切り替えはプリセットの適用（`profile.rs`）と同じ。本番保護・復旧は `AudioHost::live_modes` を使い、操作には直前に読んだ `epoch` と、この窓の id・通し番号を付ける
//! （ホストが重なった操作を断る）。切り替えの反映は後から進むので、音づくりの読み直しは画面が終わりを見てから頼む。

use super::*;
use auralyn_ui_model::live_modes::{LiveModes, Transaction};
use vst_host_lib::audio_engine::live_modes::{
    Intent, Request as ModesRequest, Snapshot as ModesSnapshot,
};

/// 歌・雑談モードの操作。
#[derive(Debug, Clone, PartialEq)]
pub enum ModeAction {
    Read,
    /// ショートカットからプリセットへ切り替える。断られたら上の帯にも出す（隠れていても音づくりの画面を見ていなくても分かるように）。
    Shortcut(String),
    /// OBS のシーン連動からプリセットへ切り替える。その名前のプリセットが無ければ何もしない
    /// （同じ名前の方式では、プリセットの無いシーンがふつうにある）。断られたらショートカットと同じく上の帯に出す。
    Scene(String),
    /// 本番保護を付ける・外す。
    Protect(bool),
    Recover,
}

impl Control {
    /// 読むだけなら状態を送る。変える操作なら結果（`ModesDone`）を送ってから状態を送る。
    pub(super) fn live_modes(&mut self, action: ModeAction) {
        let result = match action {
            ModeAction::Read => {
                let result = self.host.live_modes(ModesRequest::Snapshot);
                return self.send_modes(result);
            }
            ModeAction::Scene(ref name) if !self.known_preset(name) => return,
            ModeAction::Shortcut(ref name) | ModeAction::Scene(ref name) => {
                let result = self.select_preset(name);
                if let Err(e) = &result {
                    let source = if matches!(action, ModeAction::Scene(_)) {
                        "obs_scene"
                    } else {
                        "shortcut"
                    };
                    self.fail(source, anyhow::anyhow!("{e}"));
                }
                result
            }
            ModeAction::Protect(armed) => self.modes_intent(|intent| {
                if armed {
                    ModesRequest::Arm { intent }
                } else {
                    ModesRequest::Disarm { intent }
                }
            }),
            ModeAction::Recover => self.modes_last().and_then(|last| {
                self.host.live_modes(ModesRequest::Recover {
                    expected_epoch: last.epoch,
                })
            }),
        };
        let done = result.as_ref().map(|_| ()).map_err(|e| e.to_string());
        let _ = self.notices.send(Notice::ModesDone(done));
        let result = result.or_else(|_| self.host.live_modes(ModesRequest::Snapshot));
        self.send_modes(result);
    }

    fn send_modes(&mut self, result: anyhow::Result<ModesSnapshot>) {
        let notice = result
            .map(|snapshot| view(&snapshot))
            .map_err(|e| e.to_string());
        let _ = self.notices.send(Notice::Modes(notice));
    }

    /// 読み直した状態で切り替えられるときだけ、そのプリセットをかける。
    fn select_preset(&mut self, name: &str) -> anyhow::Result<ModesSnapshot> {
        let last = self.modes_last()?;
        anyhow::ensure!(view(&last).can_switch(), "a preset is still switching");
        anyhow::ensure!(self.known_preset(name), "there is no preset named {name}");
        self.start_profile(name, false)?;
        self.modes_last()
    }

    fn known_preset(&self, name: &str) -> bool {
        name != presets::BACKUP_PROFILE_NAME
            && presets::list_presets(&self.config_dir)
                .is_ok_and(|names| names.iter().any(|known| known == name))
    }

    /// 今の状態（操作に付ける世代・保存の版を取るため、毎回読む）。
    fn modes_last(&mut self) -> anyhow::Result<ModesSnapshot> {
        self.host.live_modes(ModesRequest::Snapshot)
    }

    pub(super) fn modes_intent(
        &mut self,
        request: impl FnOnce(Intent) -> ModesRequest,
    ) -> anyhow::Result<ModesSnapshot> {
        let last = self.modes_last()?;
        self.modes_sequence += 1;
        self.host.live_modes(request(Intent {
            client_id: format!("gpui-{}", std::process::id()),
            sequence: self.modes_sequence,
            expected_epoch: last.epoch,
        }))
    }
}

fn view(snapshot: &ModesSnapshot) -> LiveModes {
    LiveModes {
        running: snapshot.running,
        preset: snapshot.preset.clone(),
        phase: snapshot.phase.clone(),
        armed: snapshot.armed,
        transaction: snapshot.transaction.as_ref().map(|t| Transaction {
            phase: t.phase.clone(),
            recovery_available: t.recovery_available,
            error: t.error.clone(),
        }),
        error: snapshot.error.clone(),
    }
}

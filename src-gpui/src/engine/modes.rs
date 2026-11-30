//! 歌・雑談モード。歌・雑談は役目を持つプリセット（`Order::role`）で、切り替えはプリセットの適用と同じ。
//! 本番保護・復旧は `AudioHost::live_modes` を使い、操作には直前に読んだ `epoch` と、この窓の id・通し番号を付ける
//! （ホストが重なった操作を断る）。切り替えの反映は後から進むので、音づくりの読み直しは画面が終わりを見てから頼む。

use super::*;
use auralyn_ui_model::live_modes::{LiveModes, Mode, Transaction};
use auralyn_ui_model::profile::{free_name, save_name, Order};
use vst_host_lib::audio_engine::live_modes::{
    Intent, Request as ModesRequest, Snapshot as ModesSnapshot,
};

/// 歌・雑談モードの操作。
#[derive(Debug, Clone, PartialEq)]
pub enum ModeAction {
    Read,
    Select(Mode),
    /// ショートカットからの切り替え。断られたら上の帯にも出す（隠れていても音づくりの画面を見ていなくても分かるように）。
    Shortcut(Mode),
    /// OBS のシーン連動からの切り替え。断られたらショートカットと同じく上の帯に出す。
    Scene(Mode),
    /// 本番保護を付ける・外す。
    Protect(bool),
    /// 今の音づくりを、そのモードのプリセットへ保存する。`drop_reverb` は雑談で残響を切って保存する（確認のあと）。
    /// `name` はプリセットがまだ無いときに作る名前（画面の言葉）。
    Save {
        mode: Mode,
        drop_reverb: bool,
        name: String,
    },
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
            ModeAction::Select(mode) => self.select_mode(mode),
            ModeAction::Shortcut(mode) | ModeAction::Scene(mode) => {
                let result = self.select_mode(mode);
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
            ModeAction::Save {
                mode,
                drop_reverb,
                ref name,
            } => self.save_mode(mode, drop_reverb, name),
            ModeAction::Recover => self.modes_last().and_then(|last| {
                self.host.live_modes(ModesRequest::Recover {
                    expected_epoch: last.epoch,
                })
            }),
        };
        let notice = match &result {
            Err(e) if e.is::<KeepsReverb>() => Notice::ModesKeepsReverb,
            _ => Notice::ModesDone(result.as_ref().map(|_| ()).map_err(|e| e.to_string())),
        };
        let _ = self.notices.send(notice);
        let result = result.or_else(|_| self.host.live_modes(ModesRequest::Snapshot));
        self.send_modes(result);
    }

    fn send_modes(&mut self, result: anyhow::Result<ModesSnapshot>) {
        let notice = result
            .map(|snapshot| self.view(&snapshot))
            .map_err(|e| e.to_string());
        let _ = self.notices.send(Notice::Modes(notice));
    }

    /// 役目のプリセットのうち、ファイルがあるもの。状態を読むたびに呼ぶので、中身は読まずに名前だけを見る。
    fn role(&self, mode: Mode) -> Option<String> {
        let name = self.order.role(mode)?;
        presets::list_presets(&self.config_dir)
            .ok()?
            .into_iter()
            .find(|known| known == name)
    }

    fn view(&self, snapshot: &ModesSnapshot) -> LiveModes {
        view(snapshot, &self.order, |mode| self.role(mode).is_some())
    }

    /// 読み直した状態で選べるときだけ、そのモードのプリセットをかける。
    fn select_mode(&mut self, mode: Mode) -> anyhow::Result<ModesSnapshot> {
        let last = self.modes_last()?;
        anyhow::ensure!(
            self.view(&last).can_select(mode),
            "this mode is not registered or is still switching"
        );
        let name = self
            .role(mode)
            .ok_or_else(|| anyhow::anyhow!("this mode is not registered"))?;
        self.start_profile(&name, false)?;
        self.modes_last()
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

    /// 今の声の処理とノイズ低減を、そのモードのプリセットへ保存する。プリセットの VST はそのまま保つ。
    /// まだ無ければ、VST を含めないプリセットを `name`（使われていれば別の名前）で作る。
    fn save_mode(
        &mut self,
        mode: Mode,
        drop_reverb: bool,
        name: &str,
    ) -> anyhow::Result<ModesSnapshot> {
        let applied = self.host.builtin_effects(BuiltinRequest::Snapshot)?;
        anyhow::ensure!(
            !applied.pending,
            "the sound settings are still being applied"
        );
        let mut current = self.capture_profile(name)?;
        if mode == Mode::Talk {
            if let Some(reverb) = current
                .builtin_fx
                .as_mut()
                .and_then(|fx| fx.reverb.as_mut())
                .filter(|r| r.enabled)
            {
                anyhow::ensure!(drop_reverb, KeepsReverb);
                reverb.enabled = false;
            }
        }
        let preset = match self.role(mode) {
            Some(role) => presets::Preset {
                noise_control: current.noise_control,
                builtin_fx: current.builtin_fx,
                ..presets::load_preset(&self.config_dir, &role).map_err(anyhow::Error::msg)?
            },
            None => {
                let entries = self.profile_entries()?;
                let name = save_name(&free_name(&[name], &entries), &entries)
                    .map_err(|issue| anyhow::anyhow!("cannot add a preset: {issue:?}"))?;
                presets::Preset {
                    name,
                    plugins: Vec::new(),
                    plugins_included: Some(false),
                    ..current
                }
            }
        };
        presets::save_preset(&self.config_dir, &preset.name, &preset)
            .map_err(anyhow::Error::msg)?;
        let name = preset.name;
        self.change_order(|order| order.set_role(mode, name));
        self.list_profiles();
        self.modes_last()
    }
}

/// 雑談として登録しようとした音づくりで、残響が ON だった。
#[derive(Debug)]
struct KeepsReverb;

impl std::fmt::Display for KeepsReverb {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("talk mode would keep the reverb")
    }
}

impl std::error::Error for KeepsReverb {}

/// かかっているモードは、エンジンがかけたプリセットの役目から決める（残響の有無からは決めない）。
fn view(snapshot: &ModesSnapshot, order: &Order, saved: impl Fn(Mode) -> bool) -> LiveModes {
    let mode = snapshot
        .preset
        .as_deref()
        .and_then(|name| order.mode_of(name));
    LiveModes {
        running: snapshot.running,
        applied: mode,
        target: mode,
        phase: snapshot.phase.clone(),
        singing_saved: saved(Mode::Singing),
        talk_saved: saved(Mode::Talk),
        armed: snapshot.armed,
        transaction: snapshot.transaction.as_ref().map(|t| Transaction {
            phase: t.phase.clone(),
            recovery_available: t.recovery_available,
            error: t.error.clone(),
        }),
        error: snapshot.error.clone(),
    }
}

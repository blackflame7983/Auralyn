//! 保存した構成（`presets/`）の一覧・保存・適用・削除・書き出し・読み込み。接続は扱わない。

use super::*;
use vst_host_lib::audio_engine::live_modes::Request as ModesRequest;
use vst_host_lib::ipc::{SessionRackReply, SessionRackRequest};

impl Control {
    fn profile_entries(&self) -> anyhow::Result<Vec<ProfileEntry>> {
        let list = presets::list_profile_meta(&self.config_dir).map_err(anyhow::Error::msg)?;
        Ok(list.into_iter().map(entry).collect())
    }

    pub(super) fn list_profiles(&mut self) {
        match self.profile_entries() {
            Ok(entries) => {
                let _ = self.notices.send(Notice::Profiles(entries));
            }
            Err(e) => self.fail("list_profiles", e),
        }
    }

    pub(super) fn delete_profile(&mut self, name: &str) {
        if let Err(e) = presets::delete_preset(&self.config_dir, name) {
            self.fail("delete_profile", anyhow::anyhow!(e));
        }
        self.list_profiles();
    }

    pub(super) fn export_profile(&mut self, name: &str, path: &Path) {
        let result = presets::load_preset(&self.config_dir, name)
            .map_err(anyhow::Error::msg)
            .and_then(|mut preset| {
                preset.audio_config = None;
                Ok(serde_json::to_string_pretty(&preset)?)
            })
            .and_then(|json| Ok(std::fs::write(path, json)?));
        match result {
            Ok(()) => self.tell(ProfileFile::Exported(name.to_owned())),
            Err(e) => self.fail("export_profile", e),
        }
    }

    pub(super) fn import_profile(&mut self, path: &Path) {
        match self.import_parts(path) {
            Ok(done) => {
                self.list_profiles();
                self.tell(done);
            }
            Err(e) => self.fail("import_profile", e),
        }
    }

    fn import_parts(&mut self, path: &Path) -> anyhow::Result<ProfileFile> {
        let text = std::fs::read_to_string(path)?;
        let Ok(mut preset) = serde_json::from_str::<presets::Preset>(&text) else {
            return Ok(ProfileFile::NotImported(ImportIssue::Invalid));
        };
        let name = match import_name(&entry(preset.to_meta()), &self.profile_entries()?) {
            Ok(name) => name,
            Err(issue) => return Ok(ProfileFile::NotImported(issue)),
        };
        preset.name = name.clone();
        presets::save_preset(&self.config_dir, &name, &preset).map_err(anyhow::Error::msg)?;
        Ok(ProfileFile::Imported(name))
    }

    fn tell(&self, done: ProfileFile) {
        let _ = self.notices.send(Notice::ProfileFile(done));
    }

    /// 今の並び（中の設定を取り直す）と音づくりを、構成の形にする。接続は含めない
    /// （GPUI 版は入出力の音量・チャンネルを 保存した構成の形（dB）で持たないので、違う値を保存しないため）。
    pub(super) fn capture_profile(&mut self, name: &str) -> anyhow::Result<presets::Preset> {
        // 子が落ちていると既定の音づくりが読めてしまうので、先に読み直す。
        self.recover();
        self.save(true);
        let plugins = self
            .rack
            .iter()
            .map(|slot| presets::PresetPlugin {
                path: slot.path.clone(),
                name: slot.name.clone(),
                vendor: String::new(),
                version: String::new(),
                enabled: slot.enabled,
                muted: slot.muted,
                gain: slot.gain,
                state: slot.state.clone(),
                class_id: slot.class_id.clone(),
            })
            .collect();
        let mut preset = vst_host_lib::profile::capture_current_profile(
            &mut self.host,
            name.to_owned(),
            plugins,
            None,
        )
        .map_err(anyhow::Error::msg)?;
        preset.audio_config = None;
        Ok(preset)
    }

    pub(super) fn save_profile(&mut self, name: &str) {
        let result = self.capture_profile(name).and_then(|preset| {
            presets::save_preset(&self.config_dir, name, &preset).map_err(anyhow::Error::msg)
        });
        if let Err(e) = result {
            self.fail("save_profile", e);
        }
        self.list_profiles();
    }

    /// OBS のシーンと同じ名前の構成の VST の並びだけを読む（
    /// 退避は作らず音づくりも変えない）。無い名前・退避の名前は読まない。
    pub(super) fn scene_profile(&mut self, name: &str) {
        let known = name != presets::BACKUP_PROFILE_NAME
            && presets::list_presets(&self.config_dir)
                .is_ok_and(|names| names.iter().any(|known| known == name));
        if !known {
            return;
        }
        self.recover();
        let result = self.host.preflight_live_changes().and_then(|()| {
            let profile =
                presets::load_preset(&self.config_dir, name).map_err(anyhow::Error::msg)?;
            if profile.includes_plugin_category() {
                self.replace_rack(profile.plugins)?;
            }
            Ok(())
        });
        if let Err(e) = result {
            self.fail("scene_profile", e);
        }
    }

    /// 並びは今の VST を外して構成の VST を読み直し、音づくりは構成の値を送る。
    /// 構成に無い分類は変えない。読めなかった VST は「読めていない」枠として残す（起動時の復元と同じ）。
    pub(super) fn apply_profile(&mut self, name: &str, restore: bool) {
        // 子が落ちていたら先に読み直す（あとで読み直すと、落ちる前の音づくりで構成の値を上書きしてしまう）。
        self.recover();
        let result = self.apply_profile_parts(name, restore);
        if matches!(result, Ok(Applying::Later)) {
            self.applying = Some((name.to_owned(), restore));
            return;
        }
        self.applied(name, restore, result.map(|_| ()));
    }

    /// 構成をかけ終えた（失敗も）。音づくりを読み直して保存し、結果を知らせる。
    fn applied(&mut self, name: &str, restore: bool, result: anyhow::Result<()>) {
        let applied = result.is_ok();
        if let Err(e) = result {
            self.fail("apply_profile", e);
        }
        // 次の起動もこの構成の音づくりで始まる。
        self.reread_and_save_sound();
        // 一覧を送ると前の結果は消えるので、適用できたことはそのあとに知らせる。
        self.list_profiles();
        if applied {
            self.tell(ProfileFile::Applied {
                name: name.to_owned(),
                restore,
            });
        }
    }

    /// 構成に無い分類は変えない。外せない VST があればそこで止める（画面から消えたまま鳴り続けないように）。
    /// 音声が動いているときはエンジンの切り替えを使い、VST を入れ替えるなら後で終わる（`Applying::Later`）。
    pub(super) fn apply_profile_parts(
        &mut self,
        name: &str,
        restore: bool,
    ) -> anyhow::Result<Applying> {
        // 操作ロック中は VST を外せないので、音づくりだけ変わって止まらないよう、先に丸ごと断る。
        self.host.preflight_live_changes()?;
        let profile = presets::load_preset(&self.config_dir, name).map_err(anyhow::Error::msg)?;
        if !restore {
            let backup = self.capture_profile(presets::BACKUP_PROFILE_NAME)?;
            presets::save_preset(&self.config_dir, presets::BACKUP_PROFILE_NAME, &backup)
                .map_err(anyhow::Error::msg)?;
        }
        if let Some(nc) = &profile.noise_control {
            self.host.set_noise_control_config(
                nc.enabled,
                nc.mode.clone(),
                nc.strength,
                nc.voice_guard,
            )?;
        }
        if self.running_config().is_some() {
            return self.switch_live(name, profile);
        }
        if let Some(fx) = &profile.builtin_fx {
            self.host.set_built_in_effects_from_profile(
                fx.enabled,
                Some(fx.preset.clone()),
                fx.amount,
                fx.singing,
                Some(fx.reverb.unwrap_or_default()),
                fx.deesser,
            )?;
        }
        if profile.includes_plugin_category() {
            self.replace_rack(profile.plugins)?;
        }
        Ok(Applying::Done)
    }

    /// 動いている間に構成をかける。VST を含むなら無音にして内蔵の処理と一体で入れ替え（ホストが後から進める）、
    /// 含まなければ内蔵の処理だけを途切れずに替える（歌・雑談の切り替えと同じ）。
    fn switch_live(&mut self, name: &str, profile: presets::Preset) -> anyhow::Result<Applying> {
        let config = match &profile.builtin_fx {
            Some(fx) => fx.config(),
            None => self.host.builtin_effects(BuiltinRequest::Snapshot)?.config,
        };
        let later = profile.includes_plugin_category();
        let plugins = later.then_some(profile.plugins);
        self.modes_intent(|intent| ModesRequest::Select {
            intent,
            name: name.to_owned(),
            config,
            plugins,
        })?;
        Ok(if later {
            Applying::Later
        } else {
            Applying::Done
        })
    }

    /// VST ごとの切り替えが終わったら、並びをエンジンから読み直して（中の設定も取り直して）保存し、結果を知らせる。
    /// 失敗したときもホストが元の並びへ戻すので、同じく読み直す。
    pub(super) fn settle_profile(&mut self) {
        if self.host.mode_vst_pending() {
            return;
        }
        let Some((name, restore)) = self.applying.take() else {
            return;
        };
        let failed = self
            .host
            .live_modes(ModesRequest::Snapshot)
            .ok()
            .and_then(|snapshot| snapshot.transaction)
            .filter(|t| t.phase != "completed")
            .map(|t| t.error.unwrap_or(t.phase));
        self.reread_rack();
        let result = match failed {
            Some(error) => Err(anyhow::anyhow!(error)),
            None => Ok(()),
        };
        self.applied(&name, restore, result);
    }

    /// エンジンの並びをそのまま画面の並びにする。中の設定は取り直して保存する。
    fn reread_rack(&mut self) {
        match self.host.session_rack(SessionRackRequest::Snapshot) {
            Ok(SessionRackReply::Snapshot { plugins, .. }) => {
                self.renamed.clear();
                self.rack = plugins
                    .into_iter()
                    .map(|plugin| Slot {
                        id: plugin.id,
                        name: plugin.name,
                        enabled: plugin.enabled,
                        muted: plugin.muted,
                        gain: plugin.gain,
                        loaded: true,
                        path: plugin.path,
                        class_id: plugin.class_id,
                        state: None,
                    })
                    .collect();
                self.send_rack();
                self.save(true);
            }
            Ok(_) => self.send_rack(),
            Err(e) => self.fail("read_rack", e),
        }
    }

    /// 並びを構成の VST に入れ替える。外せない VST があればそこで止める（画面から消えたまま鳴り続けないように）。
    fn replace_rack(&mut self, plugins: Vec<presets::PresetPlugin>) -> anyhow::Result<()> {
        // 位置がずれるので、古い ID では当てない。
        self.renamed.clear();
        let loaded: Vec<String> = self
            .rack
            .iter()
            .filter(|s| s.loaded)
            .map(|s| s.id.clone())
            .collect();
        for id in loaded {
            if let Err(e) = self.host.remove_plugin(&id) {
                self.changed();
                return Err(e);
            }
            self.rack.retain(|slot| slot.id != id);
        }
        self.rack.clear();
        for plugin in plugins {
            self.restore(RestorePluginRequest {
                path: plugin.path,
                state: plugin.state,
                bypassed: !plugin.enabled,
                muted: plugin.muted,
                gain: plugin.gain,
                class_id: plugin.class_id,
            });
        }
        self.changed();
        Ok(())
    }
}

/// 構成をかけた結果。`Later` は VST の入れ替えをホストが進めていて、終わったら `settle_profile` が知らせる。
pub(super) enum Applying {
    Done,
    Later,
}

fn entry(meta: presets::ProfileMeta) -> ProfileEntry {
    ProfileEntry {
        name: meta.name,
        has_plugins: meta.has_plugins,
        has_noise: meta.has_noise_control,
        has_effects: meta.has_builtin_fx,
        is_backup: meta.is_backup,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_backup_name_matches_the_core() {
        assert_eq!(
            auralyn_ui_model::profile::BACKUP_NAME,
            presets::BACKUP_PROFILE_NAME
        );
    }
}

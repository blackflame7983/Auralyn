//! プリセット（`presets/`）の一覧・保存・適用・削除・書き出し・読み込みと、歌・雑談からの移行。接続は扱わない。

use super::*;
use auralyn_ui_model::live_modes::Mode;
use auralyn_ui_model::profile::{
    choices, duplicate_name, free_name, NameIssue, Order, MAX_PRESETS,
};
use vst_host_lib::audio_engine::live_modes::Request as ModesRequest;
use vst_host_lib::ipc::{SessionRackReply, SessionRackRequest};

impl Control {
    /// プリセットの一覧（並びの順）。
    pub(super) fn profile_entries(&self) -> anyhow::Result<Vec<ProfileEntry>> {
        let list = presets::list_profile_meta(&self.config_dir).map_err(anyhow::Error::msg)?;
        let entries = list.into_iter().map(entry).collect();
        Ok(self.order.sort(entries))
    }

    /// 並びと役目を書き換えて保存する。書けなくても今回の画面には効かせる。
    pub(super) fn change_order(&mut self, change: impl FnOnce(&mut Order)) {
        change(&mut self.order);
        // 読めない記録は上書きしない（中身を残し、起動の画面で退避できるようにする）。
        if let Err(e) = crate::preset_file::load_strict(&self.config_dir) {
            return self.fail("save_preset_order", e);
        }
        if let Err(e) = crate::preset_file::save(&self.config_dir, &self.order) {
            self.fail("save_preset_order", e.into());
        }
    }

    /// 並びを読む。まだ無ければ（初めて）、保存してある歌・雑談をプリセットへ移す。
    /// 歌・雑談の元のファイルは消さない（`live_modes.v1.json` に写しも残す）。
    pub(super) fn load_order(&mut self) {
        match crate::preset_file::load_strict(&self.config_dir) {
            Ok(Some(order)) => {
                self.order = order;
                return;
            }
            Ok(None) => {}
            Err(e) => return self.fail("load_preset_order", e),
        }
        let mut order = Order {
            names: presets::list_presets(&self.config_dir).unwrap_or_default(),
            ..Order::default()
        };
        if self.purpose == Purpose::Music {
            self.change_order(|current| *current = order);
            return;
        }
        if let Err(e) = self.migrate_modes(&mut order) {
            // 移せなかったら並びも書かない（次の起動でやり直す）。
            self.order = order;
            return self.fail("migrate_modes", e);
        }
        self.change_order(|current| *current = order);
    }

    fn migrate_modes(&mut self, order: &mut Order) -> anyhow::Result<()> {
        let snapshot = self.host.live_modes(ModesRequest::Snapshot)?;
        if let Some(error) = snapshot.error {
            anyhow::bail!(error);
        }
        let definitions = snapshot.definitions;
        let modes = [
            (
                Mode::Singing,
                definitions.singing,
                definitions.profiles.singing,
                ["歌", "歌モード"],
            ),
            (
                Mode::Talk,
                definitions.talk,
                definitions.profiles.talk,
                ["雑談", "雑談モード"],
            ),
        ];
        for (mode, config, linked, names) in modes {
            let Some(config) = config else { continue };
            let name = free_name(&names, &self.profile_entries()?);
            // 以前の版で VST の構成を結び付けたモードは、その VST も持つ。
            let plugins = linked
                .and_then(|binding| presets::load_preset(&self.config_dir, &binding.name).ok())
                .filter(|linked| linked.includes_plugin_category())
                .map(|linked| linked.plugins);
            let preset = presets::Preset {
                schema_version: 2,
                name: name.clone(),
                plugins_included: Some(plugins.is_some()),
                plugins: plugins.unwrap_or_default(),
                audio_config: None,
                noise_control: None,
                builtin_fx: Some(presets::ProfileBuiltinFx::from_config(&config)),
            };
            presets::save_preset(&self.config_dir, &name, &preset).map_err(anyhow::Error::msg)?;
            order.set_role(mode, name);
        }
        let modes_file = self.config_dir.join("live_modes.json");
        let kept = self.config_dir.join("live_modes.v1.json");
        if modes_file.exists() && !kept.exists() {
            std::fs::copy(modes_file, kept)?;
        }
        Ok(())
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
        match presets::delete_preset(&self.config_dir, name) {
            Ok(()) => {
                if self.applied_preset.as_deref() == Some(name) {
                    self.applied_preset = None;
                }
                self.change_order(|order| order.remove(name));
                let _ = self.notices.send(Notice::PresetDeleted(name.to_owned()));
            }
            Err(e) => self.fail("delete_profile", anyhow::anyhow!(e)),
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
        self.change_order(|order| order.add(name.clone()));
        Ok(ProfileFile::Imported(name))
    }

    fn tell(&self, done: ProfileFile) {
        let _ = self.notices.send(Notice::ProfileFile(done));
    }

    /// 今の並び（中の設定を取り直す）と音づくりを、構成の形にする。接続は含めない
    /// （GPUI 版は入出力の音量・チャンネルを保存した構成の形（dB）で持たないので、違う値を保存しないため）。
    pub(super) fn capture_profile(&mut self, name: &str) -> anyhow::Result<presets::Preset> {
        // 子が落ちていると既定の音づくりが読めてしまうので、先に読み直す。
        self.recover();
        self.save_for_switch()?;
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
        // 音楽鑑賞は接続・声向け内蔵処理を含めず、VST の並びだけを保存する。
        if self.purpose == Purpose::Music {
            return Ok(presets::Preset {
                schema_version: 2,
                name: name.to_owned(),
                plugins_included: Some(true),
                plugins,
                audio_config: None,
                noise_control: None,
                builtin_fx: None,
            });
        }
        // 声も接続設定は含めないため、`capture_current_profile`（接続込みの検査）を通さずランタイム統計から組み立てる。
        // 音づくりを全部は受け取っていない子の値も、初期値が混ざるので使わない（#1106）。
        let Some(stats) = self.engine_stats()?.filter(|_| self.sound_is_held()) else {
            anyhow::bail!("音声エンジンが止まり、今の音づくりを読めません。落ちる VST があれば外し、音声を開始できてから、もう一度お試しください");
        };
        let noise_control = presets::ProfileNoiseControl {
            enabled: stats.noise_reduction_enabled,
            mode: stats.noise_reduction_mode,
            strength: stats.noise_control_strength,
            voice_guard: stats.noise_voice_guard,
            learned_profile: None,
        };
        let builtin_fx = presets::ProfileBuiltinFx {
            preset: stats.built_in_effects_preset,
            enabled: stats.built_in_effects_enabled,
            amount: stats.built_in_effects_amount,
            singing: stats.built_in_singing,
            reverb: stats.built_in_reverb,
            deesser: stats.built_in_deesser,
        };
        Ok(presets::Preset {
            schema_version: 2,
            name: name.to_owned(),
            plugins_included: Some(true),
            plugins,
            audio_config: None,
            noise_control: Some(noise_control),
            builtin_fx: Some(builtin_fx),
        })
    }

    pub(super) fn save_profile(&mut self, name: &str, with_vst: bool) {
        self.applied_preset = None;
        let result = self.capture_profile(name).and_then(|mut preset| {
            if !with_vst {
                without_vst(&mut preset);
            }
            presets::save_preset(&self.config_dir, name, &preset).map_err(anyhow::Error::msg)
        });
        match result {
            Ok(()) => self.change_order(|order| order.add(name.to_owned())),
            Err(e) => self.fail("save_profile", e),
        }
        self.list_profiles();
    }

    /// 今の設定で上書きする。VST を含めないプリセットは、含めないまま。
    pub(super) fn overwrite_profile(&mut self, name: &str) {
        self.applied_preset = None;
        let result = presets::load_preset(&self.config_dir, name)
            .map_err(anyhow::Error::msg)
            .and_then(|old| {
                let mut preset = self.capture_profile(name)?;
                if !old.includes_plugin_category() {
                    without_vst(&mut preset);
                }
                presets::save_preset(&self.config_dir, name, &preset).map_err(anyhow::Error::msg)
            });
        self.list_profiles();
        match result {
            Ok(()) => self.tell(ProfileFile::Overwritten(name.to_owned())),
            Err(e) => self.fail("overwrite_profile", e),
        }
    }

    /// 保存してある中身を、番号を付けた名前で複製する。今の並びや音づくりは読まない。
    pub(super) fn duplicate_profile(&mut self, from: &str) {
        match self.duplicate_parts(from) {
            Ok(to) => {
                self.change_order(|order| order.add(to.clone()));
                // 一覧を送ると前の結果は消えるので、複製できたことはそのあとに知らせる。
                self.list_profiles();
                self.tell(ProfileFile::Duplicated {
                    from: from.to_owned(),
                    to,
                });
            }
            Err(e) => self.fail("duplicate_profile", e),
        }
    }

    fn duplicate_parts(&mut self, from: &str) -> anyhow::Result<String> {
        let mut preset =
            presets::load_preset(&self.config_dir, from).map_err(anyhow::Error::msg)?;
        let to = duplicate_name(from, &self.profile_entries()?).map_err(|issue| match issue {
            NameIssue::Full => anyhow::anyhow!("プリセットは{MAX_PRESETS}個までです"),
            issue => anyhow::anyhow!("複製の名前を作れません: {issue:?}"),
        })?;
        // 音楽の側へは、声向けの設定を持ち込まない。
        if self.purpose == Purpose::Music {
            preset.builtin_fx = None;
            preset.noise_control = None;
        }
        preset.name = to.clone();
        // 中身が残らない複製は一覧に出ないので、作らない。
        anyhow::ensure!(
            entry(preset.to_meta()).listed(),
            "複製できる設定がありません"
        );
        presets::save_preset(&self.config_dir, &to, &preset).map_err(anyhow::Error::msg)?;
        Ok(to)
    }

    /// 名前を変える。新しい名前で書いてから古いファイルを消す（途中で止まっても中身は残る）。
    pub(super) fn rename_profile(&mut self, from: &str, to: &str) {
        let result = presets::load_preset(&self.config_dir, from)
            .map_err(anyhow::Error::msg)
            .and_then(|mut preset| {
                preset.name = to.to_owned();
                presets::save_preset(&self.config_dir, to, &preset).map_err(anyhow::Error::msg)?;
                presets::delete_preset(&self.config_dir, from).map_err(anyhow::Error::msg)
            });
        match result {
            Ok(()) => {
                if self.applied_preset.as_deref() == Some(from) {
                    self.applied_preset = Some(to.to_owned());
                }
                self.change_order(|order| order.rename(from, to));
                let _ = self.notices.send(Notice::PresetRenamed {
                    from: from.to_owned(),
                    to: to.to_owned(),
                });
            }
            Err(e) => self.fail("rename_profile", e),
        }
        self.list_profiles();
    }

    pub(super) fn move_profile(&mut self, name: &str, up: bool) {
        match self.profile_entries() {
            Ok(entries) => {
                let shown = choices(&entries);
                self.change_order(|order| order.shift(&shown, name, up));
            }
            Err(e) => self.fail("move_profile", e),
        }
        self.list_profiles();
    }

    /// 並びは今の VST を外して構成の VST を読み直し、音づくりは構成の値を送る。
    /// 構成に無い分類は変えない。読めなかった VST は「読めていない」枠として残す（起動時の復元と同じ）。
    pub(super) fn apply_profile(&mut self, name: &str, restore: bool) {
        if let Err(e) = self.start_profile(name, restore) {
            self.fail("apply_profile", e);
        }
    }

    /// 構成をかけ始める。VST の入れ替えをホストが進めるときは、終わりを `settle_profile` が知らせる。
    pub(super) fn start_profile(&mut self, name: &str, restore: bool) -> anyhow::Result<()> {
        // 同じ指示の VST の入れ替えが進んでいる間の重ねての指示は、何もしない（終われば `settle_profile` が知らせる）。
        if self
            .applying
            .as_ref()
            .is_some_and(|(applying, back)| applying == name && *back == restore)
        {
            return Ok(());
        }
        // 子が落ちていたら先に読み直す（あとで読み直すと、落ちる前の音づくりで構成の値を上書きしてしまう）。
        self.recover();
        let profile = match self.ready_profile(name, restore) {
            Ok(profile) => profile,
            // まだ何も変えていない。
            Err(e) => return self.applied(name, restore, Err(e)),
        };
        let result = self.apply_profile_parts(name, profile);
        if matches!(result, Ok(Applying::Later)) {
            self.applying = Some((name.to_owned(), restore));
            return Ok(());
        }
        let result = self.applied(name, restore, result.map(|_| ()));
        self.keep_backup_after(name, restore, &result);
        result
    }

    /// 途中で失敗したら、並びはもう替わっていることがある。同じ構成をかけ直すときに、かける前の退避を上書きしない。
    fn keep_backup_after(&mut self, name: &str, restore: bool, result: &anyhow::Result<()>) {
        if result.is_err() && !restore {
            self.applied_preset = Some(name.to_owned());
            self.applied_part = true;
        }
    }

    /// 構成をかけ終えた（失敗も）。音づくりを読み直して保存し、結果を知らせる。
    fn applied(
        &mut self,
        name: &str,
        restore: bool,
        result: anyhow::Result<()>,
    ) -> anyhow::Result<()> {
        // 次の起動もこの構成の音づくりで始まる。
        self.reread_and_save_sound();
        // 一覧を送ると前の結果は消えるので、適用できたことはそのあとに知らせる。
        self.list_profiles();
        if result.is_ok() {
            // 退避から戻したあとは、次の適用でいまの状態を退避し直す。
            self.applied_preset = (!restore).then(|| name.to_owned());
            self.applied_part = false;
            self.tell(ProfileFile::Applied {
                name: name.to_owned(),
                restore,
            });
        }
        result
    }

    /// 構成を読み、今かけられるかを確かめ、かける前の状態を退避する。ここまでは何も変えない。
    fn ready_profile(&mut self, name: &str, restore: bool) -> anyhow::Result<presets::Preset> {
        let mut profile =
            presets::load_preset(&self.config_dir, name).map_err(anyhow::Error::msg)?;
        if self.purpose == Purpose::Music {
            profile.builtin_fx = None;
            profile.noise_control = None;
        }
        // 操作ロック中は VST を外せないので、音づくりだけ変わって止まらないよう、先に丸ごと断る。
        // VST を含まないプリセット（歌・雑談など）は、ロック中も切り替えられる。
        if profile.includes_plugin_category() {
            self.host.preflight_live_changes()?;
        }
        // 同じ構成をかけ直すときと、入れ替えが進んでいる途中は、退避（かける前の状態）を上書きしない。
        let keeps_backup = self.applying.is_some() || self.applied_preset.as_deref() == Some(name);
        if !restore && !keeps_backup {
            let backup = self.capture_profile(presets::BACKUP_PROFILE_NAME)?;
            presets::save_preset(&self.config_dir, presets::BACKUP_PROFILE_NAME, &backup)
                .map_err(anyhow::Error::msg)?;
        }
        Ok(profile)
    }

    /// 構成に無い分類は変えない。外せない VST があればそこで止める（画面から消えたまま鳴り続けないように）。
    /// 音声が動いているときはエンジンの切り替えを使い、VST を入れ替えるなら後で終わる（`Applying::Later`）。
    fn apply_profile_parts(
        &mut self,
        name: &str,
        profile: presets::Preset,
    ) -> anyhow::Result<Applying> {
        // 構成に無い区画が初期値になったり、あとの送り直しで構成の値が消えたりしないよう、先に今の音づくりをそろえる。
        if profile.noise_control.is_some() || profile.builtin_fx.is_some() {
            if let Some(sound) = self.sound.filter(|_| !self.sound_is_held()) {
                self.apply_sound(sound, None);
            }
        }
        let began = Began {
            child: self.host.engine_generation(),
            whole: self.sound_held == sound::Held::By(self.host.engine_generation()),
            dead: self.dead.load(Ordering::SeqCst),
            exits: self.exits,
        };
        if let Some(nc) = &profile.noise_control {
            self.host.set_noise_control_config(
                nc.enabled,
                nc.mode.clone(),
                nc.strength,
                nc.voice_guard,
            )?;
        }
        if self.running_config().is_some() {
            let applying = self.switch_live(name, profile)?;
            if matches!(applying, Applying::Done) {
                self.ensure_child(&began)?;
            }
            return Ok(applying);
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
        self.ensure_child(&began)?;
        Ok(Applying::Done)
    }

    /// 途中で子が落ちた・かけ始めに音づくりがそろっていた子が替わったら、
    /// このあとかける前の音づくりを送り直すので、かけ終えたことにしない。
    /// かけ始めより前の子の遅れた終了は、失敗にしない。
    fn ensure_child(&self, began: &Began) -> anyhow::Result<()> {
        let dead = self.dead.load(Ordering::SeqCst);
        let died = self.exited.load(Ordering::SeqCst)
            || self.exits != began.exits
            // 落ちた知らせが来ないまま替わり、前の子に読んだ枠が残っている。
            || self.needs_refill()
            || (dead > began.dead && dead >= began.child);
        anyhow::ensure!(
            !died && (!began.whole || began.child == self.host.engine_generation()),
            "適用の途中で音声エンジンが止まりました。もう一度適用してください"
        );
        Ok(())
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
        let failed = match self.host.live_modes(ModesRequest::Snapshot) {
            Ok(snapshot) => snapshot
                .transaction
                .filter(|t| t.phase != "completed")
                .map(|t| t.error.unwrap_or(t.phase)),
            // 終わりを確かめられないので、かけ終えたことにしない。
            Err(e) => Some(e.to_string()),
        };
        self.reread_rack();
        // 切り替えの失敗でエンジン側が安全のミュートを掛けていたら、控えと画面に合わせる。
        self.adopt_host_mute();
        let result = match failed {
            Some(error) => Err(anyhow::anyhow!(error)),
            None => Ok(()),
        };
        let result = self.applied(&name, restore, result);
        self.keep_backup_after(&name, restore, &result);
        if let Err(e) = result {
            self.fail("apply_profile", e);
        }
    }

    /// エンジンの並びをそのまま画面の並びにする。中の設定は取り直して保存する。
    /// 子プロセスが終了しているとき（`present: false`）は空の一覧が返るため、保存済みの並びを消さない。
    fn reread_rack(&mut self) {
        // 子が替わっていたら、次の子の空の並びで上書きしない。
        if self.child_gone() || self.needs_refill() {
            return;
        }
        match self.host.session_rack(SessionRackRequest::Snapshot) {
            Ok(SessionRackReply::Snapshot {
                present, plugins, ..
            }) => {
                if apply_rack_snapshot(&mut self.rack, &mut self.renamed, present, plugins) {
                    let child = self.host.engine_generation();
                    self.rack.iter_mut().for_each(|slot| slot.child = child);
                    self.send_rack();
                    self.save(true);
                }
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

/// 構成をかけ始めたときの子。
struct Began {
    child: u64,
    /// 音づくりを全部持っていた。
    whole: bool,
    dead: u64,
    exits: u64,
}

/// 構成をかけた結果。`Later` は VST の入れ替えをホストが進めていて、終わったら `settle_profile` が知らせる。
pub(super) enum Applying {
    Done,
    Later,
}

/// VST を含めないプリセットにする（切り替えても VST はそのまま）。
fn without_vst(preset: &mut presets::Preset) {
    preset.plugins.clear();
    preset.plugins_included = Some(false);
}

/// エンジンの並びのスナップショットを画面の並びへ反映する。
/// 子が不在（`present == false`）なら既存の並びを保ち、`false` を返す（空の並びで保存を上書きしない）。
fn apply_rack_snapshot(
    rack: &mut Vec<Slot>,
    renamed: &mut Vec<String>,
    present: bool,
    plugins: Vec<vst_host_lib::ipc::RackPlugin>,
) -> bool {
    if !present {
        return false;
    }
    renamed.clear();
    *rack = plugins
        .into_iter()
        .map(|plugin| Slot {
            id: plugin.id,
            name: plugin.name,
            enabled: plugin.enabled,
            muted: plugin.muted,
            gain: plugin.gain,
            loaded: true,
            child: 0,
            path: plugin.path,
            class_id: plugin.class_id,
            state: None,
        })
        .collect();
    true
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

    /// 子を起こさない制御と、試験ごとの設定のフォルダ。
    fn control(name: &str, purpose: Purpose) -> (Control, flume::Receiver<Notice>, PathBuf) {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "auralyn-duplicate-{}-{stamp}-{name}",
            std::process::id()
        ));
        std::fs::create_dir(&root).unwrap();
        let workspace = Workspace::load(&root, purpose).unwrap();
        let (notices, received) = flume::unbounded();
        let host = AudioHost::new(workspace.dir.clone());
        let control = Control::new(
            host,
            root.clone(),
            &workspace,
            notices,
            Arc::default(),
            Arc::default(),
        );
        (control, received, root)
    }

    fn voice_preset(name: &str) -> presets::Preset {
        presets::Preset {
            schema_version: 2,
            name: name.into(),
            plugins: Vec::new(),
            plugins_included: Some(true),
            audio_config: None,
            noise_control: Some(presets::ProfileNoiseControl {
                enabled: true,
                mode: "standard".into(),
                strength: 0.5,
                voice_guard: true,
                learned_profile: None,
            }),
            builtin_fx: Some(presets::ProfileBuiltinFx::from_config(&Default::default())),
        }
    }

    #[test]
    fn duplicating_keeps_the_contents_and_music_drops_the_voice_settings() {
        for purpose in [Purpose::Voice, Purpose::Music] {
            let (mut control, received, root) = control("copy", purpose);
            let source = voice_preset("Talk");
            presets::save_preset(&control.config_dir, "Talk", &source).unwrap();
            control.duplicate_profile("Talk");

            let copy = presets::load_preset(&control.config_dir, "Talk (2)").unwrap();
            assert_eq!(copy.name, "Talk (2)");
            assert!(copy.includes_plugin_category());
            let keeps_voice = purpose == Purpose::Voice;
            assert_eq!(copy.builtin_fx.is_some(), keeps_voice);
            assert_eq!(copy.noise_control.is_some(), keeps_voice);
            assert_eq!(control.order.names, ["Talk (2)"]);
            // 元は変えない。
            assert_eq!(
                presets::load_preset(&control.config_dir, "Talk").unwrap(),
                source
            );
            let notices: Vec<Notice> = received.try_iter().collect();
            assert!(matches!(
                &notices[..],
                [
                    Notice::Profiles(_),
                    Notice::ProfileFile(ProfileFile::Duplicated { from, to }),
                ] if from == "Talk" && to == "Talk (2)"
            ));
            let _ = std::fs::remove_dir_all(&root);
        }
    }

    #[test]
    fn duplicating_is_refused_at_the_limit_or_when_nothing_would_remain() {
        let (mut control, received, root) = control("limit", Purpose::Music);
        // 声向けの設定だけの構成は、音楽の側では中身が残らない。
        let mut voice_only = voice_preset("Voice");
        voice_only.plugins_included = Some(false);
        presets::save_preset(&control.config_dir, "Voice", &voice_only).unwrap();
        control.duplicate_profile("Voice");
        for n in 0..MAX_PRESETS {
            let name = format!("P{n}");
            presets::save_preset(&control.config_dir, &name, &voice_preset(&name)).unwrap();
        }
        control.duplicate_profile("P0");
        control.duplicate_profile("missing");

        let notices: Vec<Notice> = received.try_iter().collect();
        assert_eq!(notices.len(), 3);
        assert!(notices.iter().all(|notice| matches!(
            notice,
            Notice::Failed {
                command: "duplicate_profile",
                ..
            }
        )));
        assert_eq!(
            presets::list_presets(&control.config_dir).unwrap().len(),
            MAX_PRESETS + 1
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// 子がいないので読めず、保存した中の設定だけを持つ VST。
    fn plugin(name: &str) -> presets::PresetPlugin {
        presets::PresetPlugin {
            path: format!("C:/VST3/{name}.vst3"),
            name: name.into(),
            vendor: String::new(),
            version: String::new(),
            enabled: true,
            muted: false,
            gain: 1.0,
            state: Some(name.into()),
            class_id: None,
        }
    }

    fn states(control: &Control) -> Vec<&str> {
        control
            .rack
            .iter()
            .filter_map(|slot| slot.state.as_deref())
            .collect()
    }

    fn backup_states(control: &Control) -> Vec<String> {
        presets::load_preset(&control.config_dir, presets::BACKUP_PROFILE_NAME)
            .unwrap()
            .plugins
            .into_iter()
            .filter_map(|plugin| plugin.state)
            .collect()
    }

    #[test]
    fn reapplying_a_preset_keeps_the_backup_until_something_is_changed_by_hand() {
        let (mut control, received, root) = control("reapply", Purpose::Music);
        let mut preset = voice_preset("B");
        preset.plugins = vec![plugin("B")];
        presets::save_preset(&control.config_dir, "B", &preset).unwrap();
        control.restore(RestorePluginRequest {
            path: "C:/VST3/A.vst3".into(),
            state: Some("A".into()),
            bypassed: false,
            muted: false,
            gain: 0.5,
            class_id: None,
        });

        control.apply_profile("B", false);
        control.apply_profile("B", false);
        assert_eq!(states(&control), ["B"]);
        assert_eq!(backup_states(&control), ["A"]);

        control.apply_profile(presets::BACKUP_PROFILE_NAME, true);
        assert_eq!(states(&control), ["A"]);
        assert_eq!(control.applied_preset, None);

        // 並びを手で変えたあとは、同じ構成でも退避し直す。
        control.apply_profile("B", false);
        let id = control.rack[0].id.clone();
        control.remove(&id);
        control.apply_profile("B", false);
        assert!(backup_states(&control).is_empty());

        // 音づくりを手で変えたあとも同じ。
        control.set_sound(Change::NoiseOn(true));
        control.apply_profile("B", false);
        assert_eq!(backup_states(&control), ["B"]);

        // VST の入れ替えが進んでいる間の同じ指示は、何も変えず、何も知らせない。
        received.try_iter().for_each(drop);
        control.applying = Some(("B".into(), false));
        control.apply_profile("B", false);
        assert!(received.try_iter().next().is_none());
        assert_eq!(backup_states(&control), ["B"]);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// 途中で失敗した構成をかけ直しても、最初にかける前の退避を残す。落ちた子の読み直しをはさんでも同じ。
    #[test]
    fn retrying_a_half_applied_preset_keeps_the_first_backup() {
        let (mut control, _received, root) = control("half-applied", Purpose::Music);
        let mut preset = voice_preset("B");
        preset.plugins = vec![plugin("B")];
        presets::save_preset(&control.config_dir, "B", &preset).unwrap();
        control.restore(RestorePluginRequest {
            path: "C:/VST3/A.vst3".into(),
            state: Some("A".into()),
            bypassed: false,
            muted: false,
            gain: 0.5,
            class_id: None,
        });
        control.apply_profile("B", false);
        // 並びは替わったが、かけ終えられなかったことにする。
        control.keep_backup_after("B", false, &Err(anyhow::anyhow!("the engine exited")));
        control.exited.store(true, Ordering::SeqCst);
        control.apply_profile("B", false);
        assert_eq!(backup_states(&control), ["A"]);

        // かけ終えたあとに落ちたら、これまでどおり次の適用で退避し直す。
        control.exited.store(true, Ordering::SeqCst);
        control.apply_profile("B", false);
        assert_eq!(backup_states(&control), ["B"]);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// エンジンがいないときに読める初期値で、保存してあるプリセットと最後に読めた音づくりを上書きしない（#1103）。
    #[test]
    fn a_voice_preset_is_not_saved_from_the_defaults_of_a_missing_engine() {
        let (mut control, received, root) = control("no-engine", Purpose::Voice);
        let kept = voice_preset("Talk");
        presets::save_preset(&control.config_dir, "Talk", &kept).unwrap();
        control.overwrite_profile("Talk");
        control.save_profile("New", true);
        assert_eq!(
            presets::load_preset(&control.config_dir, "Talk").unwrap(),
            kept
        );
        assert!(presets::load_preset(&control.config_dir, "New").is_err());
        assert!(control.order.names.is_empty());
        let failed: Vec<_> = received
            .try_iter()
            .filter_map(|notice| match notice {
                Notice::Failed { command, .. } => Some(command),
                _ => None,
            })
            .collect();
        assert_eq!(failed, ["overwrite_profile", "save_profile"]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_last_sound_is_kept_when_the_engine_is_missing() {
        let (mut control, _received, root) = control("keep-sound", Purpose::Voice);
        control.read_sound();
        let last = control.sound.unwrap().with(Change::Strength(0.3));
        control.sound = Some(last);
        // 落ちた知らせが来ないまま、子がいなくなった。
        control.reread_and_save_sound();
        assert_eq!(control.sound, Some(last));
        let saved = std::fs::read_to_string(control.config_dir.join(SOUND_FILE)).unwrap();
        let saved = serde_json::from_str::<serde_json::Value>(&saved).unwrap();
        assert_eq!(saved["strength"], serde_json::json!(last.strength));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn music_profile_capture_omits_audio_and_voice_fields() {
        let (mut control, _received, root) = control("music-save", Purpose::Music);
        control.restore(RestorePluginRequest {
            path: "C:/VST3/Nova.vst3".into(),
            state: Some("state-nova".into()),
            bypassed: false,
            muted: false,
            gain: 0.75,
            class_id: None,
        });
        control.save_profile("Night", true);
        let saved = presets::load_preset(&control.config_dir, "Night").unwrap();
        assert_eq!(saved.name, "Night");
        assert!(saved.includes_plugin_category());
        assert_eq!(saved.plugins.len(), 1);
        assert_eq!(saved.plugins[0].state.as_deref(), Some("state-nova"));
        assert!(saved.audio_config.is_none());
        assert!(saved.builtin_fx.is_none());
        assert!(saved.noise_control.is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_absent_snapshot_keeps_the_saved_rack() {
        let mut rack = vec![Slot {
            id: "slot-1".into(),
            name: "Nova".into(),
            enabled: true,
            muted: false,
            gain: 0.5,
            loaded: true,
            child: 0,
            path: "C:/VST3/Nova.vst3".into(),
            class_id: None,
            state: Some("kept".into()),
        }];
        let mut renamed = vec!["old-1".into()];
        assert!(!apply_rack_snapshot(
            &mut rack,
            &mut renamed,
            false,
            Vec::new()
        ));
        assert_eq!(rack.len(), 1);
        assert_eq!(rack[0].state.as_deref(), Some("kept"));
        assert_eq!(renamed, vec!["old-1"]);
    }
}

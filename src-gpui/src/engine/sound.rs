//! 音づくり・ピーク保護・周囲の音の測定と、音づくりの保存。

use super::output::peak_config;
use super::*;

/// 覚えている音づくり（`Control::sound`）を、どの子が全部持っているか（#1106）。
/// 子は初期値で始まるので、替わったあとに変えた区画だけを送ると、残りが初期値のまま保存される。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Held {
    /// まだ本物の子から読んでいない（子がいないときの初期値を含む）。次に読めた値を採る。
    #[default]
    Guess,
    /// `Guess` に利用者の変更を足して、この世代の子が受け付けた。その子から読めた値を採るが、
    /// 読む前に替わったら次の子へ送り直す。
    Touched(u64),
    /// 送りたい音づくりがあるが、全部を受け取った子がいない。
    Pending,
    /// この世代の子。
    By(u64),
}

impl Held {
    /// 今の子（`generation`）から読んだ値を採ってよい・変わった区画だけを送ってよい。
    fn fits(self, generation: u64) -> bool {
        match self {
            Held::Guess => true,
            Held::Touched(child) | Held::By(child) => child == generation,
            Held::Pending => false,
        }
    }

    fn is_guess(self) -> bool {
        matches!(self, Held::Guess | Held::Touched(_))
    }
}

/// 音づくりを送る。`whole` なら全部の区画、そうでなければ変わった区画だけ（子が替わっていたら全部）。
/// 送る途中で子が替わったら、前半の区画は前の子に消えているので、もう一度だけ全部を送る。
/// 返すのは、送ったあとの `Held` と、最後の回に断られた操作。
fn deliver<T, F>(
    host: &mut T,
    held: Held,
    whole: bool,
    generation: impl Fn(&T) -> u64,
    mut send: impl FnMut(&mut T, bool) -> Vec<F>,
) -> (Held, Vec<F>) {
    let mut failures = Vec::new();
    for again in [false, true] {
        let child = generation(host);
        let whole = whole || again || !held.fits(child);
        failures = send(host, whole);
        let replaced = matches!(held, Held::Touched(_)) && generation(host) != child;
        if !whole && held.is_guess() && !replaced {
            let held = if failures.is_empty() {
                // 子がいなければ、送ったときに起きた子が受け取っている。
                Held::Touched(generation(host))
            } else {
                held
            };
            return (held, failures);
        }
        if generation(host) == child {
            let held = if whole && failures.is_empty() {
                Held::By(child)
            } else if held == Held::By(child) {
                held
            } else {
                Held::Pending
            };
            return (held, failures);
        }
    }
    (Held::Pending, failures)
}

impl Control {
    /// 今の子から読む音づくりは、覚えている設定を全部受け取ったあとの値か。
    pub(super) fn sound_is_held(&self) -> bool {
        self.sound_held.fits(self.host.engine_generation())
    }

    /// 落ちた知らせが来ないまま子が替わっていたら、覚えている音づくりを全部送る。子がいなければ起こさない。
    pub(super) fn refill_sound(&mut self) {
        // 読むだけの操作からも来るので、子が生きて答えるときだけ送る（送ると、終わった子の次を起こしてしまう）。
        if self.sound_is_held() || !matches!(self.engine_stats(), Ok(Some(_))) {
            return;
        }
        if let Some(sound) = self.sound {
            self.apply_sound(sound, None);
        }
    }

    /// エンジンの統計から音づくりの設定を読み、画面へ送る。子が落ちていたら、最後に読んだ値を送る。
    /// 読むだけで並びを読み直すと、落ちる VST で何度も落ち、復旧の方法を選ぶ間も止まった知らせが続く（#1091）。
    pub(super) fn read_sound(&mut self) {
        if self.child_gone() || self.needs_refill() {
            if let Some(sound) = self.sound {
                let _ = self.notices.send(Notice::Sound(sound));
            }
            return;
        }
        self.current_sound();
    }

    /// 歌向けの値・残響・歯擦音の抑制。統計に無いので内蔵処理の状態から読む。
    /// 止まっていて読めなければ、最後に読んだ値（無ければ既定）。
    fn builtin_values(&mut self) -> (Singing, Reverb, DeEsser) {
        let last = self
            .sound
            .map_or_else(Default::default, |s| (s.singing, s.reverb, s.deesser));
        match self.host.builtin_effects(BuiltinRequest::Snapshot) {
            Ok(snapshot) => (
                snapshot.config.singing.map_or(last.0, |p| Singing {
                    low_cut_hz: p.low_cut_hz,
                    dynamics: p.dynamics,
                    brightness_db: p.brightness_db,
                }),
                snapshot.config.reverb.map_or(last.1, |p| Reverb {
                    enabled: p.enabled,
                    mix: p.mix,
                    decay_seconds: p.decay_seconds,
                    damping: p.damping,
                }),
                // OFF（`None`）でも量は最後の値を保つ。
                snapshot.config.deesser.map_or(
                    DeEsser {
                        on: false,
                        ..last.2
                    },
                    |p| DeEsser {
                        on: true,
                        amount: p.amount,
                    },
                ),
            ),
            Err(e) => {
                log::info!("内蔵処理の状態を読めません: {e}");
                last
            }
        }
    }

    /// 音づくりを含む統計を読む。子がいないと、ホストは初期値を成功として返すので `None` にする（#1103）。
    /// 動いている子は、ノイズ低減の種類を必ず名前で返す。
    pub(super) fn engine_stats(
        &mut self,
    ) -> anyhow::Result<Option<vst_host_lib::audio::EngineRuntimeStats>> {
        let stats = self.host.get_engine_runtime_stats()?;
        Ok((!stats.noise_reduction_mode.is_empty()).then_some(stats))
    }

    /// 変える前に読んで送り（子が落ちていたら先に読み直す。落ちた子の既定値を読まない）、読めた値と、ノイズ低減の種類がまだ無い（空）かを返す。読めなければ `None`。
    fn current_sound(&mut self) -> Option<(Sound, bool)> {
        self.recover();
        match self.engine_stats().map(|stats| (stats, self.sound)) {
            // 子がいなければ、最後に読めた値を初期値で上書きしない。
            Ok((None, Some(last))) => {
                let _ = self.notices.send(Notice::Sound(last));
                Some((last, last.noise_mode.is_none()))
            }
            Ok((stats, _)) => {
                let read = stats.is_some();
                let stats = stats.unwrap_or_default();
                let (singing, reverb, deesser) = self.builtin_values();
                let sound = Sound {
                    noise_on: stats.noise_reduction_enabled,
                    noise_mode: NoiseMode::parse(&stats.noise_reduction_mode),
                    strength: stats.noise_control_strength,
                    voice_guard: stats.noise_voice_guard,
                    effects_on: stats.built_in_effects_enabled,
                    preset: Preset::parse(&stats.built_in_effects_preset),
                    amount: stats.built_in_effects_amount,
                    singing,
                    reverb,
                    deesser,
                }
                .normalized();
                let _ = self.notices.send(Notice::Sound(sound));
                if !self.sound_is_held() {
                    // 送り直しも断られた。画面には今鳴っている値を出し、覚えている設定は残す。
                    return None;
                }
                self.sound = Some(sound);
                if read {
                    self.sound_held = Held::By(self.host.engine_generation());
                }
                Some((sound, stats.noise_reduction_mode.is_empty()))
            }
            Err(e) => {
                self.fail("get_engine_runtime_stats", e);
                None
            }
        }
    }

    /// 制限を読む（`config` があれば変えてから読む）。読めなければ `None` を送る。
    /// 止まっているときは読めないのが普通なので、読むだけの失敗は帯に出さない。
    pub(super) fn peak(&mut self, limit: Limit, config: Option<PeakConfig>) {
        let answered = config.is_some();
        let peak = match self.limit(limit, config) {
            Ok(peak) => {
                // 確定した変更だけを残す（動かしている間の `preview_peak` はここを通らない）。
                if answered {
                    self.levels.set_limit(limit, peak_config(&peak));
                    self.levels_dirty = true;
                }
                Some(peak)
            }
            Err(e) if answered => {
                // 断られても状態は読めることがある。
                self.fail(limit_command(limit), e);
                self.limit(limit, None).ok()
            }
            Err(e) => {
                log::info!("{} の状態を読めません: {e}", limit_command(limit));
                None
            }
        };
        let _ = self.notices.send(Notice::Peak {
            limit,
            peak,
            answered,
        });
    }

    /// ホストの制限を読む（`config` があれば変えてから）。2つの制限は設定の形が同じ。
    pub(super) fn limit(
        &mut self,
        limit: Limit,
        config: Option<PeakConfig>,
    ) -> anyhow::Result<Peak> {
        Ok(match limit {
            Limit::Sample => {
                let snapshot = self.host.peak_protection(config)?;
                Peak {
                    enabled: snapshot.config.enabled,
                    ceiling_db: snapshot.config.ceiling_db,
                    release_ms: snapshot.config.release_ms,
                    running: snapshot.running,
                    pending: snapshot.pending,
                    lookahead: None,
                }
            }
            Limit::TruePeak => {
                let config = config.map(|c| TruePeakConfig {
                    enabled: c.enabled,
                    ceiling_db: c.ceiling_db,
                    release_ms: c.release_ms,
                });
                let snapshot = self.host.broadcast_true_peak(config)?;
                Peak {
                    enabled: snapshot.config.enabled,
                    ceiling_db: snapshot.config.ceiling_db,
                    release_ms: snapshot.config.release_ms,
                    running: snapshot.running,
                    pending: snapshot.pending,
                    lookahead: Some(Lookahead {
                        applied: snapshot.applied,
                        reduction_db: snapshot.reduction_db.max(0.0),
                        samples: snapshot.added_latency_samples,
                    }),
                }
            }
        })
    }

    /// 測定を頼み、そのあとの状態を読んで送る。読むだけの失敗は、止まっているときの普通のことなので帯に出さない。
    pub(super) fn measure(&mut self, action: &measurement::Action) {
        use measurement::Action;
        let request = match action.clone() {
            Action::Read => None,
            Action::Start(Take { epoch, generation }) => {
                Some(MeasureRequest::Start { epoch, generation })
            }
            Action::Cancel(Take { epoch, generation }) => {
                Some(MeasureRequest::Cancel { epoch, generation })
            }
            Action::Approve(Take { epoch, generation }) => Some(MeasureRequest::Approve {
                epoch,
                generation,
                acknowledged_quiet: true,
            }),
        };
        if let Some(request) = request {
            if let Err(e) = self.host.noise_measurement(request) {
                self.fail("noise_measurement", e);
            } else if matches!(action, Action::Approve(_)) {
                // 採用すると抑制の値が変わるので、音づくりも読み直す。
                self.applied_preset = None;
                self.read_sound();
            }
        }
        let reading = match self.host.noise_measurement(MeasureRequest::Snapshot) {
            Ok(snapshot) => reading(snapshot),
            Err(e) => {
                log::info!("測定の状態を読めません: {e}");
                None
            }
        };
        let _ = self.notices.send(Notice::Measurement(reading));
    }

    /// 今の設定の一部だけを変える（ON/OFF だけ、または天井と復帰時間だけ）。
    /// 保存した値をまだ渡せていなければ先に渡す（エンジンの既定値に重ねて、保存を上書きしないように）。
    pub(super) fn set_peak(&mut self, limit: Limit, change: impl FnOnce(PeakConfig) -> PeakConfig) {
        let ready = if self.protected {
            Ok(())
        } else {
            self.protect()
        };
        match ready.and_then(|()| self.limit(limit, None)) {
            Ok(peak) => self.peak(limit, Some(change(peak_config(&peak)))),
            Err(e) => {
                self.fail(limit_command(limit), e);
                let _ = self.notices.send(Notice::Peak {
                    limit,
                    peak: None,
                    answered: true,
                });
            }
        }
    }

    /// 送るだけ。動かしている間に何度も知らせないよう、断られたら記録だけ残す（離したときの `SetPeakLimits` が知らせる）。
    pub(super) fn preview_peak(&mut self, limit: Limit, ceiling_db: f32, release_ms: f32) {
        let result = self.limit(limit, None).and_then(|peak| {
            self.limit(
                limit,
                Some(PeakConfig {
                    enabled: peak.enabled,
                    ceiling_db,
                    release_ms,
                }),
            )
        });
        if let Err(e) = result {
            log::warn!("{}: {e}", limit_command(limit));
        }
    }

    /// 変わった区画だけを送る。終わったら、エンジンが受け付けた結果を読み直して画面へ送り、保存する。
    pub(super) fn set_sound(&mut self, change: Change) {
        if self.sound.is_none() {
            self.read_sound();
        }
        let Some(before) = self.sound else {
            return;
        };
        // 手で変えた音づくりは、次の適用で退避し直す。
        self.applied_preset = None;
        self.apply_sound(before.with(change), Some(before));
        self.reread_and_save_sound();
    }

    /// 送るだけ。送った値はエンジンの「最後の値」になるので、離したときの `set_sound` は差が無ければ保存だけする。
    pub(super) fn preview_sound(&mut self, change: Change) {
        // 動かしている間に何度も知らせないよう、断られたら記録だけ残す。離したときの `set_sound` が知らせる。
        if let Some(before) = self.sound {
            for (command, e) in self.send_sound(before.with(change), Some(before)) {
                log::warn!("{command}: {e}");
            }
        }
    }

    /// ノイズ低減の ON/OFF を反転する。画面の値でなく、いまのエンジンの値から決める。
    /// 種類がまだ無ければ「弱」で入れる。分からない種類は書き換えないので、切り替えずに断る。
    pub(super) fn toggle_noise(&mut self) {
        let Some((before, unset)) = self.current_sound() else {
            return;
        };
        let mut next = before.with(Change::NoiseOn(!before.noise_on));
        if next.noise_mode.is_none() {
            if !unset {
                return self.fail(
                    "set_noise_control_config",
                    anyhow::anyhow!("unknown noise reduction mode"),
                );
            }
            next.noise_mode = Some(NoiseMode::Low);
        }
        self.applied_preset = None;
        self.apply_sound(next, Some(before));
        self.reread_and_save_sound();
    }

    /// エンジンが受け付けた音づくりを読み、次の起動のために保存する。
    /// 読む前に `sound` を消さない（子が落ちていたら、読み直しで前の設定を送り直すのに使う）。
    pub(super) fn reread_and_save_sound(&mut self) {
        self.read_sound();
        if let Some(sound) = self.sound {
            self.save_sound(sound);
        }
    }

    /// `before` が `None`（起動時の読み直しなど）なら、両方の区画を送る。分からない種類は送らない。
    /// 何を送るかは `Sound::effects_request`。断られなければ（前の値を知らなければ断られても）、送った値を「最後の値」として持つ
    /// （エンジンが持たない値＝歌向けでないときの歌向けの値・OFF の歯擦音の量は、次に読むときこの値を使う）。
    pub(super) fn apply_sound(&mut self, next: Sound, before: Option<Sound>) {
        for (command, e) in self.send_sound(next, before) {
            self.fail(command, e);
        }
    }

    /// `apply_sound` の本体。断られた操作を返す（知らせるかは呼ぶ側が決める）。
    fn send_sound(
        &mut self,
        next: Sound,
        before: Option<Sound>,
    ) -> Vec<(&'static str, anyhow::Error)> {
        let (held, failures) = deliver(
            self,
            self.sound_held,
            before.is_none(),
            |control| control.host.engine_generation(),
            |control, whole| control.send_sections(next, before.filter(|_| !whole)),
        );
        self.sound_held = held;
        // 前の値を知らない（起動時の復元が断られた）ときも持つ。既定値より保存した値のほうが正しい。
        if failures.is_empty() || self.sound.is_none() {
            self.sound = Some(next);
        }
        failures
    }

    /// `before` と違う区画（`None` なら両方）を1回送り、断られた操作を返す。
    fn send_sections(
        &mut self,
        next: Sound,
        before: Option<Sound>,
    ) -> Vec<(&'static str, anyhow::Error)> {
        let mut failures = Vec::new();
        // 種類が分からない（エンジンが知らない名前を返した）ときは送らない。種類を「弱」に書き換えないため。
        if let Some(mode) = next
            .noise_mode
            .filter(|_| before.is_none_or(|before| next.noise_differs(&before)))
        {
            if let Err(e) = self.host.set_noise_control_config(
                next.noise_on,
                mode.key().to_owned(),
                next.strength,
                next.voice_guard,
            ) {
                failures.push(("set_noise_control_config", e));
            }
        }
        if let Some(request) = next.effects_request(before) {
            let preset = request.preset.map(|p| p.key().to_owned());
            let singing = request.singing.map(|s| SingingParams {
                low_cut_hz: s.low_cut_hz,
                dynamics: s.dynamics,
                brightness_db: s.brightness_db,
            });
            let reverb = request.reverb.map(|r| ReverbParams {
                enabled: r.enabled,
                mix: r.mix,
                decay_seconds: r.decay_seconds,
                damping: r.damping,
            });
            let result = match request.deesser {
                Some(deesser) => self.host.set_built_in_effects_from_profile(
                    request.active,
                    preset,
                    request.amount,
                    singing,
                    reverb,
                    deesser.map(|amount| DeEsserParams { amount }),
                ),
                None => self.host.set_built_in_effects_with_reverb(
                    request.active,
                    preset,
                    request.amount,
                    singing,
                    reverb,
                ),
            };
            if let Err(e) = result {
                failures.push(("set_built_in_effects", e));
            }
        }
        failures
    }

    /// 起動したら、音を始める前に、保存した音づくりをエンジンへ送る。
    pub(super) fn restore_sound(&mut self) {
        let text = match std::fs::read_to_string(self.config_dir.join(SOUND_FILE)) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
            Err(e) => return self.fail("read_sound", e.into()),
        };
        match serde_json::from_str::<serde_json::Value>(&text)
            .ok()
            .and_then(|value| sound_from_json(&value))
        {
            Some(sound) => self.apply_sound(sound, None),
            None => self.fail("read_sound", anyhow::anyhow!("{SOUND_FILE} を読めません")),
        }
    }

    pub(super) fn save_sound(&self, sound: Sound) {
        if self.purpose == Purpose::Music {
            return;
        }
        let path = self.config_dir.join(SOUND_FILE);
        if let Err(e) = store::write_atomic(&path, sound_to_json(sound).to_string().as_bytes()) {
            self.fail("save_sound", e.into());
        }
    }
}

pub(super) fn sound_to_json(sound: Sound) -> serde_json::Value {
    serde_json::json!({
        "noiseOn": sound.noise_on,
        "noiseMode": sound.noise_mode.map(NoiseMode::key),
        "strength": sound.strength,
        "voiceGuard": sound.voice_guard,
        "effectsOn": sound.effects_on,
        "preset": sound.preset.map(Preset::key),
        "amount": sound.amount,
        "singing": {
            "lowCutHz": sound.singing.low_cut_hz,
            "dynamics": sound.singing.dynamics,
            "brightnessDb": sound.singing.brightness_db,
        },
        "reverb": {
            "enabled": sound.reverb.enabled,
            "mix": sound.reverb.mix,
            "decaySeconds": sound.reverb.decay_seconds,
            "damping": sound.reverb.damping,
        },
        "deesser": {
            "on": sound.deesser.on,
            "amount": sound.deesser.amount,
        },
    })
}

/// 形の違う保存は `None`（読めないと知らせ、上書きは次に変えたときだけ）。
/// 歌向けの値・残響・歯擦音の抑制は後から足したので、無ければ既定にする。
pub(super) fn sound_from_json(value: &serde_json::Value) -> Option<Sound> {
    let text = |key: &str| value.get(key).and_then(serde_json::Value::as_str);
    let flag = |key: &str| value.get(key).and_then(serde_json::Value::as_bool);
    let number = |key: &str| value.get(key).and_then(serde_json::Value::as_f64);
    Some(
        Sound {
            noise_on: flag("noiseOn")?,
            noise_mode: text("noiseMode").and_then(NoiseMode::parse),
            strength: number("strength")? as f32,
            voice_guard: flag("voiceGuard")?,
            effects_on: flag("effectsOn")?,
            preset: text("preset").and_then(Preset::parse),
            amount: number("amount")? as f32,
            singing: singing_from_json(value),
            reverb: reverb_from_json(value),
            deesser: DeEsser {
                on: value
                    .pointer("/deesser/on")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false),
                amount: value
                    .pointer("/deesser/amount")
                    .and_then(serde_json::Value::as_f64)
                    .map_or(DeEsser::default().amount, |n| n as f32),
            },
        }
        .normalized(),
    )
}

fn singing_from_json(value: &serde_json::Value) -> Singing {
    let d = Singing::default();
    let number = |key: &str, default: f32| {
        value
            .pointer(&format!("/singing/{key}"))
            .and_then(serde_json::Value::as_f64)
            .map_or(default, |n| n as f32)
    };
    Singing {
        low_cut_hz: number("lowCutHz", d.low_cut_hz),
        dynamics: number("dynamics", d.dynamics),
        brightness_db: number("brightnessDb", d.brightness_db),
    }
}

fn reverb_from_json(value: &serde_json::Value) -> Reverb {
    let d = Reverb::default();
    let number = |key: &str, default: f32| {
        value
            .pointer(&format!("/reverb/{key}"))
            .and_then(serde_json::Value::as_f64)
            .map_or(default, |n| n as f32)
    };
    Reverb {
        enabled: value
            .pointer("/reverb/enabled")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(d.enabled),
        mix: number("mix", d.mix),
        decay_seconds: number("decaySeconds", d.decay_seconds),
        damping: number("damping", d.damping),
    }
}

/// エンジンの測定の状態を画面の形にする。知らない状態は読めないものとする。
pub(super) fn reading(snapshot: Snapshot) -> Option<Measurement> {
    Some(Measurement {
        state: measurement::State::parse(&snapshot.state)?,
        take: Take {
            epoch: snapshot.epoch,
            generation: snapshot.generation,
        },
        progress: snapshot.progress,
        quality: snapshot.quality.iter().map(|q| Quality::parse(q)).collect(),
        previous: snapshot.previous_available,
        rms: snapshot.rms,
        recommended: snapshot.recommended_mix,
    })
}

/// 失敗を帯に出すときの命令の名前（ホストの命令と同じ）。
fn limit_command(limit: Limit) -> &'static str {
    match limit {
        Limit::Sample => "peak_protection",
        Limit::TruePeak => "broadcast_true_peak",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 子の代わり。`dies` 回目の送信（1から）のあとで、初期値だけの次の子に替わる。
    struct Fake {
        generation: u64,
        dies: Vec<usize>,
        sent: Vec<bool>,
    }

    fn give(held: Held, whole: bool, dies: &[usize], refuse: bool) -> (Held, usize, Vec<bool>) {
        let mut fake = Fake {
            generation: 2,
            dies: dies.to_vec(),
            sent: Vec::new(),
        };
        let (held, failures) = deliver(
            &mut fake,
            held,
            whole,
            |fake| fake.generation,
            |fake, whole| {
                fake.sent.push(whole);
                if fake.dies.contains(&fake.sent.len()) {
                    fake.generation += 1;
                }
                if refuse {
                    vec!["refused"]
                } else {
                    Vec::new()
                }
            },
        );
        (held, failures.len(), fake.sent)
    }

    /// 送る途中で子が替わったら、残りだけでなく全部を送り直す。替わり続けたら、そろったことにしない（#1106）。
    #[test]
    fn a_child_replaced_while_sending_gets_every_section_again() {
        let whole = [true, true];
        assert_eq!(
            give(Held::By(1), true, &[1], false),
            (Held::By(3), 0, whole.to_vec())
        );
        assert_eq!(
            give(Held::By(2), false, &[1], false),
            (Held::By(3), 0, vec![false, true])
        );
        assert_eq!(
            give(Held::By(2), false, &[1, 2], false),
            (Held::Pending, 0, vec![false, true])
        );
    }

    /// 落ちた知らせなしで替わった子には、1つの区画だけを変えるときも全部を送る（#1106）。
    #[test]
    fn a_change_after_a_silent_replacement_sends_every_section() {
        assert_eq!(
            give(Held::By(1), false, &[], false),
            (Held::By(2), 0, vec![true])
        );
        assert_eq!(
            give(Held::By(2), false, &[], false),
            (Held::By(2), 0, vec![false])
        );
        // 断られたら、その子の値は採らない。同じ子への変更が断られただけなら、前の値がそろったまま。
        assert_eq!(
            give(Held::By(1), false, &[], true),
            (Held::Pending, 1, vec![true])
        );
        assert_eq!(
            give(Held::By(2), false, &[], true),
            (Held::By(2), 1, vec![false])
        );
        // まだ本物の子から読んでいない初期値では、子の設定を上書きしない。受け付けた変更は、読む前に落ちても失わない。
        assert_eq!(
            give(Held::Guess, false, &[1], false),
            (Held::Touched(3), 0, vec![false])
        );
        assert_eq!(
            give(Held::Guess, false, &[], true),
            (Held::Guess, 1, vec![false])
        );
        assert_eq!(
            give(Held::Touched(2), true, &[], false),
            (Held::By(2), 0, vec![true])
        );
        // 変更を受け付けた子が知らせなしで替わっていたら、次の子へは全部を送る。
        assert_eq!(
            give(Held::Touched(1), false, &[], false),
            (Held::By(2), 0, vec![true])
        );
        // 送っている間に替わったら、前の変更を受け取っていないので、全部を送り直す。
        assert_eq!(
            give(Held::Touched(2), false, &[1], false),
            (Held::By(3), 0, vec![false, true])
        );
        assert!(Held::Guess.fits(2) && Held::Touched(2).fits(2) && Held::By(2).fits(2));
        assert!(!Held::Touched(1).fits(2) && !Held::By(1).fits(2) && !Held::Pending.fits(2));
    }

    #[test]
    fn defaults_match_the_engine() {
        let singing = SingingParams::default();
        assert_eq!(
            Singing::default(),
            Singing {
                low_cut_hz: singing.low_cut_hz,
                dynamics: singing.dynamics,
                brightness_db: singing.brightness_db,
            }
        );
        let reverb = ReverbParams::default();
        assert_eq!(
            Reverb::default(),
            Reverb {
                enabled: reverb.enabled,
                mix: reverb.mix,
                decay_seconds: reverb.decay_seconds,
                damping: reverb.damping,
            }
        );
    }

    #[test]
    fn sound_survives_the_save_file() {
        let sound = Sound {
            noise_on: true,
            noise_mode: Some(NoiseMode::High),
            strength: 0.8,
            voice_guard: false,
            effects_on: true,
            preset: Some(Preset::Singing),
            amount: 0.5,
            singing: Singing {
                low_cut_hz: 100.0,
                dynamics: 0.5,
                brightness_db: -1.0,
            },
            reverb: Reverb {
                enabled: true,
                mix: 0.1,
                decay_seconds: 2.0,
                damping: 0.25,
            },
            deesser: DeEsser {
                on: true,
                amount: 0.3,
            },
        };
        assert_eq!(sound_from_json(&sound_to_json(sound)), Some(sound));
        let mut old = sound_to_json(sound);
        old.as_object_mut().unwrap().remove("reverb");
        assert_eq!(sound_from_json(&old).unwrap().reverb, Reverb::default());
        assert_eq!(sound_from_json(&serde_json::json!({"noiseOn": true})), None);
    }
}

//! 本番用の内蔵処理だけを保持する。VST/device/NR/gain/muteを変更しない。
use super::{
    builtin::{Config, Preset},
    reverb, singing,
};
use serde::{Deserialize, Serialize};
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Singing,
    Talk,
}
impl Mode {
    /// プリセットの種類。残響を使わないものは雑談と同じく、残響の余韻を自然に消し、自分用は雑談の加工を使う。
    pub fn of(config: &Config) -> Self {
        if config.reverb.is_some_and(|r| r.enabled) {
            Self::Singing
        } else {
            Self::Talk
        }
    }
}
/// プリセットの名前の長さの上限（バイト）。画面の規則（16文字）より緩く、壊れた値だけを断る。
const MAX_PRESET_NAME: usize = 256;
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Definitions {
    pub schema_version: u32,
    pub version: String,
    pub singing: Option<Config>,
    pub talk: Option<Config>,
    #[serde(default)]
    pub profiles: ProfileBindings,
}
impl Default for Definitions {
    fn default() -> Self {
        Self {
            schema_version: 1,
            version: "1".into(),
            singing: None,
            talk: None,
            profiles: ProfileBindings::default(),
        }
    }
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProfileBindings {
    #[serde(default)]
    pub singing: Option<ProfileBinding>,
    #[serde(default)]
    pub talk: Option<ProfileBinding>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProfileBinding {
    pub name: String,
    pub revision: String,
    /// 復帰したVST内容は通常プロファイルと別に保持する。PCMやstateをUIへ返さない。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<String>,
}
impl Definitions {
    pub fn validate(mut self) -> Result<Self, String> {
        if self.schema_version != 1
            || self
                .version
                .parse::<u64>()
                .ok()
                .is_none_or(|version| version == 0)
        {
            return Err("本番モードの保存形式を確認してください".into());
        }
        for binding in [&self.profiles.singing, &self.profiles.talk]
            .into_iter()
            .flatten()
        {
            if binding.name.len() > 255
                || crate::vst_host::presets::preset_path(std::path::Path::new(""), &binding.name)
                    .is_err()
                || binding.revision.len() != 64
                || !binding.revision.bytes().all(|b| b.is_ascii_hexdigit())
                || binding
                    .snapshot
                    .as_ref()
                    .is_some_and(|s| s != &binding.revision)
            {
                return Err("プロファイル参照が不正です".into());
            }
        }
        self.singing = self.singing.map(Config::normalize).transpose()?;
        self.talk = self.talk.map(Config::normalize).transpose()?;
        if self
            .talk
            .as_ref()
            .is_some_and(|config| config.reverb.is_some_and(|p| p.enabled))
        {
            return Err(
                "雑談モードは新しい残響を送らないため、残響をOFFにして保存してください".into(),
            );
        }
        Ok(self)
    }
    pub(crate) fn config(&self, mode: Mode) -> Result<Config, String> {
        match mode {
            Mode::Singing => &self.singing,
            Mode::Talk => &self.talk,
        }
        .clone()
        .ok_or_else(|| "本番モードが未割当です。先に内蔵設定を保存してください".into())
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Intent {
    pub client_id: String,
    pub sequence: u64,
    pub expected_epoch: String,
}
#[derive(Default)]
pub(crate) struct Intents(Vec<(String, u64)>);
impl Intents {
    pub(crate) fn accept(&mut self, intent: &Intent) -> Result<(), String> {
        if intent.expected_epoch.is_empty()
            || intent.expected_epoch.len() > 128
            || intent.client_id.is_empty()
            || intent.client_id.len() > 128
            || !intent
                .client_id
                .bytes()
                .all(|ch| ch.is_ascii_alphanumeric() || b"-_:".contains(&ch))
            || !(1..=9_007_199_254_740_991).contains(&intent.sequence)
        {
            return Err("本番操作の識別情報が不正です".into());
        }
        if let Some((_, previous)) = self
            .0
            .iter_mut()
            .find(|(client, _)| client == &intent.client_id)
        {
            if intent.sequence <= *previous {
                return Err("古い本番操作を拒否しました。現在値を確認してください".into());
            }
            *previous = intent.sequence;
            return Ok(());
        }
        if self.0.len() == 16 {
            return Err("本番操作clientの上限です。アプリを再起動してください".into());
        }
        self.0.push((intent.client_id.clone(), intent.sequence));
        Ok(())
    }
}
impl Request {
    pub(crate) fn intent(&self) -> Option<&Intent> {
        match self {
            Self::SingingOn { intent }
            | Self::TalkOn { intent }
            | Self::Select { intent, .. }
            | Self::Arm { intent }
            | Self::Disarm { intent } => Some(intent),
            _ => None,
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(
    tag = "action",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum Request {
    Snapshot,
    Save {
        expected_version: String,
        singing: Option<Config>,
        talk: Option<Config>,
    },
    BindProfile {
        expected_version: String,
        mode: Mode,
        name: Option<String>,
    },
    Recover {
        expected_epoch: String,
    },
    SingingOn {
        intent: Intent,
    },
    TalkOn {
        intent: Intent,
    },
    /// 名前を付けたプリセットの内蔵の処理へ切り替える。`plugins` があれば Host が VST ごと入れ替える（エンジンへは送らない）。
    Select {
        intent: Intent,
        name: String,
        config: Config,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        plugins: Option<Vec<crate::vst_host::presets::PresetPlugin>>,
    },
    Arm {
        intent: Intent,
    },
    Disarm {
        intent: Intent,
    },
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub epoch: String,
    pub running: bool,
    pub revision: String,
    pub accepted_revision: String,
    pub completed_revision: String,
    pub target: Option<Mode>,
    pub applied: Option<Mode>,
    /// 切り替え先のプリセットの名前。歌・雑談モードで選んだときと、手で変えたあとは無い。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
    pub phase: String,
    pub armed: bool,
    pub natural_tail: bool,
    pub definitions: Definitions,
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transaction: Option<TransactionSnapshot>,
}
impl Snapshot {
    pub(crate) fn include_monitor_progress(&mut self, accepted: u64, completed: u64, failed: bool) {
        self.accepted_revision = self
            .accepted_revision
            .parse::<u64>()
            .unwrap_or(0)
            .min(accepted)
            .to_string();
        self.completed_revision = self
            .completed_revision
            .parse::<u64>()
            .unwrap_or(0)
            .min(completed)
            .to_string();
        if failed {
            self.phase = "partial".into();
            self.applied = None;
            return;
        }
        // カスタム構成は本人用処理を保持するため、モード選択とは完了世代が異なる。
        if self.target.is_some() && self.completed_revision != self.revision {
            self.applied = None;
            if self.running {
                self.phase = "transitioning".into();
            }
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransactionSnapshot {
    pub id: String,
    pub phase: String,
    pub target: Option<Mode>,
    pub error: Option<String>,
    pub recovery_available: bool,
}
#[derive(Default)]
pub(crate) struct Shared {
    pub accepted: AtomicU64,
    pub completed: AtomicU64,
}
#[derive(Clone)]
pub(crate) struct Job {
    pub revision: u64,
    pub mode: Mode,
    pub config: Config,
}
pub(crate) struct Controller {
    pub definitions: Definitions,
    pub armed: bool,
    pub bound: Option<StartSpec>,
    pub intents: Intents,
    pub shared: Arc<Shared>,
    revision: u64,
    target: Option<Mode>,
    preset: Option<String>,
    applied: Option<Mode>,
    desired: Option<Config>,
    in_flight: Option<Job>,
    completed: u64,
}
impl Controller {
    pub(crate) fn new() -> Self {
        Self {
            definitions: Definitions::default(),
            armed: false,
            bound: None,
            intents: Intents::default(),
            shared: Arc::new(Shared::default()),
            revision: 1,
            target: None,
            preset: None,
            applied: None,
            desired: None,
            in_flight: None,
            completed: 0,
        }
    }
    pub(crate) fn accept_request(&mut self, request: &Request, epoch: &str) -> Result<(), String> {
        if let Some(intent) = request.intent() {
            if intent.expected_epoch != epoch {
                return Err("古い音声世代の本番操作を拒否しました".into());
            }
            self.intents.accept(intent)?;
        }
        Ok(())
    }
    pub(crate) fn configure(
        &mut self,
        definitions: Definitions,
        armed: bool,
    ) -> Result<(), String> {
        if self.in_flight.is_some() {
            return Err("切替完了後に本番モードを保存してください".into());
        }
        let definitions = definitions.validate()?;
        if self.definitions.version != definitions.version {
            self.custom();
        }
        self.definitions = definitions;
        self.armed = armed;
        Ok(())
    }
    pub(crate) fn select(&mut self, mode: Mode) -> Result<Option<Config>, String> {
        let config = self.definitions.config(mode)?;
        self.choose(mode, None, config)
    }
    pub(crate) fn select_preset(
        &mut self,
        name: String,
        config: Config,
    ) -> Result<Option<Config>, String> {
        if name.trim().is_empty()
            || name.len() > MAX_PRESET_NAME
            || name.chars().any(char::is_control)
        {
            return Err("プリセットの名前が不正です".into());
        }
        let config = config.normalize()?;
        self.choose(Mode::of(&config), Some(name), config)
    }
    fn choose(
        &mut self,
        mode: Mode,
        preset: Option<String>,
        config: Config,
    ) -> Result<Option<Config>, String> {
        if self.target == Some(mode)
            && self.preset == preset
            && self.desired.as_ref() == Some(&config)
        {
            return Ok(None);
        }
        self.revision = self
            .revision
            .checked_add(1)
            .ok_or("本番モードの操作上限です")?;
        self.target = Some(mode);
        self.preset = preset;
        self.desired = Some(config.clone());
        Ok(Some(config))
    }
    pub(crate) fn custom(&mut self) {
        self.revision = self.revision.saturating_add(1);
        self.target = None;
        self.preset = None;
        self.applied = None;
        self.desired = None;
        self.in_flight = None;
    }
    pub(crate) fn stop(&mut self) {
        self.in_flight = None;
        self.applied = None;
        self.completed = 0;
    }
    pub(crate) fn start(&mut self) -> u64 {
        self.in_flight = self
            .target
            .zip(self.desired.clone())
            .map(|(mode, config)| Job {
                revision: self.revision,
                mode,
                config,
            });
        self.applied = None;
        self.completed = 0;
        self.shared.accepted.store(0, Ordering::Release);
        self.shared.completed.store(0, Ordering::Release);
        self.revision
    }
    /// 音楽入力のように声向け内蔵処理（`RtVoice`）を通さない経路で、選択済みプリセットを即時完了にする。
    pub(crate) fn settle_immediately(&mut self, running: bool) {
        if !running {
            return;
        }
        if let Some(mode) = self.target {
            self.applied = Some(mode);
            self.completed = self.revision;
            self.in_flight = None;
            self.shared
                .accepted
                .fetch_max(self.revision, Ordering::Release);
            self.shared
                .completed
                .fetch_max(self.revision, Ordering::Release);
        }
    }
    pub(crate) fn next(&mut self, running: bool) -> Option<Job> {
        if let Some(job) = &self.in_flight {
            if self.shared.completed.load(Ordering::Acquire) == job.revision {
                self.applied = Some(job.mode);
                self.completed = job.revision;
                self.in_flight = None;
            }
        }
        if !running || self.in_flight.is_some() || self.completed == self.revision {
            return None;
        }
        let job = Job {
            revision: self.revision,
            mode: self.target?,
            config: self.desired.clone()?,
        };
        self.in_flight = Some(job.clone());
        Some(job)
    }
    pub(crate) fn snapshot(&self, epoch: String, running: bool) -> Snapshot {
        Snapshot {
            epoch,
            running,
            revision: self.revision.to_string(),
            accepted_revision: self.shared.accepted.load(Ordering::Acquire).to_string(),
            completed_revision: self.completed.to_string(),
            target: self.target,
            applied: self.applied,
            preset: self.preset.clone(),
            phase: if self.target.is_none() {
                "custom"
            } else if !running {
                "stopped"
            } else if self.completed == self.revision {
                "settled"
            } else if self.shared.accepted.load(Ordering::Acquire) == self.revision {
                "transitioning"
            } else {
                "queued"
            }
            .into(),
            armed: self.armed,
            natural_tail: running && self.target == Some(Mode::Talk),
            definitions: self.definitions.clone(),
            error: None,
            transaction: None,
        }
    }
}

// 状態は固定サイズで、係数はcontrol側で構築する。旧通常設定経路の式を保つ。
pub struct Voice {
    active: bool,
    preset: Preset,
    amount: f32,
    legacy: super::core::dsp::RtBuiltInVoiceChain,
    singing: singing::SingingChain,
    deesser: super::deesser::DeEsser,
}
impl Voice {
    pub(crate) fn prepare(config: &Config, rate: u32) -> Result<Self, String> {
        Ok(Self {
            active: config.active,
            preset: config.preset,
            amount: config.amount,
            legacy: super::core::dsp::RtBuiltInVoiceChain::new(rate.min(192_000)),
            singing: singing::SingingChain::new(
                singing::Coefficients::prepare(config.singing.unwrap_or_default(), rate)?,
                config.active && config.preset == Preset::Singing,
            ),
            // コンプの後、残響の前。残響は別プロセッサなので Voice の末尾が境界になる。
            deesser: super::deesser::DeEsser::new(super::deesser::Coefficients::prepare(
                config.deesser,
                rate,
            )?),
        })
    }
    fn update(
        &mut self,
        active: bool,
        preset: Preset,
        amount: f32,
        coefficients: singing::Coefficients,
        deesser: super::deesser::Coefficients,
    ) {
        self.active = active;
        self.preset = preset;
        self.amount = amount;
        self.singing
            .update(coefficients, active && preset == Preset::Singing);
        self.deesser.update(deesser);
    }
    pub(crate) fn process(&mut self, input: [f32; 2]) -> [f32; 2] {
        let base = if self.active && self.preset != Preset::Singing {
            let (l, r) = self
                .legacy
                .process_sample(input[0], input[1], self.preset, self.amount);
            [l, r]
        } else {
            input
        };
        let voiced = if self.singing.active() {
            self.singing.process(input, base)
        } else {
            base
        };
        self.deesser.process(voiced)
    }
    /// 取り出すまでにコンプが掛けた最小ゲイン。声を整えるが働いていないときは無い。
    fn take_min_gain(&mut self) -> Option<f32> {
        let legacy = self.legacy.take_min_gain();
        let singing = self.singing.take_min_gain();
        (self.active || self.singing.active()).then_some(legacy.min(singing))
    }
}
struct Transition {
    voice: Voice,
    revision: u64,
    builtin_revision: u64,
    frame: u32,
    frames: u32,
}
pub(crate) struct RtVoice {
    current: Voice,
    transition: Option<Transition>,
    done: Option<(u64, u64)>,
    /// 切り替えで手放した側が、取り出す前に掛けていた最小ゲイン。
    retired_min_gain: Option<f32>,
}
fn min_gain(a: Option<f32>, b: Option<f32>) -> Option<f32> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}
impl RtVoice {
    pub(crate) fn new(current: Voice) -> Self {
        Self {
            current,
            transition: None,
            done: None,
            retired_min_gain: None,
        }
    }
    pub(crate) fn update_normal(
        &mut self,
        active: bool,
        preset: Preset,
        amount: f32,
        coefficients: singing::Coefficients,
        deesser: super::deesser::Coefficients,
    ) {
        if let Some(mut transition) = self.transition.take() {
            self.retired_min_gain =
                min_gain(self.retired_min_gain, transition.voice.take_min_gain());
        }
        self.done = None;
        self.current
            .update(active, preset, amount, coefficients, deesser);
    }
    pub(crate) fn start(
        &mut self,
        voice: Voice,
        revision: u64,
        builtin_revision: u64,
        frames: u32,
    ) {
        self.transition = Some(Transition {
            voice,
            revision,
            builtin_revision,
            frame: 0,
            frames: frames.max(1),
        });
    }
    pub(crate) fn process(&mut self, input: [f32; 2]) -> [f32; 2] {
        let base = self.current.process(input);
        let Some(transition) = &mut self.transition else {
            return base;
        };
        let target = transition.voice.process(input);
        transition.frame += 1;
        let mix = transition.frame as f32 / transition.frames as f32;
        let output = std::array::from_fn(|ch| {
            ((1.0 - mix) as f64 * base[ch] as f64 + mix as f64 * target[ch] as f64)
                .clamp(-(f32::MAX as f64), f32::MAX as f64) as f32
        });
        if transition.frame == transition.frames {
            let transition = self.transition.take().expect("実行中の遷移");
            self.done = Some((transition.revision, transition.builtin_revision));
            let mut replaced = std::mem::replace(&mut self.current, transition.voice);
            self.retired_min_gain = min_gain(self.retired_min_gain, replaced.take_min_gain());
        }
        output
    }
    /// 切り替えのあいだは新旧を混ぜて出すので、両方の最小を返す。
    pub(crate) fn take_min_gain(&mut self) -> Option<f32> {
        let current = self.current.take_min_gain();
        let next = self
            .transition
            .as_mut()
            .and_then(|transition| transition.voice.take_min_gain());
        min_gain(min_gain(current, next), self.retired_min_gain.take())
    }
    pub(crate) fn take_completed(&mut self) -> Option<(u64, u64)> {
        self.done.take()
    }
}

pub(crate) fn reverb_coefficients(
    config: &Config,
    rate: u32,
) -> Result<reverb::Coefficients, String> {
    reverb::Coefficients::prepare(config.reverb.unwrap_or_default(), rate)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StartSpec {
    pub host: String,
    pub input: Option<String>,
    pub output: Option<String>,
    pub input_id: Option<String>,
    pub output_id: Option<String>,
    pub rate: Option<u32>,
    pub buffer: Option<u32>,
}
impl StartSpec {
    pub(crate) fn concrete(&self) -> bool {
        self.input.as_ref().is_some_and(|s| !s.is_empty())
            && self.output.as_ref().is_some_and(|s| !s.is_empty())
            && self.rate.is_some_and(|r| r > 0)
            && self.buffer.is_some_and(|b| b > 0)
    }
    pub(crate) fn from_command(command: &crate::ipc::Command) -> Option<Self> {
        if let crate::ipc::Command::Start {
            host,
            input,
            output,
            input_id,
            output_id,
            sample_rate,
            buffer_size,
            ..
        } = command
        {
            Some(Self {
                host: host.clone(),
                input: input.clone(),
                output: output.clone(),
                input_id: input_id.clone(),
                output_id: output_id.clone(),
                rate: *sample_rate,
                buffer: *buffer_size,
            })
        } else {
            None
        }
    }
}
pub(crate) const PROTECTED: &str = "本番保護中はデバイス変更・スキャン・ラック／プロファイル置換はできません。停止・ミュートは利用できます。変更する場合は本番保護を解除してください";
pub(crate) fn guard(
    armed: bool,
    bound: Option<&StartSpec>,
    command: &crate::ipc::Command,
) -> Result<(), String> {
    use crate::ipc::Command;
    if !armed {
        return Ok(());
    }
    let blocked = match command {
        Command::Start {
            initial_controls,
            channel_routing,
            ..
        } => {
            initial_controls.is_some()
                || channel_routing.is_some()
                || StartSpec::from_command(command)
                    .is_none_or(|requested| !requested.concrete() || bound != Some(&requested))
        }
        Command::BeginDeviceScan
        | Command::LoadPlugin { .. }
        | Command::RestorePlugin { .. }
        | Command::RestoreSessionPlugin { .. }
        | Command::UnloadPlugin { .. }
        | Command::ReorderPlugins { .. }
        | Command::SetPluginState { .. } => true,
        _ => false,
    };
    if blocked {
        Err(PROTECTED.into())
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn min_gain_of_a_voice_replaced_mid_period_is_kept_until_taken() {
        let loud = Config {
            active: true,
            amount: 1.0,
            ..Default::default()
        };
        let mut voice = RtVoice::new(Voice::prepare(&loud, 48_000).unwrap());
        // 閾値を超える声で、今の側のコンプが下げる。
        for i in 0..2_400 {
            let x = (i as f32 * 0.05).sin() * 0.9;
            voice.process([x, x]);
        }
        voice.start(Voice::prepare(&Config::default(), 48_000).unwrap(), 1, 1, 4);
        for _ in 0..8 {
            voice.process([0.0; 2]);
        }
        assert!(voice.take_completed().is_some(), "切り替えを終えた");
        // 手放した側の値は、取り出すまで残る。新しい側は OFF なので、そのあとは無い。
        let gain = voice.take_min_gain().expect("手放した側が下げていた");
        assert!(gain < 1.0, "{gain}");
        assert_eq!(voice.take_min_gain(), None);
    }
    #[test]
    fn tail482_deesser_normal_disable_enable_discards_old_state() {
        use crate::audio_engine::deesser::{Coefficients, DeEsserParams};
        let enabled = Config {
            deesser: Some(DeEsserParams { amount: 1.0 }),
            ..Default::default()
        };
        let disabled = Config::default();
        let singing = singing::Coefficients::prepare(Default::default(), 48_000).unwrap();
        let off = Coefficients::prepare(None, 48_000).unwrap();
        let on = Coefficients::prepare(enabled.deesser, 48_000).unwrap();
        let mut used = RtVoice::new(Voice::prepare(&enabled, 48_000).unwrap());
        let mut fresh = RtVoice::new(Voice::prepare(&disabled, 48_000).unwrap());
        let mut changed = false;
        for i in 0..4_800 {
            let x = (i as f32 * std::f32::consts::TAU * 7_000.0 / 48_000.0).sin() * 0.8;
            changed |= (used.process([x, -x])[0] - x).abs() > 0.01;
        }
        assert!(changed, "抑制の内部状態を作る");
        assert_eq!(
            crate::vst_host::instance::allocation_counts(|| {
                used.update_normal(false, Preset::Broadcast, 0.7, singing, off);
                for _ in 0..1_024 {
                    used.process([0.0; 2]);
                }
                used.update_normal(false, Preset::Broadcast, 0.7, singing, on);
                fresh.update_normal(false, Preset::Broadcast, 0.7, singing, on);
                for i in 0..4_800 {
                    let x = if i == 0 { 0.4 } else { 0.0 };
                    assert_eq!(
                        used.process([x, -x]),
                        fresh.process([x, -x]),
                        "再有効化後に古い検出・フィルタ状態を持ち越さない"
                    );
                }
            }),
            (0, 0)
        );
    }

    #[test]
    fn custom_monitor_keeps_its_own_generation_without_becoming_a_pending_mode_switch() {
        let mut controller = Controller::new();
        controller.custom(); // 個別編集で本人用処理の完了世代とは分かれる。
        let mut custom = controller.snapshot("fixture".into(), true);
        custom.include_monitor_progress(1, 1, false);
        assert_eq!(custom.phase, "custom");
        controller.definitions.singing = Some(Default::default());
        controller.select(Mode::Singing).unwrap();
        let mut selected = controller.snapshot("fixture".into(), true);
        selected.include_monitor_progress(1, 1, false);
        assert_eq!(selected.phase, "transitioning");
        assert_eq!(selected.applied, None);
        custom.include_monitor_progress(1, 1, true);
        assert_eq!(custom.phase, "partial");
    }
    #[test]
    fn profile_bindings_accept_legacy_and_validate_name_and_revision() {
        let old: Definitions =
            serde_json::from_str(r#"{"schemaVersion":1,"version":"1","singing":null,"talk":null}"#)
                .unwrap();
        assert!(old.profiles.singing.is_none());
        let mut definitions = old;
        definitions.profiles.singing = Some(ProfileBinding {
            snapshot: None,
            name: "歌用".into(),
            revision: "a".repeat(64),
        });
        assert!(definitions.clone().validate().is_ok());
        definitions.profiles.singing.as_mut().unwrap().name = "../bad".into();
        assert!(definitions.clone().validate().is_err());
        definitions.profiles.singing.as_mut().unwrap().name = "valid".into();
        definitions.profiles.singing.as_mut().unwrap().revision = "z".repeat(64);
        assert!(definitions.validate().is_err());
    }
    fn definitions() -> Definitions {
        Definitions {
            singing: Some(Config {
                active: true,
                preset: Preset::Singing,
                reverb: Some(reverb::ReverbParams {
                    enabled: true,
                    ..Default::default()
                }),
                ..Default::default()
            }),
            talk: Some(Config::default()),
            ..Default::default()
        }
    }
    #[test]
    fn live_modes_protection_intents_are_epoch_and_sequence_checked_in_engine() {
        let mut controller = Controller::new();
        let make = |sequence, epoch: &str| Intent {
            client_id: "ui".into(),
            sequence,
            expected_epoch: epoch.into(),
        };
        controller
            .accept_request(
                &Request::Arm {
                    intent: make(2, "current"),
                },
                "current",
            )
            .unwrap();
        assert!(controller
            .accept_request(
                &Request::Disarm {
                    intent: make(1, "current")
                },
                "current"
            )
            .is_err());
        controller
            .accept_request(
                &Request::Disarm {
                    intent: make(3, "current"),
                },
                "current",
            )
            .unwrap();
        for request in [
            Request::Arm {
                intent: make(99, "old"),
            },
            Request::Disarm {
                intent: make(100, "old"),
            },
        ] {
            assert!(controller.accept_request(&request, "current").is_err());
        }
        controller
            .accept_request(
                &Request::Arm {
                    intent: make(4, "current"),
                },
                "current",
            )
            .unwrap();
    }

    #[test]
    fn presets_switch_by_name_take_their_kind_from_reverb_and_clear_on_custom() {
        let mut controller = Controller::new();
        let dry = Config::default();
        let wet = Config {
            reverb: Some(reverb::ReverbParams {
                enabled: true,
                ..Default::default()
            }),
            ..Config::default()
        };
        assert!(controller.select_preset(" ".into(), dry.clone()).is_err());
        assert!(controller
            .select_preset("a\nb".into(), dry.clone())
            .is_err());
        assert!(controller
            .select_preset("ロック".into(), wet.clone())
            .unwrap()
            .is_some());
        let snapshot = controller.snapshot("epoch".into(), true);
        assert_eq!(snapshot.target, Some(Mode::Singing));
        assert_eq!(snapshot.preset.as_deref(), Some("ロック"));
        assert!(!snapshot.natural_tail);
        let revision = controller.revision;
        assert!(controller
            .select_preset("ロック".into(), wet.clone())
            .unwrap()
            .is_none());
        assert_eq!(controller.revision, revision);
        // 同じ中身でも名前が替われば切り替える。
        assert!(controller
            .select_preset("バラード".into(), wet)
            .unwrap()
            .is_some());
        controller.select_preset("雑談".into(), dry).unwrap();
        let snapshot = controller.snapshot("epoch".into(), true);
        assert_eq!(snapshot.target, Some(Mode::Talk));
        assert!(snapshot.natural_tail);
        assert_eq!(controller.next(true).unwrap().mode, Mode::Talk);
        controller.custom();
        assert_eq!(controller.snapshot("epoch".into(), true).preset, None);
    }
    #[test]
    fn live_modes_idempotence_latest_one_old_ack_custom_stop_and_start_are_separate() {
        let mut controller = Controller::new();
        assert!(controller.select(Mode::Singing).is_err());
        controller.configure(definitions(), false).unwrap();
        assert!(controller.select(Mode::Singing).unwrap().is_some());
        let revision = controller.revision;
        assert!(controller.select(Mode::Singing).unwrap().is_none());
        assert_eq!(controller.revision, revision);
        let first = controller.next(true).unwrap();
        for mode in [Mode::Talk, Mode::Singing, Mode::Talk] {
            controller.select(mode).unwrap();
            assert!(controller.next(true).is_none());
        }
        let latest = controller.revision;
        controller
            .shared
            .accepted
            .store(first.revision, Ordering::Release);
        assert_eq!(controller.snapshot("epoch".into(), true).phase, "queued");
        controller
            .shared
            .completed
            .store(first.revision - 1, Ordering::Release);
        assert!(controller.next(true).is_none());
        controller
            .shared
            .completed
            .store(first.revision, Ordering::Release);
        let last = controller.next(true).unwrap();
        assert_eq!(last.mode, Mode::Talk);
        assert_eq!(last.revision, latest);
        controller
            .shared
            .completed
            .store(first.revision, Ordering::Release);
        assert!(controller.next(true).is_none());
        assert_eq!(controller.target, Some(Mode::Talk));
        controller.custom();
        controller
            .shared
            .completed
            .store(last.revision, Ordering::Release);
        assert!(controller.next(true).is_none());
        assert_eq!(controller.snapshot("epoch".into(), true).phase, "custom");
        controller.select(Mode::Singing).unwrap();
        controller.stop();
        assert_eq!(controller.snapshot("epoch".into(), false).phase, "stopped");
        assert!(controller.next(false).is_none());
        let first_callback_revision = controller.start();
        assert_eq!(
            controller.snapshot("new-epoch".into(), true).phase,
            "queued"
        );
        controller
            .shared
            .accepted
            .store(first_callback_revision, Ordering::Release);
        controller
            .shared
            .completed
            .store(first_callback_revision, Ordering::Release);
        assert!(controller.next(true).is_none());
        assert_eq!(
            controller.snapshot("new-epoch".into(), true).phase,
            "settled"
        );
    }
    #[test]
    fn live_modes_voice_crossfade_is_convex_finite_and_has_no_rt_allocations_or_drops() {
        use crate::dsp_verification_allocator::allocation_counts;
        for rate in [44_100, 48_000, 96_000, 192_000, 384_000] {
            let definitions = definitions();
            let dry = Config::default();
            let mut live = RtVoice::new(Voice::prepare(&dry, rate).unwrap());
            let target = Voice::prepare(definitions.singing.as_ref().unwrap(), rate).unwrap();
            let mut expected = Voice::prepare(definitions.singing.as_ref().unwrap(), rate).unwrap();
            let frames = rate / 50;
            assert_eq!(
                allocation_counts(|| {
                    live.start(target, 7, 9, frames);
                    for i in 0..frames {
                        let input = [(i as f32 * 0.1).sin() * 0.3, -0.1];
                        let to = expected.process(input);
                        let mix = (i + 1) as f32 / frames as f32;
                        let actual = live.process(input);
                        for ch in 0..2 {
                            assert!(actual[ch].is_finite());
                            assert!(
                                (actual[ch]
                                    - (input[ch] as f64 * (1.0 - mix) as f64
                                        + to[ch] as f64 * mix as f64)
                                        as f32)
                                    .abs()
                                    < 1e-7
                            );
                        }
                        if i + 1 < frames {
                            assert!(live.take_completed().is_none());
                        }
                    }
                    assert_eq!(live.take_completed(), Some((7, 9)));
                    assert_eq!(live.process([0.1; 2]), expected.process([0.1; 2]));
                }),
                (0, 0)
            );
        }
        for preset in [Preset::Broadcast, Preset::Warm, Preset::Bright] {
            let config = Config {
                active: true,
                preset,
                ..Default::default()
            };
            let mut voice = Voice::prepare(&config, 48_000).unwrap();
            let mut legacy = super::super::core::dsp::RtBuiltInVoiceChain::new(48_000);
            for i in 0..4096 {
                let x = (i as f32 * 0.07).sin() * 0.3;
                let expected = legacy.process_sample(x, -x, preset, 0.7);
                assert_eq!(voice.process([x, -x]), [expected.0, expected.1]);
            }
        }
    }
    #[test]
    fn live_modes_definitions_and_client_intents_are_bounded_and_no_profile_fields_can_leak() {
        let mut definitions = definitions();
        definitions.talk.as_mut().unwrap().reverb = Some(reverb::ReverbParams {
            enabled: true,
            ..Default::default()
        });
        assert!(definitions.validate().is_err());
        assert!(serde_json::from_str::<Definitions>(
            r#"{"schemaVersion":1,"version":"1","singing":null,"talk":null,"device":"bad"}"#
        )
        .is_err());
        let mut intents = Intents::default();
        let mut intent = Intent {
            client_id: "ui".into(),
            sequence: 2,
            expected_epoch: "epoch".into(),
        };
        intents.accept(&intent).unwrap();
        intent.sequence = 1;
        assert!(intents.accept(&intent).is_err());
        intent.sequence = 3;
        intents.accept(&intent).unwrap();
        for i in 0..15 {
            intents
                .accept(&Intent {
                    client_id: format!("client-{i}"),
                    ..intent.clone()
                })
                .unwrap();
        }
        assert!(intents
            .accept(&Intent {
                client_id: "overflow".into(),
                ..intent
            })
            .is_err());
    }
    #[test]
    fn live_modes_protection_blocks_pre_start_changes_but_allows_exact_recovery_stop_and_mute() {
        use crate::ipc::Command;
        let start = Command::Start {
            input_source: None,
            host: "ASIO".into(),
            input: Some("input".into()),
            output: Some("output".into()),
            input_id: None,
            output_id: None,
            sample_rate: Some(96_000),
            buffer_size: Some(512),
            initial_controls: None,
            channel_routing: None,
        };
        let bound = StartSpec::from_command(&start).unwrap();
        assert!(guard(true, Some(&bound), &start).is_ok());
        let mut routed = start.clone();
        if let Command::Start {
            channel_routing, ..
        } = &mut routed
        {
            *channel_routing = Some(crate::ipc::ChannelRouting::default());
        }
        assert!(guard(true, Some(&bound), &routed).is_err());
        for command in [
            Command::BeginDeviceScan,
            Command::LoadPlugin {
                path: "x".into(),
                class_id: None,
            },
            Command::UnloadPlugin { id: "x".into() },
            Command::ReorderPlugins { order: vec![] },
            Command::Start {
                input_source: None,
                host: "ASIO".into(),
                input: None,
                output: Some("output".into()),
                input_id: None,
                output_id: None,
                sample_rate: Some(96_000),
                buffer_size: Some(512),
                initial_controls: None,
                channel_routing: None,
            },
        ] {
            assert!(guard(true, Some(&bound), &command).is_err());
        }
        for command in [
            Command::Stop,
            Command::SetGlobalMute { active: true },
            Command::CancelDeviceScan { token: 1 },
        ] {
            assert!(guard(true, Some(&bound), &command).is_ok());
        }
    }

    #[test]
    fn music_preset_settles_immediately_without_rt_voice() {
        let mut controller = Controller::new();
        controller
            .select_preset("MusicWarm".into(), Config::default())
            .unwrap();
        controller.settle_immediately(true);
        let snap = controller.snapshot("e1".into(), true);
        assert_eq!(snap.phase, "settled");
        assert_eq!(snap.preset.as_deref(), Some("MusicWarm"));
        assert!(controller.next(true).is_none());
    }
}

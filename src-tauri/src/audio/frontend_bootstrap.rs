//! 初回画面とwarmupだけが共有する、Host寿命内で一度の自動開始権限。
use super::*;

#[derive(Default)]
pub(super) struct Startup {
    pub(super) frontend_seen: bool,
    pub(super) canceled: bool,
    pub(super) warmup_seen: bool,
    pub(super) automatic_attempted: bool,
    pub(super) warmup_succeeded: bool,
    pub(super) input_gain: Option<f32>,
    pub(super) output_gain: Option<f32>,
    pub(super) session_claimed: bool,
    pub(super) warmup_error: Option<String>,
    pub(super) deferred_config: Option<ActiveAudioConfig>,
}
impl Startup {
    pub(super) fn cancel(&mut self) {
        self.canceled = true;
        self.warmup_error = None;
    }
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GainObservation {
    pub generation: String,
    pub state: crate::audio_engine::auto_gain::Snapshot,
}
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GainIntent {
    pub generation: String,
    pub revision: u64,
    pub gain: f32,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Config {
    #[serde(default)]
    pub input_source: Option<crate::input_source::Config>,
    pub host: String,
    pub input: Option<String>,
    pub output: Option<String>,
    #[serde(default)]
    pub input_id: Option<String>,
    #[serde(default)]
    pub output_id: Option<String>,
    pub buffer_size: Option<u32>,
    pub sample_rate: Option<u32>,
    pub input_channels: Option<[usize; 2]>,
    #[serde(default)]
    pub output_routing: Option<crate::ipc::OutputRouting>,
}
fn input_pair_matches(config: &Config, active: &ActiveAudioConfig, requested: [usize; 2]) -> bool {
    let actual = active.routing.and_then(|routing| routing.input_channels);
    actual == Some(requested)
        || (config.host.eq_ignore_ascii_case("wasapi")
            && active.host.eq_ignore_ascii_case("wasapi")
            && requested == [0, 1]
            && actual == Some([0, 0]))
}
fn merge_deferred_ids(config: &mut Config, deferred: Option<&ActiveAudioConfig>) {
    if let Some(previous) = deferred.filter(|previous| {
        config.host.eq_ignore_ascii_case(&previous.host)
            && config.input_source == previous.input_source
            && config.input == previous.input
            && config.output == previous.output
    }) {
        if config.input_id.is_none() {
            config.input_id = previous.input_id.clone();
        }
        if config.output_id.is_none() {
            config.output_id = previous.output_id.clone();
        }
    }
}
fn output_routing_matches(
    config: &Config,
    active: &ActiveAudioConfig,
    requested: crate::ipc::OutputRouting,
    actual: crate::ipc::OutputRouting,
) -> bool {
    use crate::ipc::OutputRouting;
    actual == requested
        || (config.host.eq_ignore_ascii_case("wasapi")
            && active.host.eq_ignore_ascii_case("wasapi")
            && requested == (OutputRouting::Independent { channels: [0, 1] })
            && actual == (OutputRouting::Independent { channels: [0, 0] }))
}
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Request {
    pub config: Option<Config>,
    pub input_gain: f32,
    pub output_gain: f32,
}
#[derive(Clone, Copy, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Outcome {
    Started,
    Attached,
    Inactive,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Reply {
    pub outcome: Outcome,
    pub initial_page: bool,
    pub error: Option<String>,
}
impl AudioHost {
    pub(crate) fn output_gain_observation(&mut self) -> Result<GainObservation> {
        let generation = self.engine_generation;
        let state = self.auto_gain(crate::audio_engine::auto_gain::Request::Status)?;
        validate_start_generation(generation, self.engine_generation)?;
        Ok(GainObservation {
            generation: generation.to_string(),
            state,
        })
    }
    pub(crate) fn shortcut_gain_intent(&mut self, gain: f32) -> Result<GainIntent> {
        let observed = self.output_gain_observation()?;
        anyhow::ensure!(
            !observed.state.stream_failed && (observed.state.gain - gain).abs() < 0.000001,
            "音量の要求が変更されました"
        );
        Ok(GainIntent {
            generation: observed.generation,
            revision: observed.state.revision,
            gain,
        })
    }
    pub(super) fn prepare_warmup(
        &mut self,
        ensure: impl FnOnce(&mut Self) -> Result<()>,
    ) -> Result<bool> {
        if self.frontend_bootstrap.canceled || self.frontend_bootstrap.warmup_seen {
            return Ok(false);
        }
        self.frontend_bootstrap.warmup_seen = true;
        if let Some(child) = &mut self.child {
            let connected =
                self.reader_active.load(Ordering::Acquire) && matches!(child.try_wait(), Ok(None));
            let state = if connected {
                self.auto_gain(crate::audio_engine::auto_gain::Request::Status)
                    .ok()
            } else {
                None
            };
            if state.as_ref().is_none_or(|state| state.stream_failed) {
                self.frontend_bootstrap.cancel();
                self.frontend_bootstrap.warmup_error =
                    Some("音声接続を確認できません。設定から明示的に再開してください。".into());
                return Err(anyhow!("既存接続は自動再生成しません"));
            }
            if state.is_some_and(|state| state.running) {
                self.frontend_bootstrap.automatic_attempted = true;
                return Ok(false);
            }
        }
        if let Err(error) = ensure(self) {
            self.frontend_bootstrap.cancel();
            self.frontend_bootstrap.warmup_error =
                Some("音声エンジンの準備に失敗しました。設定から明示的に再開してください。".into());
            return Err(error);
        }
        Ok(true)
    }
    pub(crate) fn frontend_bootstrap(&mut self, request: Request) -> Result<Reply> {
        // reload、停止、明示操作後は状態の取得さえこの要求に付随させない。
        if self.frontend_bootstrap.frontend_seen {
            return Ok(Reply {
                outcome: if self.frontend_bootstrap.warmup_error.is_some() {
                    Outcome::Inactive
                } else {
                    Outcome::Attached
                },
                initial_page: false,
                error: self.frontend_bootstrap.warmup_error.clone(),
            });
        }
        if self.frontend_bootstrap.canceled {
            return Ok(Reply {
                outcome: if self.frontend_bootstrap.warmup_error.is_some() {
                    Outcome::Inactive
                } else {
                    Outcome::Attached
                },
                initial_page: false,
                error: self.frontend_bootstrap.warmup_error.clone(),
            });
        }
        self.frontend_bootstrap.frontend_seen = true;
        anyhow::ensure!(
            [request.input_gain, request.output_gain]
                .iter()
                .all(|gain| gain.is_finite() && (0.0..=2.0).contains(gain)),
            "保存音量が不正です"
        );
        if self
            .last_config_path
            .parent()
            .is_some_and(crate::migration::review_required)
        {
            return Ok(Reply {
                outcome: Outcome::Inactive,
                initial_page: true,
                error: None,
            });
        }
        // 遅いbackground warmupも同じフラグを先に消費し、二度目のStartを送らない。
        if let Err(error) = self.warmup_once() {
            return Ok(Reply {
                outcome: Outcome::Inactive,
                initial_page: true,
                error: self
                    .frontend_bootstrap
                    .warmup_error
                    .clone()
                    .or_else(|| Some(error.to_string())),
            });
        }
        let running = if self.child.is_some() {
            match self.auto_gain(crate::audio_engine::auto_gain::Request::Status) {
                Ok(state) if !state.stream_failed => state.running,
                Ok(_) => {
                    return Ok(Reply {
                        outcome: Outcome::Inactive,
                        initial_page: true,
                        error: Some(
                            "音声状態を確認できません。設定から明示的に再開してください。".into(),
                        ),
                    })
                }
                Err(error) => {
                    return Ok(Reply {
                        outcome: Outcome::Inactive,
                        initial_page: true,
                        error: Some(error.to_string()),
                    })
                }
            }
        } else {
            false
        };
        if self.frontend_bootstrap.canceled {
            return Ok(Reply {
                outcome: if self.frontend_bootstrap.warmup_error.is_some() {
                    Outcome::Inactive
                } else {
                    Outcome::Attached
                },
                initial_page: true,
                error: self.frontend_bootstrap.warmup_error.clone(),
            });
        }
        if self.frontend_bootstrap.automatic_attempted && !running {
            return Ok(Reply {
                outcome: Outcome::Inactive,
                initial_page: true,
                error: Some(
                    "自動開始が完了していません。設定から明示的に再開してください。".into(),
                ),
            });
        }
        if running {
            // warmup自身の開始だけが初回pair/gain適用を許可する。既存の任意稼働には触れない。
            if self.frontend_bootstrap.warmup_succeeded {
                if let (Some(config), Some(active)) = (
                    request.config.as_ref(),
                    self.active_config
                        .as_ref()
                        .filter(|config| config.routing.is_some()),
                ) {
                    let current = active.routing.expect("routing checked above");
                    if config.output_routing.is_some_and(|output| {
                        !output_routing_matches(config, active, output, current.output_routing)
                    }) || (config.output_routing.is_some()
                        && config
                            .input_channels
                            .is_some_and(|input| !input_pair_matches(config, active, input)))
                    {
                        return Err(anyhow!("自動開始した入出力と保存設定が異なります。設定を確認して再開してください"));
                    }
                }
                let generation = self.engine_generation;
                let mut commands = Vec::new();
                if self.frontend_bootstrap.input_gain.is_none() {
                    commands.push(IpcCommand::SetInputGain {
                        value: request.input_gain,
                    });
                }
                if self.frontend_bootstrap.output_gain.is_none() {
                    commands.push(IpcCommand::SetOutputGain {
                        value: request.output_gain,
                    });
                }
                if let Some(channels) = request
                    .config
                    .as_ref()
                    .and_then(|config| config.input_channels)
                {
                    if !request
                        .config
                        .as_ref()
                        .zip(self.active_config.as_ref())
                        .is_some_and(|(config, active)| {
                            input_pair_matches(config, active, channels)
                        })
                    {
                        commands.push(IpcCommand::SetInputChannels {
                            left: channels[0],
                            right: channels[1],
                        });
                    }
                }
                for command in commands {
                    validate_start_generation(generation, self.engine_generation)?;
                    self.guard_live_command(&command)?;
                    let input = if let IpcCommand::SetInputGain { value } = &command {
                        Some(*value)
                    } else {
                        None
                    };
                    let output = if let IpcCommand::SetOutputGain { value } = &command {
                        Some(*value)
                    } else {
                        None
                    };
                    match self.execute_running_command(command)? {
                        IpcResponse::Success => {}
                        IpcResponse::Error(error) => return Err(anyhow!(error)),
                        _ => return Err(anyhow!("初回設定の応答が不正です")),
                    }
                    if let Some(value) = input {
                        self.frontend_bootstrap.input_gain = Some(value);
                    }
                    if let Some(value) = output {
                        self.frontend_bootstrap.output_gain = Some(value);
                    }
                }
            }
            return Ok(Reply {
                outcome: Outcome::Attached,
                initial_page: true,
                error: None,
            });
        }
        let Some(mut config) = request.config.filter(|config| !config.host.is_empty()) else {
            return Ok(Reply {
                outcome: Outcome::Inactive,
                initial_page: true,
                error: None,
            });
        };
        if config
            .input_source
            .as_ref()
            .is_some_and(|s| *s != crate::input_source::Config::default())
        {
            return Ok(Reply {
                outcome: Outcome::Inactive,
                initial_page: true,
                error: Some("音声設定で入力を確認してから開始してください。".into()),
            });
        }
        merge_deferred_ids(
            &mut config,
            self.frontend_bootstrap.deferred_config.as_ref(),
        );
        self.frontend_bootstrap.automatic_attempted = true;
        // warmupがconfig無しでchildだけを準備した場合の、一度だけのfallback。
        if self.child.is_none() {
            self.ensure_engine_running()?;
        }
        let generation = self.engine_generation;
        let input_gain = self
            .frontend_bootstrap
            .input_gain
            .unwrap_or(request.input_gain);
        let output_gain = self
            .frontend_bootstrap
            .output_gain
            .unwrap_or(request.output_gain);
        let routing = crate::ipc::ChannelRouting {
            input_channels: config.input_channels,
            output_routing: config.output_routing.unwrap_or_default(),
        };
        self.start_internal_guarded_with_ids(
            Some(config.host),
            config.input,
            config.output,
            config.buffer_size,
            config.sample_rate,
            Some(crate::ipc::StartControls {
                input_gain,
                output_gain,
                input_channels: config.input_channels.unwrap_or([0, 1]),
                output_routing: config.output_routing.unwrap_or_default(),
                muted: self.is_global_muted,
                bypassed: false,
            }),
            Some(generation),
            config.input_id,
            config.output_id,
            Some(routing),
        )?;
        self.frontend_bootstrap.input_gain = Some(input_gain);
        self.frontend_bootstrap.output_gain = Some(output_gain);
        Ok(Reply {
            outcome: Outcome::Started,
            initial_page: true,
            error: None,
        })
    }
}

impl AudioHost {
    /// 開始に成功した設定を、次回起動の自動開始が読む保存設定へ書く。`start_without_saving` の中の開始では書かない。
    pub(super) fn persist_started_config(&mut self, config: &ActiveAudioConfig) {
        // どの開始も、前の確認の音声を本番にする資格を失わせる。確認の音声の番号は、開始のあとで改めて記録する。
        self.checked_generation = None;
        if self.unsaved_start {
            return;
        }
        if let Err(error) = persist_audio_config(&self.last_config_path, config) {
            log::warn!("Failed to save last audio config: {}", error);
        }
    }

    /// セットアップの確認のための開始を包む。`unsaved` が true のとき、開始に成功しても保存設定を書き換えない。
    /// 保存せずに終了しても、確認のための入力元・機器が次回の起動に残らない。
    /// 保存設定を書かずに始めた音声の番号を、確認の音声として覚える。保存の要求は、この番号と一致するときだけ通る。
    pub(crate) fn start_without_saving(
        &mut self,
        unsaved: bool,
        start: impl FnOnce(&mut Self) -> Result<AudioConfig>,
    ) -> Result<AudioConfig> {
        self.checked_generation = None;
        self.unsaved_start = unsaved;
        let started = start(self);
        self.unsaved_start = false;
        if let (true, Ok(config)) = (unsaved, &started) {
            self.checked_generation = config.stream_generation.clone();
        }
        started
    }

    /// 確認のために動かした音声を、そのまま本番の保存設定にする。音声は止めず、開き直さない。
    /// `generation` は呼び出し側が確認した音声の番号。今動いている確認の音声がその番号でなければ書かない。
    pub(crate) fn save_running_config(&self, generation: &str) -> Result<()> {
        anyhow::ensure!(
            self.child.is_some(),
            "音声が動いていないため、設定を保存できません"
        );
        self.ensure_checked_audio(generation)?;
        self.save_active_config()
    }

    fn ensure_checked_audio(&self, generation: &str) -> Result<()> {
        anyhow::ensure!(
            self.checked_generation.as_deref() == Some(generation)
                && generation.starts_with(&format!("{}:", self.engine_generation)),
            "確認した音声ではないため、設定を保存できません。もう一度確かめてください"
        );
        Ok(())
    }

    fn save_active_config(&self) -> Result<()> {
        let config = self
            .active_config
            .as_ref()
            .ok_or_else(|| anyhow!("動いている音声の設定がありません"))?;
        persist_audio_config(&self.last_config_path, config)
    }
}

#[cfg(test)]
mod unsaved_start_tests {
    use super::*;

    /// 試験が作る一時のディレクトリ。終わったら消す。
    struct TempDir(std::path::PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "auralyn-unsaved-start-{name}-{}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn config(input: &str) -> ActiveAudioConfig {
        ActiveAudioConfig {
            host: "WASAPI".into(),
            input: Some(input.into()),
            ..Default::default()
        }
    }

    fn started(generation: &str) -> AudioConfig {
        AudioConfig {
            sample_rate: 48000,
            buffer_size: 512,
            channels: 2,
            routing: None,
            stream_generation: Some(generation.into()),
        }
    }

    fn saved_input(host: &AudioHost) -> Option<String> {
        let bytes = std::fs::read(&host.last_config_path).ok()?;
        serde_json::from_slice::<ActiveAudioConfig>(&bytes)
            .ok()?
            .input
    }

    #[test]
    fn an_unsaved_start_leaves_the_saved_config_alone_and_resets_the_flag() {
        let dir = TempDir::new("unsaved");
        let mut host = AudioHost::new(dir.0.clone());
        host.persist_started_config(&config("saved-microphone"));
        let before = std::fs::read(&host.last_config_path).unwrap();
        host.start_without_saving(true, |engine| {
            assert!(engine.unsaved_start);
            engine.persist_started_config(&config("cable-output"));
            Ok(started("1:2"))
        })
        .unwrap();
        assert_eq!(std::fs::read(&host.last_config_path).unwrap(), before);
        assert!(!host.unsaved_start);
    }

    #[test]
    fn a_failed_unsaved_start_also_resets_the_flag() {
        let dir = TempDir::new("failed");
        let mut host = AudioHost::new(dir.0.clone());
        let result = host.start_without_saving(true, |_| Err(anyhow!("起動失敗")));
        assert!(result.is_err());
        assert!(!host.unsaved_start);
        host.persist_started_config(&config("saved-microphone"));
        assert_eq!(saved_input(&host).as_deref(), Some("saved-microphone"));
    }

    #[test]
    fn a_normal_start_saves_the_started_config() {
        let dir = TempDir::new("normal");
        let mut host = AudioHost::new(dir.0.clone());
        host.start_without_saving(false, |engine| {
            engine.persist_started_config(&config("cable-output"));
            Ok(started("1:2"))
        })
        .unwrap();
        assert_eq!(saved_input(&host).as_deref(), Some("cable-output"));
    }

    #[test]
    fn saving_the_running_audio_writes_its_config_without_a_new_start() {
        let dir = TempDir::new("adopt");
        let mut host = AudioHost::new(dir.0.clone());
        host.persist_started_config(&config("saved-microphone"));
        host.active_config = Some(config("cable-output"));
        host.save_active_config().unwrap();
        assert_eq!(saved_input(&host).as_deref(), Some("cable-output"));
    }

    fn checked(host: &mut AudioHost, generation: &str) {
        host.start_without_saving(true, |engine| {
            engine.persist_started_config(&config("cable-output"));
            Ok(started(generation))
        })
        .unwrap();
    }

    #[test]
    fn only_the_checked_audio_may_be_saved() {
        let dir = TempDir::new("generation");
        let mut host = AudioHost::new(dir.0.clone());
        host.engine_generation = 1;
        checked(&mut host, "1:2");
        assert!(host.ensure_checked_audio("1:2").is_ok());
        // 同じ設定で別の経路から始まった、別の番号の音声は通さない。
        assert!(host.ensure_checked_audio("1:3").is_err());
        assert!(host.ensure_checked_audio("2:2").is_err());
        assert!(host.ensure_checked_audio("").is_err());
    }

    #[test]
    fn a_later_start_a_stop_or_a_new_child_ends_the_checked_audio() {
        let dir = TempDir::new("ended");
        let mut host = AudioHost::new(dir.0.clone());
        host.engine_generation = 1;
        checked(&mut host, "1:2");
        host.persist_started_config(&config("other"));
        assert!(host.ensure_checked_audio("1:2").is_err());
        checked(&mut host, "1:2");
        host.checked_generation = None;
        assert!(host.ensure_checked_audio("1:2").is_err());
        checked(&mut host, "1:2");
        host.engine_generation = 2;
        assert!(host.ensure_checked_audio("1:2").is_err());
        host.engine_generation = 1;
        host.start_without_saving(false, |engine| {
            engine.persist_started_config(&config("normal"));
            Ok(started("1:3"))
        })
        .unwrap();
        assert!(host.ensure_checked_audio("1:3").is_err());
    }

    #[test]
    fn an_unsaved_restore_leaves_the_saved_file_byte_for_byte() {
        let dir = TempDir::new("restore");
        let mut host = AudioHost::new(dir.0.clone());
        host.persist_started_config(&config("saved-microphone"));
        let before = std::fs::read(&host.last_config_path).unwrap();
        // 元の音声を開き直す開始も、保存設定を書かない。元の音声の設定は、保存された設定と同じとは限らない。
        host.start_without_saving(true, |engine| {
            engine.persist_started_config(&ActiveAudioConfig {
                host: "WASAPI".into(),
                input: Some("running-microphone".into()),
                sample_rate: Some(44100),
                ..Default::default()
            });
            Ok(started("1:4"))
        })
        .unwrap();
        assert_eq!(std::fs::read(&host.last_config_path).unwrap(), before);
    }

    #[test]
    fn saving_requires_running_audio_and_leaves_the_saved_config_when_it_is_missing() {
        let dir = TempDir::new("missing");
        let mut host = AudioHost::new(dir.0.clone());
        host.persist_started_config(&config("saved-microphone"));
        host.active_config = Some(config("cable-output"));
        host.checked_generation = Some("1:2".into());
        assert!(host.save_running_config("1:2").is_err());
        assert_eq!(saved_input(&host).as_deref(), Some("saved-microphone"));
        host.active_config = None;
        assert!(host.save_active_config().is_err());
        assert_eq!(saved_input(&host).as_deref(), Some("saved-microphone"));
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    pub(super) fn request() -> Request {
        Request {
            config: Some(Config {
                input_source: None,
                host: "ASIO".into(),
                input: None,
                output: None,
                input_id: None,
                output_id: None,
                sample_rate: Some(96000),
                buffer_size: Some(512),
                input_channels: Some([6, 7]),
                output_routing: None,
            }),
            input_gain: 0.3,
            output_gain: 0.2,
        }
    }
    #[cfg(windows)]
    pub(super) fn status(running: bool, failed: bool, gain: f32) -> IpcResponse {
        IpcResponse::AutoGain(crate::audio_engine::auto_gain::Snapshot {
            revision: 3,
            gain,
            confirmed_gain: gain,
            settled: true,
            running,
            stream_failed: failed,
            id: 0,
            phase: "idle".into(),
            progress: 0.,
            proposal: None,
            playing: false,
            error: None,
            devices: Vec::new(),
            history_id: None,
            history_epoch: None,
            history_reason: Some(crate::audio_engine::history::Reason::NotCreated),
            undo_available: false,
            redo_available: false,
        })
    }
    #[test]
    fn frontend_bootstrap_stop_without_child_and_warmup_prepare_failure_never_retry_spawn() {
        let mut stopped = AudioHost::new(std::env::temp_dir());
        stopped.stop().unwrap();
        let response = stopped.frontend_bootstrap(request()).unwrap();
        assert!(!response.initial_page);
        stopped.warmup().unwrap();
        assert!(stopped.child.is_none());
        let mut failed = AudioHost::new(std::env::temp_dir());
        let mut attempts = 0;
        assert!(failed
            .prepare_warmup(|_| {
                attempts += 1;
                Err(anyhow!("fixture spawn/job/pipe failure"))
            })
            .is_err());
        assert!(failed.frontend_bootstrap.canceled);
        let response = failed.frontend_bootstrap(request()).unwrap();
        assert_eq!(response.outcome, Outcome::Inactive);
        assert!(response.error.is_some());
        failed.warmup().unwrap();
        assert!(failed.child.is_none());
        assert_eq!(attempts, 1);
    }
    #[cfg(windows)]
    #[test]
    fn frontend_bootstrap_cold_fallback_once_carries_saved_pair_and_prior_session_gains_then_late_warmup_is_noop(
    ) {
        use super::super::session_rack::tests::with_host;
        with_host(
            |command| match command {
                IpcCommand::AutoGain { .. } => status(false, false, 0.4),
                IpcCommand::StartIdentityCapability => {
                    IpcResponse::StartIdentityCapability { version: 2 }
                }
                IpcCommand::Start {
                    initial_controls: Some(controls),
                    channel_routing: Some(routing),
                    ..
                } => {
                    assert_eq!(controls.input_channels, [6, 7]);
                    assert_eq!(controls.input_gain, 0.6);
                    assert_eq!(controls.output_gain, 0.4);
                    assert_eq!(routing.input_channels, Some([6, 7]));
                    assert_eq!(
                        routing.output_routing,
                        crate::ipc::OutputRouting::Independent { channels: [0, 1] }
                    );
                    IpcResponse::Started {
                        sample_rate: 96000,
                        buffer_size: 512,
                        routing: Some(routing),
                        input_id: None,
                        output_id: None,
                        stream_generation: Some(1),
                    }
                }
                _ => panic!("unexpected IPC"),
            },
            |host, calls| {
                host.frontend_bootstrap.warmup_seen = true; // native config無しでchildだけ準備済み。
                host.frontend_bootstrap.input_gain = Some(0.6);
                host.frontend_bootstrap.output_gain = Some(0.4);
                host.last_config_path = std::env::temp_dir().join(format!(
                    "bootstrap-{}-{}.json",
                    std::process::id(),
                    crate::audio_engine::restoration::unix_ms()
                ));
                let mut first_request = request();
                first_request.config.as_mut().unwrap().output_routing =
                    Some(crate::ipc::OutputRouting::Independent { channels: [0, 1] });
                let response = host.frontend_bootstrap(first_request).unwrap();
                assert_eq!(response.outcome, Outcome::Started);
                assert!(response.initial_page);
                let count = calls.lock().unwrap().len();
                assert!(!host.frontend_bootstrap(request()).unwrap().initial_page);
                host.warmup().unwrap();
                assert_eq!(calls.lock().unwrap().len(), count);
                assert_eq!(
                    calls
                        .lock()
                        .unwrap()
                        .iter()
                        .filter(|c| matches!(c, IpcCommand::Start { .. }))
                        .count(),
                    1
                );
                let _ = std::fs::remove_file(&host.last_config_path);
            },
        );
    }
    #[cfg(windows)]
    #[test]
    fn legacy_warmup_waits_for_saved_pair_and_gains_before_first_start() {
        use super::super::session_rack::tests::with_host;
        with_host(
            |command| match command {
                IpcCommand::AutoGain { .. } => status(false, false, 1.0),
                IpcCommand::StartIdentityCapability => {
                    IpcResponse::StartIdentityCapability { version: 2 }
                }
                IpcCommand::Start {
                    initial_controls: Some(controls),
                    channel_routing: Some(routing),
                    input_id,
                    output_id,
                    ..
                } => {
                    assert_eq!(controls.input_channels, [2, 3]);
                    assert_eq!((controls.input_gain, controls.output_gain), (0.3, 0.2));
                    assert_eq!(routing.input_channels, Some([2, 3]));
                    assert_eq!(input_id.as_deref(), Some("saved-input-id"));
                    assert_eq!(output_id.as_deref(), Some("saved-output-id"));
                    IpcResponse::Started {
                        sample_rate: 96000,
                        buffer_size: 512,
                        routing: Some(routing),
                        input_id,
                        output_id,
                        stream_generation: Some(1),
                    }
                }
                _ => panic!("旧設定は先に再生やチャンネル変更をしない"),
            },
            |host, calls| {
                host.last_config_path = std::env::temp_dir().join(format!(
                    "legacy-warmup-{}-{}.json",
                    std::process::id(),
                    crate::audio_engine::restoration::unix_ms()
                ));
                std::fs::write(&host.last_config_path, r#"{"host":"ASIO","input":null,"output":null,"input_id":"saved-input-id","output_id":"saved-output-id","buffer_size":512,"sample_rate":96000}"#).unwrap();
                host.warmup().unwrap();
                assert!(!host.frontend_bootstrap.automatic_attempted);
                assert!(calls
                    .lock()
                    .unwrap()
                    .iter()
                    .all(|cmd| !matches!(cmd, IpcCommand::Start { .. })));
                let mut request = request();
                let config = request.config.as_mut().unwrap();
                config.input_channels = Some([2, 3]);
                assert_eq!(
                    host.frontend_bootstrap(request).unwrap().outcome,
                    Outcome::Started
                );
                let observed = calls.lock().unwrap();
                assert_eq!(
                    observed
                        .iter()
                        .filter(|cmd| matches!(cmd, IpcCommand::Start { .. }))
                        .count(),
                    1
                );
                assert!(!observed
                    .iter()
                    .any(|cmd| matches!(cmd, IpcCommand::SetInputChannels { .. })));
                let _ = std::fs::remove_file(&host.last_config_path);
            },
        );
    }
    #[test]
    fn deferred_ids_only_fill_missing_ids_for_matching_devices() {
        let previous = ActiveAudioConfig {
            host: "ASIO".into(),
            input: Some("mic".into()),
            output: Some("speakers".into()),
            input_id: Some("old-input".into()),
            output_id: Some("old-output".into()),
            ..Default::default()
        };
        let mut config = request().config.unwrap();
        config.input = previous.input.clone();
        config.output = previous.output.clone();
        config.input_id = Some("new-input".into());
        merge_deferred_ids(&mut config, Some(&previous));
        assert_eq!(config.input_id.as_deref(), Some("new-input"));
        assert_eq!(config.output_id.as_deref(), Some("old-output"));
        config.input = Some("different mic".into());
        config.input_id = None;
        config.output_id = None;
        merge_deferred_ids(&mut config, Some(&previous));
        assert!(config.input_id.is_none() && config.output_id.is_none());
        config.input = previous.input.clone();
        config.host = "WASAPI".into();
        merge_deferred_ids(&mut config, Some(&previous));
        assert!(config.input_id.is_none() && config.output_id.is_none());
    }
    #[test]
    fn bootstrap_config_accepts_old_data_and_explicit_camel_case_ids() {
        let old = serde_json::json!({"host":"ASIO","input":null,"output":null,"bufferSize":512,"sampleRate":48000,"inputChannels":[2,3]});
        let mut config: Config = serde_json::from_value(old.clone()).unwrap();
        assert!(config.input_id.is_none() && config.output_id.is_none());
        let mut newer = old;
        newer["inputId"] = serde_json::json!("input-id");
        newer["outputId"] = serde_json::json!("output-id");
        config = serde_json::from_value(newer).unwrap();
        assert_eq!(config.input_id.as_deref(), Some("input-id"));
        assert_eq!(config.output_id.as_deref(), Some("output-id"));
    }
    #[cfg(windows)]
    #[test]
    fn wasapi_mono_warmup_accepts_logical_stereo_without_late_input_change() {
        use super::super::session_rack::tests::with_host;
        with_host(
            |command| match command {
                IpcCommand::AutoGain { .. } => status(true, false, 0.4),
                _ => panic!("一致した接続は変更しない"),
            },
            |host, calls| {
                host.frontend_bootstrap.warmup_succeeded = true;
                host.frontend_bootstrap.automatic_attempted = true;
                host.frontend_bootstrap.input_gain = Some(0.3);
                host.frontend_bootstrap.output_gain = Some(0.4);
                host.active_config = Some(ActiveAudioConfig {
                    host: "WASAPI".into(),
                    routing: Some(crate::ipc::ChannelRouting {
                        input_channels: Some([0, 0]),
                        output_routing: crate::ipc::OutputRouting::Independent { channels: [0, 0] },
                    }),
                    ..Default::default()
                });
                let mut request = request();
                let config = request.config.as_mut().unwrap();
                config.host = "WASAPI".into();
                config.input_channels = Some([0, 1]);
                config.output_routing =
                    Some(crate::ipc::OutputRouting::Independent { channels: [0, 1] });
                assert_eq!(
                    host.frontend_bootstrap(request).unwrap().outcome,
                    Outcome::Attached
                );
                assert!(!calls
                    .lock()
                    .unwrap()
                    .iter()
                    .any(|cmd| matches!(cmd, IpcCommand::SetInputChannels { .. })));
            },
        );
    }
    #[cfg(windows)]
    #[test]
    fn frontend_bootstrap_does_not_silently_replace_running_warmup_routing() {
        use super::super::session_rack::tests::with_host;
        with_host(
            |command| match command {
                IpcCommand::AutoGain { .. } => status(true, false, 0.4),
                _ => panic!("接続不一致時は操作しない"),
            },
            |host, _| {
                host.frontend_bootstrap.warmup_succeeded = true;
                host.frontend_bootstrap.automatic_attempted = true;
                host.active_config = Some(ActiveAudioConfig {
                    routing: Some(crate::ipc::ChannelRouting {
                        input_channels: Some([2, 3]),
                        output_routing: crate::ipc::OutputRouting::Insert,
                    }),
                    ..Default::default()
                });
                let mut request = request();
                request.config.as_mut().unwrap().output_routing =
                    Some(crate::ipc::OutputRouting::Independent { channels: [0, 1] });
                assert!(host.frontend_bootstrap(request).is_err());
            },
        );
    }
    #[cfg(windows)]
    #[test]
    fn frontend_bootstrap_warmup_running_pair_survives_initialize_ack_and_never_reapplies_prior_gains(
    ) {
        use super::super::session_rack::tests::with_host;
        with_host(
            |command| match command {
                IpcCommand::AutoGain { .. } => status(true, false, 0.4),
                IpcCommand::SetInputChannels { left, right } => {
                    assert_eq!([left, right], [6, 7]);
                    IpcResponse::Success
                }
                _ => panic!("gain再適用・Startは禁止"),
            },
            |host, calls| {
                host.frontend_bootstrap.warmup_seen = true;
                host.frontend_bootstrap.warmup_succeeded = true;
                host.frontend_bootstrap.automatic_attempted = true;
                host.frontend_bootstrap.input_gain = Some(0.6); // session Begin ACK先行。
                host.auto_gain(crate::audio_engine::auto_gain::Request::Initialize { value: 0.4 })
                    .unwrap();
                assert!(!host.frontend_bootstrap.canceled);
                assert_eq!(
                    host.frontend_bootstrap(request()).unwrap().outcome,
                    Outcome::Attached
                );
                assert_eq!(
                    calls
                        .lock()
                        .unwrap()
                        .iter()
                        .filter(|c| matches!(c, IpcCommand::SetInputChannels { .. }))
                        .count(),
                    1
                );
            },
        );
    }
    #[cfg(windows)]
    #[test]
    fn frontend_bootstrap_explicit_controls_or_stop_win_before_queued_initialization() {
        use super::super::session_rack::tests::with_host;
        for action in ["stop", "input", "output", "pair", "profile"] {
            with_host(
                |command| {
                    if matches!(command, IpcCommand::AutoGain { .. }) {
                        status(false, false, 0.8)
                    } else {
                        IpcResponse::Success
                    }
                },
                |host, calls| {
                    host.frontend_bootstrap.warmup_seen = true;
                    match action {
                        "stop" => host.stop().unwrap(),
                        "input" => host.set_input_gain(0.7).unwrap(),
                        "output" => host.set_output_gain(0.8).unwrap(),
                        "pair" => {
                            host.execute_command(IpcCommand::SetInputChannels {
                                left: 4,
                                right: 5,
                            })
                            .unwrap();
                        }
                        _ => {
                            host.begin_live_changes().unwrap();
                        }
                    }
                    let count = calls.lock().unwrap().len();
                    let response = host.frontend_bootstrap(request()).unwrap();
                    assert!(!response.initial_page);
                    assert_eq!(calls.lock().unwrap().len(), count);
                    host.warmup().unwrap();
                    assert_eq!(calls.lock().unwrap().len(), count);
                },
            );
        }
    }
    #[cfg(windows)]
    #[test]
    fn frontend_bootstrap_running_stopped_failed_and_absent_reloads_are_attach_only_and_failed_warmup_is_not_retried(
    ) {
        use super::super::session_rack::tests::with_host;
        for (running, failed) in [(true, false), (false, false), (false, true)] {
            with_host(
                move |_| status(running, failed, 0.2),
                |host, calls| {
                    host.frontend_bootstrap.frontend_seen = true;
                    assert!(!host.frontend_bootstrap(request()).unwrap().initial_page);
                    assert!(calls.lock().unwrap().is_empty());
                },
            );
        }
        let mut absent = AudioHost::new(std::env::temp_dir());
        absent.frontend_bootstrap.frontend_seen = true;
        assert!(!absent.frontend_bootstrap(request()).unwrap().initial_page);
        assert!(absent.child.is_none());
        with_host(
            |_| status(false, false, 1.),
            |host, calls| {
                host.frontend_bootstrap.warmup_seen = true;
                host.frontend_bootstrap.automatic_attempted = true;
                assert_eq!(
                    host.frontend_bootstrap(request()).unwrap().outcome,
                    Outcome::Inactive
                );
                assert!(calls
                    .lock()
                    .unwrap()
                    .iter()
                    .all(|c| matches!(c, IpcCommand::AutoGain { .. })));
            },
        );
    }
    #[cfg(windows)]
    #[test]
    fn frontend_bootstrap_stop_claims_auto_session_but_explicit_restore_can_begin_on_same_existing_engine(
    ) {
        use super::super::session_rack::tests::with_host;
        use crate::ipc::{SessionRackReply as RackReply, SessionRackRequest as RackRequest};
        with_host(
            |command| match command {
                IpcCommand::GetPluginRack => IpcResponse::PluginRack {
                    plugins: vec![],
                    restore_eligible: true,
                    revision: 0,
                    running: false,
                },
                _ => IpcResponse::Success,
            },
            |host, _| {
                host.stop().unwrap();
                assert!(matches!(
                    host.session_rack(RackRequest::Snapshot).unwrap(),
                    RackReply::Snapshot {
                        restore_eligible: false,
                        ..
                    }
                ));
                let begin = |explicit| RackRequest::Begin {
                    generation: "0".into(),
                    revision: "0".into(),
                    ids: vec![],
                    input_gain: 0.3,
                    output_gain: 0.2,
                    explicit,
                };
                assert!(matches!(
                    host.session_rack(begin(false)).unwrap(),
                    RackReply::Conflict
                ));
                assert!(matches!(
                    host.session_rack(begin(true)).unwrap(),
                    RackReply::Ready { .. }
                ));
            },
        );
    }
}

#[cfg(all(test, windows))]
mod warmup_failure_tests {
    use super::super::session_rack::tests::with_host;
    use super::tests::{request, status};
    use super::*;
    #[test]
    fn frontend_bootstrap_actual_warmup_start_failure_returns_manual_error_and_never_falls_back() {
        with_host(
            |command| match command {
                IpcCommand::Start { .. } => IpcResponse::Error("fixture start failure".into()),
                IpcCommand::StartIdentityCapability => {
                    IpcResponse::StartIdentityCapability { version: 2 }
                }
                IpcCommand::SetGlobalMute { .. } => IpcResponse::Success,
                IpcCommand::AutoGain { .. } => status(false, false, 1.),
                _ => panic!("unexpected IPC"),
            },
            |host, calls| {
                host.last_config_path = std::env::temp_dir().join(format!(
                    "warmup-failure-{}-{}.json",
                    std::process::id(),
                    crate::audio_engine::restoration::unix_ms()
                ));
                std::fs::write(&host.last_config_path, r#"{"host":"ASIO","input":null,"output":null,"buffer_size":512,"sample_rate":96000,"routing":{"inputChannels":[0,1],"outputRouting":{"mode":"legacy"}}}"#).unwrap();
                let reply = host.frontend_bootstrap(request()).unwrap();
                assert_eq!(reply.outcome, Outcome::Inactive);
                assert!(reply.error.is_some());
                assert_eq!(
                    host.frontend_bootstrap(request()).unwrap().outcome,
                    Outcome::Inactive
                );
                host.warmup().unwrap();
                assert_eq!(
                    calls
                        .lock()
                        .unwrap()
                        .iter()
                        .filter(|command| matches!(command, IpcCommand::Start { .. }))
                        .count(),
                    1
                );
                let _ = std::fs::remove_file(&host.last_config_path);
            },
        );
    }
}

#[cfg(all(test, windows))]
mod connection_tests {
    use super::super::session_rack::tests::with_host;
    use super::tests::{request, status};
    use super::*;
    #[test]
    fn frontend_bootstrap_existing_failed_or_closed_connection_does_not_reenter_ensure() {
        for closed in [false, true] {
            with_host(
                |_| status(false, true, 1.),
                |host, _| {
                    if closed {
                        host.reader_active.store(false, Ordering::Release);
                    }
                    let mut attempts = 0;
                    assert!(host
                        .prepare_warmup(|_| {
                            attempts += 1;
                            Ok(())
                        })
                        .is_err());
                    assert_eq!(attempts, 0);
                    assert_eq!(
                        host.frontend_bootstrap(request()).unwrap().outcome,
                        Outcome::Inactive
                    );
                    assert!(host.child.is_some());
                },
            );
        }
    }
    #[test]
    fn frontend_bootstrap_gain_observation_is_existing_only_and_carries_current_generation_and_ack_revision(
    ) {
        let mut cold = AudioHost::new(std::env::temp_dir());
        assert!(cold.output_gain_observation().is_err());
        assert!(cold.child.is_none());
        with_host(
            |_| status(true, false, 0.6),
            |host, calls| {
                host.conditions.lifecycle(true);
                let witness = host.conditions.snapshot().unwrap();
                let intent = host.shortcut_gain_intent(0.6).unwrap();
                assert_eq!(intent.generation, "0");
                assert_eq!(intent.revision, 3);
                let observed = host.output_gain_observation().unwrap();
                assert_eq!(observed.generation, intent.generation);
                assert_eq!(observed.state.revision, intent.revision);
                assert!(witness.validate().is_ok());
                assert!(calls.lock().unwrap().iter().all(|command| matches!(
                    command,
                    IpcCommand::AutoGain {
                        request: crate::audio_engine::auto_gain::Request::Status
                    }
                )));
            },
        );
    }
}

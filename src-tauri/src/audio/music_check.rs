//! 音楽鑑賞のセットアップの「確認のセッション」。
//! 確認の音声を始める・本番にする・取り消す、の判定と実行を、それぞれ `AudioHost` の1回の操作（呼び出し側のロックの中）で行う。
//! 命令と命令のあいだに別の音声が入り込んでも、止める・戻す・保存するのは、番号が一致する確認の音声だけにする。
use super::*;
use crate::audio_engine::auto_gain::Request as GainRequest;
use crate::input_source::{Config, Purpose, Start};

/// 確認を始める前に動いていた音声。取り消すときに、元の設定・元の入力元で開き直す。
struct Original {
    config: ActiveAudioConfig,
    source: Option<Start>,
}

/// 確認のセッション。開始のときに記録し、取り消しの復元の対象と、本番にするときの照合に使う。最後に選んだ使い道には依存しない。
pub(crate) struct Session {
    /// 元の音声が動いていたときだけ。動いていなければ、取り消しでは音声を開かない。
    original: Option<Original>,
    /// 開始前の `active_config` と入力元。元が停止中のとき、取り消しでこの値へ戻す。
    previous_active: Option<ActiveAudioConfig>,
    previous_source: Option<Start>,
    /// 確認の音声の番号と、開始したときの設定。
    generation: Option<String>,
    config: Option<ActiveAudioConfig>,
}

/// 確認を始める操作に渡す接続。入力元は音楽の機器入力に固定する。
pub(crate) struct CheckStart {
    pub host: Option<String>,
    pub input: Option<String>,
    pub output: Option<String>,
    pub buffer_size: Option<u32>,
    pub sample_rate: Option<u32>,
    pub input_id: Option<String>,
    pub output_id: Option<String>,
    pub channel_routing: Option<crate::ipc::ChannelRouting>,
}

#[derive(Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub(crate) enum BeginOutcome {
    /// 別の音声が動いている。利用者が止めてよいと操作するまで、何も変えていない。
    NeedsConsent,
    Started {
        config: AudioConfig,
    },
}

#[derive(Serialize, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CancelOutcome {
    /// 確認のセッションが無い。
    NothingToRestore,
    Restored,
    /// 別の音声が動いているので、止めず、上書きもせず、戻さなかった。
    KeptOther,
}

#[derive(Debug, PartialEq)]
enum BeginPlan {
    AskConsent,
    Proceed { stop: bool },
}

/// 動いているのが確認の音声なら、同意なしで止めて始め直せる。別の音声は、利用者が止めてよいと操作したときだけ止める。
fn plan_begin(running: bool, own: bool, stop_running: bool) -> BeginPlan {
    if running && !own && !stop_running {
        BeginPlan::AskConsent
    } else {
        BeginPlan::Proceed { stop: running }
    }
}

#[derive(Debug, PartialEq)]
enum CancelPlan {
    StopOwnThenRestore,
    Restore,
    KeepOther,
}

fn plan_cancel(own: bool, any: bool) -> CancelPlan {
    if own {
        CancelPlan::StopOwnThenRestore
    } else if any {
        CancelPlan::KeepOther
    } else {
        CancelPlan::Restore
    }
}

const NOT_CHECKED: &str =
    "確認した音声ではないため、設定を保存できません。もう一度確かめてください";

impl AudioHost {
    /// 開始に成功した設定を、次回起動の自動開始が読む保存設定へ書く。`start_without_saving` の中の開始では書かない。
    pub(super) fn persist_started_config(&self, config: &ActiveAudioConfig) {
        if self.unsaved_start {
            return;
        }
        if let Err(error) = persist_audio_config(&self.last_config_path, config) {
            log::warn!("Failed to save last audio config: {}", error);
        }
    }

    /// 開始を包む。`unsaved` が true のとき、開始に成功しても保存設定を書き換えない。
    pub(crate) fn start_without_saving<T>(
        &mut self,
        unsaved: bool,
        start: impl FnOnce(&mut Self) -> Result<T>,
    ) -> Result<T> {
        self.unsaved_start = unsaved;
        let started = start(self);
        self.unsaved_start = false;
        started
    }

    fn save_active_config(&self) -> Result<()> {
        let config = self
            .active_config
            .as_ref()
            .ok_or_else(|| anyhow!("動いている音声の設定がありません"))?;
        persist_audio_config(&self.last_config_path, config)
    }

    /// 音声のストリームが動いていて、失敗していないか。子プロセスが無いときは、状態を取得せず false。
    fn audio_running(&mut self) -> bool {
        if self.child.is_none() || !self.reader_active.load(Ordering::Acquire) {
            return false;
        }
        self.auto_gain(GainRequest::Status)
            .map(|state| state.running && !state.stream_failed)
            .unwrap_or(false)
    }

    /// 今動いているのが、`generation` の確認の音声か。番号・子プロセスの世代・ストリームの稼働をすべて確かめる。
    fn is_checked_audio_running(&mut self, generation: Option<&str>) -> bool {
        let Some(generation) = generation else {
            return false;
        };
        self.started_generation.as_deref() == Some(generation)
            && generation.starts_with(&format!("{}:", self.engine_generation))
            && self.audio_running()
    }

    /// 確認の音声を、保存設定を書かずに始める。別の音声が動いていて `stop_running` が false なら、何も変えずに同意を求める。
    /// 元の状態は、セッションを作るときに一度だけ記録する。「もう一度確かめる」は、同じセッションの元の状態を引き継ぐ。
    pub(crate) fn begin_music_check(
        &mut self,
        request: CheckStart,
        stop_running: bool,
    ) -> Result<BeginOutcome> {
        let running = self.audio_running();
        let own = running
            && self.is_checked_audio_running(
                self.music_check
                    .as_ref()
                    .and_then(|session| session.generation.clone())
                    .as_deref(),
            );
        let BeginPlan::Proceed { stop } = plan_begin(running, own, stop_running) else {
            return Ok(BeginOutcome::NeedsConsent);
        };
        let created = self.music_check.is_none();
        if created {
            let original = if running {
                Some(Original {
                    config: self.active_config.clone().ok_or_else(|| {
                        anyhow!("動いている音声の設定を取得できないため、止めずに中断します")
                    })?,
                    source: self.process_inputs.selected.clone(),
                })
            } else {
                None
            };
            self.music_check = Some(Session {
                original,
                previous_active: self.active_config.clone(),
                previous_source: self.process_inputs.selected.clone(),
                generation: None,
                config: None,
            });
        }
        if stop {
            if let Err(error) = self.stop() {
                if created {
                    self.music_check = None;
                }
                return Err(error);
            }
        }
        if let Some(session) = self.music_check.as_mut() {
            session.generation = None;
            session.config = None;
        }
        let source = Start {
            source: Config::Device {
                purpose: Purpose::Music,
            },
            target: None,
        };
        let started = self.start_without_saving(true, |engine| {
            engine.start_with_input_source(
                request.host,
                request.input,
                request.output,
                request.buffer_size,
                request.sample_rate,
                request.input_id,
                request.output_id,
                request.channel_routing,
                Some(source),
            )
        })?;
        let active = self.active_config.clone();
        if let Some(session) = self.music_check.as_mut() {
            session.generation = started.stream_generation.clone();
            session.config = active;
        }
        Ok(BeginOutcome::Started { config: started })
    }

    /// 本番にしてよいかの照合。確認の音声の番号・開始したときの設定・ストリームの稼働（失敗していない）をすべて確かめる。
    pub(crate) fn verify_music_check(&mut self, generation: &str) -> Result<()> {
        let session = self
            .music_check
            .as_ref()
            .ok_or_else(|| anyhow!(NOT_CHECKED))?;
        anyhow::ensure!(
            session.generation.as_deref() == Some(generation)
                && self.started_generation.as_deref() == Some(generation)
                && generation.starts_with(&format!("{}:", self.engine_generation)),
            NOT_CHECKED
        );
        anyhow::ensure!(
            serde_json::to_value(&self.active_config)? == serde_json::to_value(&session.config)?,
            "確認したあとに、音声の接続が変わりました。もう一度確かめてください"
        );
        anyhow::ensure!(
            self.audio_running(),
            "確認した音声が止まっているため、設定を保存できません。もう一度確かめてください"
        );
        Ok(())
    }

    /// 確認した音声を、開き直さずに本番にする。照合に通ったときだけ、次回起動用の保存設定を書き、セッションを消す。
    pub(crate) fn commit_music_check(&mut self, generation: &str) -> Result<()> {
        self.verify_music_check(generation)?;
        self.save_active_config()?;
        self.music_check = None;
        Ok(())
    }

    /// 確認を取り消し、元の状態へ戻す。止めるのは、番号が一致して終わっていない確認の音声だけ。別の音声が動いていれば、触れない。
    /// 保存設定は書かない。失敗したら、セッションを残して、もう一度取り消せるようにする。
    pub(crate) fn cancel_music_check(&mut self) -> Result<CancelOutcome> {
        let Some(session) = self.music_check.take() else {
            return Ok(CancelOutcome::NothingToRestore);
        };
        match self.restore_after_check(&session) {
            Ok(outcome) => Ok(outcome),
            Err(error) => {
                self.music_check = Some(session);
                Err(error)
            }
        }
    }

    fn restore_after_check(&mut self, session: &Session) -> Result<CancelOutcome> {
        let own = self.is_checked_audio_running(session.generation.as_deref());
        let any = own || self.audio_running();
        match plan_cancel(own, any) {
            CancelPlan::KeepOther => return Ok(CancelOutcome::KeptOther),
            CancelPlan::StopOwnThenRestore => self.stop()?,
            CancelPlan::Restore => {}
        }
        match &session.original {
            Some(original) => self.reopen_original(original)?,
            None => {
                self.active_config = session.previous_active.clone();
                self.process_inputs.selected = session.previous_source.clone();
            }
        }
        Ok(CancelOutcome::Restored)
    }

    /// 元の設定・元の入力元で、保存設定を書かずに開き直す。入力元は明示する。
    fn reopen_original(&mut self, original: &Original) -> Result<()> {
        let config = &original.config;
        let source = Start {
            source: config.input_source.clone().unwrap_or_default(),
            target: original
                .source
                .as_ref()
                .and_then(|start| start.target.clone()),
        };
        self.start_without_saving(true, |engine| {
            engine.start_with_input_source(
                Some(config.host.clone()),
                config.input.clone(),
                config.output.clone(),
                config.buffer_size,
                config.sample_rate,
                config.input_id.clone(),
                config.output_id.clone(),
                config.routing,
                Some(source),
            )
        })?;
        if let Some(active) = self.active_config.as_mut() {
            active.input_source = config.input_source.clone();
        }
        self.process_inputs.selected = original.source.clone();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 試験が作る一時のディレクトリ。終わったら消す。
    struct TempDir(std::path::PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "auralyn-music-check-{name}-{}",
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

    fn music() -> Start {
        Start {
            source: Config::Device {
                purpose: Purpose::Music,
            },
            target: None,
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

    /// 確認の音声が始まったあとの状態を作る（エンジンの子プロセスは無い）。
    fn with_session(host: &mut AudioHost, generation: &str, original: Option<Original>) {
        host.engine_generation = 1;
        host.started_generation = Some(generation.into());
        host.active_config = Some(config("cable-output"));
        host.process_inputs.selected = Some(music());
        host.music_check = Some(Session {
            original,
            previous_active: Some(config("saved-microphone")),
            previous_source: None,
            generation: Some(generation.into()),
            config: Some(config("cable-output")),
        });
    }

    #[test]
    fn consent_is_needed_only_for_a_running_audio_that_is_not_the_checked_one() {
        assert_eq!(
            plan_begin(false, false, false),
            BeginPlan::Proceed { stop: false }
        );
        assert_eq!(plan_begin(true, false, false), BeginPlan::AskConsent);
        assert_eq!(
            plan_begin(true, false, true),
            BeginPlan::Proceed { stop: true }
        );
        assert_eq!(
            plan_begin(true, true, false),
            BeginPlan::Proceed { stop: true }
        );
    }

    #[test]
    fn cancel_never_stops_or_overwrites_another_audio() {
        assert_eq!(plan_cancel(true, true), CancelPlan::StopOwnThenRestore);
        assert_eq!(plan_cancel(false, true), CancelPlan::KeepOther);
        assert_eq!(plan_cancel(false, false), CancelPlan::Restore);
    }

    #[test]
    fn outcomes_have_the_shape_the_frontend_reads() {
        assert_eq!(
            serde_json::to_value(BeginOutcome::NeedsConsent).unwrap(),
            serde_json::json!({ "outcome": "needs_consent" })
        );
        let started = serde_json::to_value(BeginOutcome::Started {
            config: started("1:2"),
        })
        .unwrap();
        assert_eq!(started["outcome"], "started");
        assert_eq!(started["config"]["stream_generation"], "1:2");
        assert_eq!(
            serde_json::to_value(CancelOutcome::KeptOther).unwrap(),
            serde_json::json!("kept_other")
        );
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
        let failed =
            host.start_without_saving(true, |_| -> Result<()> { Err(anyhow!("起動失敗")) });
        assert!(failed.is_err());
        assert!(!host.unsaved_start);
        host.start_without_saving(false, |engine| {
            engine.persist_started_config(&config("cable-output"));
            Ok(())
        })
        .unwrap();
        assert_eq!(saved_input(&host).as_deref(), Some("cable-output"));
    }

    #[test]
    fn only_the_checked_audio_passes_the_check() {
        let dir = TempDir::new("verify");
        let mut host = AudioHost::new(dir.0.clone());
        with_session(&mut host, "1:2", None);
        // 同じ設定で別の経路から始まった、別の番号の音声は通さない。
        let other = host.verify_music_check("1:3").unwrap_err().to_string();
        assert!(other.contains("確認した音声ではない"), "{other}");
        assert!(host.verify_music_check("2:2").is_err());
        host.started_generation = Some("1:3".into());
        assert!(host.verify_music_check("1:2").is_err());
        host.started_generation = Some("1:2".into());
        // 確認したあとに接続が変わった。
        host.active_config = Some(config("other-input"));
        let changed = host.verify_music_check("1:2").unwrap_err().to_string();
        assert!(changed.contains("接続が変わりました"), "{changed}");
        // 番号も接続も合っていても、ストリームが動いていなければ（子プロセスが無い）通さない。
        host.active_config = Some(config("cable-output"));
        let stopped = host.verify_music_check("1:2").unwrap_err().to_string();
        assert!(stopped.contains("止まっている"), "{stopped}");
        host.music_check = None;
        assert!(host.verify_music_check("1:2").is_err());
    }

    #[test]
    fn a_failed_commit_writes_nothing_and_keeps_the_session() {
        let dir = TempDir::new("commit");
        let mut host = AudioHost::new(dir.0.clone());
        host.persist_started_config(&config("saved-microphone"));
        let before = std::fs::read(&host.last_config_path).unwrap();
        with_session(&mut host, "1:2", None);
        assert!(host.commit_music_check("1:2").is_err());
        assert_eq!(std::fs::read(&host.last_config_path).unwrap(), before);
        assert!(host.music_check.is_some());
        host.save_active_config().unwrap();
        assert_eq!(saved_input(&host).as_deref(), Some("cable-output"));
        host.active_config = None;
        assert!(host.save_active_config().is_err());
    }

    #[test]
    fn cancelling_when_the_original_was_stopped_restores_the_config_and_the_input_source() {
        let dir = TempDir::new("cancel");
        let mut host = AudioHost::new(dir.0.clone());
        host.persist_started_config(&config("saved-microphone"));
        let before = std::fs::read(&host.last_config_path).unwrap();
        with_session(&mut host, "1:2", None);
        assert_eq!(host.cancel_music_check().unwrap(), CancelOutcome::Restored);
        assert_eq!(
            serde_json::to_value(&host.active_config).unwrap(),
            serde_json::to_value(Some(config("saved-microphone"))).unwrap()
        );
        assert!(host.process_inputs.selected.is_none());
        assert!(host.music_check.is_none());
        // 取り消しは、保存設定を書かない。
        assert_eq!(std::fs::read(&host.last_config_path).unwrap(), before);
        assert_eq!(
            host.cancel_music_check().unwrap(),
            CancelOutcome::NothingToRestore
        );
    }
}

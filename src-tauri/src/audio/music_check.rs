//! 音楽鑑賞のセットアップの「確認のセッション」。
//! 確認の音声を始める・本番にする・取り消す、の判定と実行を、それぞれ `AudioHost` の1回の操作（呼び出し側のロックの中）で行う。
//! 命令と命令のあいだに別の音声が入り込んでも、止める・戻す・保存する・処理設定を変えるのは、番号が一致する確認の音声だけにする。
use super::*;
use crate::audio_engine::auto_gain::Request as GainRequest;
use crate::audio_engine::builtin::{
    Config as BuiltinConfig, Request as BuiltinRequest, Snapshot as BuiltinSnapshot,
};
use crate::input_source::{Config, Purpose, Request as SourceRequest, Start};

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
    /// `generation` は、そのとき動いている音声の番号。同意は、この番号と一緒に送り返され、停止の直前に照合される。
    NeedsConsent {
        generation: Option<String>,
    },
    Started {
        config: AudioConfig,
    },
}

#[derive(Serialize, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CancelOutcome {
    /// 確認のセッションが無い。
    NothingToRestore,
    /// 元の音声が動いていたので、元の設定で開き直した。
    RestoredRunning,
    /// 元は停止中だったので、音声は開かず、設定と入力元だけを戻した。
    RestoredStopped,
    /// 別の音声が動いているので、止めず、上書きもせず、戻さなかった。
    KeptOther,
}

/// 音声のストリームの状態。取得できないことを、止まっていることと区別する。
#[derive(Debug, PartialEq, Clone, Copy)]
enum Stream {
    Stopped,
    Running,
    /// 障害で、ハンドルだけが残っている。
    Failed,
    Unknown,
}

impl Stream {
    fn occupied(self) -> bool {
        matches!(self, Self::Running | Self::Failed)
    }
}

/// 別の音声を止めることへの同意。
enum Consent {
    None,
    /// 利用者が操作した。見せられた音声の番号を添える。
    Given(Option<String>),
    /// 声の確認は、従来どおり、同意なしで置き換える。
    Implied,
}

#[derive(Debug, PartialEq)]
enum BeginPlan {
    AskConsent,
    Proceed { stop: bool },
}

/// 動いているのが確認の音声なら、同意なしで止めて始め直せる。別の音声は、利用者が止めてよいと操作したときだけ止める。
fn plan_begin(occupied: bool, own: bool, consented: bool) -> BeginPlan {
    if occupied && !own && !consented {
        BeginPlan::AskConsent
    } else {
        BeginPlan::Proceed { stop: occupied }
    }
}

#[derive(Debug, PartialEq)]
enum CancelPlan {
    StopOwnThenRestore,
    Restore,
    KeepOther,
}

fn plan_cancel(own_handle: bool, occupied: bool) -> CancelPlan {
    if own_handle {
        CancelPlan::StopOwnThenRestore
    } else if occupied {
        CancelPlan::KeepOther
    } else {
        CancelPlan::Restore
    }
}

const NOT_CHECKED: &str =
    "確認した音声ではないため、設定を保存できません。もう一度確かめてください";
const NOT_READ: &str =
    "音声の状態を取得できないため、何も変えずに中断しました。もう一度試してください";

/// 音楽鑑賞で変える処理設定の操作。実際の音声エンジンと、試験の模擬が実装する。
pub(super) trait ProcessingPort {
    fn noise(&mut self) -> Result<Noise>;
    fn builtin_snapshot(&mut self) -> Result<BuiltinSnapshot>;
    fn builtin_apply(
        &mut self,
        base: &BuiltinSnapshot,
        config: BuiltinConfig,
    ) -> Result<BuiltinSnapshot>;
    fn builtin_undo(&mut self, applied: &BuiltinSnapshot) -> Result<()>;
    fn set_noise(&mut self, noise: &Noise, enabled: bool) -> Result<()>;
    /// 反映の完了を待つあいだの短い間隔。
    fn pause(&mut self) {}
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Noise {
    pub enabled: bool,
    pub mode: String,
    pub strength: f32,
    pub voice_guard: bool,
}

/// 反映の完了を待つ回数の上限。間隔は `pause`（実エンジンでは数十 ms）。
const SETTLE_ATTEMPTS: usize = 8;

/// 内蔵エフェクトの変更の記録。戻すときに、変える前の設定と、変えたあとのリビジョンを使う。
#[derive(Debug)]
struct BuiltinChange {
    before: BuiltinConfig,
    music: BuiltinConfig,
    /// 変更が反映された、設定のリビジョン。ほかの変更が入っていないことの照合に使う。
    ours: Option<String>,
}

/// 適用した処理設定。失敗したときに、この操作で変えたものだけを戻す。
#[derive(Debug)]
pub(super) struct Applied {
    noise: Noise,
    builtin: Option<BuiltinChange>,
}

/// 戻せなかったことを、画面が見分けるための文。
pub(crate) const NOT_RESTORED: &str = "処理設定を元へ戻せませんでした";

fn music_builtin(config: &BuiltinConfig) -> BuiltinConfig {
    let mut music = config.clone();
    music.active = false;
    if let Some(reverb) = music.reverb.as_mut() {
        reverb.enabled = false;
    }
    music
}

/// 内蔵エフェクトの反映が完了するのを、上限つきで待つ。
fn settled(port: &mut impl ProcessingPort) -> Result<BuiltinSnapshot> {
    for attempt in 0..SETTLE_ATTEMPTS {
        let snapshot = port.builtin_snapshot()?;
        if !snapshot.pending && snapshot.revision == snapshot.applied_revision {
            return Ok(snapshot);
        }
        if attempt + 1 < SETTLE_ATTEMPTS {
            port.pause();
        }
    }
    Err(anyhow!("内蔵エフェクトの変更が反映されません"))
}

/// ノイズ低減・内蔵エフェクト・残響をOFFにする。途中で失敗したら、変えたものを戻してから失敗を返す。
pub(super) fn apply_music_processing(port: &mut impl ProcessingPort) -> Result<Applied> {
    let before = port.noise()?;
    anyhow::ensure!(
        matches!(before.mode.as_str(), "low" | "high" | "smart" | "venue")
            && before.strength.is_finite(),
        "ノイズ低減の状態を取得できません"
    );
    let base = settled(port)?;
    let music = music_builtin(&base.config);
    let needs_builtin =
        base.config.active || base.config.reverb.as_ref().is_some_and(|r| r.enabled);
    let mut applied = Applied {
        noise: before,
        builtin: None,
    };
    if needs_builtin {
        // 反映待ちを返すことがある。完了を待ってから確かめ、戻すときも、変える前の設定から戻す。
        port.builtin_apply(&base, music.clone())?;
        applied.builtin = Some(BuiltinChange {
            before: base.config.clone(),
            music: music.clone(),
            ours: None,
        });
    }
    let result = confirm_processing(port, &mut applied, &base, &music, needs_builtin);
    if let Err(error) = result {
        return Err(with_rollback(error, rollback_processing(port, &applied)));
    }
    Ok(applied)
}

fn confirm_processing(
    port: &mut impl ProcessingPort,
    applied: &mut Applied,
    base: &BuiltinSnapshot,
    music: &BuiltinConfig,
    needs_builtin: bool,
) -> Result<()> {
    let noise_before = applied.noise.clone();
    port.set_noise(&noise_before, false)?;
    let noise = port.noise()?;
    let builtin = if needs_builtin {
        settled(port)?
    } else {
        port.builtin_snapshot()?
    };
    if let Some(change) = applied.builtin.as_mut() {
        change.ours = Some(builtin.revision.clone());
    }
    anyhow::ensure!(
        !noise.enabled
            && noise.mode == noise_before.mode
            && noise.strength == noise_before.strength
            && noise.voice_guard == noise_before.voice_guard
            && builtin.epoch == base.epoch
            && !builtin.pending
            && builtin.error.is_none()
            && builtin.revision == builtin.applied_revision
            && builtin.config == *music,
        "音楽鑑賞の処理設定を確認できませんでした"
    );
    Ok(())
}

/// 戻しの失敗を、元の失敗に足す。戻せたときは、元の失敗のまま。
pub(super) fn with_rollback(error: anyhow::Error, failures: Vec<String>) -> anyhow::Error {
    if failures.is_empty() {
        error
    } else {
        anyhow!("{error}。{NOT_RESTORED}：{}", failures.join("、"))
    }
}

/// この操作で変えた内蔵エフェクトを、変える前の設定へ戻す。
/// 反映の完了を待ってから、取り消しを試す。履歴が失効していたら、取り消しを使わず、変える前の設定をそのまま適用し直す。
/// 今回の変更のあとに別の変更が入っていたら、上書きしない。最後に、戻ったことを確かめる。
fn restore_builtin(port: &mut impl ProcessingPort, change: &BuiltinChange) -> Result<()> {
    let current = settled(port)?;
    if current.config == change.before {
        return Ok(());
    }
    anyhow::ensure!(
        current.config == change.music
            && change
                .ours
                .as_ref()
                .is_none_or(|ours| *ours == current.revision),
        "ほかの変更が入っているため、上書きしません"
    );
    let mut base = current;
    if base.undo_token.is_some() && port.builtin_undo(&base).is_ok() {
        base = settled(port)?;
        if base.config == change.before {
            return Ok(());
        }
    }
    port.builtin_apply(&base, change.before.clone())?;
    let after = settled(port)?;
    anyhow::ensure!(
        after.config == change.before,
        "戻した設定が反映されませんでした"
    );
    Ok(())
}

/// この操作で変えた処理設定を戻す。内蔵エフェクトが戻せなくても、ノイズ低減の設定の戻しは飛ばさない。
/// 戻せなかったものを、文で返す。
pub(super) fn rollback_processing(
    port: &mut impl ProcessingPort,
    applied: &Applied,
) -> Vec<String> {
    let mut failures = Vec::new();
    if let Some(change) = &applied.builtin {
        if let Err(error) = restore_builtin(port, change) {
            log::warn!("Failed to restore the built-in effects: {error}");
            failures.push(format!("内蔵エフェクト（{error}）"));
        }
    }
    if let Err(error) = port.set_noise(&applied.noise, applied.noise.enabled) {
        log::warn!("Failed to restore the noise control: {error}");
        failures.push(format!("ノイズ低減（{error}）"));
    }
    failures
}

/// 開き直したあとの入力元の登録。アプリの入力は、開始が登録した新しい対象（PID）をそのまま保持する。
/// 古い PID を書き戻すと、候補の ID を省く次の開始が、古い対象を照合する。
fn selected_after_reopen(original: &Original, registered: Option<Start>) -> Option<Start> {
    if matches!(
        original.config.input_source,
        Some(Config::ProcessLoopback(_))
    ) {
        registered
    } else {
        original.source.clone()
    }
}

impl ProcessingPort for AudioHost {
    fn pause(&mut self) {
        std::thread::sleep(std::time::Duration::from_millis(60));
    }

    fn noise(&mut self) -> Result<Noise> {
        let stats = self.get_engine_runtime_stats()?;
        Ok(Noise {
            enabled: stats.noise_reduction_enabled,
            mode: stats.noise_reduction_mode,
            strength: stats.noise_control_strength,
            voice_guard: stats.noise_voice_guard,
        })
    }

    fn builtin_snapshot(&mut self) -> Result<BuiltinSnapshot> {
        self.builtin_effects(BuiltinRequest::Snapshot)
    }

    fn builtin_apply(
        &mut self,
        base: &BuiltinSnapshot,
        config: BuiltinConfig,
    ) -> Result<BuiltinSnapshot> {
        self.builtin_effects(BuiltinRequest::Apply {
            epoch: base.epoch.clone(),
            expected_revision: base.revision.clone(),
            config,
        })
    }

    fn builtin_undo(&mut self, applied: &BuiltinSnapshot) -> Result<()> {
        let token = applied
            .undo_token
            .clone()
            .ok_or_else(|| anyhow!("取り消しの記録がありません"))?;
        self.builtin_effects(BuiltinRequest::Undo {
            epoch: applied.epoch.clone(),
            expected_revision: applied.revision.clone(),
            undo_token: token,
        })
        .map(|_| ())
    }

    fn set_noise(&mut self, noise: &Noise, enabled: bool) -> Result<()> {
        self.set_noise_control_config(
            enabled,
            noise.mode.clone(),
            noise.strength,
            noise.voice_guard,
        )
    }
}

impl AudioHost {
    /// 開始に成功した設定を、次回起動の自動開始が読む保存設定へ書く。`start_without_saving` の中の開始では書かない。
    pub(super) fn persist_started_config(&mut self, config: &ActiveAudioConfig) {
        if self.unsaved_start {
            return;
        }
        // 利用者が保存を確定した開始は、確認のセッションを終わらせる。元の記録を、あとの取り消しで使わない。
        self.music_check = None;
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

    /// 音声のストリームの状態。子プロセスが無ければ止まっている。取得に失敗したら Unknown（止まっているとは扱わない）。
    fn stream_state(&mut self) -> Stream {
        if self.child.is_none() || !self.reader_active.load(Ordering::Acquire) {
            return Stream::Stopped;
        }
        match self.auto_gain(GainRequest::Status) {
            // 障害のフラグは、停止したあとも残ることがある。ハンドルが残っているときだけ、障害のストリームとして扱う。
            Ok(state) if state.stream_open && state.stream_failed => Stream::Failed,
            Ok(state) if state.stream_open || state.running => Stream::Running,
            Ok(_) => Stream::Stopped,
            Err(_) => Stream::Unknown,
        }
    }

    /// 今のストリームのハンドルが、`generation` の確認の音声のものか。番号と子プロセスの世代で確かめる。
    fn owns_stream(&self, generation: Option<&str>) -> bool {
        generation.is_some_and(|generation| {
            self.started_generation.as_deref() == Some(generation)
                && generation.starts_with(&format!("{}:", self.engine_generation))
        })
    }

    /// 音楽鑑賞の確認の音声を、保存設定を書かずに始める。別の音声が動いているときは、`consent_for`（同意のときに見せられた音声の番号）が
    /// 今の音声の番号と一致するときだけ止める。入れ替わっていたら、止めずに、今の音声について同意を求め直す。
    pub(crate) fn begin_music_check(
        &mut self,
        request: CheckStart,
        stop_running: bool,
        consent_for: Option<String>,
    ) -> Result<BeginOutcome> {
        let consent = if stop_running {
            Consent::Given(consent_for)
        } else {
            Consent::None
        };
        self.begin_check(Purpose::Music, request, consent)
    }

    /// 声の確認（配信・通話・自分の声を聴く）の音声を、保存設定を書かずに始める。音楽の確認と同じセッションに、元の状態を記録する。
    /// 声の確認は、従来どおり、動いている音声を同意なしで置き換える。保存設定は、利用者が保存を確定するときの開始だけが書く。
    pub(crate) fn begin_voice_check(&mut self, request: CheckStart) -> Result<BeginOutcome> {
        self.begin_check(Purpose::Voice, request, Consent::Implied)
    }

    fn begin_check(
        &mut self,
        purpose: Purpose,
        request: CheckStart,
        consent: Consent,
    ) -> Result<BeginOutcome> {
        let state = self.stream_state();
        anyhow::ensure!(state != Stream::Unknown, NOT_READ);
        let own = state.occupied()
            && self.owns_stream(
                self.music_check
                    .as_ref()
                    .and_then(|session| session.generation.as_deref()),
            );
        let consented = match &consent {
            Consent::Implied => true,
            Consent::Given(shown) => *shown == self.started_generation,
            Consent::None => false,
        };
        let BeginPlan::Proceed { stop } = plan_begin(state.occupied(), own, consented) else {
            return Ok(BeginOutcome::NeedsConsent {
                generation: self.started_generation.clone(),
            });
        };
        if self.music_check.is_none() {
            let original = if state == Stream::Running {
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
            // 止めることに手をつけたら、結果に関わらず記録を残す。一部だけ止まっても、次の試行が今の音声を照合し直す。
            self.stop()?;
        }
        if let Some(session) = self.music_check.as_mut() {
            session.generation = None;
            session.config = None;
        }
        let source = Start {
            source: Config::Device { purpose },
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
        let Some(generation) = started.stream_generation.clone() else {
            // 番号の無い開始は、確かめられない音声を残さない。同じロックの中で片付けて、元へ戻してから、失敗を返す。
            self.stop()?;
            if let Some(session) = self.music_check.take() {
                if let Err(error) = self.apply_restore(&session) {
                    self.music_check = Some(session);
                    return Err(error);
                }
            }
            return Err(anyhow!(
                "開始した音声の番号を確認できないため、確認を取り消しました"
            ));
        };
        let active = self.active_config.clone();
        if let Some(session) = self.music_check.as_mut() {
            session.generation = Some(generation);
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
            session.generation.as_deref() == Some(generation) && self.owns_stream(Some(generation)),
            NOT_CHECKED
        );
        anyhow::ensure!(
            serde_json::to_value(&self.active_config)? == serde_json::to_value(&session.config)?,
            "確認したあとに、音声の接続が変わりました。もう一度確かめてください"
        );
        anyhow::ensure!(
            self.stream_state() == Stream::Running,
            "確認した音声が止まっているため、設定を保存できません。もう一度確かめてください"
        );
        Ok(())
    }

    /// 確認した音声を、開き直さずに本番にする。照合→処理設定の適用→照合→保存の書き込みを、1回の操作で行う。
    /// 途中で失敗したら、この操作で変えた処理設定を元へ戻す。保存設定は、最後の書き込みが成功したときだけ変わる。
    pub(crate) fn commit_music_check(&mut self, generation: &str) -> Result<()> {
        self.verify_music_check(generation)?;
        let applied = apply_music_processing(self)?;
        // 処理設定を変えているあいだに、障害や別の音声が入り込んでいないことを、書く直前に照合し直す。
        let written = self
            .verify_music_check(generation)
            .and_then(|()| self.save_active_config());
        if let Err(error) = written {
            let failures = rollback_processing(self, &applied);
            return Err(with_rollback(error, failures));
        }
        self.music_check = None;
        Ok(())
    }

    /// 確認を取り消し、元の状態へ戻す。止めるのは、番号が一致する確認の音声のハンドルだけ。別の音声が動いていれば、触れない。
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
        let state = self.stream_state();
        anyhow::ensure!(state != Stream::Unknown, NOT_READ);
        let own_handle = state.occupied() && self.owns_stream(session.generation.as_deref());
        match plan_cancel(own_handle, state.occupied()) {
            CancelPlan::KeepOther => return Ok(CancelOutcome::KeptOther),
            CancelPlan::StopOwnThenRestore => self.stop()?,
            CancelPlan::Restore => {}
        }
        self.apply_restore(session)
    }

    /// 記録した元の状態へ戻す。元が動いていたら元の設定で開き直し、停止中だったら設定と入力元だけを戻す。
    fn apply_restore(&mut self, session: &Session) -> Result<CancelOutcome> {
        match &session.original {
            Some(original) => {
                self.reopen_original(original)?;
                Ok(CancelOutcome::RestoredRunning)
            }
            None => {
                self.active_config = session.previous_active.clone();
                self.process_inputs.selected = session.previous_source.clone();
                // 子は、停止しても直前の入力元を持ち続ける。入力元を省いた開始が拒まれないよう、既定へ戻す。
                if self.child.is_some() {
                    match self.execute_running_command(IpcCommand::ResetInputSource)? {
                        IpcResponse::Success => {}
                        IpcResponse::Error(error) => return Err(anyhow!(error)),
                        _ => return Err(anyhow!("Unexpected response type")),
                    }
                }
                Ok(CancelOutcome::RestoredStopped)
            }
        }
    }

    /// アプリの入力は、記録した古い PID・作成時刻でなく、今の候補を、アプリの識別子と出力で照合し直す。1つに特定できたときだけ再開する。
    fn resolve_original_source(&mut self, original: &Original) -> Result<Start> {
        let source = original.config.input_source.clone().unwrap_or_default();
        let Config::ProcessLoopback(config) = &source else {
            return Ok(Start {
                source,
                target: None,
            });
        };
        let candidates = serde_json::to_value(self.process_input_sources()?)?;
        let key = config.app_key.to_lowercase();
        let found: Vec<&serde_json::Value> = candidates
            .as_array()
            .into_iter()
            .flatten()
            .filter(|candidate| {
                candidate["appKey"]
                    .as_str()
                    .map(str::to_lowercase)
                    .as_deref()
                    == Some(key.as_str())
            })
            .collect();
        let same_output: Vec<&serde_json::Value> = found
            .iter()
            .copied()
            .filter(|candidate| {
                candidate["routes"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|route| route["id"].as_str() == Some(config.raw_endpoint_id.as_str()))
            })
            .collect();
        let pool = if same_output.is_empty() {
            found
        } else {
            same_output
        };
        anyhow::ensure!(
            pool.len() == 1,
            "元のアプリを1つに特定できないため、再開できません"
        );
        let id = pool[0]["id"].as_str().map(str::to_owned);
        self.resolve_input_source(Some(SourceRequest {
            source,
            candidate_id: id,
        }))?
        .ok_or_else(|| anyhow!("元のアプリの入力を再開できません"))
    }

    /// 元の設定・元の入力元で、保存設定を書かずに開き直す。入力元は明示する。
    fn reopen_original(&mut self, original: &Original) -> Result<()> {
        let config = &original.config;
        let source = self.resolve_original_source(original)?;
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
        self.process_inputs.selected =
            selected_after_reopen(original, self.process_inputs.selected.take());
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
    fn consent_is_needed_only_for_an_occupied_stream_that_is_not_the_checked_one() {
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
    fn a_failed_stream_still_holds_its_handle_and_is_not_confused_with_an_unreadable_state() {
        assert!(Stream::Failed.occupied());
        assert!(Stream::Running.occupied());
        assert!(!Stream::Stopped.occupied());
        assert!(!Stream::Unknown.occupied());
    }

    #[test]
    fn outcomes_have_the_shape_the_frontend_reads() {
        assert_eq!(
            serde_json::to_value(BeginOutcome::NeedsConsent {
                generation: Some("1:2".into())
            })
            .unwrap(),
            serde_json::json!({ "outcome": "needs_consent", "generation": "1:2" })
        );
        let started = serde_json::to_value(BeginOutcome::Started {
            config: started("1:2"),
        })
        .unwrap();
        assert_eq!(started["outcome"], "started");
        assert_eq!(started["config"]["stream_generation"], "1:2");
        for (outcome, text) in [
            (CancelOutcome::KeptOther, "kept_other"),
            (CancelOutcome::RestoredRunning, "restored_running"),
            (CancelOutcome::RestoredStopped, "restored_stopped"),
        ] {
            assert_eq!(
                serde_json::to_value(outcome).unwrap(),
                serde_json::json!(text)
            );
        }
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
        assert_eq!(
            host.cancel_music_check().unwrap(),
            CancelOutcome::RestoredStopped
        );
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

    // --- 処理設定の適用と、失敗したときの戻し ---

    #[derive(Clone)]
    struct Fake {
        noise: Noise,
        builtin: BuiltinSnapshot,
        /// 変更の前の設定の履歴（取り消しの記録）。
        history: Vec<BuiltinConfig>,
        next_revision: u32,
        /// 取り消しの履歴が失効している。
        undo_works: bool,
        /// 変更のあと、反映済みになるまでに、snapshot が反映待ちを返す回数。
        pending_polls: u32,
        pending_left: u32,
        fail_noise_set: bool,
        stick_noise_on: bool,
        /// 取り消しのあとの snapshot の前に、別の変更が入る。
        other_change_after_apply: bool,
        calls: Vec<String>,
    }

    fn snapshot(config: BuiltinConfig, revision: u32, undo: bool) -> BuiltinSnapshot {
        BuiltinSnapshot {
            epoch: "e".into(),
            revision: revision.to_string(),
            applied_revision: revision.to_string(),
            config,
            pending: false,
            undo_token: undo.then(|| format!("undo-{revision}")),
            redo_token: None,
            history_reason: None,
            error: None,
        }
    }

    fn fake(builtin_active: bool, noise_on: bool) -> Fake {
        let config = BuiltinConfig {
            active: builtin_active,
            ..Default::default()
        };
        Fake {
            noise: Noise {
                enabled: noise_on,
                mode: "high".into(),
                strength: 0.6,
                voice_guard: true,
            },
            builtin: snapshot(config, 1, false),
            history: Vec::new(),
            next_revision: 2,
            undo_works: true,
            pending_polls: 0,
            pending_left: 0,
            fail_noise_set: false,
            stick_noise_on: false,
            other_change_after_apply: false,
            calls: Vec::new(),
        }
    }

    impl ProcessingPort for Fake {
        fn noise(&mut self) -> Result<Noise> {
            Ok(self.noise.clone())
        }
        fn builtin_snapshot(&mut self) -> Result<BuiltinSnapshot> {
            if self.pending_left > 0 {
                self.pending_left -= 1;
                let mut pending = self.builtin.clone();
                pending.pending = true;
                pending.applied_revision = "0".into();
                pending.undo_token = None;
                return Ok(pending);
            }
            Ok(self.builtin.clone())
        }
        fn builtin_apply(
            &mut self,
            base: &BuiltinSnapshot,
            config: BuiltinConfig,
        ) -> Result<BuiltinSnapshot> {
            self.calls.push("builtin_apply".into());
            anyhow::ensure!(
                base.revision == self.builtin.revision,
                "リビジョンが違います"
            );
            self.history.push(self.builtin.config.clone());
            self.builtin = snapshot(config, self.next_revision, true);
            self.next_revision += 1;
            self.pending_left = self.pending_polls;
            let mut first = self.builtin.clone();
            first.pending = self.pending_polls > 0;
            first.undo_token = None;
            Ok(first)
        }
        fn builtin_undo(&mut self, applied: &BuiltinSnapshot) -> Result<()> {
            self.calls.push("builtin_undo".into());
            anyhow::ensure!(self.undo_works, "履歴が失効しました");
            assert_eq!(applied.revision, self.builtin.revision);
            let before = self.history.pop().expect("履歴");
            self.builtin = snapshot(before, self.next_revision, false);
            self.next_revision += 1;
            Ok(())
        }
        fn set_noise(&mut self, noise: &Noise, enabled: bool) -> Result<()> {
            self.calls.push(format!("noise:{enabled}"));
            anyhow::ensure!(
                !self.fail_noise_set || enabled,
                "ノイズ低減を変えられません"
            );
            if !(self.stick_noise_on && !enabled) {
                self.noise = Noise {
                    enabled,
                    ..noise.clone()
                };
            }
            if !enabled && self.other_change_after_apply {
                // ノイズ低減を変えているあいだに、別の変更が内蔵エフェクトへ入った。
                self.other_change_after_apply = false;
                let mut config = self.builtin.config.clone();
                config.amount += 0.1;
                self.builtin = snapshot(config, self.next_revision, true);
                self.next_revision += 1;
            }
            Ok(())
        }
    }

    #[test]
    fn music_processing_turns_noise_and_builtin_effects_off_and_can_be_rolled_back() {
        let mut port = fake(true, true);
        let applied = apply_music_processing(&mut port).unwrap();
        assert!(!port.noise.enabled);
        assert!(!port.builtin.config.active);
        assert!(rollback_processing(&mut port, &applied).is_empty());
        assert!(port.noise.enabled);
        assert!(port.builtin.config.active);
    }

    #[test]
    fn nothing_is_applied_when_both_are_already_off() {
        let mut port = fake(false, false);
        apply_music_processing(&mut port).unwrap();
        assert_eq!(port.calls, ["noise:false"]);
    }

    #[test]
    fn a_failure_to_change_the_noise_restores_the_builtin_effects() {
        let mut port = fake(true, true);
        port.fail_noise_set = true;
        assert!(apply_music_processing(&mut port).is_err());
        assert!(port.builtin.config.active);
        assert!(port.noise.enabled);
    }

    #[test]
    fn an_unconfirmed_result_is_rolled_back() {
        let mut port = fake(true, true);
        port.stick_noise_on = true;
        let error = apply_music_processing(&mut port).unwrap_err().to_string();
        assert!(error.contains("確認できません"), "{error}");
        assert!(port.builtin.config.active);
        assert!(port.noise.enabled);
    }

    #[test]
    fn a_pending_state_that_lasts_for_two_polls_is_waited_out_before_confirming_and_restoring() {
        let mut port = fake(true, true);
        port.pending_polls = 2;
        let applied = apply_music_processing(&mut port).unwrap();
        assert!(!port.builtin.config.active);
        // 巻き戻しのときも、反映待ちが続いてから反映される。
        port.pending_left = 2;
        assert!(rollback_processing(&mut port, &applied).is_empty());
        assert!(port.builtin.config.active);
        assert!(port.noise.enabled);
    }

    #[test]
    fn an_expired_undo_history_falls_back_to_applying_the_settings_from_before() {
        let mut port = fake(true, true);
        let applied = apply_music_processing(&mut port).unwrap();
        port.undo_works = false;
        let failures = rollback_processing(&mut port, &applied);
        assert!(failures.is_empty(), "{failures:?}");
        assert!(port.builtin.config.active);
        assert!(port.noise.enabled);
        assert!(port.calls.contains(&"builtin_undo".to_string()));
        assert_eq!(
            port.calls
                .iter()
                .filter(|call| *call == "builtin_apply")
                .count(),
            2
        );
    }

    #[test]
    fn another_change_made_after_ours_is_never_overwritten_and_is_reported() {
        let mut port = fake(true, true);
        port.other_change_after_apply = true;
        let error = apply_music_processing(&mut port).unwrap_err().to_string();
        assert!(error.contains(NOT_RESTORED), "{error}");
        assert!(error.contains("内蔵エフェクト"), "{error}");
        // 別の変更はそのまま残り、ノイズ低減だけが戻る。
        assert!(port.builtin.config.amount > BuiltinConfig::default().amount);
        assert!(port.noise.enabled);
    }

    #[test]
    fn an_apply_that_never_settles_is_reported_as_not_restored() {
        let mut port = fake(true, true);
        port.pending_polls = u32::MAX;
        let error = apply_music_processing(&mut port).unwrap_err().to_string();
        assert!(error.contains("反映されません"), "{error}");
        assert!(error.contains(NOT_RESTORED), "{error}");
        assert!(port.noise.enabled);
    }

    #[test]
    fn an_invalid_noise_state_changes_nothing() {
        let mut port = fake(true, true);
        port.noise.mode = "unknown".into();
        assert!(apply_music_processing(&mut port).is_err());
        assert!(port.calls.is_empty());
    }

    #[test]
    fn a_reopened_app_input_keeps_the_new_target_instead_of_the_old_pid() {
        let app = |pid: u32| Start {
            source: Config::ProcessLoopback(crate::input_source::ProcessConfig {
                app_key: "a".repeat(64),
                app_name: "player.exe".into(),
                raw_endpoint_id: "endpoint".into(),
                purpose: Purpose::Music,
            }),
            target: Some(crate::input_source::Target { pid, created: 1 }),
        };
        let original = Original {
            config: ActiveAudioConfig {
                input_source: Some(app(1).source),
                ..config("app")
            },
            source: Some(app(1)),
        };
        assert_eq!(selected_after_reopen(&original, Some(app(2))), Some(app(2)));
        let device = Original {
            config: config("microphone"),
            source: None,
        };
        assert_eq!(selected_after_reopen(&device, Some(music())), None);
    }

    #[test]
    fn consent_is_bound_to_the_audio_that_was_shown() {
        // 同意が有効なのは、見せられた音声が、今の音声のときだけ。
        assert_eq!(plan_begin(true, false, false), BeginPlan::AskConsent);
        assert_eq!(
            plan_begin(true, false, true),
            BeginPlan::Proceed { stop: true }
        );
    }

    #[test]
    fn a_persisting_start_ends_the_check_session() {
        let dir = TempDir::new("persist");
        let mut host = AudioHost::new(dir.0.clone());
        with_session(&mut host, "1:2", None);
        // 確認の開始は、セッションを残す。
        host.start_without_saving(true, |engine| {
            engine.persist_started_config(&config("cable-output"));
            Ok(())
        })
        .unwrap();
        assert!(host.music_check.is_some());
        // 利用者が保存を確定した開始は、セッションを終わらせる。
        host.persist_started_config(&config("saved"));
        assert!(host.music_check.is_none());
    }
}

/// 稼働中の子を模擬した、取り消し・開始の判断の試験。子は、状態の問い合わせにだけ応答を変え、受けた命令を記録する。
#[cfg(all(test, windows))]
mod child_tests {
    use super::*;
    use crate::audio::session_rack::tests::with_host;
    use std::sync::{Arc, Mutex};

    fn status(open: bool, failed: bool) -> IpcResponse {
        IpcResponse::AutoGain(
            serde_json::from_value(serde_json::json!({
                "revision": 0, "gain": 1.0, "confirmedGain": 1.0, "settled": false, "running": open && !failed,
                "streamFailed": failed, "streamOpen": open, "id": 0, "phase": "idle", "progress": 0.0, "proposal": null,
                "playing": false, "error": null, "devices": [], "historyId": null, "historyEpoch": null,
                "undoAvailable": false, "redoAvailable": false
            }))
            .unwrap(),
        )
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

    fn session(generation: &str, original: Option<Original>) -> Session {
        Session {
            original,
            previous_active: Some(config("saved-microphone")),
            previous_source: None,
            generation: Some(generation.into()),
            config: Some(config("cable-output")),
        }
    }

    /// 確認の音声（1:2）が始まったあとの状態。
    fn checked(host: &mut AudioHost, original: Option<Original>) {
        host.engine_generation = 1;
        host.started_generation = Some("1:2".into());
        host.active_config = Some(config("cable-output"));
        host.process_inputs.selected = Some(music());
        host.music_check = Some(session("1:2", original));
    }

    type Calls = Arc<Mutex<Vec<IpcCommand>>>;

    fn names(calls: &Calls) -> Vec<&'static str> {
        calls
            .lock()
            .unwrap()
            .iter()
            .map(|command| match command {
                IpcCommand::AutoGain { .. } => "status",
                IpcCommand::Stop => "stop",
                IpcCommand::ResetInputSource => "reset-input-source",
                _ => "other",
            })
            .collect()
    }

    fn reply_with(
        open: bool,
        failed: bool,
        stop: IpcResponse,
    ) -> impl FnMut(IpcCommand) -> IpcResponse + Send + 'static {
        let mut stop = Some(stop);
        move |command| match command {
            IpcCommand::AutoGain { .. } => status(open, failed),
            IpcCommand::Stop => stop.take().unwrap_or(IpcResponse::Success),
            _ => IpcResponse::Success,
        }
    }

    #[test]
    fn cancelling_a_running_check_stops_it_and_resets_the_child_input_source() {
        with_host(
            reply_with(true, false, IpcResponse::Success),
            |host, calls| {
                checked(host, None);
                assert_eq!(
                    host.cancel_music_check().unwrap(),
                    CancelOutcome::RestoredStopped
                );
                let seen = names(calls);
                let stop = seen.iter().position(|name| *name == "stop").unwrap();
                let reset = seen
                    .iter()
                    .position(|name| *name == "reset-input-source")
                    .unwrap();
                assert!(stop < reset, "{seen:?}");
                assert!(host.music_check.is_none());
            },
        );
    }

    #[test]
    fn a_failed_stream_that_still_holds_our_handle_is_stopped_then_the_child_is_reset() {
        with_host(
            reply_with(true, true, IpcResponse::Success),
            |host, calls| {
                checked(host, None);
                assert_eq!(
                    host.cancel_music_check().unwrap(),
                    CancelOutcome::RestoredStopped
                );
                let seen = names(calls);
                assert!(
                    seen.contains(&"stop") && seen.contains(&"reset-input-source"),
                    "{seen:?}"
                );
            },
        );
    }

    #[test]
    fn another_audio_is_never_stopped_or_overwritten_by_cancel() {
        with_host(
            reply_with(true, false, IpcResponse::Success),
            |host, calls| {
                checked(host, None);
                // 確認の音声は終わり、別の経路で別の番号の音声が始まった。
                host.started_generation = Some("1:3".into());
                host.active_config = Some(config("other-audio"));
                assert_eq!(host.cancel_music_check().unwrap(), CancelOutcome::KeptOther);
                let seen = names(calls);
                assert!(
                    !seen.contains(&"stop") && !seen.contains(&"reset-input-source"),
                    "{seen:?}"
                );
                assert_eq!(
                    host.active_config.as_ref().unwrap().input.as_deref(),
                    Some("other-audio")
                );
                assert!(host.music_check.is_none());
            },
        );
    }

    #[test]
    fn an_unreadable_state_changes_nothing_and_keeps_the_session_for_another_try() {
        with_host(
            |command| match command {
                IpcCommand::AutoGain { .. } => IpcResponse::Error("読めません".into()),
                _ => IpcResponse::Success,
            },
            |host, calls| {
                checked(host, None);
                assert!(host.cancel_music_check().is_err());
                assert!(host.music_check.is_some());
                assert_eq!(
                    host.active_config.as_ref().unwrap().input.as_deref(),
                    Some("cable-output")
                );
                assert!(!names(calls).contains(&"stop"));
                let begin = host.begin_music_check(
                    CheckStart {
                        host: None,
                        input: None,
                        output: None,
                        buffer_size: None,
                        sample_rate: None,
                        input_id: None,
                        output_id: None,
                        channel_routing: None,
                    },
                    true,
                    None,
                );
                assert!(begin.is_err());
                assert!(!names(calls).contains(&"stop"));
            },
        );
    }

    fn request() -> CheckStart {
        CheckStart {
            host: Some("WASAPI".into()),
            input: Some("cable-output".into()),
            output: Some("headphones".into()),
            buffer_size: None,
            sample_rate: None,
            input_id: None,
            output_id: None,
            channel_routing: None,
        }
    }

    #[test]
    fn begin_asks_for_consent_without_touching_a_running_audio_of_another_use() {
        with_host(
            reply_with(true, false, IpcResponse::Success),
            |host, calls| {
                host.engine_generation = 1;
                host.started_generation = Some("1:1".into());
                host.active_config = Some(config("microphone"));
                assert!(matches!(
                    host.begin_music_check(request(), false, None).unwrap(),
                    BeginOutcome::NeedsConsent { .. }
                ));
                assert!(host.music_check.is_none());
                assert_eq!(names(calls), ["status"]);
            },
        );
    }

    #[test]
    fn a_partly_failed_first_stop_keeps_the_record_to_restore_the_original() {
        with_host(
            reply_with(
                true,
                false,
                IpcResponse::Error("配信用の停止に失敗しました".into()),
            ),
            |host, _| {
                host.engine_generation = 1;
                host.started_generation = Some("1:1".into());
                host.active_config = Some(config("microphone"));
                assert!(host
                    .begin_music_check(request(), true, Some("1:1".into()))
                    .is_err());
                let session = host.music_check.as_ref().expect("記録を消さない");
                assert!(session.original.is_some());
                assert!(session.generation.is_none());
            },
        );
    }

    #[test]
    fn a_lingering_failure_flag_without_a_handle_is_not_mistaken_for_another_audio() {
        // 障害のあとに停止できたが、フラグだけが残っている。ハンドルは無い。
        with_host(
            reply_with(false, true, IpcResponse::Success),
            |host, calls| {
                checked(host, None);
                assert_eq!(
                    host.cancel_music_check().unwrap(),
                    CancelOutcome::RestoredStopped
                );
                assert!(!names(calls).contains(&"stop"));
            },
        );
    }

    #[test]
    fn a_rejected_stop_keeps_our_number_so_a_retry_still_recognizes_the_audio() {
        with_host(
            reply_with(true, false, IpcResponse::Error("停止が拒まれました".into())),
            |host, calls| {
                checked(host, None);
                assert!(host.cancel_music_check().is_err());
                assert_eq!(host.started_generation.as_deref(), Some("1:2"));
                assert!(host.music_check.is_some());
                // 次の取り消しは、同じ音声を自分のものとして止め、別の音声とは扱わない。
                assert_eq!(
                    host.cancel_music_check().unwrap(),
                    CancelOutcome::RestoredStopped
                );
                assert_eq!(
                    names(calls).iter().filter(|name| **name == "stop").count(),
                    2
                );
            },
        );
    }
}

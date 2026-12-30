//! 音楽鑑賞の「かんたん」の3つの質問、通過の確認、チャンネルを探す、前回正常時との違いの UI。
//!
//! - 診断・経路評価・LKG 差分は `auralyn-core`、状態機械は `auralyn-ui-model` に置き、
//!   このファイルは描画と操作イベントの橋渡しだけに絞る。
//! - 配信・通話（Voice）モードでは音楽用 LKG の読込・退避を行わず、画面にも表示しない。

use std::path::Path;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use auralyn_core::known_good::{
    app_to_record, diff_known_good, KnownGoodDiff, KnownGoodRecord, KnownGoodStore,
};
use auralyn_core::route_eval::{
    evaluate_listening_routes, DiagnosticCode, InputSignalState, OutputGoal, PassThroughAnswer,
    RecommendedAction, RouteGoal, RoutePlan, SourceGoal,
};
use auralyn_core::routing::{
    DeviceKind, EndpointDirection, EndpointId, EndpointState, EnvironmentSnapshot,
};
use auralyn_ui_model::channel_probe::{ChannelProbeSession, ProbeOutcome, ProbePhase, ProbeSample};
use auralyn_ui_model::connect::{Device, DevicesState, Purpose, Saved, StartWith};
use auralyn_ui_model::guided_connect::{
    candidate_start, BlockedStart, CandidateStart, GuidedStart, ManualStart, SourceChoices,
};
use auralyn_ui_model::known_good::{
    FlowingGoodInput, FlowingGoodTracker, PassThroughUi, PASS_THROUGH_DURATION_SECS,
};
use auralyn_ui_model::session::Phase;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::{Disableable as _, Icon, Selectable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::color;
use crate::connect::{app_hint, channel_hint, music_start, trial_hint, RestartNote};
use crate::control::Button;
use crate::i18n::{core, core_with, keys, Lang};
use crate::known_good_file;
use crate::part::{card, note, noted, panel};

/// 通過確認テスト開始時の接続を識別するための鍵（再接続後に別構成へ誤記録しない）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RouteKey {
    pub host: Option<String>,
    pub input_id: Option<String>,
    pub input_name: Option<String>,
    pub output_id: Option<String>,
    pub output_name: Option<String>,
    pub asio_pair: Option<[usize; 2]>,
}

impl RouteKey {
    pub fn from_saved(saved: Option<&Saved>, asio_pair: Option<[usize; 2]>) -> Self {
        Self {
            host: saved.map(|s| s.host.clone()),
            input_id: saved.and_then(|s| s.input_id.clone()),
            input_name: saved.and_then(|s| s.input.clone()),
            output_id: saved.and_then(|s| s.output_id.clone()),
            output_name: saved.and_then(|s| s.output.clone()),
            asio_pair,
        }
    }
}

/// `ConnectAssist::tick` へ渡す現在フレームの状態。
#[derive(Clone, Copy, Debug)]
pub struct AssistTick {
    pub now: Instant,
    pub running: bool,
    pub muted: bool,
    pub output_gain_positive: bool,
    pub fresh_peaks: Option<(f32, f32)>,
    pub window_hidden: bool,
    pub external_freeze: bool,
}

/// 通過確認テスト・チャンネル探索の実行前提。
#[derive(Clone, Copy, Debug)]
pub struct VerifyContext {
    pub running: bool,
    pub muted: bool,
    pub output_gain_positive: bool,
    /// 出力音量を反映できていない。始められない理由を 0% とは言わない。
    pub output_unapplied: bool,
    pub input: InputSignalState,
    pub can_probe_asio: bool,
    pub trial_active: bool,
}

/// 通過確認・チャンネルの探索を始められない理由。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VerifyBlocker {
    /// 音声（探索では ASIO の入力）が動いていない。
    Stopped,
    Trial,
    /// 別の通過確認か探索の途中。
    Verifying,
    Muted,
    OutputZero,
    /// 画面の値は 0% だが、まだ反映できていない。
    OutputUnapplied,
    Silent,
    /// 音がまだ届いていないか、測れていない。
    Unmeasured,
}

impl VerifyContext {
    pub fn can_start_pass_through(&self, verifying: bool) -> bool {
        self.pass_through_blocker(verifying).is_none()
    }

    pub fn can_start_probe(&self, verifying: bool) -> bool {
        self.probe_blocker(verifying).is_none()
    }

    fn pass_through_blocker(&self, verifying: bool) -> Option<VerifyBlocker> {
        if !self.running {
            Some(VerifyBlocker::Stopped)
        } else if let Some(busy) = self.busy(verifying) {
            Some(busy)
        } else if self.muted {
            Some(VerifyBlocker::Muted)
        } else if !self.output_gain_positive {
            Some(if self.output_unapplied {
                VerifyBlocker::OutputUnapplied
            } else {
                VerifyBlocker::OutputZero
            })
        } else {
            match self.input {
                InputSignalState::Present => None,
                InputSignalState::Silent => Some(VerifyBlocker::Silent),
                InputSignalState::Unmeasured => Some(VerifyBlocker::Unmeasured),
            }
        }
    }

    fn probe_blocker(&self, verifying: bool) -> Option<VerifyBlocker> {
        if !self.running || !self.can_probe_asio {
            Some(VerifyBlocker::Stopped)
        } else {
            self.busy(verifying)
        }
    }

    fn busy(&self, verifying: bool) -> Option<VerifyBlocker> {
        if self.trial_active {
            Some(VerifyBlocker::Trial)
        } else {
            verifying.then_some(VerifyBlocker::Verifying)
        }
    }
}

/// 「かんたん」で始められるかを決める、いまの接続の状態。
#[derive(Clone, Copy)]
pub struct StartContext<'a> {
    pub phase: Phase,
    pub locked: bool,
    pub trial_active: bool,
    /// 動いている接続。停止中は保存した接続。
    pub saved: Option<&'a Saved>,
    /// ページの開始を主ボタンにするか。
    pub primary: bool,
    pub devices: &'a [Device],
    pub devices_state: DevicesState,
}

/// 画面からの操作通知（`MainView` が受け取ってエンジン命令や設定保存を実行する）。
#[derive(Clone, Debug)]
pub enum AssistAction {
    RefreshEnvironment,
    SelectSource(SourceGoal),
    SelectOutput(OutputGoal),
    /// おすすめのつなぎ方で開始する。
    Start(StartWith),
    /// おすすめのつなぎ方で決まらない項目を、詳細設定で選んでもらう。
    ContinueManually(ManualStart),
    StartPassThrough,
    CancelPassThrough,
    AnswerPassThrough(PassThroughAnswer),
    StartProbe,
    VerifySingleWithPause,
    MarkProbePaused,
    MarkProbeResumed,
    CancelProbe,
    UseProbePair([usize; 2]),
    RescanDevices,
}

/// 音楽鑑賞の接続支援・通過確認・探索・LKG 復旧の状態。
pub struct ConnectAssist {
    snapshot: Option<EnvironmentSnapshot>,
    source: SourceGoal,
    /// 「何を聴きたいですか？」の候補。
    sources: SourceChoices,
    output: OutputGoal,
    /// かんたんから最後に頼んだ開始。
    guided: Option<GuidedStart>,
    /// `guided` の開始の結果を待っている。
    guided_pending: bool,
    pass_through: PassThroughUi,
    pass_through_route: Option<RouteKey>,
    next_test_id: u64,
    probe: Option<ChannelProbeSession>,
    /// 探索開始後に待つ新世代の基準（`generation > min_gen` の最初のサンプルで同期確定）。
    probe_awaiting_generation_gt: Option<u64>,
    last_scan_generation: u64,
    known_good: KnownGoodStore,
    known_good_quarantined: bool,
    known_good_writable: bool,
    flowing_tracker: FlowingGoodTracker,
}

impl ConnectAssist {
    /// Voice 起動時は音楽用 `gpui_known_good.json` の読込・退避を行わない。
    pub fn new(config_dir: &Path, music: bool) -> Self {
        let (known_good, known_good_quarantined, known_good_writable) = if music {
            let loaded = known_good_file::load(config_dir, Purpose::Music);
            (loaded.store, loaded.quarantined, loaded.writable)
        } else {
            (KnownGoodStore::default(), false, false)
        };
        Self {
            snapshot: None,
            source: SourceGoal::SystemBus,
            sources: SourceChoices::default(),
            output: OutputGoal::CurrentActiveOutput,
            guided: None,
            guided_pending: false,
            pass_through: PassThroughUi::Idle,
            pass_through_route: None,
            next_test_id: 1,
            probe: None,
            probe_awaiting_generation_gt: None,
            last_scan_generation: 0,
            known_good,
            known_good_quarantined,
            known_good_writable,
            flowing_tracker: FlowingGoodTracker::default(),
        }
    }

    pub fn reload_known_good(&mut self, config_dir: &Path) {
        let loaded = known_good_file::load(config_dir, Purpose::Music);
        self.known_good = loaded.store;
        self.known_good_quarantined = loaded.quarantined;
        self.known_good_writable = loaded.writable;
        self.flowing_tracker.reset();
    }

    pub fn set_snapshot(&mut self, snapshot: EnvironmentSnapshot) {
        self.sources
            .observe(&snapshot.sessions, selected_app(&self.source));
        self.snapshot = Some(snapshot);
    }

    /// 接続を開いた・「再確認」を押した。次の観測で、聴きたいアプリの候補を並べ直す。
    pub fn rearrange_sources(&mut self) {
        self.sources.rearrange();
    }

    pub fn snapshot(&self) -> Option<&EnvironmentSnapshot> {
        self.snapshot.as_ref()
    }

    /// 現在のセッションで確定した通過確認テストの回答（未回答・実行中・失敗時は `None`）。
    pub fn pass_through_answer(&self) -> Option<PassThroughAnswer> {
        match self.pass_through {
            PassThroughUi::Answered(ans) => Some(ans),
            _ => None,
        }
    }

    pub fn set_source(&mut self, source: SourceGoal) {
        self.source = source;
    }

    pub fn set_output(&mut self, output: OutputGoal) {
        self.output = output;
    }

    /// いまの選択での開始を頼んだ。
    pub fn starting(&mut self, start: &StartWith) {
        self.guided = Some(GuidedStart {
            start: start.clone(),
            source: self.source.clone(),
            output: self.output.clone(),
        });
        self.guided_pending = true;
    }

    /// 頼んだ開始が失敗した、または音声が止まった。
    pub fn start_failed(&mut self) {
        self.guided_pending = false;
    }

    /// 接続が動き始めた。かんたんから頼んだ開始の結果で、いまの選択に効いていれば `true`。
    /// 帯などから始めたものは、前にかんたんで始めた接続と同じでも `false`。
    pub fn choice_started(&mut self, running: Option<&Saved>) -> bool {
        std::mem::take(&mut self.guided_pending)
            && running
                .zip(self.guided.as_ref())
                .is_some_and(|(running, guided)| {
                    guided.settles(running, &self.source, &self.output)
                })
    }

    /// チャンネル探索・通過確認テスト中は LKG の自動記録を凍結する。
    pub fn is_freezing_lkg(&self) -> bool {
        self.pass_through.is_busy() || self.probe_active()
    }

    pub fn pass_through_active(&self) -> bool {
        matches!(
            self.pass_through,
            PassThroughUi::Starting { .. }
                | PassThroughUi::Attenuating { .. }
                | PassThroughUi::AwaitingAnswer { .. }
        )
    }

    pub fn probe_active(&self) -> bool {
        self.probe
            .as_ref()
            .is_some_and(|p| !matches!(p.phase(), ProbePhase::Finished(_)))
    }

    /// 通過確認テストの開始 ID を払い出し、開始時の接続鍵を紐付けて `Starting` へ進める。
    pub fn begin_pass_through(&mut self, route_key: RouteKey) -> (u64, u32) {
        let id = self.next_test_id;
        self.next_test_id = self.next_test_id.wrapping_add(1).max(1);
        self.pass_through_route = Some(route_key);
        self.pass_through.begin(id);
        (id, PASS_THROUGH_DURATION_SECS)
    }

    pub fn on_pass_through_started(
        &mut self,
        test_id: u64,
        result: Result<(), String>,
        now: Instant,
    ) {
        if result.is_err() {
            self.pass_through_route = None;
        }
        self.pass_through
            .on_started(test_id, result, PASS_THROUGH_DURATION_SECS, now);
    }

    /// 回答を受け付け、開始時の接続と一致している場合だけ `should_record_verified == true` を返す。
    pub fn answer_pass_through(
        &mut self,
        answer: PassThroughAnswer,
        current_route: &RouteKey,
    ) -> (bool, bool) {
        if self.probe_active() {
            return (false, false);
        }
        if !self.pass_through.answer(answer) {
            return (false, false);
        }
        let route_matches = self
            .pass_through_route
            .take()
            .is_some_and(|started| started == *current_route);
        let should_record = route_matches && answer == PassThroughAnswer::ClearlyQuieter;
        (true, should_record)
    }

    pub fn interrupt_pass_through(&mut self) {
        self.pass_through_route = None;
        self.pass_through.interrupt();
    }

    pub fn reset_pass_through(&mut self) {
        self.pass_through_route = None;
        self.pass_through.reset();
    }

    /// 再接続・入力ペア変更・開始完了・停止時にテスト回答・探索・60 秒積算をすべて初期化する。
    pub fn on_route_changed(&mut self) {
        self.pass_through_route = None;
        self.pass_through.reset();
        self.probe = None;
        self.probe_awaiting_generation_gt = None;
        self.flowing_tracker.reset();
    }

    /// チャンネル探索を開始し、現在の世代より新しい世代の最初のサンプルで同期を確定する。
    pub fn start_probe(&mut self, now: Instant) {
        self.probe_awaiting_generation_gt = Some(self.last_scan_generation);
        self.probe = Some(ChannelProbeSession::start(self.last_scan_generation, now));
    }

    pub fn verify_single_with_pause(&mut self, now: Instant) {
        if let Some(probe) = &mut self.probe {
            probe.verify_single_with_pause(now);
        }
    }

    pub fn mark_probe_paused(&mut self, now: Instant) {
        if let Some(probe) = &mut self.probe {
            probe.mark_paused(now);
        }
    }

    pub fn mark_probe_resumed(&mut self, now: Instant) {
        if let Some(probe) = &mut self.probe {
            probe.mark_resumed(now);
        }
    }

    pub fn cancel_probe(&mut self) {
        if let Some(probe) = &mut self.probe {
            probe.cancel();
        }
        self.probe = None;
        self.probe_awaiting_generation_gt = None;
    }

    pub fn ingest_channel_sample(
        &mut self,
        generation: u64,
        seq: u64,
        peaks: &[f32],
        now: Instant,
    ) -> bool {
        if generation > self.last_scan_generation {
            self.last_scan_generation = generation;
        }
        let Some(probe) = &mut self.probe else {
            return false;
        };
        // 探索開始後に新しい世代が届いた最初のサンプルで同期を確定し、以後は旧世代を拒否する。
        if let Some(min_gen) = self.probe_awaiting_generation_gt {
            if generation > min_gen {
                *probe = ChannelProbeSession::start(generation, now);
                self.probe_awaiting_generation_gt = None;
            } else {
                return false;
            }
        }
        probe.ingest(
            ProbeSample {
                stream_generation: generation,
                seq,
                peaks,
            },
            now,
        );
        true
    }

    /// 毎フレームの状態進行。`fresh_peaks` は新着メーター通知が届いたフレームだけ `Some((in, out))` を渡す。
    /// 非表示中や通知途絶時は `None` とし、古いピーク値での 60 秒積算を防ぐ。
    /// `external_freeze` が真（バッファ段階試行中など）の間も LKG 自動更新を凍結する。
    pub fn tick(&mut self, input: AssistTick) -> bool {
        self.pass_through.tick(input.now);
        if let Some(probe) = &mut self.probe {
            probe.tick(input.now);
        }
        if input.window_hidden || !input.running {
            self.flowing_tracker.reset();
            return false;
        }
        let Some((input_peak, output_peak)) = input.fresh_peaks else {
            return false;
        };
        self.flowing_tracker.update(
            FlowingGoodInput {
                running: input.running,
                muted: input.muted,
                output_gain_positive: input.output_gain_positive,
                frozen: self.is_freezing_lkg() || input.external_freeze,
                input_peak,
                output_peak,
            },
            input.now,
        )
    }

    pub fn on_audio_stopped(&mut self) {
        self.start_failed();
        self.on_route_changed();
    }

    pub fn record_verified(
        &mut self,
        config_dir: &Path,
        saved: Option<&Saved>,
        asio_pair: Option<[usize; 2]>,
        external_freeze: bool,
    ) {
        if external_freeze || self.is_freezing_lkg() {
            log::info!("試行・検証中のため last_verified_good の更新を凍結しました");
            return;
        }
        if !self.known_good_writable {
            log::warn!("gpui_known_good.json が読取不能状態のため保存を見送りました");
            return;
        }
        let Some(record) = self.build_record(saved, asio_pair) else {
            return;
        };
        self.known_good.record_verified(record);
        if let Err(err) = known_good_file::save(config_dir, Purpose::Music, &self.known_good) {
            log::warn!("gpui_known_good.json の保存に失敗しました: {err}");
        }
    }

    pub fn record_flowing(
        &mut self,
        config_dir: &Path,
        saved: Option<&Saved>,
        asio_pair: Option<[usize; 2]>,
    ) {
        if !self.known_good_writable {
            return;
        }
        let Some(record) = self.build_record(saved, asio_pair) else {
            return;
        };
        self.known_good.record_flowing(record);
        if let Err(err) = known_good_file::save(config_dir, Purpose::Music, &self.known_good) {
            log::warn!("gpui_known_good.json の保存に失敗しました: {err}");
        }
    }

    fn build_record(
        &self,
        saved: Option<&Saved>,
        asio_pair: Option<[usize; 2]>,
    ) -> Option<KnownGoodRecord> {
        let saved = saved?;
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis().min(u128::from(u64::MAX)) as u64)
            .unwrap_or(0);
        let default_render = self.snapshot.as_ref().and_then(|snap| {
            snap.endpoints.iter().find(|ep| {
                ep.direction == EndpointDirection::Render
                    && ep.state == EndpointState::Active
                    && ep.is_default
            })
        });
        // かんたんで選んだだけのアプリは、動いている接続のアプリではない。
        let selected = saved
            .app
            .as_ref()
            .map(|app| app.key.as_str())
            .or_else(|| self.guided.as_ref()?.app_on(saved));
        let chosen_session = self.snapshot.as_ref().and_then(|snap| {
            let device = saved.input.as_deref().filter(|_| saved.app.is_none());
            app_to_record(snap, device, selected)
        });
        let host = saved.host.clone();
        Some(KnownGoodRecord {
            recorded_at_unix_ms: now_ms,
            host: host.clone(),
            input_id: saved
                .input_id
                .as_deref()
                .map(|id| EndpointId::from_device_id(id, Some(&host))),
            input_name: saved.input.clone(),
            output_id: saved
                .output_id
                .as_deref()
                .map(|id| EndpointId::from_device_id(id, Some(&host))),
            output_name: saved.output.clone(),
            input_pair: asio_pair.map(|[l, r]| [l as u16 + 1, r as u16 + 1]),
            sample_rate_hz: saved.sample_rate,
            buffer_size: saved.buffer_size,
            default_render_id: default_render.map(|ep| ep.id.clone()),
            default_render_name: default_render.map(|ep| ep.name.clone()),
            active_app_name: chosen_session.map(|s| s.name.clone()),
            active_app_endpoint_id: chosen_session.map(|s| s.endpoint_id.clone()),
            active_app_endpoint_name: chosen_session.map(|s| s.endpoint_name.clone()),
        })
    }

    /// 確認中・確認の結果・前回正常時との違い。出すものが無ければ `None`。
    /// 確認の入口と「再確認」は上の接続マップにあるので、ここには置かない。
    /// `app_key` は、アプリの音声を取り込む接続のそのアプリ。
    /// `map_offers_pass` は、接続マップの次の1手が「通過を確認」か。そのときは結果のカードに同じボタンを重ねない。
    pub fn render_status(
        &self,
        lang: Lang,
        ctx: VerifyContext,
        app_key: Option<&str>,
        map_offers_pass: bool,
        restart: RestartNote,
        on_action: impl Fn(AssistAction, &mut Window, &mut App) + Clone + 'static,
    ) -> Option<AnyElement> {
        let pass = (self.pass_through != PassThroughUi::Idle).then(|| {
            self.render_pass_card(lang, ctx, map_offers_pass, on_action.clone())
                .into_any_element()
        });
        let probe = self.probe.as_ref().map(|probe| {
            self.render_probe_card(lang, probe, ctx, restart, on_action)
                .into_any_element()
        });
        let input_silent = ctx.input == InputSignalState::Silent;
        let changes = (!ctx.running || input_silent)
            .then(|| {
                let diffs = diff_known_good(
                    self.known_good.preferred()?,
                    self.snapshot.as_ref()?,
                    ctx.running && input_silent,
                    app_key,
                );
                (!diffs.is_empty()).then(|| render_changes(lang, &diffs).into_any_element())
            })
            .flatten();
        let quarantined = self
            .known_good_quarantined
            .then(|| note(core(lang, keys::MUSIC_LKG_QUARANTINED)).into_any_element());

        // 答えや操作を待っているものを先に、済んだ結果は違いの後に出す。
        let checks = [pass, probe].into_iter().flatten();
        let cards: Vec<AnyElement> = if self.pass_through_active() || self.probe_active() {
            quarantined
                .into_iter()
                .chain(checks)
                .chain(changes)
                .collect()
        } else {
            quarantined
                .into_iter()
                .chain(changes)
                .chain(checks)
                .collect()
        };
        (!cards.is_empty()).then(|| {
            div()
                .flex()
                .flex_col()
                .gap_3()
                .children(cards)
                .into_any_element()
        })
    }

    /// いまの選択に合うおすすめのつなぎ方。機器を確かめ終わるまでは `None`。
    fn plan(&self) -> Option<RoutePlan> {
        self.snapshot.as_ref().map(|snapshot| {
            evaluate_listening_routes(
                snapshot,
                &RouteGoal {
                    source: self.source.clone(),
                    output: self.output.clone(),
                    target_sample_rate_hz: Some(48_000),
                },
            )
        })
    }

    /// 詳細設定の欄へ引き継ぐ、いまの選択に合うつなぎ方。始められないものは引き継がない。
    pub fn hand_over(&self, devices: &[Device], state: DevicesState) -> Option<ManualStart> {
        let recommended = self.plan()?.recommended?;
        candidate_start(&recommended, devices, state).hand_over()
    }

    /// 「かんたん」の中身：聴きたいもの、聴く機器、おすすめのつなぎ方。
    pub fn render_guided(
        &self,
        lang: Lang,
        start: StartContext,
        on_action: impl Fn(AssistAction, &mut Window, &mut App) + Clone + 'static,
    ) -> impl IntoElement {
        let mut body = panel();

        // Step 1: 何を聴きたいですか？
        let mut step1_row = div().flex().flex_wrap().gap_1p5();
        let bus_selected = matches!(self.source, SourceGoal::SystemBus);
        step1_row = step1_row.child(choice_button(
            "music-step1-bus",
            core(lang, keys::MUSIC_ASSIST_SYSTEM_BUS).to_string(),
            bus_selected,
            {
                let on_action = on_action.clone();
                move |window, cx| {
                    on_action(
                        AssistAction::SelectSource(SourceGoal::SystemBus),
                        window,
                        cx,
                    )
                }
            },
        ));
        let selected = selected_app(&self.source);
        for choice in self.sources.shown(selected) {
            let goal = SourceGoal::App {
                app_key: choice.key.clone(),
                app_name: choice.name.clone(),
            };
            // 鳴り始め・曲間で札の幅が変わらないよう、印の場所はいつも取る。
            let mark =
                Icon::new(IconName::AudioLines).when(!choice.sounding, |mark| mark.invisible());
            let on_action = on_action.clone();
            step1_row = step1_row.child(
                choice_button(
                    SharedString::from(format!("music-step1-app-{}", choice.key)),
                    choice.name.clone(),
                    selected == Some(choice.key.as_str()),
                    move |window, cx| {
                        on_action(AssistAction::SelectSource(goal.clone()), window, cx)
                    },
                )
                .icon(mark)
                .when(choice.sounding, |button| {
                    button.tooltip(core(lang, keys::MUSIC_ASSIST_PLAYING_TAG))
                }),
            );
        }
        body = body.child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(core(lang, keys::MUSIC_ASSIST_STEP1)),
                )
                .child(step1_row),
        );

        // Step 2: どこから聴きたいですか？
        let mut step2_row = div().flex().flex_wrap().gap_1p5();
        let current_selected = matches!(self.output, OutputGoal::CurrentActiveOutput);
        step2_row = step2_row.child(choice_button(
            "music-step2-current",
            core(lang, keys::MUSIC_ASSIST_CURRENT_OUTPUT).to_string(),
            current_selected,
            {
                let on_action = on_action.clone();
                move |window, cx| {
                    on_action(
                        AssistAction::SelectOutput(OutputGoal::CurrentActiveOutput),
                        window,
                        cx,
                    )
                }
            },
        ));
        if let Some(snap) = &self.snapshot {
            let physicals: Vec<_> = snap
                .endpoints
                .iter()
                .filter(|ep| {
                    ep.direction == EndpointDirection::Render
                        && ep.state == EndpointState::Active
                        && ep.kind == DeviceKind::Physical
                })
                .take(6)
                .collect();
            for (idx, ep) in physicals.into_iter().enumerate() {
                let selected = matches!(
                    &self.output,
                    OutputGoal::Endpoint { id, .. } if *id == ep.id
                );
                let goal = OutputGoal::Endpoint {
                    id: ep.id.clone(),
                    name: ep.name.clone(),
                };
                step2_row = step2_row.child(choice_button(
                    ElementId::NamedInteger("music-step2-out".into(), idx as u64),
                    ep.name.clone(),
                    selected,
                    {
                        let on_action = on_action.clone();
                        move |window, cx| {
                            on_action(AssistAction::SelectOutput(goal.clone()), window, cx)
                        }
                    },
                ));
            }
        }
        body = body.child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(core(lang, keys::MUSIC_ASSIST_STEP2)),
                )
                .child(step2_row),
        );

        // Step 3: おすすめのつなぎ方
        let mut step3 = div().flex().flex_col().gap_1p5().child(
            div()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .child(core(lang, keys::MUSIC_ASSIST_STEP3)),
        );

        if let Some(plan) = self.plan() {
            if let Some(rec) = plan.recommended {
                step3 = step3.child(div().text_sm().child(route_text(
                    rec.input_name.as_deref(),
                    rec.output_name.as_deref(),
                )));
                for issue in &rec.checklist {
                    if let Some(text) =
                        format_checklist_issue(lang, issue.code, issue.recommended_action.as_ref())
                    {
                        step3 = step3.child(note(text));
                    }
                }
                let candidate = candidate_start(&rec, start.devices, start.devices_state).guard(
                    start.phase,
                    start.saved,
                    start.locked,
                    start.trial_active,
                );
                step3 = step3.child(render_start(lang, candidate, &start, on_action));
            } else if plan.fallback.is_some() {
                step3 = step3.child(note(core(lang, keys::MUSIC_ASSIST_NO_VIRTUAL)));
            }
        } else {
            step3 = step3.child(note(core(lang, keys::MUSIC_ROUTE_LOADING)));
        }
        body.child(step3)
    }

    /// 通過確認の途中と結果。
    fn render_pass_card(
        &self,
        lang: Lang,
        ctx: VerifyContext,
        map_offers_pass: bool,
        on_action: impl Fn(AssistAction, &mut Window, &mut App) + Clone + 'static,
    ) -> impl IntoElement {
        let blocker = ctx.pass_through_blocker(self.probe_active() || self.pass_through_active());
        let reason = blocker.map(|blocker| blocked_text(lang, blocker));
        let retry = (!map_offers_pass).then(|| {
            let on_action = on_action.clone();
            let button = Button::new("music-pass-retry")
                .label(core(lang, keys::MUSIC_MAP_ACTION_PASS))
                .outline()
                .small()
                .disabled(blocker.is_some())
                .on_click(move |_, window, cx| {
                    on_action(AssistAction::StartPassThrough, window, cx)
                });
            noted(button, reason.clone())
        });
        let mut pass_box = div()
            .flex()
            .flex_col()
            .gap_1p5()
            .child(note(core(lang, keys::MUSIC_PASS_NOTE)));

        let now = Instant::now();
        match &self.pass_through {
            PassThroughUi::Idle => {}
            PassThroughUi::Failed(err) => {
                let text = if err == "not_running" {
                    core(lang, keys::REASON_START_AUDIO).to_string()
                } else {
                    err.clone()
                };
                // ボタンの理由と同じ文は重ねない。
                pass_box = pass_box
                    .children((reason.as_ref() != Some(&text)).then(|| note(text)))
                    .children(retry);
            }
            PassThroughUi::Starting { .. } => {
                pass_box = pass_box.child(note(core(lang, keys::MUSIC_PASS_STARTING)));
            }
            PassThroughUi::Attenuating { .. } | PassThroughUi::AwaitingAnswer { .. } => {
                if let Some(secs) = self.pass_through.remaining_secs(now) {
                    pass_box = pass_box.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(div().text_sm().child(core_with(
                                lang,
                                keys::MUSIC_PASS_ATTENUATING,
                                &[("secs", &secs)],
                            )))
                            .child(
                                Button::new("music-pass-restore")
                                    .label(core(lang, keys::MUSIC_PASS_RESTORE_NOW))
                                    .outline()
                                    .small()
                                    .on_click({
                                        let on_action = on_action.clone();
                                        move |_, window, cx| {
                                            on_action(AssistAction::CancelPassThrough, window, cx)
                                        }
                                    }),
                            ),
                    );
                }
                pass_box = pass_box
                    .child(div().text_sm().child(core(lang, keys::MUSIC_PASS_ASK)))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_1p5()
                            .child(pass_answer_button(
                                "music-pass-clear",
                                core(lang, keys::MUSIC_PASS_CLEAR),
                                PassThroughAnswer::ClearlyQuieter,
                                on_action.clone(),
                            ))
                            .child(pass_answer_button(
                                "music-pass-slight",
                                core(lang, keys::MUSIC_PASS_SLIGHT),
                                PassThroughAnswer::SlightlyQuieter,
                                on_action.clone(),
                            ))
                            .child(pass_answer_button(
                                "music-pass-none",
                                core(lang, keys::MUSIC_PASS_NONE),
                                PassThroughAnswer::NoChange,
                                on_action.clone(),
                            ))
                            .child(pass_answer_button(
                                "music-pass-unsure",
                                core(lang, keys::MUSIC_PASS_UNSURE),
                                PassThroughAnswer::Unsure,
                                on_action.clone(),
                            )),
                    );
            }
            PassThroughUi::Answered(ans) => {
                let key = match ans {
                    PassThroughAnswer::ClearlyQuieter => keys::MUSIC_PASS_RESULT_OK,
                    PassThroughAnswer::SlightlyQuieter => keys::MUSIC_PASS_RESULT_DOUBLE,
                    PassThroughAnswer::NoChange => keys::MUSIC_PASS_RESULT_NONE,
                    PassThroughAnswer::Unsure => keys::MUSIC_PASS_RESULT_UNSURE,
                };
                pass_box = pass_box.child(note(core(lang, key))).children(retry);
            }
        }
        card(core(lang, keys::MUSIC_PASS_TITLE), div(), pass_box).icon(IconName::Check)
    }

    /// チャンネルの探索の途中と結果。`restart` は見つけた組に替えるボタンの添え書き。
    fn render_probe_card(
        &self,
        lang: Lang,
        probe: &ChannelProbeSession,
        ctx: VerifyContext,
        restart: RestartNote,
        on_action: impl Fn(AssistAction, &mut Window, &mut App) + Clone + 'static,
    ) -> impl IntoElement {
        let blocker = ctx.probe_blocker(self.pass_through_active() || self.probe_active());
        let mut box_el = div().flex().flex_col().gap_1p5();
        let use_pair = |id: ElementId, pair: [usize; 2]| {
            let on_action = on_action.clone();
            Button::new(id)
                .label(core_with(
                    lang,
                    keys::MUSIC_PROBE_USE_PAIR,
                    &[("left", &(pair[0] + 1)), ("right", &(pair[1] + 1))],
                ))
                .small()
                .disabled(restart.blocked)
                .on_click(move |_, window, cx| {
                    on_action(AssistAction::UseProbePair(pair), window, cx)
                })
        };
        let restart_text = note(restart.text.clone());

        let cancel_btn = Button::new("music-probe-cancel")
            .label(core(lang, keys::MUSIC_PROBE_CANCEL))
            .ghost()
            .small()
            .on_click({
                let on_action = on_action.clone();
                move |_, window, cx| on_action(AssistAction::CancelProbe, window, cx)
            });

        match probe.phase() {
            ProbePhase::ObservingPlayback { .. } => {
                box_el = box_el
                    .child(note(core(lang, keys::MUSIC_PROBE_PLAYING)))
                    .child(cancel_btn);
            }
            ProbePhase::SingleCandidateReady(ev) => {
                box_el = box_el
                    .child(note(core_with(
                        lang,
                        keys::MUSIC_PROBE_SINGLE_FOUND,
                        &[("left", &(ev.pair[0] + 1)), ("right", &(ev.pair[1] + 1))],
                    )))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_1p5()
                            .child(use_pair("music-probe-use-single".into(), ev.pair).primary())
                            .child(
                                Button::new("music-probe-verify-pause")
                                    .label(core(lang, keys::MUSIC_PROBE_VERIFY_PAUSE))
                                    .outline()
                                    .small()
                                    .on_click({
                                        let on_action = on_action.clone();
                                        move |_, window, cx| {
                                            on_action(
                                                AssistAction::VerifySingleWithPause,
                                                window,
                                                cx,
                                            )
                                        }
                                    }),
                            )
                            .child(cancel_btn),
                    )
                    .child(restart_text);
            }
            ProbePhase::AwaitingPause { .. } => {
                box_el = box_el
                    .child(note(core(lang, keys::MUSIC_PROBE_PAUSE_PROMPT)))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_1p5()
                            .child(
                                Button::new("music-probe-paused")
                                    .label(core(lang, keys::MUSIC_PROBE_MARKED_PAUSED))
                                    .primary()
                                    .small()
                                    .on_click({
                                        let on_action = on_action.clone();
                                        move |_, window, cx| {
                                            on_action(AssistAction::MarkProbePaused, window, cx)
                                        }
                                    }),
                            )
                            .child(cancel_btn),
                    );
            }
            ProbePhase::MeasuringPause { .. } => {
                box_el = box_el
                    .child(note(core(lang, keys::MUSIC_PROBE_MEASURING_PAUSE)))
                    .child(cancel_btn);
            }
            ProbePhase::AwaitingResume { .. } => {
                box_el = box_el
                    .child(note(core(lang, keys::MUSIC_PROBE_RESUME_PROMPT)))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_1p5()
                            .child(
                                Button::new("music-probe-resumed")
                                    .label(core(lang, keys::MUSIC_PROBE_MARKED_RESUMED))
                                    .primary()
                                    .small()
                                    .on_click({
                                        let on_action = on_action.clone();
                                        move |_, window, cx| {
                                            on_action(AssistAction::MarkProbeResumed, window, cx)
                                        }
                                    }),
                            )
                            .child(cancel_btn),
                    );
            }
            ProbePhase::MeasuringResume { .. } => {
                box_el = box_el
                    .child(note(core(lang, keys::MUSIC_PROBE_MEASURING_RESUME)))
                    .child(cancel_btn);
            }
            ProbePhase::Finished(outcome) => match outcome {
                ProbeOutcome::ConfirmedSingle(ev) | ProbeOutcome::SingleCandidate(ev) => {
                    box_el = box_el
                        .child(note(core_with(
                            lang,
                            keys::MUSIC_PROBE_CONFIRMED,
                            &[("left", &(ev.pair[0] + 1)), ("right", &(ev.pair[1] + 1))],
                        )))
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap_1p5()
                                .child(
                                    use_pair("music-probe-use-confirmed".into(), ev.pair).primary(),
                                )
                                .child(cancel_btn),
                        )
                        .child(restart_text);
                }
                ProbeOutcome::MultipleCandidates(list) => {
                    let mut row = div().flex().flex_wrap().gap_1p5();
                    for (idx, ev) in list.iter().enumerate() {
                        let id =
                            ElementId::NamedInteger("music-probe-use-multi".into(), idx as u64);
                        row = row.child(use_pair(id, ev.pair).outline());
                    }
                    row = row.child(cancel_btn);
                    box_el = box_el
                        .child(note(core(lang, keys::MUSIC_PROBE_MULTIPLE)))
                        .child(row)
                        .child(restart_text);
                }
                ProbeOutcome::NoSignalDetected => {
                    box_el = box_el
                        .child(note(core(lang, keys::MUSIC_PROBE_NO_SIGNAL)))
                        .child(probe_retry_row(lang, blocker, on_action, cancel_btn));
                }
                ProbeOutcome::NoTelemetry => {
                    box_el = box_el
                        .child(note(core(lang, keys::MUSIC_PROBE_NO_TELEMETRY)))
                        .child(probe_retry_row(lang, blocker, on_action, cancel_btn));
                }
                ProbeOutcome::NoCorrelatedPair => {
                    box_el = box_el
                        .child(note(core(lang, keys::MUSIC_PROBE_NO_MATCH)))
                        .child(probe_retry_row(lang, blocker, on_action, cancel_btn));
                }
                ProbeOutcome::TimedOut => {
                    box_el = box_el
                        .child(note(core(lang, keys::MUSIC_PROBE_TIMEOUT)))
                        .child(probe_retry_row(lang, blocker, on_action, cancel_btn));
                }
                ProbeOutcome::Cancelled => {
                    box_el = box_el.child(noted(
                        probe_again("music-probe-restart", lang, blocker, on_action),
                        blocker.map(|blocker| blocked_text(lang, blocker)),
                    ));
                }
            },
        }
        card(core(lang, keys::MUSIC_PROBE_TITLE), div(), box_el).icon(IconName::Check)
    }
}

fn probe_retry_row(
    lang: Lang,
    blocker: Option<VerifyBlocker>,
    on_action: impl Fn(AssistAction, &mut Window, &mut App) + 'static,
    cancel_btn: Button,
) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap_1p5()
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap_1p5()
                .child(probe_again("music-probe-retry", lang, blocker, on_action))
                .child(cancel_btn),
        )
        .children(blocker.map(|blocker| note(blocked_text(lang, blocker))))
}

fn probe_again(
    id: &'static str,
    lang: Lang,
    blocker: Option<VerifyBlocker>,
    on_action: impl Fn(AssistAction, &mut Window, &mut App) + 'static,
) -> Button {
    Button::new(id)
        .label(core(lang, keys::MUSIC_MAP_ACTION_PROBE))
        .outline()
        .small()
        .disabled(blocker.is_some())
        .on_click(move |_, window, cx| on_action(AssistAction::StartProbe, window, cx))
}

fn blocked_text(lang: Lang, blocker: VerifyBlocker) -> String {
    let key = match blocker {
        VerifyBlocker::Stopped => keys::REASON_START_AUDIO,
        VerifyBlocker::Trial => return trial_hint(lang),
        VerifyBlocker::Verifying => keys::MUSIC_TRIAL_VERIFYING,
        VerifyBlocker::Muted => keys::MUSIC_MAP_NEXT_MUTED,
        VerifyBlocker::OutputZero => keys::MUSIC_MAP_NEXT_GAIN_ZERO,
        VerifyBlocker::OutputUnapplied => keys::MUSIC_MAP_NEXT_UNAPPLIED,
        VerifyBlocker::Silent => keys::MUSIC_LKG_SILENT,
        VerifyBlocker::Unmeasured => keys::MUSIC_MAP_NEXT_AWAITING,
    };
    core(lang, key).to_owned()
}

/// おすすめの経路の1行。入力と出力が同じ機器（Voicemeeter の Insert）なら名前は1回だけ出す。
fn route_text(input: Option<&str>, output: Option<&str>) -> String {
    match (input, output) {
        (Some(input), Some(output)) if input != output => format!("{input} → {output}"),
        (input, output) => input.or(output).unwrap_or("-").to_string(),
    }
}

/// おすすめのつなぎ方のボタンと、押せない理由・続きで選ぶもの・押すと起きること。
fn render_start(
    lang: Lang,
    candidate: CandidateStart,
    context: &StartContext,
    on_action: impl Fn(AssistAction, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let reason = start_note(lang, &candidate, context.phase);
    let button = music_start("music-assist-start", lang, context.phase, context.primary);
    let (button, action) = match candidate {
        CandidateStart::Ready(start) => (button, Some(AssistAction::Start(start))),
        CandidateStart::Manual(start) => (
            button
                .label(core(lang, keys::MUSIC_ASSIST_CONTINUE_MANUALLY))
                .icon(IconName::ChevronRight),
            Some(AssistAction::ContinueManually(start)),
        ),
        CandidateStart::Blocked(_) => (button, None),
    };
    noted(
        button
            .disabled(action.is_none())
            .on_click(move |_, window, cx| {
                if let Some(action) = action.clone() {
                    on_action(action, window, cx);
                }
            }),
        reason,
    )
}

/// ボタンの横に出す1行。押せない理由、続きで選ぶもの、または動作中に押すと起きること。
fn start_note(lang: Lang, start: &CandidateStart, phase: Phase) -> Option<String> {
    let blocked = match start {
        CandidateStart::Ready(_) => {
            return phase
                .running()
                .then(|| core(lang, keys::MUSIC_CUTS_OUT).to_string());
        }
        CandidateStart::Manual(ManualStart::App { .. }) => return Some(app_hint(lang)),
        CandidateStart::Manual(ManualStart::Insert { .. }) => return Some(channel_hint(lang)),
        CandidateStart::Manual(ManualStart::Devices { .. }) => return None,
        CandidateStart::Blocked(blocked) => blocked,
    };
    Some(match blocked {
        BlockedStart::DevicesLoading => core(lang, keys::MUSIC_ASSIST_DEVICES_LOADING).to_string(),
        BlockedStart::DeviceNotListed { name } => core_with(
            lang,
            keys::MUSIC_ASSIST_DEVICE_MISSING,
            &[
                ("name", name),
                ("refresh", &core(lang, keys::MUSIC_MAP_ACTION_REFRESH)),
            ],
        ),
        BlockedStart::VoicemeeterNotRunning => {
            core(lang, keys::MUSIC_ASSIST_VM_NOT_RUNNING).to_string()
        }
        BlockedStart::CableLoop => core(lang, keys::REASON_CABLE_LOOP).to_string(),
        BlockedStart::Busy => core(lang, keys::MUSIC_REASON_BUSY).to_string(),
        BlockedStart::BufferTrial => trial_hint(lang),
        BlockedStart::Unchanged => core(lang, keys::REASON_UNCHANGED).to_string(),
        BlockedStart::Locked => core(lang, keys::REASON_LOCKED).to_string(),
    })
}

fn selected_app(source: &SourceGoal) -> Option<&str> {
    match source {
        SourceGoal::App { app_key, .. } => Some(app_key),
        SourceGoal::SystemBus => None,
    }
}

fn choice_button(
    id: impl Into<ElementId>,
    label: String,
    selected: bool,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> Button {
    Button::new(id)
        .label(label)
        .small()
        .outline()
        .selected(selected)
        .toggled(selected)
        .when(selected, |button| button.border_color(color::primary()))
        .on_click(move |_, window, cx| on_click(window, cx))
}

fn pass_answer_button(
    id: &'static str,
    label: &'static str,
    answer: PassThroughAnswer,
    on_action: impl Fn(AssistAction, &mut Window, &mut App) + 'static,
) -> Button {
    Button::new(id)
        .label(label)
        .outline()
        .small()
        .on_click(move |_, window, cx| {
            on_action(AssistAction::AnswerPassThrough(answer), window, cx)
        })
}

/// 前回正常時との違い。ここには直す操作を置かない。
fn render_changes(lang: Lang, diffs: &[KnownGoodDiff]) -> impl IntoElement {
    let body = div()
        .flex()
        .flex_col()
        .gap_1p5()
        .children(diffs.iter().map(|diff| note(format_lkg_diff(lang, diff))));
    card(core(lang, keys::MUSIC_LKG_TITLE), div(), body).icon(IconName::TriangleAlert)
}

fn format_lkg_diff(lang: Lang, diff: &KnownGoodDiff) -> String {
    match diff.code {
        DiagnosticCode::DeviceNotPresent => core_with(
            lang,
            keys::MUSIC_LKG_NOT_PRESENT,
            &[("name", &diff.subject)],
        ),
        DiagnosticCode::DeviceUnplugged => {
            core_with(lang, keys::MUSIC_LKG_UNPLUGGED, &[("name", &diff.subject)])
        }
        DiagnosticCode::DeviceDisabled => {
            core_with(lang, keys::MUSIC_LKG_DISABLED, &[("name", &diff.subject)])
        }
        DiagnosticCode::DefaultOutputChanged => core_with(
            lang,
            keys::MUSIC_LKG_DEFAULT_CHANGED,
            &[
                ("prev", &diff.previous.as_deref().unwrap_or("-")),
                ("cur", &diff.current.as_deref().unwrap_or("-")),
            ],
        ),
        DiagnosticCode::AppOutputNeedsRouting => core_with(
            lang,
            keys::MUSIC_LKG_APP_CHANGED,
            &[
                ("name", &diff.subject),
                ("prev", &diff.previous.as_deref().unwrap_or("-")),
                ("cur", &diff.current.as_deref().unwrap_or("-")),
            ],
        ),
        DiagnosticCode::SampleRateMismatch => core_with(
            lang,
            keys::MUSIC_ASSIST_RATE_MISMATCH,
            &[
                ("name", &diff.subject),
                ("device", &diff.current.as_deref().unwrap_or("-")),
                ("target", &diff.previous.as_deref().unwrap_or("-")),
            ],
        ),
        DiagnosticCode::VoicemeeterNotRunning => {
            core(lang, keys::MUSIC_ASSIST_VM_NOT_RUNNING).to_string()
        }
        _ => core(lang, keys::MUSIC_LKG_SILENT).to_string(),
    }
}

fn format_checklist_issue(
    lang: Lang,
    code: DiagnosticCode,
    action: Option<&RecommendedAction>,
) -> Option<String> {
    match (code, action) {
        (DiagnosticCode::BusWideProcessingNotice, _) => {
            Some(core(lang, keys::MUSIC_ASSIST_BUS_WIDE).to_string())
        }
        (
            DiagnosticCode::VoicemeeterPatchInsertCheck,
            Some(RecommendedAction::GuideCheckVoicemeeterPatchInsert {
                channel_pair: Some([l, r]),
            }),
        ) => Some(core_with(
            lang,
            keys::MUSIC_ASSIST_CHECK_PATCH_INSERT_PAIR,
            &[("left", l), ("right", r)],
        )),
        (DiagnosticCode::VoicemeeterPatchInsertCheck, _) => {
            Some(core(lang, keys::MUSIC_ASSIST_CHECK_PATCH_INSERT).to_string())
        }
        (
            DiagnosticCode::VoicemeeterA1OutputCheck,
            Some(RecommendedAction::GuideCheckVoicemeeterA1 { target_output }),
        ) => Some(core_with(
            lang,
            keys::MUSIC_ASSIST_CHECK_A1,
            &[("name", target_output)],
        )),
        (
            DiagnosticCode::AppOutputNeedsRouting | DiagnosticCode::ProcessLoopbackNeedsMutedSink,
            Some(RecommendedAction::GuideRouteAppOutput { target_endpoint }),
        ) => Some(core_with(
            lang,
            keys::MUSIC_ASSIST_ROUTE_APP,
            &[("name", target_endpoint)],
        )),
        (
            DiagnosticCode::SampleRateMismatch,
            Some(RecommendedAction::GuideMatchSampleRate {
                device_name,
                device_hz,
                target_hz,
            }),
        ) => Some(core_with(
            lang,
            keys::MUSIC_ASSIST_RATE_MISMATCH,
            &[
                ("name", device_name),
                ("device", device_hz),
                ("target", target_hz),
            ],
        )),
        // おすすめに付く機器の状態は、どれも選んだ出力先のもの（`evaluate_listening_routes`）。
        (DiagnosticCode::DeviceNotPresent, _) => {
            Some(output_issue(lang, keys::MUSIC_ASSIST_OUTPUT_MISSING))
        }
        (DiagnosticCode::DeviceUnplugged, _) => {
            Some(output_issue(lang, keys::MUSIC_ASSIST_OUTPUT_UNPLUGGED))
        }
        (DiagnosticCode::DeviceDisabled, _) => {
            Some(output_issue(lang, keys::MUSIC_ASSIST_OUTPUT_DISABLED))
        }
        // Voicemeeter の未起動は、始められない理由としてボタンの横に出す。
        _ => None,
    }
}

fn output_issue(lang: Lang, key: &'static str) -> String {
    core_with(
        lang,
        key,
        &[("refresh", &core(lang, keys::MUSIC_MAP_ACTION_REFRESH))],
    )
}

#[cfg(test)]
mod tests {
    use super::{
        format_checklist_issue, route_text, start_note, ConnectAssist, RouteKey, VerifyBlocker,
        VerifyContext,
    };
    use crate::i18n::Lang;
    use auralyn_core::route_eval::{
        DiagnosticCode, InputSignalState, OutputGoal, PassThroughAnswer, SourceGoal,
    };
    use auralyn_core::routing::{ActiveAppSession, EndpointId, EnvironmentSnapshot, PeakReading};
    use auralyn_ui_model::connect::{Device, Input, Purpose, Routing, Saved, StartWith};
    use auralyn_ui_model::guided_connect::{BlockedStart, CandidateStart, ManualStart};
    use auralyn_ui_model::session::Phase;
    use std::time::Instant;

    #[test]
    fn route_key_mismatch_prevents_verifying_a_different_connection() {
        let dir = std::env::temp_dir().join(format!("auralyn-assist-key-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut assist = ConnectAssist::new(&dir, true);
        let t0 = Instant::now();
        let route_a = RouteKey {
            host: Some("ASIO".into()),
            input_id: Some("asio:A".into()),
            input_name: Some("Driver A".into()),
            output_id: Some("asio:A".into()),
            output_name: Some("Driver A".into()),
            asio_pair: Some([6, 7]),
        };
        let route_b = RouteKey {
            asio_pair: Some([0, 1]),
            ..route_a.clone()
        };

        let (id, _) = assist.begin_pass_through(route_a);
        assist.on_pass_through_started(id, Ok(()), t0);
        let (accepted, should_record) =
            assist.answer_pass_through(PassThroughAnswer::ClearlyQuieter, &route_b);
        assert!(accepted);
        assert!(!should_record, "別構成への確認済み記録を防がねばならない");
    }

    #[test]
    fn probe_waits_for_strictly_newer_generation_and_rejects_old_generation() {
        let dir = std::env::temp_dir().join(format!("auralyn-assist-gen-{}", std::process::id()));
        let mut assist = ConnectAssist::new(&dir, true);
        let t0 = Instant::now();

        // 以前の探索で世代 5 を観測済み。
        assist.ingest_channel_sample(5, 10, &[0.0; 32], t0);
        assist.start_probe(t0);

        // 旧世代 5 の遅着サンプル（seq == 1 を含む）は無視される。
        assert!(!assist.ingest_channel_sample(5, 1, &[0.5; 32], t0));
        // 新世代 6 の最初のサンプルで同期確定する（seq が 1 でなくても可）。
        assert!(assist.ingest_channel_sample(6, 4, &[0.4; 32], t0));
        assert!(assist.probe_awaiting_generation_gt.is_none());
    }

    #[test]
    fn a_recommendation_that_cannot_start_always_says_why() {
        let device = Device {
            host: "WASAPI".into(),
            id: None,
            name: "DAC".into(),
            label: None,
            is_input: false,
            is_default: false,
            channels: 2,
            rates: None,
            buffers: None,
        };
        let blocked = [
            BlockedStart::DevicesLoading,
            BlockedStart::DeviceNotListed { name: "DAC".into() },
            BlockedStart::VoicemeeterNotRunning,
            BlockedStart::CableLoop,
            BlockedStart::Busy,
            BlockedStart::BufferTrial,
            BlockedStart::Unchanged,
            BlockedStart::Locked,
        ]
        .map(CandidateStart::Blocked);
        let manual = [
            ManualStart::App {
                key: "key".into(),
                output: device.clone(),
            },
            ManualStart::Insert { driver: device },
        ]
        .map(CandidateStart::Manual);
        for lang in [Lang::Ja, Lang::En] {
            for start in blocked.iter().chain(&manual) {
                let text = start_note(lang, start, Phase::Stopped).unwrap_or_default();
                assert!(!text.is_empty(), "{start:?}");
                assert!(!text.contains('{'), "{text}");
            }
        }
    }

    #[test]
    fn the_recommended_route_names_each_device_once() {
        assert_eq!(
            route_text(Some("CABLE Output"), Some("DAC")),
            "CABLE Output → DAC"
        );
        let insert = Some("Voicemeeter Insert Virtual ASIO");
        assert_eq!(
            route_text(insert, insert),
            "Voicemeeter Insert Virtual ASIO"
        );
        assert_eq!(route_text(None, Some("DAC")), "DAC");
    }

    #[test]
    fn verify_context_enforces_preconditions_and_mutual_exclusion() {
        let ok = VerifyContext {
            running: true,
            muted: false,
            output_gain_positive: true,
            output_unapplied: false,
            input: InputSignalState::Present,
            can_probe_asio: true,
            trial_active: false,
        };
        assert!(ok.can_start_pass_through(false));
        assert!(!ok.can_start_pass_through(true));
        assert!(ok.can_start_probe(false));
        assert!(!ok.can_start_probe(true));

        let in_trial = VerifyContext {
            trial_active: true,
            ..ok
        };
        assert!(!in_trial.can_start_pass_through(false));
        assert!(!in_trial.can_start_probe(false));

        // 測れていないときも、耳で比べる音があるとは言えない。
        for input in [InputSignalState::Silent, InputSignalState::Unmeasured] {
            let unheard = VerifyContext { input, ..ok };
            assert!(!unheard.can_start_pass_through(false));
        }
    }

    #[test]
    fn a_blocked_check_names_what_has_to_change() {
        let ok = VerifyContext {
            running: true,
            muted: false,
            output_gain_positive: true,
            output_unapplied: false,
            input: InputSignalState::Present,
            can_probe_asio: true,
            trial_active: false,
        };
        let muted = VerifyContext { muted: true, ..ok };
        let trial = VerifyContext {
            trial_active: true,
            ..muted
        };
        let stopped = VerifyContext {
            running: false,
            ..trial
        };
        let zero = VerifyContext {
            output_gain_positive: false,
            ..ok
        };
        let unapplied = VerifyContext {
            output_unapplied: true,
            ..zero
        };
        assert_eq!(
            zero.pass_through_blocker(false),
            Some(VerifyBlocker::OutputZero)
        );
        assert_eq!(
            unapplied.pass_through_blocker(false),
            Some(VerifyBlocker::OutputUnapplied)
        );
        assert_eq!(ok.pass_through_blocker(false), None);
        assert_eq!(
            ok.pass_through_blocker(true),
            Some(VerifyBlocker::Verifying)
        );
        assert_eq!(
            muted.pass_through_blocker(false),
            Some(VerifyBlocker::Muted)
        );
        assert_eq!(
            trial.pass_through_blocker(false),
            Some(VerifyBlocker::Trial)
        );
        assert_eq!(
            stopped.pass_through_blocker(false),
            Some(VerifyBlocker::Stopped)
        );
        // 探索はミュート中でもできる。
        assert_eq!(muted.probe_blocker(false), None);
        assert_eq!(trial.probe_blocker(false), Some(VerifyBlocker::Trial));
        assert_eq!(stopped.probe_blocker(false), Some(VerifyBlocker::Stopped));
    }

    #[test]
    fn every_unusable_state_of_the_chosen_output_is_told() {
        for lang in [Lang::Ja, Lang::En] {
            let texts = [
                DiagnosticCode::DeviceNotPresent,
                DiagnosticCode::DeviceUnplugged,
                DiagnosticCode::DeviceDisabled,
            ]
            .map(|code| format_checklist_issue(lang, code, None).unwrap());
            assert!(texts.iter().all(|text| !text.contains(['{', '}'])));
            assert!(texts[0] != texts[1] && texts[1] != texts[2] && texts[0] != texts[2]);
        }
    }

    #[test]
    fn record_verified_respects_external_freeze_during_buffer_trial() {
        let dir =
            std::env::temp_dir().join(format!("auralyn-assist-freeze-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut assist = ConnectAssist::new(&dir, true);
        let saved = auralyn_ui_model::connect::Saved {
            host: "WASAPI".into(),
            input: Some("CABLE Output".into()),
            input_id: Some("wasapi:{in}".into()),
            output: Some("DAC".into()),
            output_id: Some("wasapi:{out}".into()),
            sample_rate: Some(48_000),
            buffer_size: Some(256),
            routing: None,
            purpose: auralyn_ui_model::connect::Purpose::Music,
            app: None,
        };
        // バッファ試行中（external_freeze = true）はファイルを一切書かない。
        assist.record_verified(&dir, Some(&saved), None, true);
        assert!(
            !dir.join("workspaces")
                .join("music")
                .join("gpui_known_good.json")
                .exists(),
            "バッファ試行中の通過確認で gpui_known_good.json を書き換えてはならない"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_app_picked_but_not_started_is_not_recorded_as_known_good() {
        let dir = std::env::temp_dir().join(format!("auralyn-assist-app-{}", std::process::id()));
        let mut assist = ConnectAssist::new(&dir, true);
        let session = |name: &str, endpoint: &str| ActiveAppSession {
            app_key: name.into(),
            name: name.into(),
            endpoint_id: EndpointId::from_raw_mmdevice_id(endpoint),
            endpoint_name: endpoint.into(),
            endpoint_muted: Some(false),
            session_muted: Some(false),
            peak: PeakReading::Measured { peak: 0.3 },
        };
        assist.set_snapshot(EnvironmentSnapshot {
            sessions: vec![session("a", "CABLE Input"), session("b", "Speakers")],
            ..EnvironmentSnapshot::default()
        });
        let device = |id: &str, name: &str, is_input| Device {
            host: "WASAPI".into(),
            id: Some(id.into()),
            name: name.into(),
            label: None,
            is_input,
            is_default: false,
            channels: 2,
            rates: None,
            buffers: None,
        };
        let start = |output: Device| StartWith {
            input: Input::Device(device("cable", "CABLE Output", true)),
            purpose: Purpose::Music,
            output,
            sample_rate: None,
            buffer_size: None,
            routing: Routing::default(),
        };
        let running = |output: &str| Saved {
            host: "WASAPI".into(),
            input: Some("CABLE Output".into()),
            input_id: Some("cable".into()),
            output: Some(output.into()),
            output_id: Some(output.into()),
            sample_rate: Some(48_000),
            buffer_size: Some(480),
            purpose: Purpose::Music,
            ..Saved::default()
        };
        let recorded = |assist: &ConnectAssist, output: &str| {
            assist
                .build_record(Some(&running(output)), None)
                .and_then(|record| record.active_app_name)
        };
        assist.set_source(SourceGoal::App {
            app_key: "b".into(),
            app_name: "b".into(),
        });
        assist.set_output(OutputGoal::CurrentActiveOutput);
        assert_eq!(recorded(&assist, "DAC").as_deref(), Some("a"));

        // 始めるのに失敗して、元の接続（DAC）が動いている。
        assist.starting(&start(device("HDMI", "HDMI", false)));
        assert_eq!(recorded(&assist, "DAC").as_deref(), Some("a"));
        // 始まっても、b の音がケーブルへ流れるまでは記録しない。
        assert_eq!(recorded(&assist, "HDMI").as_deref(), Some("a"));
        assist.set_snapshot(EnvironmentSnapshot {
            sessions: vec![session("a", "CABLE Input"), session("b", "CABLE Input")],
            ..EnvironmentSnapshot::default()
        });
        assert_eq!(recorded(&assist, "HDMI").as_deref(), Some("b"));

        // 選択が済みになるのは、かんたんから頼んだ開始の結果だけ。
        assert!(assist.choice_started(Some(&running("HDMI"))));
        assert!(!assist.choice_started(Some(&running("HDMI"))), "帯から再開");
        assist.starting(&start(device("HDMI", "HDMI", false)));
        assist.start_failed();
        assert!(
            !assist.choice_started(Some(&running("HDMI"))),
            "失敗のあと帯から開始"
        );
    }

    #[test]
    fn route_change_clears_previous_pass_through_answer() {
        let dir = std::env::temp_dir().join(format!("auralyn-assist-clear-{}", std::process::id()));
        let mut assist = ConnectAssist::new(&dir, true);
        let t0 = Instant::now();
        let route_a = RouteKey {
            host: Some("WASAPI".into()),
            input_id: Some("wasapi:{a}".into()),
            input_name: Some("CABLE Output".into()),
            output_id: Some("wasapi:{b}".into()),
            output_name: Some("DAC".into()),
            asio_pair: None,
        };
        let (id, _) = assist.begin_pass_through(route_a.clone());
        assist.on_pass_through_started(id, Ok(()), t0);
        let (accepted, _) = assist.answer_pass_through(PassThroughAnswer::ClearlyQuieter, &route_a);
        assert!(accepted);
        assert_eq!(
            assist.pass_through_answer(),
            Some(PassThroughAnswer::ClearlyQuieter)
        );

        assist.on_route_changed();
        assert_eq!(assist.pass_through_answer(), None);
    }
}

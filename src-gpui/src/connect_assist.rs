//! 音楽鑑賞の「目的からつなぐ 3 ステップ案内」「通過確認テスト」「チャンネル探索」「LKG 差分復旧」UI。
//!
//! - 診断・経路評価・LKG 差分は `auralyn-core`、状態機械は `auralyn-ui-model` に置き、
//!   このファイルは描画と操作イベントの橋渡しだけに絞る。
//! - 配信・通話（Voice）モードでは音楽用 LKG の読込・退避を行わず、画面にも表示しない。

use std::path::Path;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use auralyn_core::known_good::{diff_known_good, KnownGoodDiff, KnownGoodRecord, KnownGoodStore};
use auralyn_core::route_eval::{
    evaluate_listening_routes, DiagnosticCode, OutputGoal, PassThroughAnswer, RecommendedAction,
    RouteCandidate, RouteGoal, RouteKind, SourceGoal, ACTIVE_PEAK_THRESHOLD,
};
use auralyn_core::routing::{
    DeviceKind, EndpointDirection, EndpointId, EndpointState, EnvironmentSnapshot,
};
use auralyn_ui_model::channel_probe::{ChannelProbeSession, ProbeOutcome, ProbePhase, ProbeSample};
use auralyn_ui_model::connect::{Device, Input, Output, Purpose, Routing, Saved, StartWith};
use auralyn_ui_model::known_good::{
    FlowingGoodInput, FlowingGoodTracker, PassThroughUi, PASS_THROUGH_DURATION_SECS,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Disableable as _, Sizable as _};
use gpui_kit::*;

use crate::i18n::{core, core_with, keys, Lang};
use crate::known_good_file;
use crate::part::{card, note, Fold};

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
    pub input_silent: bool,
    pub can_probe_asio: bool,
    pub trial_active: bool,
}

impl VerifyContext {
    pub fn can_start_pass_through(&self, probe_active: bool) -> bool {
        self.running
            && !self.muted
            && self.output_gain_positive
            && !self.input_silent
            && !probe_active
            && !self.trial_active
    }

    pub fn can_start_probe(&self, pass_through_busy: bool) -> bool {
        self.running && self.can_probe_asio && !pass_through_busy && !self.trial_active
    }
}

/// 画面からの操作通知（`MainView` が受け取ってエンジン命令や設定保存を実行する）。
#[derive(Clone, Debug)]
pub enum AssistAction {
    RefreshEnvironment,
    SelectSource(SourceGoal),
    SelectOutput(OutputGoal),
    StartCandidate(RouteCandidate),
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
    output: OutputGoal,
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
    /// 目的からつなぐ 3 ステップ案内カードの開閉状態（停止中は既定で開き、動作中は畳む）。
    guided_fold: Fold,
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
            output: OutputGoal::CurrentActiveOutput,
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
            guided_fold: Fold::default(),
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
        self.snapshot = Some(snapshot);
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
        // 選択中のアプリがあればそのセッションを優先して記録し、無ければ鳴動中のセッションを選ぶ。
        let chosen_session = self.snapshot.as_ref().and_then(|snap| {
            if let SourceGoal::App { app_key, .. } = &self.source {
                if let Some(matched) = snap.sessions.iter().find(|s| s.app_key == *app_key) {
                    return Some(matched);
                }
            }
            snap.sessions
                .iter()
                .find(|s| s.peak.is_above(ACTIVE_PEAK_THRESHOLD))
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

    /// `RouteCandidate` を GPUI エンジンが開始できる `StartWith` へ変換する。
    /// - Voicemeeter のチャンネル対が不明（Potato / エディション不明）なら決め打ちせず `None` を返す。
    /// - VB-CABLE で ID 指定があるときは ID 厳密一致とし、別機器への同名フォールバックを行わない。
    pub fn candidate_to_start_with(
        candidate: &RouteCandidate,
        devices: &[Device],
    ) -> Option<StartWith> {
        match candidate.kind {
            RouteKind::VoicemeeterInsertAsio => {
                let name = candidate.input_name.as_deref()?;
                let [l, r] = candidate.suggested_channels?;
                let dev = devices
                    .iter()
                    .find(|d| {
                        d.host.eq_ignore_ascii_case("ASIO") && d.name.eq_ignore_ascii_case(name)
                    })?
                    .clone();
                let pair = [
                    usize::from(l.saturating_sub(1)),
                    usize::from(r.saturating_sub(1)),
                ];
                Some(StartWith {
                    input: Input::Device(dev.clone()),
                    purpose: Purpose::Music,
                    output: dev,
                    sample_rate: None,
                    buffer_size: None,
                    routing: Routing {
                        input: Some(pair),
                        output: Output::Insert,
                    },
                })
            }
            RouteKind::VbCableWasapi => {
                let in_name = candidate.input_name.as_deref()?;
                let out_name = candidate.output_name.as_deref()?;
                let in_dev = find_device_strict(
                    devices,
                    "WASAPI",
                    candidate.input_id.as_ref(),
                    in_name,
                    true,
                )?;
                let out_dev = find_device_strict(
                    devices,
                    "WASAPI",
                    candidate.output_id.as_ref(),
                    out_name,
                    false,
                )?;
                let start = StartWith {
                    input: Input::Device(in_dev),
                    purpose: Purpose::Music,
                    output: out_dev,
                    sample_rate: None,
                    buffer_size: None,
                    routing: Routing::default(),
                };
                (!start.cable_loop()).then_some(start)
            }
            RouteKind::ProcessLoopbackWasapi => None,
        }
    }

    /// 音楽鑑賞の「設定 ＞ 接続」上部に表示する支援カード群を描く。
    pub fn render(
        &self,
        lang: Lang,
        ctx: VerifyContext,
        available_devices: &[Device],
        on_action: impl Fn(AssistAction, &mut Window, &mut App) + Clone + 'static,
    ) -> impl IntoElement {
        let mut root = div().flex().flex_col().gap_3();

        if self.known_good_quarantined {
            root = root.child(note(core(lang, keys::MUSIC_LKG_QUARANTINED)));
        }

        // 1. 通過確認・チャンネル探索が進行中、または結果・回答待ちがあるときだけ検証カードを最上部へ出す。
        // 待機中は上の接続マップの単一アクション（「通過を確認」「チャンネル探索」）から 1 クリックで開始できる。
        let verify_active = self.pass_through_active() || self.probe_active();
        let show_verify = self.pass_through != PassThroughUi::Idle || self.probe.is_some();
        if verify_active {
            root = root.child(self.render_verify_card(lang, ctx, on_action.clone()));
        }

        // 2. LKG 差分復旧カード（停止中または無音時に、前回正常時との違いを最大 2 件表示）
        if (!ctx.running || ctx.input_silent) && self.known_good.preferred().is_some() {
            if let (Some(record), Some(snapshot)) =
                (self.known_good.preferred(), self.snapshot.as_ref())
            {
                let diffs = diff_known_good(record, snapshot, ctx.running && ctx.input_silent);
                if !diffs.is_empty() {
                    root = root.child(render_lkg_card(
                        lang,
                        &diffs,
                        ctx.can_start_probe(self.pass_through_active() || self.probe_active()),
                        on_action.clone(),
                    ));
                }
            }
        }

        // 3. 回答後・完了後の検証結果カード
        if show_verify && !verify_active {
            root = root.child(self.render_verify_card(lang, ctx, on_action.clone()));
        }

        // 4. 目的からつなぐ 3 ステップ案内カード（停止中は既定で開き、動作中は畳んで画面をすっきり保つ）
        root =
            root.child(self.render_guided_card(lang, !ctx.running, available_devices, on_action));

        root
    }

    fn render_guided_card(
        &self,
        lang: Lang,
        open_by_default: bool,
        available_devices: &[Device],
        on_action: impl Fn(AssistAction, &mut Window, &mut App) + Clone + 'static,
    ) -> impl IntoElement {
        let refresh = Button::new("music-assist-refresh")
            .label(core(lang, keys::MUSIC_ASSIST_REFRESH))
            .icon(IconName::RefreshCw)
            .ghost()
            .small()
            .on_click({
                let on_action = on_action.clone();
                move |_, window, cx| on_action(AssistAction::RefreshEnvironment, window, cx)
            });

        let mut body = div().flex().flex_col().gap_3();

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
        if let Some(snap) = &self.snapshot {
            let mut sessions = snap.sessions.clone();
            sessions.sort_by(|a, b| {
                b.peak
                    .is_above(ACTIVE_PEAK_THRESHOLD)
                    .cmp(&a.peak.is_above(ACTIVE_PEAK_THRESHOLD))
                    .then_with(|| a.name.cmp(&b.name))
            });
            for (idx, session) in sessions.into_iter().take(6).enumerate() {
                let selected = matches!(
                    &self.source,
                    SourceGoal::App { app_key, .. } if *app_key == session.app_key
                );
                let label = if session.peak.is_above(ACTIVE_PEAK_THRESHOLD) {
                    format!(
                        "{} ({})",
                        session.name,
                        core(lang, keys::MUSIC_ASSIST_PLAYING_TAG)
                    )
                } else {
                    session.name.clone()
                };
                let goal = SourceGoal::App {
                    app_key: session.app_key,
                    app_name: session.name,
                };
                step1_row = step1_row.child(choice_button(
                    ElementId::NamedInteger("music-step1-app".into(), idx as u64),
                    label,
                    selected,
                    {
                        let on_action = on_action.clone();
                        move |window, cx| {
                            on_action(AssistAction::SelectSource(goal.clone()), window, cx)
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

        if let Some(snap) = &self.snapshot {
            let plan = evaluate_listening_routes(
                snap,
                &RouteGoal {
                    source: self.source.clone(),
                    output: self.output.clone(),
                    target_sample_rate_hz: Some(48_000),
                },
            );
            if let Some(rec) = plan.recommended {
                let route_line = format!(
                    "{}: {} -> {}",
                    rec.host,
                    rec.input_name.as_deref().unwrap_or("-"),
                    rec.output_name.as_deref().unwrap_or("-")
                );
                step3 = step3.child(div().text_sm().child(route_line));
                for issue in &rec.checklist {
                    if let Some(text) =
                        format_checklist_issue(lang, issue.code, issue.recommended_action.as_ref())
                    {
                        step3 = step3.child(note(text));
                    }
                }
                let startable = Self::candidate_to_start_with(&rec, available_devices).is_some()
                    && rec
                        .actions
                        .contains(&RecommendedAction::StartRecommendedRoute);
                let candidate_for_click = rec.clone();
                step3 = step3.child(
                    div().flex().flex_wrap().gap_2().child(
                        Button::new("music-assist-start")
                            .label(core(lang, keys::MUSIC_ASSIST_START_RECOMMENDED))
                            .icon(IconName::Play)
                            .primary()
                            .small()
                            .disabled(!startable)
                            .on_click({
                                let on_action = on_action.clone();
                                move |_, window, cx| {
                                    on_action(
                                        AssistAction::StartCandidate(candidate_for_click.clone()),
                                        window,
                                        cx,
                                    )
                                }
                            }),
                    ),
                );
            } else if plan.fallback.is_some() {
                step3 = step3.child(note(core(lang, keys::MUSIC_ASSIST_NO_VIRTUAL)));
            }
        } else {
            step3 = step3.child(note(core(lang, keys::MUSIC_ROUTE_LOADING)));
        }
        body = body.child(step3);

        card(core(lang, keys::MUSIC_ASSIST_TITLE), refresh, body)
            .icon(IconName::Sparkles)
            .fold(&self.guided_fold, false)
            .open_by_default(open_by_default)
    }

    fn render_verify_card(
        &self,
        lang: Lang,
        ctx: VerifyContext,
        on_action: impl Fn(AssistAction, &mut Window, &mut App) + Clone + 'static,
    ) -> impl IntoElement {
        let mut body = div().flex().flex_col().gap_3();
        let can_start_pass =
            ctx.can_start_pass_through(self.probe_active() || self.pass_through_active());
        let can_start_probe =
            ctx.can_start_probe(self.pass_through_active() || self.probe_active());

        // 通過確認テスト
        let mut pass_box = div()
            .flex()
            .flex_col()
            .gap_1p5()
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(core(lang, keys::MUSIC_PASS_TITLE)),
            )
            .child(note(core(lang, keys::MUSIC_PASS_NOTE)));

        let now = Instant::now();
        match &self.pass_through {
            PassThroughUi::Idle | PassThroughUi::Failed(_) => {
                if let PassThroughUi::Failed(err) = &self.pass_through {
                    let text = if err == "not_running" {
                        core(lang, keys::REASON_START_AUDIO).to_string()
                    } else {
                        err.clone()
                    };
                    pass_box = pass_box.child(note(text));
                }
                pass_box = pass_box.child(
                    Button::new("music-pass-start")
                        .label(core(lang, keys::MUSIC_PASS_START))
                        .outline()
                        .small()
                        .disabled(!can_start_pass)
                        .on_click({
                            let on_action = on_action.clone();
                            move |_, window, cx| {
                                on_action(AssistAction::StartPassThrough, window, cx)
                            }
                        }),
                );
            }
            PassThroughUi::Starting { .. } => {
                pass_box = pass_box.child(note(core(lang, keys::STARTING)));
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
                pass_box = pass_box.child(note(core(lang, key))).child(
                    Button::new("music-pass-retry")
                        .label(core(lang, keys::MUSIC_PASS_START))
                        .ghost()
                        .small()
                        .disabled(!can_start_pass)
                        .on_click({
                            let on_action = on_action.clone();
                            move |_, window, cx| {
                                on_action(AssistAction::StartPassThrough, window, cx)
                            }
                        }),
                );
            }
        }
        body = body.child(pass_box);

        // ASIO チャンネル探索（動作中または進行中）
        if ctx.can_probe_asio || self.probe.is_some() {
            body = body.child(self.render_probe_section(lang, can_start_probe, on_action));
        }

        card(core(lang, keys::MUSIC_PASS_TITLE), div(), body).icon(IconName::Check)
    }

    fn render_probe_section(
        &self,
        lang: Lang,
        can_start_probe: bool,
        on_action: impl Fn(AssistAction, &mut Window, &mut App) + Clone + 'static,
    ) -> impl IntoElement {
        let mut box_el = div().flex().flex_col().gap_1p5().child(
            div()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .child(core(lang, keys::MUSIC_PROBE_TITLE)),
        );

        let Some(probe) = &self.probe else {
            return box_el.child(
                Button::new("music-probe-start")
                    .label(core(lang, keys::MUSIC_PROBE_START))
                    .outline()
                    .small()
                    .disabled(!can_start_probe)
                    .on_click(move |_, window, cx| on_action(AssistAction::StartProbe, window, cx)),
            );
        };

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
                let left = ev.pair[0] + 1;
                let right = ev.pair[1] + 1;
                let pair = ev.pair;
                box_el = box_el
                    .child(note(core_with(
                        lang,
                        keys::MUSIC_PROBE_SINGLE_FOUND,
                        &[("left", &left), ("right", &right)],
                    )))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_1p5()
                            .child(
                                Button::new("music-probe-use-single")
                                    .label(core_with(
                                        lang,
                                        keys::MUSIC_PROBE_USE_PAIR,
                                        &[("left", &left), ("right", &right)],
                                    ))
                                    .primary()
                                    .small()
                                    .on_click({
                                        let on_action = on_action.clone();
                                        move |_, window, cx| {
                                            on_action(AssistAction::UseProbePair(pair), window, cx)
                                        }
                                    }),
                            )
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
                    );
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
                    let left = ev.pair[0] + 1;
                    let right = ev.pair[1] + 1;
                    let pair = ev.pair;
                    box_el = box_el
                        .child(note(core_with(
                            lang,
                            keys::MUSIC_PROBE_CONFIRMED,
                            &[("left", &left), ("right", &right)],
                        )))
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap_1p5()
                                .child(
                                    Button::new("music-probe-use-confirmed")
                                        .label(core_with(
                                            lang,
                                            keys::MUSIC_PROBE_USE_PAIR,
                                            &[("left", &left), ("right", &right)],
                                        ))
                                        .primary()
                                        .small()
                                        .on_click({
                                            let on_action = on_action.clone();
                                            move |_, window, cx| {
                                                on_action(
                                                    AssistAction::UseProbePair(pair),
                                                    window,
                                                    cx,
                                                )
                                            }
                                        }),
                                )
                                .child(cancel_btn),
                        );
                }
                ProbeOutcome::MultipleCandidates(list) => {
                    let mut row = div().flex().flex_wrap().gap_1p5();
                    for (idx, ev) in list.iter().enumerate() {
                        let left = ev.pair[0] + 1;
                        let right = ev.pair[1] + 1;
                        let pair = ev.pair;
                        row = row.child(
                            Button::new(ElementId::NamedInteger(
                                "music-probe-use-multi".into(),
                                idx as u64,
                            ))
                            .label(core_with(
                                lang,
                                keys::MUSIC_PROBE_USE_PAIR,
                                &[("left", &left), ("right", &right)],
                            ))
                            .outline()
                            .small()
                            .on_click({
                                let on_action = on_action.clone();
                                move |_, window, cx| {
                                    on_action(AssistAction::UseProbePair(pair), window, cx)
                                }
                            }),
                        );
                    }
                    row = row.child(cancel_btn);
                    box_el = box_el
                        .child(note(core(lang, keys::MUSIC_PROBE_MULTIPLE)))
                        .child(row);
                }
                ProbeOutcome::NoSignalDetected => {
                    box_el = box_el
                        .child(note(core(lang, keys::MUSIC_PROBE_NO_SIGNAL)))
                        .child(probe_retry_row(
                            lang,
                            can_start_probe,
                            on_action,
                            cancel_btn,
                        ));
                }
                ProbeOutcome::NoTelemetry => {
                    box_el = box_el
                        .child(note(core(lang, keys::MUSIC_PROBE_NO_TELEMETRY)))
                        .child(probe_retry_row(
                            lang,
                            can_start_probe,
                            on_action,
                            cancel_btn,
                        ));
                }
                ProbeOutcome::NoCorrelatedPair => {
                    box_el = box_el
                        .child(note(core(lang, keys::MUSIC_PROBE_NO_MATCH)))
                        .child(probe_retry_row(
                            lang,
                            can_start_probe,
                            on_action,
                            cancel_btn,
                        ));
                }
                ProbeOutcome::TimedOut => {
                    box_el = box_el
                        .child(note(core(lang, keys::MUSIC_PROBE_TIMEOUT)))
                        .child(probe_retry_row(
                            lang,
                            can_start_probe,
                            on_action,
                            cancel_btn,
                        ));
                }
                ProbeOutcome::Cancelled => {
                    box_el = box_el.child(
                        Button::new("music-probe-restart")
                            .label(core(lang, keys::MUSIC_PROBE_START))
                            .outline()
                            .small()
                            .disabled(!can_start_probe)
                            .on_click(move |_, window, cx| {
                                on_action(AssistAction::StartProbe, window, cx)
                            }),
                    );
                }
            },
        }
        box_el
    }
}

fn probe_retry_row(
    lang: Lang,
    can_start_probe: bool,
    on_action: impl Fn(AssistAction, &mut Window, &mut App) + 'static,
    cancel_btn: Button,
) -> impl IntoElement {
    div()
        .flex()
        .flex_wrap()
        .gap_1p5()
        .child(
            Button::new("music-probe-retry")
                .label(core(lang, keys::MUSIC_PROBE_START))
                .outline()
                .small()
                .disabled(!can_start_probe)
                .on_click(move |_, window, cx| on_action(AssistAction::StartProbe, window, cx)),
        )
        .child(cancel_btn)
}

fn choice_button(
    id: impl Into<ElementId>,
    label: String,
    selected: bool,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> Button {
    let btn = Button::new(id).label(label).small();
    let btn = if selected {
        btn.primary()
    } else {
        btn.outline()
    };
    btn.on_click(move |_, window, cx| on_click(window, cx))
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

fn render_lkg_card(
    lang: Lang,
    diffs: &[KnownGoodDiff],
    can_start_probe: bool,
    on_action: impl Fn(AssistAction, &mut Window, &mut App) + Clone + 'static,
) -> impl IntoElement {
    let mut body = div().flex().flex_col().gap_1p5();
    let mut has_probe_action = false;
    for diff in diffs {
        body = body.child(note(format_lkg_diff(lang, diff)));
        if diff.recommended_action == RecommendedAction::RunChannelProbe {
            has_probe_action = true;
        }
    }
    let mut actions = div().flex().flex_wrap().gap_1p5().child(
        Button::new("music-lkg-rescan")
            .label(core(lang, keys::MUSIC_ASSIST_REFRESH))
            .icon(IconName::RefreshCw)
            .outline()
            .small()
            .on_click({
                let on_action = on_action.clone();
                move |_, window, cx| on_action(AssistAction::RescanDevices, window, cx)
            }),
    );
    if has_probe_action && can_start_probe {
        actions = actions.child(
            Button::new("music-lkg-probe")
                .label(core(lang, keys::MUSIC_PROBE_START))
                .outline()
                .small()
                .on_click(move |_, window, cx| on_action(AssistAction::StartProbe, window, cx)),
        );
    }
    body = body.child(actions);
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
        (DiagnosticCode::VoicemeeterNotRunning, _) => {
            Some(core(lang, keys::MUSIC_ASSIST_VM_NOT_RUNNING).to_string())
        }
        (DiagnosticCode::DeviceNotPresent, _) => Some(core_with(
            lang,
            keys::MUSIC_LKG_NOT_PRESENT,
            &[("name", &"")],
        )),
        _ => None,
    }
}

/// 指定 ID があるときは ID で厳密に照合し、同名別機器への暗黙フォールバックを行わない。
fn find_device_strict(
    devices: &[Device],
    host: &str,
    id: Option<&EndpointId>,
    name: &str,
    is_input: bool,
) -> Option<Device> {
    if let Some(target_id) = id {
        return devices
            .iter()
            .find(|d| {
                d.is_input == is_input
                    && d.host.eq_ignore_ascii_case(host)
                    && d.id.as_deref().is_some_and(|raw| {
                        EndpointId::from_device_id(raw, Some(&d.host)) == *target_id
                    })
            })
            .cloned();
    }
    devices
        .iter()
        .find(|d| {
            d.is_input == is_input
                && d.host.eq_ignore_ascii_case(host)
                && d.name.eq_ignore_ascii_case(name)
        })
        .cloned()
}

#[cfg(test)]
mod tests {
    use super::{ConnectAssist, RouteKey, VerifyContext};
    use auralyn_core::route_eval::{
        PassThroughAnswer, RecommendedAction, RouteCandidate, RouteKind,
    };
    use auralyn_core::routing::{Confidence, EndpointId, HealthStatus};
    use auralyn_ui_model::connect::Device;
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
    fn candidate_conversion_refuses_unknown_voicemeeter_channels_and_mismatched_vb_cable_id() {
        let vm_dev = Device {
            host: "ASIO".into(),
            id: Some("asio:Voicemeeter Insert Virtual ASIO".into()),
            name: "Voicemeeter Insert Virtual ASIO".into(),
            label: None,
            is_input: true,
            is_default: false,
            channels: 34,
            rates: None,
            buffers: None,
        };
        let unknown_channels_candidate = RouteCandidate {
            kind: RouteKind::VoicemeeterInsertAsio,
            host: "ASIO".into(),
            input_id: Some(EndpointId::Asio("Voicemeeter Insert Virtual ASIO".into())),
            input_name: Some("Voicemeeter Insert Virtual ASIO".into()),
            output_id: Some(EndpointId::Asio("Voicemeeter Insert Virtual ASIO".into())),
            output_name: Some("Voicemeeter Insert Virtual ASIO".into()),
            suggested_channels: None,
            affects_all_bus_apps: true,
            confidence: Confidence::Inferred,
            health: HealthStatus::ActionNeeded,
            segments: Vec::new(),
            checklist: Vec::new(),
            actions: vec![RecommendedAction::StartRecommendedRoute],
        };
        assert!(
            ConnectAssist::candidate_to_start_with(&unknown_channels_candidate, &[vm_dev])
                .is_none()
        );

        let cable_in = Device {
            host: "WASAPI".into(),
            id: Some("wasapi:{0.0.1}.{actual}".into()),
            name: "CABLE Output (VB-Audio Virtual Cable)".into(),
            label: None,
            is_input: true,
            is_default: false,
            channels: 2,
            rates: None,
            buffers: None,
        };
        let dac_out = Device {
            host: "WASAPI".into(),
            id: Some("wasapi:{0.0.0}.{dac}".into()),
            name: "TOPPING USB Audio Device".into(),
            label: None,
            is_input: false,
            is_default: true,
            channels: 2,
            rates: None,
            buffers: None,
        };
        let mismatched_id_candidate = RouteCandidate {
            kind: RouteKind::VbCableWasapi,
            host: "WASAPI".into(),
            input_id: Some(EndpointId::from_raw_mmdevice_id("{0.0.1}.{different}")),
            input_name: Some("CABLE Output (VB-Audio Virtual Cable)".into()),
            output_id: Some(EndpointId::from_raw_mmdevice_id("{0.0.0}.{dac}")),
            output_name: Some("TOPPING USB Audio Device".into()),
            suggested_channels: None,
            affects_all_bus_apps: true,
            confidence: Confidence::Verified,
            health: HealthStatus::Ok,
            segments: Vec::new(),
            checklist: Vec::new(),
            actions: vec![RecommendedAction::StartRecommendedRoute],
        };
        assert!(ConnectAssist::candidate_to_start_with(
            &mismatched_id_candidate,
            &[cable_in, dac_out]
        )
        .is_none());
    }

    #[test]
    fn verify_context_enforces_preconditions_and_mutual_exclusion() {
        let ok = VerifyContext {
            running: true,
            muted: false,
            output_gain_positive: true,
            input_silent: false,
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

        let silent = VerifyContext {
            input_silent: true,
            ..ok
        };
        assert!(!silent.can_start_pass_through(false));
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

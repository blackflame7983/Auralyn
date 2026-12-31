//! 窓の中身。左にレール（行き先）、中央に先頭の帯と行き先の画面、右に本番中の操作の列（DESIGN.md 10.3）。
//! 声は5画面（ホーム・音づくり・VST・接続・設定）、音楽鑑賞は3画面（ホーム・エフェクト・設定）。
//! 右の列は DESIGN.md 10.3・10.6 の並びと規則に合わせる。
//! 上から、緊急ミュート、入力（見出し・機器名・横メーター・マイク音量）、出力（一言・ミュートの札・機器名・ピーク・出力音量）、
//! VSTを外して比較。

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::assets::IconName;
use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::input::InputEvent;
use gpui_kit::component::select::{SearchableVec, SelectEvent};
use gpui_kit::component::slider::SliderEvent;
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::{Disableable as _, Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use auralyn_core::design::Theme;
use auralyn_core::route_eval::{
    evaluate_active_route, ActiveRouteInput, DiagnosticCode, InputSignalState,
};
use auralyn_core::routing::{EndpointDirection, EndpointId, EndpointState, EnvironmentSnapshot};
use auralyn_core::stability::{diagnose_stability, next_buffer_step, StabilitySnapshot};

use crate::color;
use crate::connect::{ConnectPage, RestartNote};
use crate::connect_assist::{
    AssistAction, AssistTick, ConnectAssist, RouteKey, StartContext, VerifyContext,
};
use crate::connect_map;
use crate::control::Button;
use crate::desktop::{self, Action, Desktop};
use crate::engine::{
    Command, Engine, Listen, MixAction, ModeAction, Notice, PostAction, ProfileFile, StartWith,
    SwitchFailure,
};
use crate::frame_stats::FrameStats;
use crate::home;
use crate::hotkeys::{self, Hotkeys};
use crate::i18n::{core, core_with, keys, Lang};
use crate::live::LivePanel;
use crate::locale_file;
use crate::mix::MixPanel;
use crate::modes::ModesPanel;
use crate::obs::ObsPanel;
use crate::part::{note, OnCommand};
use crate::post_mix::PostMixPanel;
use crate::prep::{Goto, PrepPanel};
use crate::presets::PresetsPanel;
use crate::recovery;
use crate::scenes::ScenePanel;
use crate::settings;
use crate::setup::{Action as SetupAction, SetupPanel};
use crate::shell::{self, Page};
use crate::sound::{EffectPart, Part, SoundPage};
use crate::theme_file;
use crate::voice::VoicePanel;
use crate::vst::VstPage;
use auralyn_ui_model::buffer_trial::{
    trial_start, BufferTrialSession, TrialFailure, TrialPhase, TrialTickInput,
};
use auralyn_ui_model::chain::{self, Reductions};
use auralyn_ui_model::channel_signal::Signal;
use auralyn_ui_model::connect::{
    band_action, switch_allows, BandAction, Input, PrimaryStart, Purpose, Switch, SYSTEM_ROUTING,
};
use auralyn_ui_model::connect_map::{
    build_connection_map, ConnectionMapModel, HomeMapMode, MapContext, MapNodeAction,
};
use auralyn_ui_model::diagnostics::{self, Stats};
use auralyn_ui_model::flow::Flow;
use auralyn_ui_model::guided_connect::{CandidateStart, ConnectSide, ManualStart, SidePick};
use auralyn_ui_model::measurement;
use auralyn_ui_model::meter::{self, Meter, OutputTag, State as MeterState, Verdict};
use auralyn_ui_model::music::{home_focus, should_auto_start, AuroraState, AutoStart, HomeFocus};
use auralyn_ui_model::peak::{self, Limit};
use auralyn_ui_model::preparation::Usage;
use auralyn_ui_model::rack::{self, Candidate};
use auralyn_ui_model::recovery::{Choice, Engines, Exit};
use auralyn_ui_model::session::{
    compare_is_over, compare_unavailable, elapsed_label, CompareBlocker, Event as SessionEvent,
    Mute, MutePress, Phase, Side, Unapplied,
};
use auralyn_ui_model::settings::Section;
use auralyn_ui_model::shortcuts;
use auralyn_ui_model::sound::{Change, Knob};
use auralyn_ui_model::start_failure::{may_need_microphone_access, StartFailure};

mod safety;

/// 描画の周期。全メーターで1つを共有する（10.6 の最後の項）。
const FRAME: Duration = Duration::from_millis(16);
/// ピーク保護の反映待ちを読み直す間隔。
const PEAK_POLL: Duration = Duration::from_millis(500);
/// 配信用の出力の状態を読み直す間隔。
const LIVE_POLL: Duration = Duration::from_secs(1);
/// Windows の「アニメーション効果」を読み直す間隔。gpui-base は Windows では変更を知らせない。
const MOTION_POLL: Duration = Duration::from_secs(1);
/// 音楽鑑賞の「設定 ＞ 接続」を開いている間、接続マップの環境スナップショットを更新する間隔。
const ENV_DIAG_POLL: Duration = Duration::from_secs(3);
/// バッファ段階試行の計測中に稼働統計を読み直す間隔。
const TRIAL_STATS_POLL: Duration = Duration::from_secs(2);
/// 音切れの警告を監視する間隔。音楽鑑賞は稼働中ずっと（M5）、声は「システム」を開いている間だけ。
const STABILITY_WATCH_POLL: Duration = Duration::from_secs(30);
/// 右の列の幅。
pub(crate) const SAFETY_COLUMN_WIDTH: f32 = 212.;

/// 帯の下のお知らせ。`detail` は技術的な原文（ⓘ の奥に置く）、`connect` は「接続の画面へ」を添えるか、
/// `allow_missing` は「VSTの画面へ」と、読めていないVSTを除いた開始を添えるか、`recovery` は立て直しの操作。
#[derive(Clone)]
struct Message {
    text: String,
    detail: Option<String>,
    connect: bool,
    allow_missing: bool,
    recovery: Option<Recovery>,
}

/// 開始に失敗した原因の1文（原因と、次にすること）。
pub(crate) fn start_failure(cause: StartFailure) -> &'static str {
    match cause {
        StartFailure::NotFound => keys::START_NOT_FOUND,
        StartFailure::CannotOpen => keys::START_CANNOT_OPEN,
        StartFailure::Unsupported => keys::START_UNSUPPORTED,
        StartFailure::AsioFormat => keys::START_ASIO_FORMAT,
        StartFailure::AppRoute => keys::START_APP_ROUTE,
        StartFailure::Denied => keys::START_DENIED,
        StartFailure::NoInput => keys::START_NO_INPUT,
        StartFailure::App => keys::START_APP,
        StartFailure::EngineSilent => keys::START_ENGINE_SILENT,
        StartFailure::EngineStuck => keys::START_ENGINE_STUCK,
        StartFailure::Locked => keys::MODES_LOCKED,
        StartFailure::Other => keys::START_OTHER,
    }
}

/// お知らせに添える立て直しの操作。
#[derive(Clone)]
enum Recovery {
    /// VST の画面を開けなかった。「VSTの画面へ」と、通している VST ならその ID を切る操作を添える。
    Editor(Option<String>),
    /// 音声が途切れた。止まっている間は、同じ設定で再開する操作を添える。
    Resume,
    /// 直近の遅着・音切れ警告が出た。「改善案を見る」で、設定の接続の「音切れの改善」へ移る。
    Stability,
    /// ミュートを入れられなかった。使い道を切り替える画面にも出し、切り替えたあとで頼み直す。
    Mute,
    /// 機器の使用を拒否された。Windows のマイクの許可の画面を開く操作を添える。
    MicrophoneSettings,
    /// 音量を反映できなかった。画面の値を送り直す操作を添える。
    Volume,
}

/// Windows の「プライバシーとセキュリティ」のマイク。
const MICROPHONE_SETTINGS: &str = "ms-settings:privacy-microphone";

pub struct MainView {
    engine: Engine,
    desktop: Rc<RefCell<Desktop>>,
    change: Switch,
    /// 初回セットアップで使い道（音楽・声）を切り替えたときに、切替先へ引き継ぐ選択。
    setup_goal: Option<auralyn_ui_model::setup::Goal>,
    next_draft: Option<auralyn_ui_model::connect::Saved>,
    /// 読めていない VST があって断られた開始（内側の `None` は保存した入出力）。除いて始めるときに送り直す。
    /// 送り直すか閉じるまでは、「かんたん」から頼んだ開始の結果をまだ待っている。
    missing_start: Option<Option<StartWith>>,
    /// 反映できていない音量。お知らせを閉じても、反映できるまで覚える。
    unapplied: Unapplied,
    lang: Lang,
    page: Page,
    /// 画面を開いた回数。変わるたびに中身を不透明度だけで短く出し（`part::fade`）、送り位置を先頭へ戻す（`turn_page`）。
    page_epoch: u64,
    /// 中央の列と右の列の送り位置（続きの印に使う）。
    page_scroll: ScrollHandle,
    /// 音楽鑑賞の接続の「かんたん｜詳細設定」の切り替え。詳細設定で続けるときに、ここまで送る。
    manual_anchor: ScrollAnchor,
    /// 音楽鑑賞の接続の「音切れの改善」。お知らせの「改善案を見る」で、ここまで送る。
    trial_anchor: ScrollAnchor,
    safety_scroll: ScrollHandle,
    /// 行き先（レール）を替えた回数。子の列を出し直すのに使う。
    page_opened: u64,
    /// 設定の画面で開いている区切り。
    settings_section: Section,
    /// 音づくりの中で開いている行き先。窓を閉じるまで覚え、保存しない。
    sound_part: Part,
    /// 音楽鑑賞の「エフェクト」の中で開いている行き先。同じく保存しない。
    effect_part: EffectPart,
    /// オーロラと波形の演出を出す（`visuals_file`）。音楽鑑賞のホームだけに効く。
    visuals_enabled: bool,
    phase: Phase,
    mute: Mute,
    bypassed: bool,
    input_name: Option<String>,
    output_name: Option<String>,
    message: Option<Message>,
    input: Meter,
    output: Meter,
    /// 加工後（出力音量・ピーク保護・ミュートの前）。音の流れの帯だけが使う。
    processed: Meter,
    flow: Flow,
    /// 音楽鑑賞のホームの多層オーロラと余韻。
    aurora: AuroraState,
    /// オーロラを最後に進めた時刻。
    aurora_at: Instant,
    /// 音楽鑑賞で起動したときに音声を自動で始める（`autostart_file`）。
    auto_start_music: bool,
    /// この画面を開いた時点の自動開始の設定。開いたあとに入れても、効くのは次に起動したとき。
    auto_start_at_launch: bool,
    /// 自動開始の判断を済ませた。手で始めた・止めたあとや、使い道の切り替えのあとは始めない。
    auto_start_attempted: bool,
    /// プリセットの適用を頼んで、結果を待っている。待つ間は切り替えを重ねて押させない。
    applying_preset: bool,
    /// 声の通り道の各段が下げた量。
    reductions: Reductions,
    level_seq: u64,
    /// ピーク保護の反映待ちを最後に読み直した時刻。
    peak_polled: Instant,
    /// 歌・雑談の状態を最後に読み直した時刻（上の帯に出すので、どの画面でも読む）。
    modes_polled: Instant,
    /// 配信用の出力を最後に読み直した時刻。
    live_polled: Instant,
    /// 動きを減らす設定を最後に読み直した時刻。
    motion_polled: Instant,
    /// 接続の画面で、動いている ASIO の入力の信号を見ている（エンジンに監視を頼んでいる）。
    channel_scan: bool,
    channel_signal: Signal,
    /// いま音が来ているチャンネル。変わったときだけ描き直す。
    channel_heard: Vec<usize>,
    /// 動いている接続が ASIO の機器なら、その入力のペア（開始の知らせで受ける）。
    asio_pair: Option<[usize; 2]>,
    /// 実際に開始されたバッファサイズ・サンプルレート（ASIO 固定バッファ照合・段階試行に使う）。
    actual_buffer_size: Option<u32>,
    actual_sample_rate: Option<u32>,
    /// 音楽鑑賞の非永続バッファ段階試行セッション。
    buffer_trial: BufferTrialSession,
    /// 「音切れの改善」の開閉（普段は畳む）。
    trial_fold: crate::part::Fold,
    trial_stats_polled: Instant,
    stability_watch_polled: Instant,
    stability_warned: bool,
    /// 入力のペアを替えて始め直している。途中の止まった知らせでは止まった表示にしない。
    restarting: bool,
    /// 音声が始まった時刻（帯の経過時間）。入力のペアを替えて始め直しても続ける。
    running_since: Option<Instant>,
    /// 帯に出している経過時間（秒）。1秒進んだときだけ描き直す。
    elapsed_shown: Option<u64>,
    /// 窓をトレイへ隠している。隠れている間はメーターを計算しない（DESIGN.md 10.6）。
    hidden: Rc<Cell<bool>>,
    input_gain: crate::part::Level,
    /// 音楽鑑賞で「再生元の音量」（VST 前の入力音量）を畳んでおく開閉状態。
    input_gain_fold: crate::part::Fold,
    output_gain: crate::part::Level,
    /// 「大きすぎ」の札のフォーカス（`keep_output_focus`）。
    too_loud_focus: FocusHandle,
    /// 表示言語を保存するフォルダ。
    config_dir: PathBuf,
    /// 音楽鑑賞の非同期環境観測ワーカー（UI スレッドをブロックしない）。
    env_diag: vst_host_lib::environment_diag::EnvironmentDiagWorker,
    env_diag_pending: bool,
    env_diag_polled: Instant,
    /// 音楽鑑賞の 3 ステップ接続案内・通過確認・チャンネル探索・LKG 差分復旧。
    connect_assist: ConnectAssist,
    /// 音楽鑑賞の接続で出している側（かんたん・詳細設定）。アプリを閉じるまで覚え、保存しない。
    connect_side: SidePick,
    /// スキャンで見つかった VST（届いた順）。追加の候補は、最近足したものを先頭にして入れる。
    candidates: Vec<Candidate>,
    /// 最近足した VST の場所（新しい順、`recent_file`）。
    recent: Vec<String>,
    /// 足したので、次に並びが届いたら候補を並べ直す（送るときは窓に触れないため）。
    resort: bool,
    /// お気に入りの VST の場所（`favorite_file`）。使い道で分けない。
    favorites: Vec<String>,
    connect: ConnectPage,
    vst: VstPage,
    scan_folders: crate::vst_folders::ScanFolders,
    /// 保存した接続（最後に始めた接続）の使い道が音楽。ホームに構成の切り替えを出す。
    music: bool,
    /// 保存した接続の入力がアプリの音声（再生元の案内を出さない）。
    from_app: bool,
    source_hint: auralyn_ui_model::music::SourceHint,
    /// ホームに再生元の案内を出す。
    show_source_hint: bool,
    presets: PresetsPanel,
    voice: VoicePanel,
    live: LivePanel,
    mix: MixPanel,
    post: PostMixPanel,
    modes: ModesPanel,
    /// 保存した入出力が無いと分かってから、まだ一度も始まっていない。ホームに「はじめての設定」を出す。
    first_run: bool,
    setup: SetupPanel,
    /// 音声エンジンが落ちて、まだ始め直していない。ホームに復旧のカードを出す。
    recovery: Option<Exit>,
    /// 最後に始まった・落ちた音声の子の世代。
    engines: Engines,
    /// 設定の画面の稼働統計。`None` は読めていない・読めなかった。
    stats: Option<Stats>,
    mix_stats: diagnostics::Mix,
    /// 音楽鑑賞の稼働統計の開閉（普段は畳む）。
    diag_fold: crate::part::Fold,
    /// 配信ミックスの診断の開閉（普段は畳む）。
    mix_diag_fold: crate::part::Fold,
    /// 音楽鑑賞の「言葉の意味」の開閉（普段は畳む）。
    terms_fold: crate::part::Fold,
    /// 読み込みを止めた VST のリセットの直前の結果（失敗なら理由。スキャン中は断られる）。
    cleared: Option<Result<(), String>>,
    sound: SoundPage,
    obs: ObsPanel,
    scenes: ScenePanel,
    prep: PrepPanel,
    /// 設定＞ホットキーのキーの取得。
    hotkeys: Hotkeys,
    _hotkeys_blur: Subscription,
    _hotkeys_away: Subscription,
    /// 上のお知らせを Esc で閉じる。
    _notice_esc: Subscription,
    _ticker: Task<()>,
    /// `AURALYN_FRAME_STATS=1` のときだけ、描画の回数と時間を数える（`frame_stats`）。
    frame_stats: Option<FrameStats>,
}

impl MainView {
    pub fn new(
        engine: Engine,
        lang: Lang,
        config_dir: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let desktop = Rc::new(RefCell::new(Desktop::new(lang, &config_dir)));
        let hidden = Rc::new(Cell::new(false));
        if desktop.borrow().tray_error.is_none() {
            let hidden = hidden.clone();
            window.on_window_should_close(cx, move |window, cx| {
                crate::part::finish_moving(window, cx);
                desktop::set_shown(window, false);
                hidden.set(true);
                false
            });
        }
        cx.observe_window_appearance(window, |_, window, _| {
            window.on_next_frame(|window, _| {
                desktop::set_dark_title(window, color::theme() != Theme::Light)
            });
        })
        .detach();
        Self::session(engine, lang, config_dir, desktop, hidden, window, cx)
    }

    fn session(
        engine: Engine,
        lang: Lang,
        config_dir: PathBuf,
        shared: Rc<RefCell<Desktop>>,
        hidden: Rc<Cell<bool>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let auto_start_music = crate::autostart_file::load(&config_dir);
        let music = engine.workspace.purpose == Purpose::Music;
        let levels = engine.workspace.levels;
        desktop::set_dark_title(window, color::theme() != Theme::Light);
        let input_gain = crate::part::Level::new(cx, (0.0, 200.0, 1.0), 100.0);
        let input_gain_fold = crate::part::Fold::default();
        if (levels.input - 1.0).abs() > f32::EPSILON {
            input_gain_fold.set(true);
        }
        let output_gain = crate::part::Level::new(cx, (0.0, 200.0, 1.0), 100.0);
        // 既定位置（目印・ダブルクリック・↶ で戻る先）は常に 100% に保ち、保存済みの値だけを初期位置に反映する。
        input_gain.set(levels.input * 100.0, window, cx);
        output_gain.set(levels.output * 100.0, window, cx);
        cx.subscribe(input_gain.state(), |this, _, event: &SliderEvent, _| {
            let (SliderEvent::Change(value) | SliderEvent::Release(value)) = event;
            this.send_volume(Side::Input, value.end());
        })
        .detach();
        cx.subscribe(output_gain.state(), |this, _, event: &SliderEvent, _| {
            let (SliderEvent::Change(value) | SliderEvent::Release(value)) = event;
            this.send_volume(Side::Output, value.end());
        })
        .detach();
        let mut connect = ConnectPage::new(lang, window, cx);
        let mut setup = SetupPanel::new(window, cx);
        if music {
            setup.set_goal(auralyn_ui_model::setup::Goal::Music, window, cx);
            connect.handoff.pick(Purpose::Music);
            connect.handoff.follow_link();
        }
        for state in [&setup.input, &setup.output] {
            cx.subscribe(
                state,
                |this, _, _: &SelectEvent<SearchableVec<SharedString>>, cx| {
                    // 前のマイクの結果を、替えたマイクのものとして描かない。
                    this.tick_mic(cx);
                    cx.notify();
                },
            )
            .detach();
        }
        for state in connect.detail_choices() {
            cx.subscribe(state, |this, _, _: &SelectEvent<Vec<SharedString>>, cx| {
                this.connect.edited(cx);
                cx.notify();
            })
            .detach();
        }
        let vst = VstPage::new(window, cx);
        let scan_folders = crate::vst_folders::ScanFolders::new(&config_dir, window, cx);
        cx.subscribe_in(
            scan_folders.draft(),
            window,
            |this, _, event: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    if !this.vst.scanning() && this.scan_folders.add(window, cx) {
                        this.send(Command::ScanPlugins);
                    }
                    cx.notify();
                }
            },
        )
        .detach();
        let presets = PresetsPanel::new(music, window, cx);
        cx.subscribe(&presets.name, |this, _, event: &InputEvent, cx| {
            if let InputEvent::PressEnter { .. } = event {
                if let Some(command) = this.presets.save(cx) {
                    this.send(command);
                }
            }
            cx.notify();
        })
        .detach();
        cx.subscribe(&presets.rename, |this, _, event: &InputEvent, cx| {
            if let InputEvent::PressEnter { .. } = event {
                if let Some(command) = this.presets.rename(cx) {
                    this.send(command);
                }
            }
            cx.notify();
        })
        .detach();
        let sound = SoundPage::new(cx);
        cx.subscribe(sound.amount.state(), |this, _, event: &SliderEvent, _| {
            this.send(sound_command(event, |v| Change::Amount(v / 100.0)));
        })
        .detach();
        cx.subscribe(sound.strength.state(), |this, _, event: &SliderEvent, _| {
            this.send(sound_command(event, |v| Change::Strength(v / 100.0)));
        })
        .detach();
        for (knob, level) in Knob::ALL.into_iter().zip(&sound.knobs) {
            cx.subscribe(level.state(), move |this, _, event: &SliderEvent, _| {
                this.send(sound_command(event, |v| knob.change(v)));
            })
            .detach();
        }
        for (limit, panel) in [
            (Limit::Sample, &sound.peak),
            (Limit::TruePeak, &sound.true_peak),
        ] {
            for level in [&panel.ceiling, &panel.release] {
                cx.subscribe(level.state(), move |this, _, event: &SliderEvent, cx| {
                    let panel = this.sound.limiter(limit);
                    let command = match event {
                        SliderEvent::Change(_) => panel.preview(cx),
                        SliderEvent::Release(_) => panel.limits(cx),
                    };
                    this.send(command);
                })
                .detach();
            }
        }
        cx.subscribe_in(
            &connect.host,
            window,
            |this, _, _: &SelectEvent<Vec<SharedString>>, window, cx| {
                this.connect.app_edited(cx);
                this.connect.fill(window, cx);
                cx.notify();
            },
        )
        .detach();
        cx.subscribe_in(
            &connect.purpose,
            window,
            |this, _, _: &SelectEvent<Vec<SharedString>>, window, cx| {
                this.connect.handoff.clear();
                this.connect.purpose_changed(window, cx);
                cx.notify();
            },
        )
        .detach();
        cx.subscribe_in(
            &connect.source,
            window,
            |this, _, _: &SelectEvent<Vec<SharedString>>, window, cx| {
                this.connect.app_edited(cx);
                this.connect.devices_changed(window, cx);
                // アプリの音声を選んだら、一覧をすぐ読む。
                if this.connect.uses_app(cx) {
                    this.send(Command::Mix(MixAction::Apps));
                }
                cx.notify();
            },
        )
        .detach();
        cx.subscribe_in(
            &connect.app,
            window,
            |this, _, _: &SelectEvent<Vec<SharedString>>, window, cx| {
                this.connect.app_edited(cx);
                this.connect.app_changed(window, cx);
                cx.notify();
            },
        )
        .detach();
        cx.subscribe(
            &connect.route,
            |this, _, _: &SelectEvent<Vec<SharedString>>, cx| {
                this.connect.app_edited(cx);
                cx.notify();
            },
        )
        .detach();
        for (state, is_input) in [(&connect.input, true), (&connect.output, false)] {
            cx.subscribe_in(
                state,
                window,
                move |this, _, _: &SelectEvent<SearchableVec<SharedString>>, window, cx| {
                    this.connect.edited(cx);
                    if is_input {
                        this.connect.picks.input_picked();
                    }
                    this.connect.devices_changed(window, cx);
                    cx.notify();
                },
            )
            .detach();
        }
        let mix = MixPanel::new(window, cx, Self::send);
        let post = PostMixPanel::new(window, cx);
        cx.subscribe_in(
            mix.source_state(),
            window,
            |this, _, _: &SelectEvent<Vec<SharedString>>, window, cx| {
                this.mix.source_changed(this.lang, window, cx);
                cx.notify();
            },
        )
        .detach();
        // 最初はホームを出すので、配信ミックスに要るもの（機器・配信用の出力・ミックスとミックス後の VST の状態）を読んでおく。
        for command in [
            Command::ListDevices,
            Command::ListProfiles,
            Command::LiveOutput(None),
            Command::Mix(MixAction::Read),
            Command::PostMix(PostAction::Read, None),
            Command::Modes(ModeAction::Read),
            Command::ReadSound,
        ] {
            engine.send(command);
        }
        let ticker = cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor().timer(FRAME).await;
            if this
                .update_in(cx, |this, window, cx| this.tick(window, cx))
                .is_err()
            {
                break;
            }
        });
        let now = Instant::now();
        let desktop = shared.borrow();
        let obs = ObsPanel::new(
            if music {
                &engine.workspace.dir
            } else {
                &config_dir
            },
            engine.sender(),
            engine.timing.clone(),
            window,
            cx,
        );
        let scenes = ScenePanel::new(&engine.workspace.dir, window, cx);
        let prep = PrepPanel::new(&engine.workspace.dir, window, cx);
        if let Some(error) = &desktop.tray_error {
            log::warn!("トレイを作れません: {error}");
        }
        if let Some(error) = &desktop.shortcuts_error {
            log::warn!("ショートカットを登録できません: {error}");
        }
        for failed in &desktop.shortcuts {
            if let Some(error) = &failed.error {
                log::warn!("{} を登録できません: {error}", failed.binding.shortcut);
            }
        }
        let message = match &desktop.shortcuts_error {
            Some(error) => Some((
                keys::SHORTCUTS_UNREADABLE,
                Some(crate::obs_text::original(lang, error)),
            )),
            None => desktop.shortcut_failed().then(|| {
                let key = if music {
                    keys::HOTKEY_FAILED_MUSIC
                } else {
                    keys::HOTKEY_FAILED
                };
                (key, None)
            }),
        }
        .map(|(key, detail)| Message {
            text: core(lang, key).to_owned(),
            detail,
            connect: false,
            allow_missing: false,
            recovery: None,
        });
        drop(desktop);
        let hotkeys = Hotkeys::new(lang, window, cx);
        let hotkeys_blur = cx.on_blur(&hotkeys.focus, window, |this, _, cx| {
            this.hotkeys.cancel(&mut this.desktop.borrow_mut());
            cx.notify();
        });
        // 取得中に窓が隠れた・ほかへ移ったら取り消す（登録を外したままにしない）。
        let hotkeys_away = cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                this.hotkeys.cancel(&mut this.desktop.borrow_mut());
                cx.notify();
            }
        });
        // 使い道の切り替えの確認を Esc で取り消す。上のお知らせも Esc で閉じる。部品（選ぶ欄・小窓・値の欄・キーの取得）が受けた Esc は、伝わらないのでここへ来ない。
        // 根の要素の key_down では、何にもフォーカスが無いとき届かないので、キーの観察で拾う。
        let notice_esc = cx.observe_keystrokes(|this, event, window, cx| {
            let key = &event.keystroke;
            if event.action.is_none()
                && key.key == "escape"
                && !key.modifiers.modified()
                && !window.has_active_dialog(cx)
            {
                if matches!(this.change, Switch::Confirm(_)) {
                    this.change.cancel();
                } else if this.message.is_some() {
                    this.close_message();
                } else {
                    return;
                }
                cx.notify();
            }
        });
        let page_scroll = ScrollHandle::default();
        let mut view = Self {
            engine,
            desktop: shared,
            change: Switch::Idle,
            setup_goal: None,
            next_draft: None,
            missing_start: None,
            unapplied: Unapplied::default(),
            lang,
            page: Page::Home,
            page_epoch: 0,
            manual_anchor: ScrollAnchor::for_handle(page_scroll.clone()),
            trial_anchor: ScrollAnchor::for_handle(page_scroll.clone()),
            page_scroll,
            safety_scroll: ScrollHandle::default(),
            page_opened: 0,
            settings_section: Section::first(music),
            sound_part: Part::default(),
            effect_part: EffectPart::default(),
            visuals_enabled: crate::visuals_file::load(&config_dir),
            phase: Phase::LAUNCH,
            mute: Mute::new(levels.muted),
            bypassed: false,
            input_name: None,
            output_name: None,
            message,
            input: Meter::stopped(now),
            output: Meter::stopped(now),
            processed: Meter::stopped(now),
            flow: Flow::default(),
            aurora: AuroraState::new(),
            aurora_at: now,
            auto_start_music,
            auto_start_at_launch: auto_start_music,
            auto_start_attempted: false,
            applying_preset: false,
            reductions: Reductions::default(),
            level_seq: 0,
            peak_polled: now,
            modes_polled: now,
            live_polled: now,
            motion_polled: now,
            channel_scan: false,
            channel_signal: Signal::default(),
            channel_heard: Vec::new(),
            asio_pair: None,
            actual_buffer_size: None,
            actual_sample_rate: None,
            buffer_trial: BufferTrialSession::default(),
            trial_fold: Default::default(),
            trial_stats_polled: now,
            stability_watch_polled: now,
            stability_warned: false,
            restarting: false,
            running_since: None,
            elapsed_shown: None,
            hidden,
            input_gain,
            input_gain_fold,
            output_gain,
            too_loud_focus: cx.focus_handle().tab_stop(true),
            candidates: Vec::new(),
            recent: crate::recent_file::load(&config_dir),
            resort: false,
            favorites: crate::favorite_file::load(&config_dir),
            connect_assist: ConnectAssist::new(&config_dir, music),
            connect_side: SidePick::default(),
            env_diag: vst_host_lib::environment_diag::EnvironmentDiagWorker::new(),
            env_diag_pending: false,
            env_diag_polled: now,
            config_dir,
            connect,
            vst,
            scan_folders,
            music,
            from_app: false,
            source_hint: Default::default(),
            show_source_hint: false,
            presets,
            voice: VoicePanel::new(window, cx),
            live: LivePanel::new(window, cx),
            mix,
            post,
            modes: ModesPanel::default(),
            first_run: false,
            setup,
            recovery: None,
            engines: Engines::default(),
            stats: None,
            mix_stats: diagnostics::Mix::default(),
            diag_fold: Default::default(),
            mix_diag_fold: Default::default(),
            terms_fold: Default::default(),
            cleared: None,
            sound,
            obs,
            scenes,
            prep,
            hotkeys,
            _hotkeys_blur: hotkeys_blur,
            _hotkeys_away: hotkeys_away,
            _notice_esc: notice_esc,
            _ticker: ticker,
            frame_stats: FrameStats::from_env(now),
        };
        if music {
            view.refresh_environment(false);
        }
        view
    }

    fn tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        crate::part::finish_unseen(window, cx);
        let mut changed = false;
        for notice in self.engine.notices.try_iter().collect::<Vec<_>>() {
            self.apply(notice, window, cx);
            changed = true;
        }
        changed |= self.obs.poll(window, cx);
        changed |= self.tick_mic(cx);
        let elapsed = self.running_since.map(|since| since.elapsed().as_secs());
        if elapsed != self.elapsed_shown {
            self.elapsed_shown = elapsed;
            changed = true;
        }
        if let Some(scene) = self.obs.take_scene().filter(|_| !self.music) {
            if let Some(name) = self.scenes.action(&scene) {
                self.engine.send(Command::Modes(ModeAction::Scene(name)));
            }
        }
        if !self.music && self.page == Page::Settings && !self.hidden.get() {
            self.obs.recheck();
        }
        // 接続の確認は音楽を聴くときは出さないので、読みにも行かない。
        if self.page == Page::Home && !self.hidden.get() && !self.music {
            if let Some(command) = self.prep.tick(window, cx) {
                self.engine.send(command);
            }
        }
        // 接続の画面（またはチャンネル探索中）で ASIO が動いている間だけ、入力チャンネルごとの信号を送らせる。
        let scan = (self.showing_connect() || self.connect_assist.probe_active())
            && !self.hidden.get()
            && self.phase == Phase::Running
            && self.asio_pair.is_some();
        if scan != self.channel_scan {
            self.channel_scan = scan;
            self.channel_signal.clear();
            self.engine.send(Command::ChannelScan(scan));
        }
        // 非同期環境観測ワーカーの完了をノンブロッキングで取り込む。
        if self.env_diag_pending {
            if let vst_host_lib::environment_diag::DiagPoll::Ready(snapshot) = self.env_diag.poll()
            {
                self.env_diag_pending = false;
                self.connect_assist.set_snapshot(snapshot);
                changed = true;
            }
        } else if self.music
            && !self.hidden.get()
            && self.showing_connect()
            && self.env_diag_polled.elapsed() >= ENV_DIAG_POLL
        {
            // 設定＞接続の接続マップ表示中だけ数秒おきに最新化する（TTL 2 秒・非同期）。
            self.refresh_environment(false);
        }
        // 保持の時間が切れて「来ていない」に変わったときも描き直す。
        let heard = self.channel_signal.heard(Instant::now());
        changed |= std::mem::replace(&mut self.channel_heard, heard) != self.channel_heard;
        // 接続の画面を出している間は、配信用の出力が届いているかを読み直す。
        if self.page == Page::Connect
            && !self.hidden.get()
            && self.live_polled.elapsed() >= LIVE_POLL
        {
            self.live_polled = Instant::now();
            self.engine.send(Command::LiveOutput(None));
        }
        // 起動中に Windows の「アニメーション効果」を切り替えても追う（DESIGN 5.6）。値が変わったときだけ
        // gpui-pre が窓を描き直し、途中の動きは最後の状態へ飛ぶ。
        if self.motion_polled.elapsed() >= MOTION_POLL {
            self.motion_polled = Instant::now();
            gpui_kit::base::apply_system_reduce_motion(cx);
        }
        // 歌・雑談と操作ロックは上の帯に出すので、窓が見えている間は  500ms ごとに読み直す
        // （手で音を変えていまの調整になったときや、ショートカットでの切り替えも追う）。登録が無ければ読まない。
        if !self.hidden.get() && self.modes.polls() && self.modes_polled.elapsed() >= PEAK_POLL {
            self.modes_polled = Instant::now();
            self.engine.send(Command::Modes(ModeAction::Read));
        }
        // 反映待ちのあいだと ON の true-peak 制限は 500ms ごとに読み直す（`peak::polls`）。
        if self.page == Page::Sound && self.peak_polled.elapsed() >= PEAK_POLL {
            for limit in Limit::ALL {
                // 音楽鑑賞の通り道はどの子にも出すので、大きな音を抑えるの反映待ちは子によらず読み直す。
                let shown =
                    self.shown_part() == Some(Part::Peak) || (self.music && limit == Limit::Sample);
                if !self.hidden.get() && shown && self.sound.limiter(limit).polls() {
                    self.peak_polled = Instant::now();
                    self.engine.send(Command::ReadPeak(limit));
                }
            }
            let checking = self.shown_part() == Some(Part::Check);
            let open = self
                .voice
                .open(checking && self.phase == Phase::Running && !self.hidden.get());
            if let Some(command) = open {
                self.engine.send(command);
            }
            if checking && self.voice.polls() {
                self.peak_polled = Instant::now();
                self.engine.send(Command::Listen(Listen::Status));
            }
            if self.shown_part() == Some(Part::Noise) && self.sound.shows_measurement() {
                self.peak_polled = Instant::now();
                self.engine
                    .send(Command::Measure(measurement::Action::Read));
            }
        }
        let actions = self.desktop.borrow_mut().poll();
        for action in actions {
            match action {
                Action::Shortcut(action) => self.shortcut(action, window, cx),
                Action::Show => {
                    desktop::set_shown(window, true);
                    self.hidden.set(false);
                    self.engine.send(Command::Modes(ModeAction::Read));
                    window.activate_window()
                }
                Action::Quit => cx.quit(),
            }
            changed = true;
        }
        // 隠れている間は録らない。
        if self.hidden.get() {
            for command in self.voice.leave() {
                self.engine.send(command);
            }
        }
        // 隠れている間は描かない。出し直したら、最新の値と経った時間から続ける。下げた量と発声は読むたびに
        // 重ね直すので、隠れている間も読み捨てる（出し直したときに、隠れていた間の量を出さない）。
        let slot = self
            .engine
            .levels
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if !self.hidden.get() {
            let fresh_peaks = if slot.seq != self.level_seq {
                self.level_seq = slot.seq;
                let at = slot.received_at.unwrap_or_else(Instant::now);
                self.input.receive(slot.input, at);
                self.output.receive(slot.output, at);
                // テスト音などで子が加工後を送らないあいだは、出力で代える。
                self.processed
                    .receive(slot.processed.unwrap_or(slot.output), at);
                let r = slot.reductions;
                self.reductions.receive(
                    [r.noise, r.voice, r.peak],
                    slot.speech,
                    self.sound.guards_voice(),
                    at,
                );
                Some((
                    slot.input[0].abs().max(slot.input[1].abs()),
                    slot.output[0].abs().max(slot.output[1].abs()),
                ))
            } else {
                None
            };
            let now = Instant::now();
            changed |= self.input.tick(now);
            changed |= self.output.tick(now);
            changed |= self.processed.tick(now);
            changed |= self.reductions.tick(now);
            if self.music {
                changed |= self.tick_aurora(now, cx.reduce_motion());
                let should_save_flowing = self.connect_assist.tick(AssistTick {
                    now,
                    running: self.phase == Phase::Running,
                    muted: self.mute.shown(),
                    output_gain_positive: self.output_gain.value(cx) > 0.0,
                    fresh_peaks,
                    window_hidden: false,
                    external_freeze: self.buffer_trial.is_freezing_lkg(),
                });
                if should_save_flowing {
                    self.connect_assist.record_flowing(
                        &self.config_dir,
                        self.connect.running.as_ref(),
                        self.asio_pair,
                    );
                }
                if self.connect_assist.is_freezing_lkg() {
                    changed = true;
                }
                if self.buffer_trial.needs_stats_poll() {
                    let completed = self.buffer_trial.tick(
                        TrialTickInput {
                            running: self.phase == Phase::Running,
                            muted: self.mute.shown(),
                            output_gain_positive: self.output_gain.value(cx) > 0.0,
                            window_hidden: false,
                            fresh_peaks,
                        },
                        now,
                    );
                    if completed || self.trial_stats_polled.elapsed() >= TRIAL_STATS_POLL {
                        self.trial_stats_polled = now;
                        self.engine.send(Command::ReadStats);
                    }
                    changed = true;
                } else if self.phase == Phase::Running
                    && self.stability_watch_polled.elapsed() >= STABILITY_WATCH_POLL
                {
                    // 通常稼働中の音切れ警告監視（30 秒間隔で軽量な統計読み取り）。
                    self.stability_watch_polled = now;
                    self.engine.send(Command::ReadStats);
                }
            } else if self.phase == Phase::Running
                && self.page == Page::Settings
                && self.settings_section == Section::System
                && self.stability_watch_polled.elapsed() >= STABILITY_WATCH_POLL
            {
                // 声の診断情報は普段は畳んである。開いている間に音切れが増えたら開くよう、ここでも読み直す。
                self.stability_watch_polled = now;
                self.engine.send(Command::ReadStats);
            }
        } else if self.music {
            self.connect_assist.tick(AssistTick {
                now: Instant::now(),
                running: self.phase == Phase::Running,
                muted: self.mute.shown(),
                output_gain_positive: self.output_gain.value(cx) > 0.0,
                fresh_peaks: None,
                window_hidden: true,
                external_freeze: self.buffer_trial.is_freezing_lkg(),
            });
            if self.buffer_trial.needs_stats_poll() {
                self.buffer_trial.tick(
                    TrialTickInput {
                        running: self.phase == Phase::Running,
                        muted: self.mute.shown(),
                        output_gain_positive: self.output_gain.value(cx) > 0.0,
                        window_hidden: true,
                        fresh_peaks: None,
                    },
                    Instant::now(),
                );
            }
        }
        let was = self.input_signal();
        let quiet = self.source_hint.update(
            self.phase.running(),
            self.from_app,
            self.input.state(),
            Instant::now(),
        );
        self.show_source_hint = self.music && quiet;
        let signal = self.input_signal();
        if signal == InputSignalState::Silent && signal != was {
            // 5 秒無音が成立したタイミングで環境スナップショットを更新し、LKG 差分を最新化する。
            self.refresh_environment(true);
        }
        changed |= was != signal;
        if changed {
            // 音の流れの帯は声だけ。音楽鑑賞はオーロラ（`tick_aurora`）が受け持つ。
            if !self.music {
                self.flow.update(
                    self.phase.running(),
                    &self.input,
                    &self.processed,
                    cx.reduce_motion(),
                );
            }
            // shortcut: メーターのために窓全体（レール・帯・画面）を 16ms ごとに組み直す。重くなったらメーターの部分を別の Entity に分け、そこだけ notify する。
            cx.notify();
            if let Some(stats) = &mut self.frame_stats {
                stats.notified();
            }
        }
        if let Some(line) = self
            .frame_stats
            .as_mut()
            .and_then(|stats| stats.take(Instant::now()))
        {
            log::info!(target: "frame", "{line}");
        }
    }

    /// オーロラを1周期進め、描き直すかを返す。余韻は音の値が変わらなくても進むので、毎周期呼ぶ。
    fn tick_aurora(&mut self, now: Instant, reduce_motion: bool) -> bool {
        let dt = now.saturating_duration_since(self.aurora_at).as_secs_f32();
        self.aurora_at = now;
        let (was_animating, had_wave) = (self.aurora.is_animating(), self.aurora.has_wave());
        self.aurora.update(
            self.visuals_enabled,
            self.phase.running(),
            self.mute.shown() || self.processed.state() != MeterState::Live,
            self.processed.smoothed(),
            dt,
            reduce_motion,
        );
        // 静まったあとは描き直さない。
        was_animating || self.aurora.is_animating() || had_wave != self.aurora.has_wave()
    }

    /// 起動して最初に機器の一覧が届いたときに、音声を自動で始めるかを1回だけ決める。
    /// あとから機器をつないだ・設定を入れただけでは、勝手に始めない。
    fn try_auto_start(&mut self) {
        let start = should_auto_start(AutoStart {
            music: self.music,
            opt_in_enabled: self.auto_start_at_launch,
            already_attempted: self.auto_start_attempted,
            phase: self.phase,
            devices: self.connect.devices_state(),
            can_resume: self.connect.can_resume(),
            has_next_draft: self.next_draft.is_some(),
            has_recovery: self.recovery.is_some(),
            first_run: self.first_run,
            from_app: self.connect.saved_uses_app(),
            switch_idle: matches!(self.change, Switch::Idle),
        });
        self.auto_start_attempted = true;
        if start {
            // 帯の開始と同じ、保存した入出力での開始。ケーブルの折り返しはエンジンが断る。
            // 起動時のお知らせ（ショートカットを登録できないなど）は消さない。
            self.advance(SessionEvent::StartRequested);
            self.engine.send(Command::Start);
        }
    }

    fn apply(&mut self, notice: Notice, window: &mut Window, cx: &mut Context<Self>) {
        match notice {
            Notice::MissingPlugins(start) => {
                self.missing_start = Some(start.map(|start| *start));
                self.advance(SessionEvent::StartFailed);
                let key = if self.music {
                    keys::WORKSPACE_MISSING_MUSIC
                } else {
                    keys::WORKSPACE_MISSING
                };
                self.say(core(self.lang, key).to_owned());
                if let Some(message) = &mut self.message {
                    message.allow_missing = true;
                }
            }
            Notice::Ready => self.advance(SessionEvent::Ready),
            Notice::Starting => self.advance(SessionEvent::StartRequested),
            Notice::ChangeFailed(failure) => {
                self.setup_goal = None;
                self.change.finish();
                // 開始を断られたときは、結果を待つ表示に残さない。始め直しを断られたときは、元の接続が流れたまま。
                if matches!(self.phase, Phase::Starting) {
                    self.advance(if self.restarting {
                        SessionEvent::Started
                    } else {
                        SessionEvent::StartFailed
                    });
                }
                // 効いていないミュートの案内は、切り替えの失敗で消さない（画面が替わらないので、失敗は見て分かる）。
                if self.mute_alert().is_some() {
                    log::warn!("使い道を切り替えられません（ミュートの案内を残す）");
                    return;
                }
                let text = match failure {
                    SwitchFailure::Busy => format!(
                        "{} {}",
                        core(self.lang, keys::WORKSPACE_FAILED),
                        core(self.lang, keys::WORKSPACE_FAILED_BUSY)
                    ),
                    SwitchFailure::StopFailed => {
                        core(self.lang, keys::WORKSPACE_FAILED_STOP).to_owned()
                    }
                    SwitchFailure::PurposeMismatch => {
                        core(self.lang, keys::WORKSPACE_PURPOSE_MISMATCH).to_owned()
                    }
                    SwitchFailure::Detail(raw) => {
                        return self.say_failed(core(self.lang, keys::WORKSPACE_FAILED), &raw)
                    }
                };
                self.say(text);
            }
            Notice::Changed(workspace) => {
                // 切り替えの終わり際に押した緊急ミュートは、古いエンジンが受け取る前に閉じることがある。
                // 入れられなかったミュートも、新しいエンジンで頼み直す（失敗すれば、また知らせる）。
                let muted = self.mute.shown() || self.mute_alert().is_some();
                let setup_goal = self.setup_goal.take();
                let engine = Engine::open(self.config_dir.clone(), workspace);
                let draft = self.change.finish();
                let mut connect_side = self.connect_side;
                *self = Self::session(
                    engine,
                    self.lang,
                    self.config_dir.clone(),
                    self.desktop.clone(),
                    self.hidden.clone(),
                    window,
                    cx,
                );
                self.next_draft = draft;
                // かんたんの選択は作り直して消えたので、引き継ぐものは無い。
                connect_side.settle();
                self.connect_side = connect_side;
                // 選んで始めようとした接続は、詳細設定の欄に入る。
                if self.next_draft.is_some() {
                    self.show_manual_side();
                }
                // 使い道を切り替えたあとは、自動では始めない。
                self.auto_start_attempted = true;
                if muted {
                    self.urgent_mute();
                }
                if let Some(goal) = setup_goal {
                    // 初回セットアップからの切替は、ホームのまま選んだ使い道の画面を出す。
                    self.first_run = !self
                        .engine
                        .workspace
                        .dir
                        .join("last_audio_config.json")
                        .exists();
                    self.setup.set_goal(goal, window, cx);
                    self.connect.handoff.pick(goal.purpose());
                } else {
                    self.open(Page::Connect);
                    self.say(core(self.lang, keys::WORKSPACE_CHECK).to_owned());
                }
            }
            Notice::Preparation {
                observation,
                confirm,
            } => self.prep.apply(observation, confirm),
            // 落ちた子の開始の知らせが、落ちた知らせよりあとに届いた（別のスレッドから届く）。
            Notice::Started { engine, .. }
                if !self.engines.start(
                    engine,
                    self.recovery.as_ref().is_some_and(|e| e.engine.is_none()),
                    matches!(self.phase, Phase::Starting),
                ) => {}
            Notice::Started {
                engine: _,
                input,
                output,
                connection,
                asio_pair,
                buffer_size,
                sample_rate,
            } => {
                self.next_draft = None;
                self.connect.started(connection.as_ref());
                self.missing_start = None;
                if self.message.as_ref().is_some_and(|m| m.allow_missing) {
                    self.message = None;
                }
                self.asio_pair = asio_pair;
                self.actual_buffer_size = buffer_size;
                self.actual_sample_rate = sample_rate;
                self.restarting = false;
                self.input_name = input;
                self.output_name = output;
                self.first_run = false;
                self.recovery = None;
                self.prep.audio_changed();
                // 流れ始めたので、途切れた・拒否されたお知らせは古い。
                if matches!(
                    self.message.as_ref().and_then(|m| m.recovery.as_ref()),
                    Some(Recovery::Resume | Recovery::MicrophoneSettings)
                ) {
                    self.message = None;
                }
                self.advance(SessionEvent::Started);
                if self.connect_assist.choice_started(connection.as_ref()) {
                    self.connect_side.settle();
                }
                self.connect_assist.on_route_changed();
                if !matches!(
                    self.buffer_trial.phase(),
                    TrialPhase::StartingTrial { .. } | TrialPhase::RollingBack { .. }
                ) {
                    self.buffer_trial.reset();
                }
                if self.music {
                    self.refresh_environment(false);
                }
                // 始めた接続を保存したので読み直す（接続の画面の切り替え先と、音楽を聴くかで変わるホーム・音づくり）。
                self.send(Command::ListDevices);
                self.reread_peak();
                self.reread_mix();
                // 止まっている間に 0 件になった比較は、ここで終える。
                self.end_idle_compare();
            }
            Notice::BufferTrialStarted { trial_id, result } => {
                self.trial_answered(trial_id, result.as_ref().err());
                let started = result.is_ok();
                self.buffer_trial
                    .on_trial_started(trial_id, result, Instant::now());
                if started && self.phase == Phase::Stopped {
                    // 試行の音声は、応答が届く前に途切れている。
                    self.buffer_trial.on_audio_stopped();
                }
                if self.buffer_trial.needs_stats_poll() {
                    self.trial_stats_polled = Instant::now();
                    self.engine.send(Command::ReadStats);
                }
            }
            Notice::BufferTrialCommitted { trial_id, result } => {
                self.buffer_trial.on_committed(trial_id, result);
                self.engine.send(Command::ReadStats);
            }
            Notice::BufferTrialRolledBack { trial_id, result } => {
                self.trial_answered(trial_id, result.as_ref().err());
                self.buffer_trial.on_rolled_back(trial_id, result);
                self.engine.send(Command::ReadStats);
            }
            Notice::Stopped if self.restarting => {}
            Notice::Stopped => {
                self.audio_stopped();
            }
            Notice::ChannelLevels(levels) => {
                self.channel_signal.record(&levels, Instant::now());
            }
            Notice::ChannelScanSample {
                generation,
                seq,
                peaks,
            } => {
                self.connect_assist
                    .ingest_channel_sample(generation, seq, &peaks, Instant::now());
            }
            Notice::PassThroughStarted { test_id, result } => {
                self.connect_assist
                    .on_pass_through_started(test_id, result, Instant::now());
            }
            Notice::StreamError(message) => {
                self.audio_stopped();
                self.message = Some(Message {
                    text: core(self.lang, keys::WORKSPACE_STREAM_ERROR).to_owned(),
                    detail: Some(crate::obs_text::original(self.lang, &message)),
                    connect: true,
                    allow_missing: false,
                    recovery: Some(Recovery::Resume),
                });
            }
            // 始め直す前の子の終了が、新しい子の開始よりあとに届いた。音は流れている。
            // 開始のときにまだ知らせが無く、並びを読み直していないことがあるので、そろえてもらう。
            Notice::EngineExited(exit) if !self.engines.exit(exit.engine) => {
                // 新しい子も落ちていれば、復旧の選び方を待つ。
                if self.recovery.is_none() {
                    self.send(Command::Refill)
                }
            }
            Notice::EngineExited(mut exit) => {
                exit.with_vst = !self.bypassed && self.vst.passing_count() > 0;
                self.applying_preset = false;
                self.audio_stopped();
                self.drop_guided_start();
                self.recovery = Some(exit);
                self.open(Page::Home);
            }
            Notice::AppNotResumed(name) => {
                self.advance(SessionEvent::StartFailed);
                self.say(core_with(
                    self.lang,
                    keys::APP_RESELECT_HELP,
                    &[("name", &name)],
                ));
            }
            // 開始・停止に失敗したときも、ホストがミックス後の VST を止めて捨てていることがあるので読み直す。
            Notice::NotStarted(message) => {
                self.missing_start = None;
                self.restarting = false;
                log::warn!("音声を開始できません: {message}");
                let cause = StartFailure::of(&message);
                let raw = crate::obs_text::original(self.lang, &message);
                self.fail(SessionEvent::StartFailed, start_failure(cause), raw);
                if let Some(shown) = &mut self.message {
                    shown.connect = cause.fixed_in_connect();
                    if may_need_microphone_access(&message) {
                        shown.recovery = Some(Recovery::MicrophoneSettings);
                    }
                }
                self.reread_mix();
                if self.music {
                    self.refresh_environment(false);
                }
            }
            Notice::CableLoop => {
                let reason = core(self.lang, keys::REASON_CABLE_LOOP).to_owned();
                // 始め直しを断ったときは、元の接続が動いたまま（このあと `Started` が届く）。
                if self.restarting {
                    self.say(reason);
                } else {
                    self.fail(SessionEvent::StartFailed, keys::CABLE_LOOP_STOPPED, reason);
                    self.reread_mix();
                }
            }
            Notice::StopFailed(message) => {
                let raw = crate::obs_text::original(self.lang, &message);
                self.fail(SessionEvent::StopFailed, keys::STOP_FAILED, raw);
                self.reread_mix();
            }
            Notice::Unconfigured => {
                self.first_run = true;
                self.advance(SessionEvent::NoSavedConfig);
            }
            Notice::VolumeFailed(side, message) => self.volume_failed(side, &message),
            Notice::VolumeApplied(side) => self.volume_applied(side),
            Notice::Muted(muted) => {
                self.mute.answered(muted);
                // 効いたので、入れられなかったという案内は古い。
                if muted && self.mute_alert().is_some() {
                    self.message = None;
                }
                if muted {
                    self.connect_assist.interrupt_pass_through();
                }
            }
            Notice::Bypassed(bypassed) => {
                if self.music && self.bypassed != bypassed {
                    self.buffer_trial.on_conditions_changed();
                }
                self.bypassed = bypassed;
                // 0 件になった知らせのあとで、比較が始まることがある。
                self.end_idle_compare();
                // 診断情報の「加工で増える遅延」は VST を外すと変わるので、出している間は読み直す。
                if self.page == Page::Settings && self.settings_section == Section::System {
                    self.engine.send(Command::ReadStats);
                }
            }
            Notice::Rack(rack) => {
                self.vst.set_rack(rack, window, cx, Self::send);
                // 切った・消えた VST には、切る操作を出し続けない。
                if let Some(Recovery::Editor(id)) =
                    self.message.as_mut().and_then(|m| m.recovery.as_mut())
                {
                    if id.as_ref().is_some_and(|id| !self.vst.passing(id)) {
                        *id = None;
                    }
                }
                self.resort_catalog(window, cx);
                self.end_idle_compare();
            }
            Notice::Sound(sound) => self.sound.set(sound, window, cx),
            Notice::Peak {
                limit,
                peak,
                answered,
            } => self.sound.limiter(limit).set(peak, answered, window, cx),
            Notice::Measurement(reading) => self.sound.measure.set(reading),
            Notice::Catalog(_) if self.vst.restart_scan() => {
                self.engine.send(Command::ScanPlugins);
            }
            Notice::Catalog(Ok(catalog)) => {
                for failure in &catalog.failures {
                    log::info!(
                        "読み込めなかった VST: {}（{}）",
                        failure.name,
                        failure.reason
                    );
                }
                self.candidates = catalog.candidates;
                self.vst.set_failures(catalog.failures);
                self.vst.scan_done();
                self.fill_catalogs(window, cx);
                self.scan_folders.set_skipped(catalog.skipped_roots);
            }
            Notice::Profiles(entries) => {
                self.presets.set(entries, window, cx);
                let names: Vec<String> = self
                    .presets
                    .listed()
                    .into_iter()
                    .map(|(name, _)| name)
                    .collect();
                self.hotkeys.set_presets(&names, self.lang, window, cx);
                self.scenes.set_presets(names);
            }
            Notice::PresetRenamed { from, to } => {
                if self.music {
                    return;
                }
                let bindings = self.desktop.borrow().bindings();
                self.scenes.rename_preset(&from, &to);
                self.follow_presets(shortcuts::rename_preset(&bindings, &from, &to));
            }
            Notice::PresetDeleted(name) => {
                if self.music {
                    return;
                }
                let bindings = self.desktop.borrow().bindings();
                self.scenes.drop_preset(&name);
                self.follow_presets(shortcuts::drop_preset(&bindings, &name));
            }
            Notice::ProfileFile(done) => {
                // かかっているプリセットの名前は読み直すまで分からないので、適用の結果が届いたら読む。
                if matches!(done, ProfileFile::Applied { .. }) {
                    self.applying_preset = false;
                    self.engine.send(Command::Modes(ModeAction::Read));
                }
                self.presets.set_done(done);
            }
            Notice::Recording(recording) => self.voice.set(recording),
            Notice::Envelope(envelope) => self.voice.set_envelope(envelope),
            Notice::Listening(result) => {
                self.voice.set_listening(result, window, cx);
                // 開くのを待つ間に画面を離れた・窓を隠したなら、開いたものをすぐ閉じる。
                if self.page != Page::Sound || self.hidden.get() {
                    for command in self.voice.leave() {
                        self.engine.send(command);
                    }
                }
            }
            Notice::RecordingSaved => self.voice.saved(),
            Notice::Stats { stats, mix } => {
                if self.music {
                    self.buffer_trial.ingest_stats(stats.as_ref());
                    let warns = stats
                        .as_ref()
                        .and_then(|s| s.health)
                        .is_some_and(|h| h.warns());
                    let prev_warned = std::mem::replace(&mut self.stability_warned, warns);
                    // 接続のページでは「音切れの改善」が開くので、お知らせは重ねない。
                    if warns
                        && !prev_warned
                        && !self.showing_connect()
                        && self.phase == Phase::Running
                        && !self.buffer_trial.is_freezing_lkg()
                        && self.message.is_none()
                    {
                        self.message = Some(Message {
                            text: core(self.lang, keys::MUSIC_TRIAL_WARNING_BANNER).to_owned(),
                            detail: None,
                            connect: false,
                            allow_missing: false,
                            recovery: Some(Recovery::Stability),
                        });
                    }
                }
                self.stats = stats;
                self.mix_stats = mix;
            }
            Notice::ExclusionsCleared(result) => {
                if let Err(e) = &result {
                    log::warn!("読み込みを止めた VST をリセットできません: {e}");
                }
                self.cleared = Some(result);
            }
            Notice::Catalog(Err(message)) => {
                self.vst.scan_failed();
                log::warn!("scan_plugins: {message}");
                self.say_failed(core(self.lang, keys::SCAN_FAILED), &message);
            }
            Notice::Devices {
                devices,
                saved,
                remembered,
            } => {
                self.setup.set_devices(&devices, window, cx);
                self.live.set_devices(&devices, self.lang, window, cx);
                self.connect.remembered = remembered;
                self.connect.running = saved.clone();
                let draft = self
                    .next_draft
                    .clone()
                    .filter(|draft| draft.purpose == self.engine.workspace.purpose);
                let unstarted = draft.is_some();
                let saved = draft.or(saved);
                self.from_app = saved.as_ref().is_some_and(|s| s.app.is_some());
                self.connect
                    .set_devices(devices.clone(), saved, unstarted, self.lang, window, cx);
                let voice = self.connect.chosen(cx).and_then(|(input, _)| input.id);
                self.mix
                    .set_devices(&devices, voice.as_deref(), self.lang, window, cx);
                // 一覧が届いたら「確認しています」は古いので消す。
                if self
                    .message
                    .as_ref()
                    .is_some_and(|m| m.text == core(self.lang, keys::WORKSPACE_CHECKING_DEVICES))
                {
                    self.message = None;
                }
                self.try_auto_start();
            }
            Notice::DevicesFailed => {
                self.connect.devices_failed();
                // 起動時に読めなければ、あとで読めても自動では始めない。
                self.auto_start_attempted = true;
            }
            Notice::Mix(result) => self.mix.set(result, self.lang, window, cx),
            Notice::MixDone(result) => self.mix.done(result),
            Notice::Modes(result) => {
                if self.modes.set(result) {
                    self.engine.send(Command::ReadSound);
                }
            }
            Notice::ModesDone(result) => self.modes.done(result),
            Notice::PostMix(result) => {
                self.post.set(result, window, cx, Self::send);
                self.resort_catalog(window, cx);
            }
            Notice::PostMixDone(result) => self.post.done(result),
            Notice::MixApps(result) => {
                // 配信ミックスのオケと接続の画面のアプリ入力は、同じ一覧（候補の id は読み直すまで有効）を使う。
                self.connect.set_apps(result.clone(), window, cx);
                self.mix.set_apps(result, self.lang, window, cx);
            }
            Notice::Live(result) => self.live.set(result, self.lang, window, cx),
            Notice::LiveSaved(result) => self.live.saved(result),
            Notice::EditorFailed { id, name, message } => {
                log::warn!("open_editor {id}（{name}）: {message}");
                self.presets.forget_done();
                let passing = self.vst.passing(&id);
                self.message = Some(Message {
                    text: core_with(self.lang, keys::VST_EDITOR_FAILED, &[("name", &name)]),
                    detail: Some(crate::obs_text::original(self.lang, &message)),
                    connect: false,
                    allow_missing: false,
                    recovery: Some(Recovery::Editor(passing.then_some(id))),
                });
            }
            Notice::Failed { command, message } => {
                // 並び・音づくり・ピーク保護は、エンジンが送り直す状態で表示が戻る。入出力の音量のスライダーは戻さない
                // （出力は反映を確かめきれなかっただけで、子には新しい値が入っていることが多い）。
                // 内部の命令の名前は画面に出さず、記録に残す。
                log::warn!("{command}: {message}");
                // 適用の失敗はこの名前で届く。途中の VST の読み込みの失敗などでは、待ちを解かない。
                if command == "apply_profile" {
                    self.applying_preset = false;
                }
                if command == crate::engine::MUTE_ON {
                    return self.mute_failed(&message);
                }
                self.presets.forget_done();
                // ミュートの解除はロック中でもできるので、失敗をロックのせいにしない。
                let key = if self.modes.armed() && command != crate::engine::MUTE_OFF {
                    keys::MODES_LOCKED
                } else {
                    keys::ACTION_FAILED
                };
                self.say_failed(core(self.lang, key), &message);
            }
        }
    }

    /// 状態を進め、音が流れ始めた・止まったときだけメーターを合わせる（停止の失敗で実行中に戻ったときも含む）。
    fn advance(&mut self, event: SessionEvent) {
        if matches!(
            event,
            SessionEvent::Started | SessionEvent::StartFailed | SessionEvent::NoSavedConfig
        ) {
            self.restarting = false;
        }
        if event == SessionEvent::StartFailed && self.missing_start.is_none() {
            self.drop_guided_start();
        }
        // 手で始めた・止めた・はじめての設定のあとは、自動では始めない。
        if matches!(
            event,
            SessionEvent::StartRequested
                | SessionEvent::StopRequested
                | SessionEvent::NoSavedConfig
        ) {
            self.auto_start_attempted = true;
        }
        // どの入口から始めても、エンジンがマイクを開く前に、確認のマイクを閉じる。
        if event == SessionEvent::StartRequested {
            self.setup.close_mic();
        }
        let was_running = self.phase.running();
        self.phase = self.phase.next(event);
        match self.phase {
            Phase::Running => {
                self.running_since.get_or_insert_with(Instant::now);
            }
            Phase::Stopped | Phase::Unconfigured => self.running_since = None,
            Phase::Launching | Phase::Starting | Phase::Stopping => {}
        }
        match (was_running, self.phase.running()) {
            (false, true) => {
                [&mut self.input, &mut self.output, &mut self.processed]
                    .into_iter()
                    .for_each(Meter::start);
                self.reductions.start();
            }
            (true, false) => {
                [&mut self.input, &mut self.output, &mut self.processed]
                    .into_iter()
                    .for_each(Meter::stop);
                self.reductions.stop();
            }
            _ => return,
        }
        // 音が流れ始めた・止まったら、見えている統計を読み直す（前の値を出し続けない）。
        if self.page == Page::Settings {
            self.engine.send(Command::ReadStats);
        }
    }

    /// 開始・停止の失敗。本文は次の操作が分かる1文にし、技術的な原文は ⓘ の奥に置く（DESIGN 6）。
    fn fail(&mut self, event: SessionEvent, key: &'static str, detail: String) {
        self.advance(event);
        self.message = Some(Message {
            text: core(self.lang, key).to_owned(),
            detail: Some(detail),
            connect: event == SessionEvent::StartFailed,
            allow_missing: false,
            recovery: None,
        });
    }

    /// 音量（%）を送る。
    fn send_volume(&mut self, side: Side, percent: f32) {
        let value = percent / 100.0;
        self.send(match side {
            Side::Input => Command::SetInputGain(value),
            Side::Output => Command::SetOutputGain(value),
        });
    }

    /// 音量を反映できなかった。緊急ミュートの失敗と音声の停止の案内は、先に要るので置き換えない。
    fn volume_failed(&mut self, side: Side, raw: &str) {
        log::warn!("音量を反映できません（{side:?}）: {raw}");
        self.unapplied.set(side, true);
        self.presets.forget_done();
        if self
            .message
            .as_ref()
            .is_some_and(|m| matches!(m.recovery, Some(Recovery::Mute | Recovery::Resume)))
        {
            return;
        }
        self.say_failed(core(self.lang, keys::VOLUME_FAILED), raw);
        if let Some(shown) = &mut self.message {
            shown.recovery = Some(Recovery::Volume);
        }
    }

    /// 失敗していた音量を反映できた。残りが無ければお知らせを消す。
    fn volume_applied(&mut self, side: Side) {
        self.unapplied.set(side, false);
        let Some(shown) = self
            .message
            .as_mut()
            .filter(|m| matches!(m.recovery, Some(Recovery::Volume)))
        else {
            return;
        };
        if self.unapplied.is_empty() {
            self.message = None;
        } else {
            // 原文は最後の失敗のもので、直った側のことがある。
            shown.detail = None;
        }
    }

    /// 反映できていない音量に、画面の値を送り直す。結果が届くまで、お知らせは残す。
    fn resend_volumes(&mut self, cx: &App) {
        for side in self.unapplied.sides() {
            let level = match side {
                Side::Input => &self.input_gain,
                Side::Output => &self.output_gain,
            };
            let shown = level.value(cx);
            self.send_volume(side, shown);
        }
    }

    /// 帯の下にお知らせを出す（前のものは置き換える）。
    fn say(&mut self, text: impl Into<String>) {
        self.message = Some(Message {
            text: text.into(),
            detail: None,
            connect: false,
            allow_missing: false,
            recovery: None,
        });
    }

    /// 失敗のお知らせ。`raw`（エンジンや OS の原文）は訳さず ⓘ の奥に置く。
    fn say_failed(&mut self, text: &str, raw: &str) {
        self.say(text);
        if let Some(message) = &mut self.message {
            message.detail = Some(crate::obs_text::original(self.lang, raw));
        }
    }

    /// 入れられなかったミュートの案内（出している間だけ）。
    fn mute_alert(&self) -> Option<&Message> {
        self.message
            .as_ref()
            .filter(|m| matches!(m.recovery, Some(Recovery::Mute)))
    }

    /// 比べる VST が無くなったら、比較を終える（外したままだと、次に ON にした VST が効かない）。
    fn end_idle_compare(&self) {
        let running = self.phase == Phase::Running;
        if compare_is_over(self.bypassed, running, self.passing()) {
            self.engine.send(Command::SetBypass(false));
        }
    }

    /// ミュートを入れられなかった。急ぎで入れたときは先に「ミュート中」と出しているので、それも取り消す
    /// （もう一度押すと、解除ではなくミュートを頼む）。前の要求が効いていれば「ミュート中」のまま、失敗だけを知らせる。
    fn mute_failed(&mut self, raw: &str) {
        self.mute.refused();
        if self.mute.shown() {
            return self.say_failed(core(self.lang, keys::ACTION_FAILED), raw);
        }
        let key = if self.music {
            keys::MUTE_FAILED_MUSIC
        } else {
            keys::MUTE_FAILED
        };
        self.say_failed(core(self.lang, key), raw);
        if let Some(message) = &mut self.message {
            message.connect = true;
            message.recovery = Some(Recovery::Mute);
        }
    }

    /// お知らせを利用者が閉じた。そのお知らせから始める操作も取り下げる。
    fn close_message(&mut self) {
        self.message = None;
        if self.missing_start.take().is_some() {
            self.drop_guided_start();
        }
    }

    /// 「かんたん」から頼んだ開始の結果を、もう待たない（失敗した・取り下げた・エンジンが落ちた）。
    fn drop_guided_start(&mut self) {
        self.connect.start_failed();
        self.connect_assist.start_failed();
    }

    /// プリセットの名前を変えた・消したら、そのショートカットも付け替える・外す（変わらなければ保存しない）。
    fn follow_presets(&mut self, bindings: Vec<shortcuts::Binding>) {
        if bindings == self.desktop.borrow().bindings() {
            return;
        }
        let result = self.desktop.borrow_mut().apply(bindings);
        if let Err(e) = result {
            self.say_failed(core(self.lang, keys::HOTKEY_SAVE_FAILED), &e);
        }
    }

    /// ピーク保護・測定・歌と雑談のモードは開始・停止で変わるので、音づくりの画面を見ていれば読み直す。
    /// ホームでは、声の通り道の「大きな音を抑える」の ON/OFF を読む（読めるまでは「—」）。
    fn reread_peak(&self) {
        if self.page == Page::Sound {
            for limit in Limit::ALL {
                self.engine.send(Command::ReadPeak(limit));
            }
            self.engine
                .send(Command::Measure(measurement::Action::Read));
        }
        if self.page == Page::Home {
            self.engine.send(Command::ReadPeak(Limit::Sample));
        }
        // 操作ロックは、ほかの画面の操作が断られた理由を出すのに使うので、どの画面でも読み直す。
        self.engine.send(Command::Modes(ModeAction::Read));
    }

    /// 音が止まった（止めた・途切れた・エンジンが落ちた）。
    fn audio_stopped(&mut self) {
        self.restarting = false;
        self.asio_pair = None;
        self.actual_buffer_size = None;
        self.actual_sample_rate = None;
        self.stability_warned = false;
        self.buffer_trial.on_audio_stopped();
        self.connect_assist.on_audio_stopped();
        if self.music {
            // 再生中の USB 抜去や StreamError 後もすぐ最新の機器状態を反映する。
            self.refresh_environment(true);
        }
        self.prep.audio_changed();
        self.advance(SessionEvent::Stopped);
        self.voice.audio_stopped();
        self.reread_peak();
        self.reread_mix();
    }

    /// バッファ試行の応答が届いた。失敗なら、音声の状態を応答に合わせる。
    fn trial_answered(&mut self, trial_id: u64, failure: Option<&TrialFailure>) {
        if !self.buffer_trial.awaits(trial_id) {
            return;
        }
        self.restarting = false;
        if let Some(event) = failure.and_then(|failure| failure.settles(self.phase)) {
            self.advance(event);
        }
    }

    /// 復旧のカードで選んだ方法。始め直す方法は、止まっているときだけ受ける。
    fn recover(&mut self, choice: Choice) {
        match choice.restart() {
            Some(hold) => {
                if !self.start_phase().can_start() {
                    return;
                }
                self.advance(SessionEvent::StartRequested);
                self.message = None;
                self.engine.send(Command::Recover(hold));
            }
            None => {
                self.recovery = None;
                if choice == Choice::ChooseDevice {
                    self.open(Page::Connect);
                }
            }
        }
    }

    /// 画面の中のキー（`shell::bind_keys`）を受ける。アプリ全体で受けるので、フォーカスがどこにあっても（消えた部品にあっても）届く。
    /// 範囲を付けない割り当ては部品の割り当てより先に試されるので、部品が使う Esc などは結ばない。
    pub fn handle_keys(view: &Entity<Self>, cx: &mut App) {
        let on = |view: &Entity<Self>, act: fn(&mut Self)| {
            let view = view.downgrade();
            move |cx: &mut App| {
                // 確認の小窓が開いている間は、裏の画面を替えない。
                let dialog = cx.active_window().is_some_and(|window| {
                    window
                        .update(cx, |_, window, cx| window.has_active_dialog(cx))
                        .unwrap_or(false)
                });
                // キーの取得中や用途の切り替え確認・待機中は、裏の画面を替えない。
                let blocked = view.upgrade().is_some_and(|view| {
                    let view = view.read(cx);
                    view.hotkeys.capturing() || !matches!(view.change, Switch::Idle)
                });
                if dialog || blocked {
                    cx.propagate();
                    return;
                }
                view.update(cx, |this, cx| {
                    act(this);
                    cx.notify();
                })
                .ok();
            }
        };
        let go = on(view, |this| this.select(Page::Home));
        cx.on_action(move |_: &shell::GoHome, cx| go(cx));
        let go = on(view, |this| this.select(Page::Sound));
        cx.on_action(move |_: &shell::GoSound, cx| go(cx));
        // 音楽鑑賞のレールは 3 画面（Ctrl+1〜3）と F1。Ctrl+4・5 は声の 5 画面でのみ使う。
        let go = on(view, |this| {
            this.select(if this.music {
                Page::Settings
            } else {
                Page::Vst
            })
        });
        cx.on_action(move |_: &shell::GoVst, cx| go(cx));
        let go = on(view, |this| {
            if !this.music {
                this.select(Page::Connect);
            }
        });
        cx.on_action(move |_: &shell::GoConnect, cx| go(cx));
        let go = on(view, |this| {
            if !this.music {
                this.select(Page::Settings);
            }
        });
        cx.on_action(move |_: &shell::GoSettings, cx| go(cx));
        // F1 でヘルプを開くときは、先に区切りをヘルプへ替えてから設定を開く（前のプラグイン管理でスキャンを走らせない）。
        let help = on(view, |this| this.open_settings(Section::Help));
        cx.on_action(move |_: &shell::OpenHelp, cx| help(cx));
    }

    /// レールで行き先を選ぶ（押す・Ctrl+数字）。設定はヘルプでなく、ふつうの区切りから開く。
    fn select(&mut self, page: Page) {
        self.open(page);
        if page == Page::Settings && self.settings_section == Section::Help {
            self.open_section(Section::first(self.music));
        }
    }

    fn open(&mut self, page: Page) {
        // 音楽鑑賞は3画面。接続と VST の行き先は、設定の接続とエフェクトの VST へ送る。
        if self.music {
            match page {
                Page::Connect => return self.open_settings(Section::Connect),
                Page::Vst => return self.open_effect_part(EffectPart::Vst),
                Page::Home | Page::Sound | Page::Settings => {}
            }
        }
        if self.showing_connect() && page != Page::Settings && page != Page::Connect {
            self.interrupt_pass_through_now();
        }
        if self.page == Page::Sound && page != Page::Sound {
            self.leave_sound();
        }
        if self.page != page {
            self.turn_page();
            self.page_opened += 1;
        }
        self.page = page;
        // 開くたびに頼む。2回目からはエンジンが覚えた一覧を返すので軽い。前回の失敗と、開始で変わった保存した設定も、これで読み直す。
        if page == Page::Connect {
            self.engine.send(Command::ListDevices);
            self.live_polled = Instant::now();
            self.engine.send(Command::LiveOutput(None));
        }
        if page == Page::Home {
            self.engine.send(Command::ListDevices);
            self.engine.send(Command::LiveOutput(None));
            self.engine.send(Command::Mix(MixAction::Read));
            self.engine.send(Command::PostMix(PostAction::Read, None));
            self.engine.send(Command::ReadSound);
            self.engine.send(Command::ReadPeak(Limit::Sample));
            if self.music {
                self.refresh_environment(false);
            }
        }
        if page == Page::Sound {
            self.engine.send(Command::ReadSound);
            // 音楽鑑賞の通り道の「大きな音を抑える」も、ここで読む。
            self.reread_peak();
            if self.music {
                self.read_effect_part();
            }
        }
        if matches!(page, Page::Sound | Page::Home | Page::Settings) {
            self.engine.send(Command::ListProfiles);
        }
        if page == Page::Settings {
            self.cleared = None;
            if !self.music {
                self.obs.open();
            }
            self.engine.send(Command::ReadStats);
            self.read_section();
        }
        if page == Page::Vst && self.vst.needs_scan() {
            self.send(Command::ScanPlugins);
        }
    }

    /// 設定の区切りを決めて、設定の画面を開く。
    fn open_settings(&mut self, section: Section) {
        if self.showing_connect() && section != Section::Connect {
            self.interrupt_pass_through_now();
        }
        if section != self.settings_section {
            self.turn_page();
            self.settings_section = section;
        }
        self.open(Page::Settings);
    }

    /// 音楽鑑賞の「エフェクト」の子を開く。ほかの行き先からでも使う。
    fn open_effect_part(&mut self, part: EffectPart) {
        if part != self.effect_part {
            self.turn_page();
            self.effect_part = part;
        }
        if self.page == Page::Sound {
            self.read_effect_part();
        } else {
            self.open(Page::Sound);
        }
    }

    /// VST の子を出すとき、まだ候補を探していなければ探す。
    fn read_effect_part(&mut self) {
        if self.effect_part == EffectPart::Vst && self.vst.needs_scan() {
            self.send(Command::ScanPlugins);
        }
    }

    /// 音楽鑑賞の設定の区切り（接続・プラグイン管理）を出すときに要る読み直し。
    fn read_section(&mut self) {
        match self.settings_section {
            Section::Connect => {
                self.engine.send(Command::ListDevices);
                if self.music {
                    self.connect_assist.rearrange_sources();
                    self.refresh_environment(false);
                }
            }
            Section::Plugins => {
                self.cleared = None;
                if self.vst.needs_scan() {
                    self.send(Command::ScanPlugins);
                }
            }
            Section::General
            | Section::Appearance
            | Section::Obs
            | Section::Shortcuts
            | Section::System
            | Section::Help => {}
        }
    }

    /// 接続の操作を出している（声は接続の画面、音楽鑑賞は設定の接続）。
    fn showing_connect(&self) -> bool {
        self.page == Page::Connect
            || (self.music
                && self.page == Page::Settings
                && self.settings_section == Section::Connect)
    }

    /// 出している音づくりの区切り。音楽鑑賞の VST の子は、音づくりの区切りではないので `None`。
    fn shown_part(&self) -> Option<Part> {
        if !self.music {
            return Some(self.sound_part);
        }
        match self.effect_part {
            EffectPart::Vst => None,
            EffectPart::Presets => Some(Part::Modes),
            EffectPart::Peak => Some(Part::Peak),
        }
    }

    /// 子の列の子を開く（今の行き先が音づくりか設定のとき）。音づくりの子を離れるときは、
    /// 見えなくなる測定・録音・試聴を止める（見ていない間に測り終えて置き去りにしない）。
    fn open_child(&mut self, index: usize) {
        match self.page {
            Page::Sound if self.music => {
                if let Some(&part) = EffectPart::ALL.get(index) {
                    self.open_effect_part(part);
                }
            }
            Page::Sound => {
                if let Some(&part) = Part::ALL.get(index) {
                    if part != self.sound_part {
                        self.turn_page();
                        self.leave_sound();
                    }
                    self.sound_part = part;
                }
            }
            Page::Settings => {
                if let Some(&section) = Section::VOICE.get(index) {
                    self.open_section(section);
                }
            }
            Page::Home | Page::Vst | Page::Connect => {}
        }
    }

    /// ホームの声の通り道（DESIGN.md 10.5）。下げた量は動いている間だけ出す。
    fn render_voice_path(&self, lang: Lang, entity: Entity<Self>) -> impl IntoElement {
        let running = self.phase.running();
        let now = Instant::now();
        let held = |stage: chain::Stage| stage.held(now).filter(|_| running);
        // まだ読めていない段は、OFF と見せずに「—」にする（`home::unread_or`）。
        let [noise_on, effects_on, peak_on] = self.sound.stages_on();
        let vst_counts = self.vst.counts();
        let vst_passing = vst_counts.is_some_and(|(passing, _)| passing > 0);
        let [noise, effects, vst, peak] = home::STAGE_KEYS;
        let stage = |id, icon, key, on: Option<bool>, reading: chain::Stage, part| home::Stage {
            id,
            icon,
            name: core(lang, key),
            on: on.unwrap_or(false),
            value: on.map(|on| home::value(chain::shown(on, held(reading)), lang)),
            gauge: (running && on == Some(true)).then(|| reading.gauge()),
            goto: home::Goto::Sound(part),
        };
        let stages = vec![
            stage(
                "path-noise",
                IconName::Wind,
                noise,
                noise_on,
                self.reductions.noise,
                Part::Noise,
            ),
            stage(
                "path-voice",
                IconName::WandSparkles,
                effects,
                effects_on,
                self.reductions.voice,
                Part::Voice,
            ),
            home::Stage {
                id: "path-vst",
                icon: IconName::Puzzle,
                name: core(lang, vst),
                on: vst_passing,
                value: vst_counts.map(|(passing, total)| format!("{passing}/{total}").into()),
                gauge: None,
                goto: home::Goto::Vst,
            },
            stage(
                "path-peak",
                IconName::Shield,
                peak,
                peak_on,
                self.reductions.peak,
                Part::Peak,
            ),
        ];
        home::voice_path(stages, lang, move |goto, _, cx| {
            entity.update(cx, |this, cx| {
                match goto {
                    home::Goto::Sound(part) => this.open_sound_part(part),
                    home::Goto::Vst => this.open(Page::Vst),
                }
                cx.notify();
            })
        })
    }

    /// 音楽鑑賞の音の通り道（エフェクトの画面の先頭）。比較中は、VST を一時オフにしていると示す。
    fn render_music_path(&self, lang: Lang, entity: Entity<Self>) -> impl IntoElement {
        let running = self.phase.running();
        let bypassed = self.bypassed && running;
        let vst_counts = self.vst.counts();
        let vst_passing = vst_counts.is_some_and(|(passing, _)| passing > 0);
        let [_, _, peak_on] = self.sound.stages_on();
        let reading = self.reductions.peak;
        let held = reading.held(Instant::now()).filter(|_| running);
        let [vst, peak] = home::MUSIC_STAGE_KEYS;
        let stages = vec![
            home::MusicStageItem {
                id: "path-vst",
                icon: IconName::Puzzle,
                name: core(lang, vst),
                on: vst_passing && !bypassed,
                value: if bypassed {
                    Some(core(lang, keys::MUSIC_PATH_BYPASSED).into())
                } else {
                    vst_counts.map(|(passing, total)| format!("{passing}/{total}").into())
                },
                gauge: None,
                goto: home::MusicGoto::Vst,
            },
            home::MusicStageItem {
                id: "path-peak",
                icon: IconName::Shield,
                name: core(lang, peak),
                on: peak_on.unwrap_or(false),
                value: peak_on.map(|on| home::value(chain::shown(on, held), lang)),
                gauge: (running && peak_on == Some(true)).then(|| reading.gauge()),
                goto: home::MusicGoto::Peak,
            },
        ];
        let active = match self.effect_part {
            EffectPart::Vst => home::MusicGoto::Vst,
            EffectPart::Presets => home::MusicGoto::Presets,
            EffectPart::Peak => home::MusicGoto::Peak,
        };
        let presets = home::MusicPresetsTab {
            label: core(lang, EffectPart::Presets.label()),
            count: self.presets.listed().len(),
            active: self.effect_part == EffectPart::Presets,
        };
        home::music_path(
            stages,
            active,
            presets,
            lang,
            core(lang, keys::MUSIC_PATH),
            move |goto, _, cx| {
                entity.update(cx, |this, cx| {
                    this.open_effect_part(match goto {
                        home::MusicGoto::Vst => EffectPart::Vst,
                        home::MusicGoto::Peak => EffectPart::Peak,
                        home::MusicGoto::Presets => EffectPart::Presets,
                    });
                    cx.notify();
                })
            },
        )
    }

    /// 音楽鑑賞のホームの主役の区画。通常の状態と経路は上の帯と重複させず、
    /// 比較中・無音・経路の未取得や未選択など、上の帯とは別に伝えたい注意だけを札で出す。
    fn render_music_stage(&self, lang: Lang, entity: Entity<Self>, cx: &App) -> impl IntoElement {
        let running = self.phase.running();
        let bypassed = self.bypassed && running;
        let silent =
            self.input.state() == MeterState::Silent && self.processed.state() != MeterState::Live;
        let focus = home_focus(self.first_run, self.recovery.is_some(), running, silent);
        let route_alert: Option<SharedString> = match auralyn_ui_model::music::stage_route(
            running,
            self.input_name.as_deref(),
            self.output_name.as_deref(),
            self.connect.running.as_ref(),
            self.connect.devices_state(),
        ) {
            auralyn_ui_model::music::StageRoute::Known { .. } => None,
            auralyn_ui_model::music::StageRoute::Loading => {
                Some(core(lang, keys::MUSIC_ROUTE_LOADING).into())
            }
            auralyn_ui_model::music::StageRoute::Failed => {
                Some(core(lang, keys::MUSIC_ROUTE_FAILED).into())
            }
            auralyn_ui_model::music::StageRoute::Unselected => {
                Some(core(lang, keys::MUSIC_NO_ROUTE).into())
            }
        };
        let notice = if bypassed {
            Some(core(lang, keys::MUSIC_COMPARING).into())
        } else if self.phase == Phase::Running && focus == HomeFocus::Silent {
            Some(core(lang, keys::STATE_SILENT).into())
        } else {
            route_alert
        };
        let connect = entity.clone();
        home::music_stage(
            home::MusicStage {
                visuals_enabled: self.visuals_enabled,
                reduce_motion: cx.reduce_motion(),
                aurora: self.aurora.clone(),
                notice,
                bypassed,
                connect_label: core(lang, keys::MUSIC_CONNECT_SETTINGS).into(),
                visuals_label: core(lang, keys::MUSIC_VISUALS_TOGGLE).into(),
                lang,
            },
            move |_, cx| {
                connect.update(cx, |this, cx| {
                    this.open(Page::Connect);
                    cx.notify();
                })
            },
            move |_, cx| {
                entity.update(cx, |this, cx| {
                    this.set_visuals(!this.visuals_enabled);
                    cx.notify();
                })
            },
        )
    }

    /// 並びの画面へ移るボタンの名前。音楽鑑賞の行き先はエフェクトの中。
    fn vst_open_label(&self) -> &'static str {
        core(
            self.lang,
            if self.music {
                keys::EFFECTS_OPEN
            } else {
                keys::VST_OPEN_PAGE
            },
        )
    }

    /// VST の並びと追加。`folders` が真（声）は右列にスキャン・フォルダ管理を並べる。
    /// `folders` が偽（音楽鑑賞）は重複する右列を省いてラックを全幅にし、検索欄横に再スキャンのアイコンを置く。
    fn render_rack(
        &self,
        lang: Lang,
        folders: bool,
        send: OnCommand,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let entity = cx.entity();
        if !folders {
            let plugins = entity.clone();
            return crate::part::across(self.vst.render(
                lang,
                &self.favorites,
                cx,
                send,
                move |path, window, cx| {
                    entity.update(cx, |this, cx| {
                        this.toggle_favorite(path, window, cx);
                        cx.notify();
                    })
                },
                Some(Rc::new(move |_, cx| {
                    plugins.update(cx, |this, cx| {
                        this.open_settings(Section::Plugins);
                        cx.notify();
                    })
                })),
            ))
            .into_any_element();
        }
        crate::part::columns(
            self.vst.render(
                lang,
                &self.favorites,
                cx,
                send.clone(),
                move |path, window, cx| {
                    entity.update(cx, |this, cx| {
                        this.toggle_favorite(path, window, cx);
                        cx.notify();
                    })
                },
                None,
            ),
            crate::part::stack()
                .children(
                    self.vst
                        .render_reload_missing(lang, send.clone())
                        .map(|body| crate::part::panel().child(body)),
                )
                .child(self.scan_folders.render(
                    lang,
                    Some(self.vst.render_refresh(lang, send.clone())),
                    self.vst.scanning(),
                    send.clone(),
                ))
                .children(self.vst.render_failures(lang, send)),
        )
        .into_any_element()
    }

    /// 音づくりの区切り1つの中身。
    fn render_sound_part(&self, part: Part, lang: Lang, send: OnCommand, cx: &App) -> AnyElement {
        match part {
            // 1つの区画の子も、広い窓では2列と同じ幅まで広げる（中央の半分以上を空けない、DESIGN 10.8）。
            Part::Modes => crate::part::across(self.presets.render(
                lang,
                self.modes.current(),
                self.applying_preset,
                self.modes.render_status(lang, send.clone()),
                cx,
                send,
            ))
            .into_any_element(),
            Part::Check => {
                crate::part::across(
                    self.voice
                        .render(lang, self.phase == Phase::Running, cx, send),
                )
                .into_any_element()
            }
            // 音楽鑑賞の「大きな音を抑える」は独立の「いまの効き」カードを置かず、
            // 同じカード内へ抑制量ゲージを統合して3重表示を無くす。
            Part::Peak if self.music => {
                let running = self.phase.running();
                let reduction = peak::reduction(self.sound.true_peak.reading(), running);
                crate::part::across(self.sound.render_music_peak(
                    lang,
                    crate::sound::MusicPeakView {
                        locked: self.modes.armed(),
                        running,
                        reduction,
                        reductions: &self.reductions,
                        now: Instant::now(),
                    },
                    send,
                ))
                .into_any_element()
            }
            // 操作の隣に、その処理のいまの効きを出す（2列では右、1列に折り返すと上）。補足は2列の上。
            // 「いま抑えている量」を出す所はここで1回だけ決め、カードと「いまの効き」の両方へ渡す（DESIGN 6）。
            part => {
                let running = self.phase.running();
                let reduction = peak::reduction(self.sound.true_peak.reading(), running);
                crate::part::stack()
                    .children(self.sound.render_lead(lang, part))
                    .child(crate::part::beside(
                        self.sound.render(
                            lang,
                            part,
                            self.music,
                            self.modes.armed(),
                            reduction,
                            send,
                        ),
                        self.sound.render_effect(
                            lang,
                            crate::sound::EffectScreen {
                                part,
                                music: self.music,
                                running,
                            },
                            reduction,
                            &self.reductions,
                            Instant::now(),
                        ),
                    ))
                    .into_any_element()
            }
        }
    }

    /// 使い道を切り替えるボタン（声は接続の画面の先頭、音楽鑑賞は設定のシステムの一番下）。
    fn render_change_purpose(&self, lang: Lang, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                Button::new("change-purpose")
                    .label(core(
                        lang,
                        if self.music {
                            keys::WORKSPACE_TO_VOICE
                        } else {
                            keys::WORKSPACE_TO_MUSIC
                        },
                    ))
                    .outline()
                    .disabled(self.start_phase().busy() || self.modes.armed())
                    .on_click(cx.listener(|this, _, _, cx| {
                        if !this.start_phase().busy() && !this.refuse_locked() {
                            this.change.ask(None);
                        }
                        cx.notify();
                    })),
            )
            .when(self.modes.armed(), |this| {
                this.child(note(core(lang, keys::REASON_LOCKED)))
            })
            .into_any_element()
    }

    /// 接続の入力・出力先の欄と開始。
    fn render_connect_form(&self, lang: Lang, cx: &mut Context<Self>) -> AnyElement {
        let entity = cx.entity();
        self.connect
            .render(
                crate::connect::Screen {
                    phase: self.start_phase(),
                    locked: self.modes.armed(),
                    lang,
                    music: self.music,
                    trial_active: self.buffer_trial.is_freezing_lkg(),
                },
                self.asio_pair.filter(|_| self.channel_scan).map(|current| {
                    crate::connect::InputSignal {
                        current,
                        heard: (!self.channel_signal.is_empty())
                            .then_some(self.channel_heard.as_slice()),
                    }
                }),
                cx,
                crate::connect::Actions {
                    on_start: Box::new({
                        let entity = entity.clone();
                        move |_, cx| {
                            entity.update(cx, |this, cx| {
                                if this.phase == Phase::Running {
                                    this.restart_chosen(cx);
                                } else {
                                    this.start_chosen(cx);
                                }
                                cx.notify();
                            })
                        }
                    }),
                    on_apps: Box::new({
                        let entity = entity.clone();
                        move |_, cx| {
                            entity.update(cx, |this, cx| {
                                this.send(Command::Mix(MixAction::Apps));
                                cx.notify();
                            })
                        }
                    }),
                    on_switch: Box::new({
                        let entity = entity.clone();
                        move |window, cx| {
                            entity.update(cx, |this, cx| {
                                this.connect.switch_purpose(window, cx);
                                // 選択を替えても選んだ通知は出ないので、アプリの一覧はここで読む。
                                if this.connect.uses_app(cx) {
                                    this.send(Command::Mix(MixAction::Apps));
                                }
                                cx.notify();
                            })
                        }
                    }),
                    on_use_pair: Rc::new(move |pair, _, cx| {
                        entity.update(cx, |this, cx| {
                            this.use_input_pair(pair);
                            cx.notify();
                        })
                    }),
                },
            )
            .into_any_element()
    }

    /// 音楽鑑賞の設定の接続。上から、接続マップ、必要なときだけの確認、切り替えと選んだ側、動いている間の音切れの改善。
    fn render_music_connect(&self, lang: Lang, cx: &mut Context<Self>) -> AnyElement {
        let entity = cx.entity();
        let side = self.shown_connect_side();
        let locked = self.modes.armed();
        let trial_active = self.buffer_trial.is_freezing_lkg();
        let on_assist = {
            let entity = entity.clone();
            move |action, window: &mut Window, cx: &mut App| {
                entity.update(cx, |this, cx| {
                    this.handle_assist_action(action, window, cx);
                });
            }
        };
        let map = self.connection_map_model(cx);
        let status = self.connect_assist.render_status(
            lang,
            self.verify_context(cx),
            self.connect
                .running
                .as_ref()
                .and_then(|saved| saved.app.as_ref())
                .map(|app| app.key.as_str()),
            map.summary.next_step.action == Some(MapNodeAction::RunPassThroughTest),
            RestartNote::new(lang, self.start_phase(), locked, trial_active),
            on_assist.clone(),
        );
        let form = match side {
            ConnectSide::Guided => self
                .connect_assist
                .render_guided(
                    lang,
                    StartContext {
                        phase: self.start_phase(),
                        locked,
                        trial_active,
                        saved: self.connect.running.as_ref(),
                        primary: self.connect.primary_start(self.start_phase())
                            == Some(PrimaryStart::Page),
                        devices: self.connect.devices_slice(),
                        devices_state: self.connect.devices_state(),
                    },
                    on_assist,
                )
                .into_any_element(),
            ConnectSide::Manual => self.render_connect_form(lang, cx),
        };
        let sides = crate::part::segment(
            "connect-side",
            lang,
            &[
                (ConnectSide::Guided, keys::MUSIC_CONNECT_GUIDED),
                (ConnectSide::Manual, keys::MUSIC_CONNECT_MANUAL),
            ],
            Some(side),
            move |side, window, cx| {
                entity.update(cx, |this, cx| {
                    this.pick_connect_side(side, window, cx);
                    cx.notify();
                })
            },
        );
        crate::part::stack()
            .child(crate::part::across(
                self.render_connection_map_full(&map, lang, cx),
            ))
            .children(status.map(crate::part::across))
            .child(
                crate::part::across(div().flex().flex_col().gap_3().child(sides).child(form))
                    .id("connect-side-form")
                    .anchor_scroll(Some(self.manual_anchor.clone())),
            )
            .when(self.shows_trial(), |this| {
                this.child(
                    crate::part::across(self.render_buffer_trial(lang, cx))
                        .id("connect-trial")
                        .anchor_scroll(Some(self.trial_anchor.clone())),
                )
            })
            .into_any_element()
    }

    /// 音楽鑑賞の接続で、いま出す側。
    fn shown_connect_side(&self) -> ConnectSide {
        self.connect_side.side(
            self.connect
                .running
                .as_ref()
                .map(|saved| saved.host.as_str()),
        )
    }

    /// 「かんたん｜詳細設定」を押した。かんたんで選び直していれば、その内容を詳細設定の欄へ入れる。
    fn pick_connect_side(
        &mut self,
        side: ConnectSide,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.connect_side.switch(side) {
            return;
        }
        let start = self
            .connect_assist
            .hand_over(self.connect.devices_slice(), self.connect.devices_state());
        if let Some(start) = start {
            self.fill_manual(&start, window, cx);
        }
    }

    /// 詳細設定の欄へ引き継ぐ。次に選んでもらう欄を返す。
    fn fill_manual(
        &mut self,
        start: &ManualStart,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<FocusHandle> {
        let undecided = self.connect.continue_manually(start, window, cx);
        if matches!(start, ManualStart::App { .. }) {
            self.send(Command::Mix(MixAction::Apps));
        }
        undecided
    }

    /// 音楽鑑賞の「音切れの改善」を出すか。試すには音声が要るので、止まっている間は、途中の試行があるときだけ出す。
    fn shows_trial(&self) -> bool {
        self.phase.running()
            || self.restarting
            || !matches!(self.buffer_trial.phase(), TrialPhase::Idle)
    }

    fn render_buffer_trial(&self, lang: Lang, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();
        let snapshot = self.stability_snapshot();
        let step = next_buffer_step(&snapshot);
        settings::buffer_trial(
            lang,
            settings::BufferTrialPanel {
                report: &diagnose_stability(&snapshot),
                start: trial_start(&step, self.phase, self.modes.armed(), self.verifying()),
                step: &step,
                phase: self.buffer_trial.phase(),
                can_isolate_vst: self.phase == Phase::Running
                    && !self.bypassed
                    && self.vst.passing_count() > 0,
                locked: self.modes.armed(),
            },
            &self.trial_fold,
            Rc::new(move |action, _, cx| {
                entity.update(cx, |this, cx| {
                    this.handle_trial_action(action);
                    cx.notify();
                });
            }),
        )
    }

    /// お知らせの「改善案を見る」：設定の接続の「音切れの改善」を開いて、そこまで送る。
    fn open_trial(&mut self, window: &mut Window) {
        self.open_settings(Section::Connect);
        if !self.shows_trial() {
            return;
        }
        self.trial_fold.set(true);
        // 送り先の位置は1枚描くまで決まらないので、描いた次の枚で送り、送ってから描き直す。
        let anchor = self.trial_anchor.clone();
        window.on_next_frame(move |window, cx| {
            anchor.scroll_to(window, cx);
            window.on_next_frame(|window, _| window.refresh());
        });
    }

    /// 設定の区切りの中身。
    fn render_section(
        &self,
        lang: Lang,
        send: OnCommand,
        on_order: crate::obs::OnOrder,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let entity = cx.entity();
        match self.settings_section {
            // 音楽鑑賞だけの区切り（声の接続はレールの画面）。
            Section::Connect => self.render_music_connect(lang, cx),
            // 探す操作と読み込めなかった VST は左、探すフォルダーと読み込みを止めた VST のリセットは右。
            Section::Plugins => crate::part::columns(
                crate::part::stack()
                    .child(self.vst.render_scan(lang, send.clone()).children(
                        self.vst.render_scan_result(
                            lang,
                            self.candidates.len(),
                            self.scan_folders.skipped(),
                            move |_, cx| {
                                entity.update(cx, |this, cx| {
                                    this.open_effect_part(EffectPart::Vst);
                                    cx.notify();
                                })
                            },
                        ),
                    ))
                    .children(self.vst.render_failures(lang, send.clone())),
                crate::part::stack()
                    .child(
                        self.scan_folders
                            .render(lang, None, self.vst.scanning(), send.clone()),
                    )
                    .child(settings::plugins(lang, true, self.cleared.as_ref(), send)),
            )
            .into_any_element(),
            Section::General | Section::Appearance => {
                let language = settings::language(lang, {
                    let entity = entity.clone();
                    move |lang, window, cx| {
                        entity.update(cx, |this, cx| {
                            this.set_lang(lang, window, cx);
                            cx.notify();
                        })
                    }
                });
                let appearance = settings::appearance(lang, color::theme(), self.music, {
                    let entity = entity.clone();
                    move |theme, window, cx| {
                        entity.update(cx, |this, cx| {
                            this.set_theme(theme, window, cx);
                            cx.notify();
                        })
                    }
                });
                if self.settings_section == Section::Appearance {
                    return crate::part::columns(language, appearance).into_any_element();
                }
                let visuals = settings::visuals(lang, self.visuals_enabled, {
                    let entity = entity.clone();
                    move |enabled, _, cx| {
                        entity.update(cx, |this, cx| {
                            this.set_visuals(enabled);
                            cx.notify();
                        })
                    }
                });
                let startup =
                    settings::startup_music(lang, self.auto_start_music, move |enabled, _, cx| {
                        entity.update(cx, |this, cx| {
                            this.set_auto_start_music(enabled);
                            cx.notify();
                        })
                    });
                crate::part::columns(
                    crate::part::stack()
                        .child(language)
                        .child(appearance)
                        .child(visuals),
                    crate::part::stack()
                        .child(startup)
                        .child(self.render_desktop(lang)),
                )
                .into_any_element()
            }
            // 子ごとにカードを2列へ振り分ける。窓が狭ければ1列に折り返し、左の列から並ぶ。
            Section::Obs | Section::Shortcuts if self.music => {
                note(core(lang, keys::WORKSPACE_VOICE_ONLY)).into_any_element()
            }
            Section::Obs => {
                let (connection, timing) = self.obs.render(lang, cx, on_order);
                crate::part::columns(
                    connection,
                    crate::part::stack()
                        .child(timing)
                        .child(self.scenes.render(lang, {
                            Rc::new(move |edit, window, cx| {
                                entity.update(cx, |this, cx| {
                                    this.scenes.edit(edit, window, cx);
                                    cx.notify();
                                })
                            })
                        })),
                )
                .into_any_element()
            }
            Section::Shortcuts => {
                let on: hotkeys::OnEdit = Rc::new(move |edit, window, cx| {
                    entity.update(cx, |this, cx| {
                        this.hotkeys.edit(
                            edit,
                            &mut this.desktop.borrow_mut(),
                            this.lang,
                            window,
                            cx,
                        );
                        cx.notify();
                    })
                });
                // ホットキーの行は名前のほかに約 334px を使うので、2列の1列には収まらない。
                // 一覧は2列の上に全幅で置き、一覧から選ぶ・アプリのキーをその下の2列に振り分ける。
                crate::part::stack()
                    .child(crate::part::across(self.hotkeys.render(
                        lang,
                        &self.desktop.borrow(),
                        on.clone(),
                    )))
                    .child(crate::part::columns(
                        self.hotkeys.render_list(lang, on),
                        settings::app_keys(lang, self.music),
                    ))
                    .into_any_element()
            }
            Section::System => {
                let diagnostics =
                    settings::diagnostics(lang, self.stats.as_ref(), &self.diag_fold, send.clone());
                let mix_diagnostics =
                    || settings::mix_diagnostics(lang, &self.mix_stats, &self.mix_diag_fold);
                if self.music {
                    crate::part::stack()
                        .child(crate::part::columns(
                            crate::part::stack()
                                .child(diagnostics)
                                .when(self.mix.in_use(), |this| this.child(mix_diagnostics())),
                            settings::app_keys(lang, self.music),
                        ))
                        .child(self.render_change_purpose(lang, cx))
                        .child(settings::version(lang))
                        .into_any_element()
                } else {
                    crate::part::columns(
                        crate::part::stack()
                            .child(self.render_desktop(lang))
                            .child(diagnostics),
                        crate::part::stack()
                            .child(mix_diagnostics())
                            .child(settings::plugins(lang, false, self.cleared.as_ref(), send)),
                    )
                    .into_any_element()
                }
            }
            Section::Help => crate::part::stack()
                .child(crate::part::across(settings::first_steps(lang, self.music)))
                .child(crate::part::columns(
                    settings::trouble(lang, self.music, self.desktop.borrow().tray_error.is_none()),
                    settings::glossary(lang, self.music.then_some(&self.terms_fold)),
                ))
                .into_any_element(),
        }
    }

    /// Windows との連携（声は設定のシステム、音楽鑑賞は設定の一般）。
    fn render_desktop(&self, lang: Lang) -> impl IntoElement {
        settings::desktop(lang, self.desktop.borrow().tray_error.as_deref())
    }

    /// 音づくりの区切りを、ほかの行き先からでも開く。音づくりの中で移るときは、離れる区切りの測定・録音を止める。
    /// 上の帯のプリセットの札。操作ロック中は、VST を含むプリセットを選ばせない（VST を外せないので）。
    fn preset_chip(&self, entity: &Entity<Self>) -> shell::PresetChip {
        let listed = self.presets.listed();
        let armed = self.modes.armed();
        shell::PresetChip {
            chip: auralyn_ui_model::live_modes::chip(self.modes.state(), listed.len()),
            items: listed
                .into_iter()
                .map(|(name, vst)| shell::PresetItem {
                    name,
                    vst,
                    enabled: !(armed && vst) && !self.applying_preset,
                })
                .collect(),
            on_pick: {
                let entity = entity.clone();
                Rc::new(move |name, _, cx| {
                    entity.update(cx, |this, cx| {
                        this.send(Command::ApplyProfile {
                            name,
                            restore: false,
                        });
                        cx.notify();
                    })
                })
            },
            on_manage: {
                let entity = entity.clone();
                Rc::new(move |_, cx| {
                    entity.update(cx, |this, cx| {
                        this.open_sound_part(Part::Modes);
                        cx.notify();
                    })
                })
            },
        }
    }

    fn open_sound_part(&mut self, part: Part) {
        if self.music {
            match EffectPart::of(part) {
                Some(part) => self.open_effect_part(part),
                None => self.open(Page::Sound),
            }
        } else if self.page != Page::Sound {
            self.sound_part = part;
            self.open(Page::Sound);
        } else {
            self.open_child(index_of(&Part::ALL, part));
        }
    }

    /// 中央に出す画面（行き先・音づくりの子・設定の区切り）が替わった。中身を出し直し、送り位置を先頭へ戻す
    /// （送り位置は画面どうしで共有しているので、戻さないと替えた先の上のカードが送った先に隠れる）。
    fn turn_page(&mut self) {
        self.page_epoch += 1;
        self.page_scroll.set_offset(Point::default());
    }

    /// 開いている設定の中で、声の子の列などから区切りを移る。システムは、開いた時点の統計を読み直す。
    fn open_section(&mut self, section: Section) {
        if section != self.settings_section {
            self.turn_page();
        }
        self.settings_section = section;
        if section == Section::System {
            self.cleared = None;
            self.engine.send(Command::ReadStats);
        }
    }

    /// 音づくりの画面を離れるとき。この画面で始めた測定は中止する（見ていない間に測り終えて置き去りにしない）。
    fn leave_sound(&mut self) {
        let leaving = self
            .sound
            .measure
            .leave()
            .into_iter()
            .chain(self.voice.leave());
        for command in leaving {
            self.engine.send(command);
        }
    }

    /// ホームを出しているなら、配信ミックスとミックス後の VST の状態を読み直す（音声の開始・停止で、流れているかが変わる）。
    fn reread_mix(&mut self) {
        if self.page == Page::Home {
            self.engine.send(Command::Mix(MixAction::Read));
            self.engine.send(Command::PostMix(PostAction::Read, None));
        }
    }

    fn refresh_environment(&mut self, force: bool) {
        self.env_diag_polled = Instant::now();
        match self.env_diag.begin(force) {
            vst_host_lib::environment_diag::DiagPoll::Ready(snapshot) => {
                self.env_diag_pending = false;
                self.connect_assist.set_snapshot(snapshot);
            }
            vst_host_lib::environment_diag::DiagPoll::Pending => {
                self.env_diag_pending = true;
            }
        }
    }

    /// 通過確認をやめる。減衰が解けて音が上がるので、ミュートのときはミュートを送ったあとに呼ぶ（#1134）。
    fn interrupt_pass_through_now(&mut self) {
        if self.connect_assist.pass_through_active() {
            self.connect_assist.interrupt_pass_through();
            if self.phase == Phase::Running {
                self.engine.send(Command::CancelPassThroughTest);
            }
        }
    }

    /// 音楽の再生元からの信号の様子（アプリの音声でも測る）。
    fn input_signal(&self) -> InputSignalState {
        if self.music {
            self.source_hint.signal()
        } else {
            InputSignalState::Present
        }
    }

    /// 開始の操作に使う状態（[`BufferTrialSession::start_phase`]）。
    fn start_phase(&self) -> Phase {
        self.buffer_trial.start_phase(self.phase)
    }

    fn verify_context(&self, cx: &App) -> VerifyContext {
        VerifyContext {
            running: self.phase == Phase::Running,
            muted: self.mute.shown(),
            output_gain_positive: self.output_gain.value(cx) > 0.0,
            output_unapplied: self.unapplied.output(),
            input: self.input_signal(),
            can_probe_asio: self.phase == Phase::Running && self.asio_pair.is_some(),
            trial_active: self.buffer_trial.is_freezing_lkg(),
        }
    }

    fn handle_assist_action(
        &mut self,
        action: AssistAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let now = Instant::now();
        match action {
            AssistAction::RefreshEnvironment => {
                self.connect_assist.rearrange_sources();
                self.refresh_environment(true);
                self.engine.send(Command::RefreshDevices);
            }
            AssistAction::SelectSource(source) => {
                self.connect_side.guided_used();
                self.connect_assist.set_source(source);
            }
            AssistAction::SelectOutput(output) => {
                self.connect_side.guided_used();
                self.connect_assist.set_output(output);
            }
            AssistAction::Start(start) => {
                // 描いてから押すまでに状態が変わっていることがあるので、ボタンと同じ規則でもう一度確かめる。
                let CandidateStart::Ready(start) = CandidateStart::Ready(start).guard(
                    self.phase,
                    self.connect.running.as_ref(),
                    self.modes.armed(),
                    self.buffer_trial.is_freezing_lkg(),
                ) else {
                    return;
                };
                self.connect_side.guided_used();
                self.connect.start_from_guided(&start);
                self.connect_assist.starting(&start);
                self.connect_assist.on_route_changed();
                if self.phase == Phase::Running {
                    self.restarting = true;
                    self.advance(SessionEvent::RestartRequested);
                    self.send(Command::Restart(start));
                } else {
                    self.advance(SessionEvent::StartRequested);
                    self.message = None;
                    self.send(Command::StartWith(start));
                }
            }
            AssistAction::ContinueManually(start) => {
                self.connect_side.switch(ConnectSide::Manual);
                if let Some(undecided) = self.fill_manual(&start, window, cx) {
                    window.focus(&undecided, cx);
                }
                self.manual_anchor.scroll_to(window, cx);
            }
            AssistAction::StartPassThrough => {
                if self.buffer_trial.is_freezing_lkg() {
                    return;
                }
                let vctx = self.verify_context(cx);
                if vctx.can_start_pass_through(
                    self.connect_assist.probe_active() || self.connect_assist.pass_through_active(),
                ) {
                    let route_key =
                        RouteKey::from_saved(self.connect.running.as_ref(), self.asio_pair);
                    let (test_id, duration_secs) =
                        self.connect_assist.begin_pass_through(route_key);
                    self.send(Command::StartPassThroughTest {
                        test_id,
                        duration_secs,
                    });
                }
            }
            AssistAction::CancelPassThrough => {
                self.connect_assist.reset_pass_through();
                self.send(Command::CancelPassThroughTest);
            }
            AssistAction::AnswerPassThrough(answer) => {
                let current_route =
                    RouteKey::from_saved(self.connect.running.as_ref(), self.asio_pair);
                let (accepted, should_record) = self
                    .connect_assist
                    .answer_pass_through(answer, &current_route);
                if accepted {
                    self.send(Command::CancelPassThroughTest);
                    if should_record {
                        self.connect_assist.record_verified(
                            &self.config_dir,
                            self.connect.running.as_ref(),
                            self.asio_pair,
                            self.buffer_trial.is_freezing_lkg(),
                        );
                    }
                }
            }
            AssistAction::StartProbe => {
                if self.buffer_trial.is_freezing_lkg() {
                    return;
                }
                let vctx = self.verify_context(cx);
                if vctx.can_start_probe(
                    self.connect_assist.pass_through_active() || self.connect_assist.probe_active(),
                ) {
                    self.connect_assist.start_probe(now);
                    self.channel_scan = true;
                    self.engine.send(Command::ChannelScan(true));
                }
            }
            AssistAction::VerifySingleWithPause => {
                self.connect_assist.verify_single_with_pause(now);
            }
            AssistAction::MarkProbePaused => {
                self.connect_assist.mark_probe_paused(now);
            }
            AssistAction::MarkProbeResumed => {
                self.connect_assist.mark_probe_resumed(now);
            }
            AssistAction::CancelProbe => {
                self.connect_assist.cancel_probe();
            }
            AssistAction::UseProbePair(pair) => self.use_input_pair(pair),
            AssistAction::RescanDevices => {
                self.connect_assist.reload_known_good(&self.config_dir);
                self.connect_assist.rearrange_sources();
                self.refresh_environment(true);
                self.engine.send(Command::RefreshDevices);
            }
        }
        cx.notify();
    }

    fn verifying(&self) -> bool {
        self.connect_assist.pass_through_active() || self.connect_assist.probe_active()
    }

    /// 音切れの診断と、試せるバッファを決めるための今の状態。
    fn stability_snapshot(&self) -> StabilitySnapshot {
        let running = self.phase == Phase::Running;
        let saved = self.connect.running.as_ref();
        let host = saved.map(|s| s.host.clone()).unwrap_or_default();
        let current_buffer_size = self
            .actual_buffer_size
            .or_else(|| saved.and_then(|s| s.buffer_size));
        let sample_rate_hz = self
            .actual_sample_rate
            .or_else(|| saved.and_then(|s| s.sample_rate));
        let buffer_size_range = saved.and_then(|s| {
            let out_name = s.output.as_deref()?;
            self.connect
                .devices_slice()
                .iter()
                .find(|d| {
                    !d.is_input
                        && d.host.eq_ignore_ascii_case(&s.host)
                        && (s
                            .output_id
                            .as_deref()
                            .is_some_and(|id| d.id.as_deref() == Some(id))
                            || d.name.eq_ignore_ascii_case(out_name))
                })
                .and_then(|d| d.buffers)
        });
        let stats = self.stats.unwrap_or_default();
        let health = stats.health;
        StabilitySnapshot {
            running,
            host,
            sample_rate_hz,
            current_buffer_size,
            buffer_size_range,
            active_vst_count: self.vst.passing_count(),
            compare_bypassed: self.bypassed && running,
            max_jitter_us: stats.max_jitter_us,
            total_glitches: stats.glitches,
            recent_late: health.map(|h| h.recent_late),
            recent_underflow: health.map(|h| h.recent_underflow),
            window_secs: health.map(|h| h.window_secs),
        }
    }

    fn handle_trial_action(&mut self, action: settings::TrialAction) {
        match action {
            settings::TrialAction::Start(next_buffer) => {
                let start = trial_start(
                    &next_buffer_step(&self.stability_snapshot()),
                    self.phase,
                    self.modes.armed(),
                    self.verifying(),
                );
                if start != Ok(next_buffer) || self.buffer_trial.is_freezing_lkg() {
                    return;
                }
                let original_saved = self.connect.running.as_ref().and_then(|s| s.buffer_size);
                let original_actual = self.actual_buffer_size.or(original_saved).unwrap_or(128);
                let stats = self.stats.unwrap_or_default();
                let trial_id = self
                    .buffer_trial
                    .begin(original_actual, next_buffer, &stats);
                self.restarting = true;
                self.advance(SessionEvent::RestartRequested);
                self.interrupt_pass_through_now();
                self.engine.send(Command::StartBufferTrial {
                    trial_id,
                    buffer_size: next_buffer,
                });
            }
            settings::TrialAction::Keep => {
                if let Some(trial_id) = self.buffer_trial.begin_commit() {
                    self.engine.send(Command::CommitBufferTrial { trial_id });
                }
            }
            settings::TrialAction::Rollback => {
                if let Some(trial_id) = self.buffer_trial.begin_rollback() {
                    self.restarting = true;
                    if self.phase == Phase::Running {
                        self.advance(SessionEvent::RestartRequested);
                    } else if self.phase.can_start() {
                        self.advance(SessionEvent::StartRequested);
                    }
                    self.interrupt_pass_through_now();
                    self.engine.send(Command::RollbackBufferTrial { trial_id });
                }
            }
            settings::TrialAction::RetryStats => {
                if self.buffer_trial.retry_final_stats() {
                    self.engine.send(Command::ReadStats);
                }
            }
            settings::TrialAction::Remeasure => {
                if self.buffer_trial.restart_measuring(Instant::now()) {
                    self.trial_stats_polled = Instant::now();
                    self.engine.send(Command::ReadStats);
                }
            }
            settings::TrialAction::IsolateVst => {
                if !self.bypassed && self.compare_unavailable(true).is_none() {
                    self.send(Command::SetBypass(true));
                }
            }
            settings::TrialAction::Dismiss => {
                self.buffer_trial.reset();
            }
        }
    }

    fn connection_map_model(&self, cx: &App) -> ConnectionMapModel {
        let running = self.phase == Phase::Running;
        let saved = self.connect.running.as_ref();
        let host = saved.map(|s| s.host.clone()).unwrap_or_default();
        let input_name = if running {
            self.input_name.clone().or_else(|| {
                saved.and_then(|s| auralyn_ui_model::music::saved_input_name(s).map(str::to_string))
            })
        } else {
            saved.and_then(|s| auralyn_ui_model::music::saved_input_name(s).map(str::to_string))
        };
        let output_name = if running {
            self.output_name
                .clone()
                .or_else(|| saved.and_then(|s| s.output.clone()))
        } else {
            saved.and_then(|s| s.output.clone())
        };
        let input_id = saved
            .and_then(|s| s.input_id.as_deref())
            .map(|id| EndpointId::from_device_id(id, Some(&host)));
        let output_id = saved
            .and_then(|s| s.output_id.as_deref())
            .map(|id| EndpointId::from_device_id(id, Some(&host)));
        let output_gain_zero = self.output_is_zero(cx);
        let compare_bypassed = self.bypassed && running;
        let active_vst_count = self.vst.counts().map(|(passing, _)| passing);
        let pass_through_answer = self.connect_assist.pass_through_answer();

        let active_input = ActiveRouteInput {
            host,
            input_id: input_id.clone(),
            input_name: input_name.clone(),
            app_input_name: saved
                .and_then(|s| s.app.as_ref())
                .map(|app| app.name.clone()),
            app_input_key: saved
                .and_then(|s| s.app.as_ref())
                .map(|app| app.key.clone()),
            output_id: output_id.clone(),
            output_name: output_name.clone(),
            running,
            muted: self.mute.shown(),
            output_gain_zero,
            compare_bypassed,
            active_vst_count,
            // 5 秒以上の無音継続（SOURCE_HINT_AFTER）成立前は無音異常にしない。
            input_signal: if running {
                self.input_signal()
            } else {
                InputSignalState::Silent
            },
            sample_rate_hz: saved.and_then(|s| s.sample_rate),
            pass_through_answer,
        };
        let empty_snap = EnvironmentSnapshot::default();
        let snap = self.connect_assist.snapshot().unwrap_or(&empty_snap);
        let eval = evaluate_active_route(snap, &active_input);
        let input_device_issue = endpoint_issue_code(
            snap,
            input_id.as_ref(),
            input_name.as_deref(),
            EndpointDirection::Capture,
        );
        let output_device_issue = endpoint_issue_code(
            snap,
            output_id.as_ref(),
            output_name.as_deref(),
            EndpointDirection::Render,
        );
        let vctx = self.verify_context(cx);
        let trial_busy = self.buffer_trial.is_freezing_lkg();
        let pass_through_busy = self.connect_assist.pass_through_active();
        let probe_busy = self.connect_assist.probe_active();
        let map_ctx = MapContext {
            running,
            has_snapshot: self.connect_assist.snapshot().is_some(),
            devices_state: self.connect.devices_state(),
            input_selected: input_name.is_some(),
            output_selected: output_name.is_some(),
            input_device_issue,
            output_device_issue,
            live_input_meter: self.input.state() == MeterState::Live,
            live_output_meter: self.processed.state() == MeterState::Live,
            muted: self.mute.shown(),
            output_gain_zero,
            output_unapplied: self.unapplied.output(),
            compare_bypassed,
            active_vst_count,
            can_probe_asio: vctx.can_probe_asio && !trial_busy,
            can_start_pass_through: vctx
                .can_start_pass_through(probe_busy || pass_through_busy || trial_busy),
            pass_through_busy,
            probe_busy,
            pass_through_answer,
        };
        build_connection_map(&eval, &map_ctx)
    }

    fn handle_map_action(
        &mut self,
        action: MapNodeAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            MapNodeAction::RefreshEnvironment => {
                self.handle_assist_action(AssistAction::RefreshEnvironment, window, cx);
            }
            MapNodeAction::OpenConnect => {
                self.open(Page::Connect);
                cx.notify();
            }
            MapNodeAction::RunChannelProbe => {
                if !self.showing_connect() {
                    self.open(Page::Connect);
                }
                self.handle_assist_action(AssistAction::StartProbe, window, cx);
            }
            MapNodeAction::CancelProbe => {
                self.handle_assist_action(AssistAction::CancelProbe, window, cx);
            }
            MapNodeAction::RescanDevices => {
                self.handle_assist_action(AssistAction::RescanDevices, window, cx);
            }
            MapNodeAction::DisableCompareBypass => {
                // 比較モード解除（加工音へ戻す向き）は操作ロック中でも許可される（DESIGN 121）。
                if self.phase == Phase::Running && self.bypassed {
                    self.send(Command::SetBypass(false));
                    cx.notify();
                }
            }
            MapNodeAction::OpenEffects => {
                self.open_effect_part(EffectPart::Vst);
                cx.notify();
            }
            MapNodeAction::RunPassThroughTest => {
                // 通過確認テストの告知・即時解除・4 択がすぐ見えるよう接続画面を開いてから開始する。
                if !self.showing_connect() {
                    self.open(Page::Connect);
                }
                self.handle_assist_action(AssistAction::StartPassThrough, window, cx);
            }
            MapNodeAction::CancelPassThrough => {
                self.handle_assist_action(AssistAction::CancelPassThrough, window, cx);
            }
        }
    }

    fn render_connection_map_full(
        &self,
        model: &ConnectionMapModel,
        lang: Lang,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let entity = cx.entity();
        connect_map::render_full(model, lang, move |action, window, cx| {
            entity.update(cx, |this, cx| {
                this.handle_map_action(action, window, cx);
            });
        })
    }

    /// ホーム画面の接続マップ。正常時・停止中・ミュート・一時停止時は何も描画せず、
    /// 実配線・機器異常検出時（`HomeMapMode::Alert`）だけ最小限の 1 行警告帯を出す。
    fn render_home_connection_map(&self, lang: Lang, cx: &mut Context<Self>) -> Option<AnyElement> {
        let model = self.connection_map_model(cx);
        let entity = cx.entity();
        match model.summary.home_mode {
            HomeMapMode::Hidden => None,
            HomeMapMode::Alert => Some(
                crate::part::across(connect_map::render_home_alert(
                    &model,
                    lang,
                    move |action, window, cx| {
                        entity.update(cx, |this, cx| {
                            this.handle_map_action(action, window, cx);
                        });
                    },
                ))
                .into_any_element(),
            ),
        }
    }

    /// 画面からの命令。候補を探し始めたら、終わるまで探し直しのボタンを止める。
    fn send(&mut self, command: Command) {
        match command {
            // エンジンが新しい音量と一緒に取り消す。先に取り消すと、前の音量へ上がる（#1134）。
            Command::SetOutputGain(_) if self.connect_assist.pass_through_active() => {
                self.connect_assist.interrupt_pass_through();
            }
            Command::Stop => self.interrupt_pass_through_now(),
            _ => {}
        }
        if matches!(
            command,
            Command::Restart(_) | Command::UseInputPair(_) | Command::StartWith(_)
        ) {
            self.connect_assist.on_route_changed();
        }
        if matches!(command, Command::ScanPlugins | Command::RetryPluginScan(_))
            && !self.vst.request_scan()
        {
            return;
        }
        if matches!(command, Command::ApplyProfile { .. }) {
            self.applying_preset = true;
        }
        // バッファ試行計測中に VST 構成やバイパス・プリセットが変わったら比較を無効化する（M3）。
        if self.music
            && matches!(
                command,
                Command::AddPlugin(_)
                    | Command::RemovePlugin(_)
                    | Command::MovePlugin { .. }
                    | Command::SetPluginEnabled { .. }
                    | Command::SetPluginMuted { .. }
                    | Command::SetBypass(_)
                    | Command::ApplyProfile { .. }
            )
        {
            self.buffer_trial.on_conditions_changed();
        }
        // 足した結果は待たずに覚える（読み込めなかった VST も、もう一度足そうとする候補として先頭に出す）。
        if let Command::AddPlugin(candidate) | Command::PostMix(PostAction::Add(candidate), _) =
            &command
        {
            rack::remember(&mut self.recent, &candidate.path);
            if let Err(e) = crate::recent_file::save(&self.config_dir, &self.recent) {
                log::warn!("最近足した VST を保存できません: {e}");
            }
            self.resort = true;
        }
        // ピーク保護・true-peak 制限は「接続の確認」の鍵に出ないので、変えたら確認をやり直す。
        if matches!(
            command,
            Command::SetPeak(..) | Command::SetPeakLimits { .. }
        ) {
            self.prep.external();
        }
        // ミックス後の VST を変える操作には、画面が見た世代を付ける（見た後に変わっていればホストが断る。
        // ただし値を決める操作は、この画面の操作だけで進んだ世代なら今の世代で頼む：engine/post_mix.rs の `Trail`）。
        let command = match command {
            Command::PostMix(action, None) => Command::PostMix(action, self.post.seen()),
            other => other,
        };
        self.engine.send(command);
    }

    /// 声用とミックス後の VST の追加の候補を、お気に入り・最近足したもの・ほかの順にして入れる。
    fn fill_catalogs(&mut self, window: &mut Window, cx: &mut App) {
        let mut candidates = self.candidates.clone();
        rack::order_candidates(&mut candidates, &self.favorites, &self.recent);
        self.vst.refill(&candidates, &self.favorites, window, cx);
        self.post
            .set_catalog(&candidates, &self.favorites, window, cx);
    }

    /// 選んだ候補のファイルをお気に入りに足す・外す。上限なら足さずに知らせる。
    fn toggle_favorite(&mut self, path: &str, window: &mut Window, cx: &mut App) {
        let full = |lang| core_with(lang, keys::VST_FAVORITE_FULL, &[("max", &rack::FAVORITES)]);
        let was = rack::is_favorite(&self.favorites, path);
        if !rack::toggle_favorite(&mut self.favorites, path) && !was {
            self.say(full(self.lang));
            return;
        }
        // 外して空きができたら、上限のお知らせは消す。
        if self
            .message
            .as_ref()
            .is_some_and(|m| m.text == full(self.lang))
        {
            self.message = None;
        }
        let result = crate::favorite_file::save(&self.config_dir, &self.favorites);
        self.report_save(keys::VST_FAVORITE_SAVE_FAILED, result);
        self.fill_catalogs(window, cx);
    }

    /// 足したあとの並びが届いたら、候補を並べ直す。
    fn resort_catalog(&mut self, window: &mut Window, cx: &mut App) {
        if std::mem::take(&mut self.resort) {
            self.fill_catalogs(window, cx);
        }
    }

    /// 接続の画面で選んだ入力・出力先で開始する。
    fn start_chosen(&mut self, cx: &App) {
        if let Some(start) = self.connect.start_with(cx) {
            self.show_manual_side();
            if self.start_phase().can_start() {
                self.connect.handoff = Default::default();
            }
            self.start_with(start);
        }
    }

    /// 音楽鑑賞の接続で詳細設定を出し、保存した接続の方式が変わっても出しておく。
    fn show_manual_side(&mut self) {
        if self.music {
            self.connect_side.switch(ConnectSide::Manual);
        }
    }

    /// 動いている接続を、接続の画面で選び直した機器で始め直す。押せるのは動いているときだけ。
    fn restart_chosen(&mut self, cx: &App) {
        if self.phase != Phase::Running
            || self.refuse_locked()
            || self.buffer_trial.is_freezing_lkg()
        {
            return;
        }
        let Some(start) = self.connect.start_with(cx) else {
            return;
        };
        if self.request_change(&start) {
            return;
        }
        self.show_manual_side();
        self.connect.handoff = Default::default();
        self.message = None;
        self.restarting = true;
        self.advance(SessionEvent::RestartRequested);
        self.engine.send(Command::Restart(start));
    }

    /// 動いている ASIO の入力のペアを替えて始め直す。押せるのは動いているときだけ。
    fn use_input_pair(&mut self, pair: [usize; 2]) {
        if self.phase != Phase::Running
            || self.refuse_locked()
            || self.buffer_trial.is_freezing_lkg()
        {
            return;
        }
        self.message = None;
        self.restarting = true;
        self.advance(SessionEvent::RestartRequested);
        self.send(Command::UseInputPair(pair));
    }

    /// 操作ロック中なら、始め直しを断ったことを上の帯に出す（本番中に音を途切れさせない）。
    fn refuse_locked(&mut self) -> bool {
        let locked = self.modes.armed();
        if locked {
            self.say(core(self.lang, keys::MODES_LOCKED).to_owned());
        }
        locked
    }

    /// 選んだ入力・出力先で開始する。押せるのは止まっているときだけ。
    fn request_change(&mut self, start: &StartWith) -> bool {
        if start.purpose == self.engine.workspace.purpose {
            return false;
        }
        if !self.refuse_locked() {
            self.change.ask(Some(crate::engine::draft(start.clone())));
        }
        true
    }

    /// 「マイクを確認」を進める。セットアップが見えていて、開始も切り替えもしていない間だけマイクを開く。
    fn tick_mic(&mut self, cx: &App) -> bool {
        let shown = self.first_run
            && self.page == Page::Home
            && !self.hidden.get()
            && matches!(self.change, Switch::Idle)
            && self.start_phase().can_start();
        self.setup.tick_mic(shown, cx)
    }

    /// セットアップのカードの操作。
    fn setup_action(&mut self, action: SetupAction, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            SetupAction::Goal(goal) => {
                if let Some(target) = auralyn_ui_model::setup::should_switch_workspace(
                    self.first_run,
                    self.engine.workspace.purpose,
                    goal,
                    self.start_phase().can_start(),
                    matches!(self.change, Switch::Idle),
                ) {
                    if self.change.start_immediately() {
                        self.setup.close_mic();
                        self.setup_goal = Some(goal);
                        self.engine.send(Command::Leave(target));
                    }
                } else {
                    self.setup.set_goal(goal, window, cx);
                    self.connect.handoff.pick(goal.purpose());
                }
            }
            SetupAction::Start => {
                if let Some((input, output)) = self.setup.chosen(cx) {
                    let goal = self.setup.goal();
                    if let Some(command) = Usage::of_goal(goal)
                        .and_then(|usage| self.prep.act(crate::prep::Action::Usage(usage)))
                    {
                        self.engine.send(command);
                    }
                    if self.start_phase().can_start() {
                        self.connect.handoff.start_from_setup();
                    }
                    self.start_with(StartWith {
                        input: Input::Device(input),
                        purpose: goal.purpose(),
                        output,
                        sample_rate: None,
                        buffer_size: None,
                        routing: SYSTEM_ROUTING,
                    });
                }
            }
            SetupAction::Connect => {
                self.connect.follow_setup_link(window, cx);
                // ASIO は詳細設定で選ぶ。
                self.show_manual_side();
                self.open(Page::Connect);
            }
            SetupAction::CheckMic => {
                self.setup.press_mic_check(cx);
            }
        }
    }

    fn start_with(&mut self, start: StartWith) {
        if !self.start_phase().can_start() {
            return;
        }
        if self.request_change(&start) {
            return;
        }
        self.advance(SessionEvent::StartRequested);
        self.message = None;
        self.engine.send(Command::StartWith(start));
    }

    /// 帯のボタン。押せるのは結果を待っていないときだけ（`Phase::busy`）。
    fn press_band(&mut self) {
        let action = band_action(
            self.start_phase(),
            self.connect.devices_state(),
            self.connect.can_resume(),
            self.next_draft.is_some(),
        );
        let (event, command) = match action {
            BandAction::Busy => return,
            BandAction::CheckingDevices => {
                self.engine.send(Command::ListDevices);
                self.say(core(self.lang, keys::WORKSPACE_CHECKING_DEVICES).to_owned());
                return;
            }
            BandAction::NeedDevices => {
                self.open(Page::Connect);
                self.say(core(self.lang, keys::WORKSPACE_DEVICES).to_owned());
                return;
            }
            BandAction::CheckSwitch => {
                self.open(Page::Connect);
                self.say(core(self.lang, keys::WORKSPACE_CHECK).to_owned());
                return;
            }
            BandAction::StartSaved => (SessionEvent::StartRequested, Command::Start),
            BandAction::Stop => {
                self.interrupt_pass_through_now();
                (SessionEvent::StopRequested, Command::Stop)
            }
        };
        self.advance(event);
        self.message = None;
        self.engine.send(command);
    }

    /// 読めていない VST を除いて、断られた開始を送り直す。
    fn start_without_missing(&mut self) {
        if !self.start_phase().can_start() {
            return;
        }
        let Some(start) = self.missing_start.take() else {
            return;
        };
        self.advance(SessionEvent::StartRequested);
        self.message = None;
        self.engine.send(Command::StartAllowMissing(start));
    }

    /// 窓を閉じて終了する前に呼ぶ。
    pub fn save_before_quit(&self) {
        self.engine.save_before_quit();
    }

    /// 長い命令の途中でも効く緊急ミュート。結果を待たずに表示を合わせる（続けて押しても解除にならない）。
    fn urgent_mute(&mut self) {
        self.engine.request_urgent_mute();
        self.interrupt_pass_through_now();
        self.mute.request_urgent();
    }

    /// 通している VST の数（並びを読み終えていなければ `None`）。
    fn passing(&self) -> Option<usize> {
        self.vst.counts().map(|(passing, _)| passing)
    }

    /// 比較を `bypass` にできない理由。
    fn compare_unavailable(&self, bypass: bool) -> Option<CompareBlocker> {
        let running = self.phase == Phase::Running;
        compare_unavailable(bypass, running, self.modes.armed(), self.passing())
    }

    /// 緊急ミュートのボタンと、切り替えるショートカット。使い道の切り替えやバッファ試行の再起動中では、
    /// 入れる操作を急ぎで送る（H6）。続けて押しても解除にしない（[`Mute::press`]）。
    fn press_emergency(&mut self) {
        let waiting = matches!(self.change, Switch::Waiting(_));
        if waiting && self.mute.shown() {
            return;
        }
        let busy = !matches!(self.change, Switch::Idle) || self.buffer_trial.is_transitioning();
        match self.mute.press(busy) {
            MutePress::Urgent => self.urgent_mute(),
            MutePress::Set(next) => {
                self.engine.send(Command::SetMute(next));
                if next {
                    self.interrupt_pass_through_now();
                }
            }
            MutePress::Ignore => {}
        }
    }

    /// グローバルショートカットの操作（動き）。比較は音声が動いているときだけ切り替え、ロック中は戻すことだけできる。
    fn shortcut(&mut self, action: shortcuts::Action, window: &mut Window, cx: &mut App) {
        use shortcuts::Action as A;
        if !switch_allows(&self.change, &action, self.mute.shown()) {
            return;
        }
        // 切り替え中に通るのはミュートを入れる操作だけ。
        if matches!(self.change, Switch::Waiting(_)) {
            self.urgent_mute();
            return;
        }
        if self.music && matches!(action, A::NoiseToggle | A::Preset(_)) {
            return;
        }
        match action {
            A::MuteToggle => self.press_emergency(),
            A::MuteOn | A::MuteOff => {
                let on = action == A::MuteOn;
                self.engine.send(Command::SetMute(on));
                if on {
                    self.interrupt_pass_through_now();
                }
            }
            A::BypassToggle | A::BypassOn | A::BypassOff => {
                let bypass = match action {
                    A::BypassOn => true,
                    A::BypassOff => false,
                    _ => !self.bypassed,
                };
                let running = self.phase == Phase::Running;
                if running && self.compare_unavailable(bypass).is_none() {
                    self.engine.send(Command::SetBypass(bypass));
                }
            }
            A::GainUp | A::GainDown => {
                let current = self.output_gain.value(cx) / 100.0;
                let next = shortcuts::gain_step(current, action == A::GainUp);
                // 押した操作なので、動かしている間でもつまみを動かす（次の押下はこの値から数える）。
                self.output_gain.set(next * 100.0, window, cx);
                self.send_volume(Side::Output, next * 100.0);
            }
            A::NoiseToggle => self.engine.send(Command::ToggleNoise),
            // 切り替えられるかはエンジンが読み直した状態で決め、断られたら上の帯に出す。
            A::Preset(name) => self.engine.send(Command::Modes(ModeAction::Shortcut(name))),
        }
    }

    /// テーマを替えて保存する。保存できなくても、この起動の間は替えたままにする。
    fn set_theme(&mut self, theme: Theme, window: &Window, cx: &mut App) {
        if theme == color::theme() {
            return;
        }
        color::set_theme(theme, cx);
        desktop::set_dark_title(window, theme != Theme::Light);
        let result = theme_file::save(&self.config_dir, theme);
        self.report_save(keys::THEME_SAVE_FAILED, result);
    }

    /// オーロラと波形の演出を切り替えて保存する。保存できなくても、この起動の間は替えたままにする。
    fn set_visuals(&mut self, enabled: bool) {
        self.visuals_enabled = enabled;
        // 戻したときに、切る前の古い波形を出さない。
        self.aurora = AuroraState::new();
        let result = crate::visuals_file::save(&self.config_dir, enabled);
        self.report_save(keys::VISUALS_SAVE_FAILED, result);
    }

    /// 音楽鑑賞の起動時の自動開始を切り替えて保存する。効くのは次に起動したとき。
    fn set_auto_start_music(&mut self, enabled: bool) {
        self.auto_start_music = enabled;
        let result = crate::autostart_file::save(&self.config_dir, enabled);
        self.report_save(keys::AUTOSTART_SAVE_FAILED, result);
    }

    /// 保存の結果を帯に出す。失敗は `failed` の文言で出し、成功したら同じ保存の前の警告だけを消す（ほかの警告は残す）。
    fn report_save(&mut self, failed: &'static str, result: std::io::Result<()>) {
        match result {
            Ok(()) => {
                let earlier = |m: &Message| {
                    [Lang::Ja, Lang::En]
                        .into_iter()
                        .any(|l| m.text.starts_with(core(l, failed)))
                };
                if self.message.as_ref().is_some_and(earlier) {
                    self.message = None;
                }
            }
            Err(e) => {
                log::warn!("{failed}: {e}");
                self.say_failed(core(self.lang, failed), &e.to_string());
            }
        }
    }

    fn set_lang(&mut self, lang: Lang, window: &mut Window, cx: &mut App) {
        if lang == self.lang {
            return;
        }
        self.lang = lang;
        gpui_kit::component::set_locale(locale_file::code(lang));
        self.desktop.borrow_mut().set_lang(lang);
        self.hotkeys.set_lang(lang, window, cx);
        self.mix.relabel(lang, window, cx);
        self.live.relabel(lang, window, cx);
        self.connect.set_lang(lang, window, cx);
        let result = locale_file::save(&self.config_dir, lang);
        self.report_save(keys::LANGUAGE_SAVE_FAILED, result);
    }
}

impl Render for MainView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.keep_output_focus(window, cx);
        let started = self.frame_stats.is_some().then(Instant::now);
        // スライダー（`part::Level` の行）はどれも、この描画の中で描く（画面の Entity はこれだけで、使い回し（`cached`）もしない）。
        crate::part::begin_pass(window, cx);
        let lang = self.lang;
        let entity = cx.entity();
        let label = core(
            lang,
            if self.music {
                keys::WORKSPACE_TO_VOICE
            } else {
                keys::WORKSPACE_TO_MUSIC
            },
        );
        if !matches!(self.change, Switch::Idle) {
            let waiting = matches!(self.change, Switch::Waiting(_));
            return div()
                .size_full()
                .bg(color::background())
                .text_color(color::foreground())
                .flex()
                .flex_col()
                .justify_center()
                .items_center()
                .gap_4()
                .p_8()
                // 確認と切り替えの間も、緊急ミュートは押せる場所に残す。
                .child(div().w(px(SAFETY_COLUMN_WIDTH)).child(self.render_mute(cx)))
                // この間は帯の下のお知らせが出ないので、入れられなかったミュートの案内だけはここに出す。
                .when_some(self.mute_alert(), |this, alert| {
                    this.child(
                        div()
                            .id("change-mute-alert")
                            .role(Role::Alert)
                            .aria_label(alert.text.clone())
                            .max_w(color::width("column-max"))
                            .child(crate::part::failed(
                                "change-mute-failed",
                                lang,
                                alert.text.clone(),
                                alert.detail.as_deref(),
                            )),
                    )
                })
                .child(label)
                .child(core(
                    lang,
                    if waiting {
                        keys::WORKSPACE_WAIT
                    } else {
                        keys::WORKSPACE_CONFIRM
                    },
                ))
                .when(!waiting, |this| {
                    this.child(
                        div()
                            .flex()
                            .gap_3()
                            .child(
                                Button::new("cancel-change")
                                    .outline()
                                    .label(core(lang, keys::CANCEL))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.change.cancel();
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("confirm-change")
                                    .primary()
                                    .label(label)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if this.refuse_locked() {
                                            this.change.cancel();
                                        } else if this.change.confirm() {
                                            this.engine.send(Command::Leave(
                                                this.engine.workspace.purpose.other(),
                                            ));
                                        }
                                        cx.notify();
                                    })),
                            ),
                    )
                })
                .into_any_element();
        }
        let help = self.page == Page::Settings && self.settings_section == Section::Help;
        let rail = shell::rail(
            self.page,
            help,
            self.music,
            lang,
            {
                let entity = entity.clone();
                move |page, _, cx| {
                    entity.update(cx, |this, cx| {
                        this.select(page);
                        cx.notify();
                    })
                }
            },
            {
                let entity = entity.clone();
                move |_, cx| {
                    entity.update(cx, |this, cx| {
                        this.open_settings(Section::Help);
                        cx.notify();
                    })
                }
            },
        );
        // 音楽鑑賞は子の列を出さない。エフェクトは上部の「音の通り道＋プリセット」、設定は上部のタブで選ぶ。
        let children = match self.page {
            Page::Sound | Page::Settings if self.music => None,
            // ヘルプは設定の子ではない。レールと子の列で、今の場所を2つ示さない（#996）。
            Page::Settings if help => None,
            Page::Sound => Some(shell::Children {
                labels: Part::ALL.map(|p| core(lang, p.label())).to_vec(),
                selected: index_of(&Part::ALL, self.sound_part),
            }),
            Page::Settings => Some(shell::Children {
                labels: Section::VOICE
                    .map(|s| core(lang, settings::label(s)))
                    .to_vec(),
                selected: index_of(&Section::VOICE, self.settings_section),
            }),
            Page::Home | Page::Vst | Page::Connect => None,
        };
        let subnav = children.map(|children| {
            let entity = entity.clone();
            shell::subnav(
                self.page.label(lang, self.music),
                children,
                self.page_opened,
                move |index, _, cx| {
                    entity.update(cx, |this, cx| {
                        this.open_child(index);
                        cx.notify();
                    })
                },
            )
        });
        // 周波数の札（「 [44/48/96 kHz]」）は帯に収まらず機器名が切れるので外す。
        let route_of = |input: &str, output: &str| {
            [input, output].map(|name| {
                SharedString::from(auralyn_ui_model::music::without_rate(name).to_string())
            })
        };
        // 止まっている間は、開始で使う保存した経路を出す（流れている経路と見分けて薄くする）。
        let route = if self.phase.running() {
            self.input_name
                .as_deref()
                .zip(self.output_name.as_deref())
                .map(|(input, output)| shell::Route::Flowing(route_of(input, output)))
        } else {
            self.connect
                .running
                .as_ref()
                .and_then(|saved| {
                    auralyn_ui_model::music::saved_input_name(saved).zip(saved.output.as_deref())
                })
                .map(|(input, output)| shell::Route::Next(route_of(input, output)))
        };
        // 声の並びを先に開く（ミックス後の VST はホームにある）。
        let muted_page = if self.vst.silenced() {
            Some(Page::Vst)
        } else {
            (self.mix.active() && self.post.silenced()).then_some(Page::Home)
        };
        let on_open_muted = muted_page.map(|page| {
            let entity = entity.clone();
            move |_: &mut Window, cx: &mut App| {
                entity.update(cx, |this, cx| {
                    this.open(page);
                    if page == Page::Home {
                        this.post.unfold();
                    }
                    cx.notify();
                })
            }
        });
        let on_voice_check = (!self.music).then(|| {
            let entity = entity.clone();
            move |_: &mut Window, cx: &mut App| {
                entity.update(cx, |this, cx| {
                    this.open_sound_part(Part::Check);
                    cx.notify();
                })
            }
        });
        let band = shell::band(
            shell::Band {
                phase: self.start_phase(),
                primary: if self.music {
                    self.connect.primary_start(self.start_phase()) == Some(PrimaryStart::Band)
                } else {
                    self.phase == Phase::Stopped
                },
                show_elapsed: !self.music,
                music: self.music,
                elapsed: self
                    .elapsed_shown
                    .map(|seconds| elapsed_label(seconds).into()),
                preset: self.preset_chip(&entity),
                badges: self.modes.badges(lang),
                route,
                lang,
            },
            on_open_muted,
            on_voice_check,
            {
                let entity = entity.clone();
                move |_, cx| {
                    entity.update(cx, |this, cx| {
                        this.press_band();
                        cx.notify();
                    })
                }
            },
        );
        let on_order: crate::obs::OnOrder = {
            let entity = entity.clone();
            Rc::new(move |order, cx| {
                entity.update(cx, |this, cx| {
                    this.obs.order(order);
                    cx.notify();
                })
            })
        };
        let send: OnCommand = {
            let entity = entity.clone();
            Rc::new(move |command, cx| {
                entity.update(cx, |this, cx| {
                    this.send(command);
                    cx.notify();
                })
            })
        };
        let music_settings = self.music && self.page == Page::Settings;
        let banner = {
            let message = self.message.clone();
            let entity = entity.clone();
            let can_start = self.start_phase().can_start();
            let vst_open = self.vst_open_label();
            let below_tabs = music_settings && self.settings_section.is_music_tab();
            move |inset| {
                Banner {
                    message,
                    lang,
                    vst_open,
                    can_start,
                    entity,
                    inset,
                    top: notice_top(inset, below_tabs),
                }
                .into_any_element()
            }
        };
        // 中身を選ぶ列（設定のタブ、エフェクトの音の通り道）は、中身と一緒に出し直さない
        // （`fade` の中に置くと、選ぶたびに Tab のフォーカスが消える）。
        let path = (self.music && self.page == Page::Sound).then(|| {
            crate::part::stack()
                .child(crate::part::page_title(self.page.name(lang, self.music)))
                .child(crate::part::across(
                    self.render_music_path(lang, entity.clone()),
                ))
        });
        let tabs = (music_settings && self.settings_section.is_music_tab()).then(|| {
            let entity = entity.clone();
            settings::tabs(lang, self.settings_section, move |section, _, cx| {
                entity.update(cx, |this, cx| {
                    this.open_settings(section);
                    cx.notify();
                })
            })
        });
        let (page_label, page_title) = if help {
            let help = core(lang, settings::label(Section::Help));
            (help, Some(help))
        } else {
            (
                self.page.label(lang, self.music),
                (self.page != Page::Home && tabs.is_none() && path.is_none())
                    .then(|| self.page.name(lang, self.music)),
            )
        };
        let root = div()
            .size_full()
            .flex()
            .bg(color::background())
            .text_color(color::foreground())
            .child(rail)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(band)
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .flex()
                            .children(subnav)
                            .child(crate::part::page(
                                &self.page_scroll,
                                page_label,
                                crate::part::stack().children(tabs).children(path).child(
                                    crate::part::fade(
                                        ElementId::NamedInteger("page".into(), self.page_epoch),
                                        crate::part::stack()
                                            .children(page_title.map(crate::part::page_title))
                                            .map(|this| {
                                                match self.page {
                                                    Page::Home => this
                                                        .when_some(
                                                            self.recovery.as_ref(),
                                                            |this, exit| {
                                                                this.child(
                                                        div().max_w(color::width("content")).child(
                                                            recovery::render(
                                                                exit,
                                                                lang,
                                                                self.music,
                                                                recovery::wait_reason(
                                                                    self.start_phase(),
                                                                ),
                                                                {
                                                                    let entity = entity.clone();
                                                                    move |choice, _, cx| {
                                                                        entity.update(
                                                                            cx,
                                                                            |this, cx| {
                                                                                this.recover(
                                                                                    choice,
                                                                                );
                                                                                cx.notify();
                                                                            },
                                                                        )
                                                                    }
                                                                },
                                                            ),
                                                        ),
                                                    )
                                                            },
                                                        )
                                                        .when(self.first_run, |this| {
                                                            this.child(
                                                        div().max_w(color::width("content")).child(
                                                            self.setup.render(
                                                                lang,
                                                                self.start_phase().can_start(),
                                                                cx,
                                                                {
                                                                    let entity = entity.clone();
                                                                    move |action, window, cx| {
                                                                        entity.update(
                                                                            cx,
                                                                            |this, cx| {
                                                                                this.setup_action(
                                                                                    action, window,
                                                                                    cx,
                                                                                );
                                                                                cx.notify();
                                                                            },
                                                                        )
                                                                    }
                                                                },
                                                            ),
                                                        ),
                                                    )
                                                        })
                                                        // 初めての起動（保存した設定が無い）は、セットアップだけを出す。音づくりや配信のカードは、始めてから出す。
                                                        // 声の通り道は2列の上に全幅で置き、各段の名前と値を省かずに出す（監査 S2）。
                                                        .when(
                                                            !self.first_run && !self.music,
                                                            |this| {
                                                                this.child(crate::part::across(
                                                                    self.render_voice_path(
                                                                        lang,
                                                                        entity.clone(),
                                                                    ),
                                                                ))
                                                            },
                                                        )
                                                        // 音楽鑑賞は、オーロラの舞台を2列の上に全幅で置く。
                                                        // 正常時・停止中はホームに接続マップを出さず、実配線異常時だけ最小限の警告帯を出す。
                                                        .when(
                                                            !self.first_run && self.music,
                                                            |this| {
                                                                this.child(crate::part::across(
                                                        self.render_music_stage(
                                                            lang,
                                                            entity.clone(),
                                                            cx,
                                                        ),
                                                    ))
                                                    .children(
                                                        self.render_home_connection_map(lang, cx),
                                                    )
                                                            },
                                                        )
                                                        .when(!self.first_run, |this| {
                                                            this.child(crate::part::columns(
                                        crate::part::stack()
                                            .children(
                                                (!self.music)
                                                    .then(|| home::sound_flow(&self.flow, lang))
                                                    .flatten(),
                                            )
                                            .when(self.music && self.show_source_hint, |this| {
                                                let playback = self.input_name.as_deref().and_then(
                                                    auralyn_ui_model::music::cable_playback_name,
                                                );
                                                this.child(
                                                    note(
                                                        match playback {
                                                            Some(name) => core_with(
                                                                lang,
                                                                keys::MUSIC_SOURCE_HINT,
                                                                &[("name", &name)],
                                                            ),
                                                            None => core(
                                                                lang,
                                                                keys::MUSIC_SOURCE_HINT_GENERIC,
                                                            )
                                                            .to_string(),
                                                        },
                                                    ),
                                                )
                                            })
                                            .when(self.music, |this| {
                                                let entity = entity.clone();
                                                this.child(self.presets.render_music(
                                                    lang,
                                                    self.modes.current(),
                                                    self.applying_preset,
                                                    send.clone(),
                                                    move |_, cx| {
                                                        entity.update(cx, |this, cx| {
                                                            this.open_sound_part(Part::Modes);
                                                            cx.notify();
                                                        })
                                                    },
                                                ))
                                            })
                                            // 接続の確認は声の送り先（OBS・通話）を確かめるので、音楽を聴くときは出さない。
                                            .when(!self.music, |this| {
                                                this.child(self.prep.render(
                                                    lang,
                                                    {
                                                        let entity = entity.clone();
                                                        Rc::new(move |action, _, cx| {
                                                            entity.update(cx, |this, cx| {
                                                                if let Some(command) =
                                                                    this.prep.act(action)
                                                                {
                                                                    this.engine.send(command);
                                                                }
                                                                cx.notify();
                                                            })
                                                        })
                                                    },
                                                    goto(&entity),
                                                ))
                                            }),
                                        crate::part::stack()
                                            // 右の列の先頭に VST の短い一覧（今どの VST を通しているかをホームで見て切り替える）。
                                            .child({
                                                let entity = entity.clone();
                                                self.vst.render_quick(
                                                    lang,
                                                    self.vst_open_label(),
                                                    send.clone(),
                                                    move |_, cx| {
                                                        entity.update(cx, |this, cx| {
                                                            this.open(Page::Vst);
                                                            cx.notify();
                                                        })
                                                    },
                                                )
                                            })
                                            .when(!self.music || self.mix.in_use(), |this| {
                                                this.child(
                                                    self.mix.render(
                                                        lang,
                                                        self.live.ready(),
                                                        cx,
                                                        send.clone(),
                                                        goto(&entity),
                                                    ),
                                                )
                                                .child(
                                                    self.post.render(
                                                        lang,
                                                        self.mix.confirmed_active(),
                                                        !self.start_phase().can_start(),
                                                        self.vst.scanning(),
                                                        cx,
                                                        send,
                                                    ),
                                                )
                                            }),
                                    ))
                                                        }),
                                                    // 音楽鑑賞の版は、システムのタブの末尾にだけ出す。
                                                    Page::Settings => this
                                                        .child(self.render_section(
                                                            lang, send, on_order, cx,
                                                        ))
                                                        .when(!self.music, |this| {
                                                            this.child(settings::version(lang))
                                                        }),
                                                    Page::Vst => this.child(
                                                        self.render_rack(lang, true, send, cx),
                                                    ),
                                                    // 音楽鑑賞のエフェクト：音の通り道（`path`）の下に、選んだ子を1つ出す。
                                                    Page::Sound if self.music => {
                                                        this.child(match self.shown_part() {
                                                            Some(part) => self.render_sound_part(
                                                                part, lang, send, cx,
                                                            ),
                                                            None => self
                                                                .render_rack(lang, false, send, cx),
                                                        })
                                                    }
                                                    Page::Sound => {
                                                        this.child(self.render_sound_part(
                                                            self.sound_part,
                                                            lang,
                                                            send,
                                                            cx,
                                                        ))
                                                    }
                                                    Page::Connect => this
                                                        .child(self.render_change_purpose(lang, cx))
                                                        .child(crate::part::columns(
                                                            self.render_connect_form(lang, cx),
                                                            div().child(
                                                                self.live.render(lang, send),
                                                            ),
                                                        )),
                                                }
                                            }),
                                    ),
                                ),
                                // お知らせはページを押し下げず、ページの上に浮く面として重ねる（監査 S4）。
                                banner,
                            )),
                    ),
            )
            .child(self.render_safety_column(cx));
        if let (Some(stats), Some(started)) = (&mut self.frame_stats, started) {
            stats.rendered(started.elapsed());
        }
        root.into_any_element()
    }
}

/// 上のお知らせの出入り。出ると消えるを対にし（`part::arrival`）、消えている間は閉じる直前のお知らせを描く。
/// 直前のお知らせは、この部品の状態（窓の要素の状態）に1つだけ持つ。
#[derive(IntoElement)]
struct Banner {
    message: Option<Message>,
    lang: Lang,
    /// 並びの画面へ移るボタンの名前（使い道で行き先が違う）。
    vst_open: &'static str,
    /// 音声が止まっていて、始められる。
    can_start: bool,
    entity: Entity<MainView>,
    inset: Pixels,
    top: Pixels,
}

/// お知らせの上端。設定のタブがある画面ではタブの下に出す（重ねると、閉じるまでタブを押せない）。
pub(crate) fn notice_top(inset: Pixels, below_tabs: bool) -> Pixels {
    let gap = color::space("item");
    if below_tabs {
        inset + px(crate::part::SEGMENT_HEIGHT) + gap
    } else {
        gap
    }
}

impl RenderOnce for Banner {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let last = window.use_keyed_state("message-last", cx, |_, _| None::<Message>);
        if let Some(message) = &self.message {
            last.update(cx, |last, _| *last = Some(message.clone()));
        }
        let live = self.message.is_some();
        let progress = crate::part::arrival("message", live, window, cx);
        match (
            progress,
            self.message.clone().or_else(|| last.read(cx).clone()),
        ) {
            (Some(progress), Some(message)) => {
                message_banner(message, &self, progress, live).into_any_element()
            }
            _ => Empty.into_any_element(),
        }
    }
}

/// 上のお知らせ。ページの上端に浮く面（`popover` に注意の色を薄く重ねた `color::notice`）として重ね、× か Esc で閉じる。
/// GPUI Kit の Alert の閉じる印はキーで届かないので、自前の面に読み上げの名前を付けた閉じるボタンを置く。
/// `inset` はページの外周（`part::page_inset`）で、左右をページの中身にそろえる。`progress` は出入りの進み具合。
/// 閉じて消えていく間（`live` が偽）は見た目だけを残す：下を押させ、ⓘ・ボタンを描かず、Alert として読ませない。
fn message_banner(
    message: Message,
    banner: &Banner,
    progress: f32,
    live: bool,
) -> impl IntoElement {
    let Banner {
        lang,
        vst_open,
        can_start,
        ref entity,
        inset,
        top,
        message: _,
    } = *banner;
    let close = entity.clone();
    div()
        .absolute()
        .left(inset)
        .right(inset)
        .map(|this| crate::part::arrive(this, top, progress))
        .child(
            div()
                .id("message")
                // GPUI は重なった要素の下にもクリックを届けるので、面の下に隠れた操作を押させない。
                // 送り（ホイール）は下のページへ通す。止めるのは面だけで、横の空いた所は下を押せる。
                // 本文の文字列は読み上げの節にならないので、Alert の名前にする。
                .when(live, |this| {
                    this.role(Role::Alert)
                        .aria_label(message.text.clone())
                        .block_mouse_except_scroll()
                })
                .max_w(color::width("column-max"))
                .flex()
                .items_center()
                .gap_2()
                .pl_3()
                .pr_1()
                .py_1()
                .rounded(px(color::radius("card")))
                .border_1()
                .border_color(color::warning().opacity(color::opacity("edge")))
                .bg(color::notice())
                .shadow_md()
                .when(live, |this| this.child(crate::control::cover()))
                .child(Icon::new(IconName::TriangleAlert).text_color(color::warning()))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(div().min_w_0().max_w_full().text_sm().child(message.text))
                        .when_some(message.detail.filter(|_| live), |this, detail| {
                            this.child(crate::part::hint("message-detail", lang, detail))
                        })
                        .when(message.allow_missing && live, |this| {
                            let (open, start) = (entity.clone(), entity.clone());
                            this.child(
                                Button::new("message-open-vst")
                                    .label(vst_open)
                                    .icon(IconName::ChevronRight)
                                    .outline()
                                    .xsmall()
                                    .on_click(move |_, _, cx| {
                                        open.update(cx, |this, cx| {
                                            this.open(Page::Vst);
                                            cx.notify();
                                        })
                                    }),
                            )
                            .child(
                                Button::new("message-start-without-missing")
                                    .label(core(lang, keys::WORKSPACE_START_WITHOUT_MISSING))
                                    .icon(IconName::Play)
                                    .outline()
                                    .xsmall()
                                    .on_click(move |_, _, cx| {
                                        start.update(cx, |this, cx| {
                                            this.start_without_missing();
                                            cx.notify();
                                        })
                                    }),
                            )
                        })
                        .when_some(message.recovery.filter(|_| live), |this, recovery| {
                            match recovery {
                                Recovery::Editor(id) => this
                                    .when_some(id, |this, id| {
                                        let entity = entity.clone();
                                        this.child(
                                            Button::new("message-disable-vst")
                                                .label(core(lang, keys::VST_DISABLE_FAILED))
                                                .outline()
                                                .xsmall()
                                                .on_click(move |_, _, cx| {
                                                    entity.update(cx, |this, cx| {
                                                        this.message = None;
                                                        this.send(Command::SetPluginEnabled {
                                                            id: id.clone(),
                                                            enabled: false,
                                                        });
                                                        cx.notify();
                                                    })
                                                }),
                                        )
                                    })
                                    .child({
                                        let entity = entity.clone();
                                        Button::new("message-editor-open-vst")
                                            .label(vst_open)
                                            .icon(IconName::ChevronRight)
                                            .outline()
                                            .xsmall()
                                            .on_click(move |_, _, cx| {
                                                entity.update(cx, |this, cx| {
                                                    this.open(Page::Vst);
                                                    cx.notify();
                                                })
                                            })
                                    }),
                                Recovery::Mute => this,
                                Recovery::Volume => this.child({
                                    let entity = entity.clone();
                                    Button::new("message-resend-volume")
                                        .label(core(lang, keys::VOLUME_RETRY))
                                        .icon(IconName::RefreshCw)
                                        .outline()
                                        .xsmall()
                                        .on_click(move |_, _, cx| {
                                            entity.update(cx, |this, cx| {
                                                this.resend_volumes(cx);
                                                cx.notify();
                                            })
                                        })
                                }),
                                Recovery::MicrophoneSettings => this.child(
                                    Button::new("message-microphone-settings")
                                        .label(core(lang, keys::OPEN_MICROPHONE_SETTINGS))
                                        .icon(IconName::ExternalLink)
                                        .outline()
                                        .xsmall()
                                        .on_click(|_, _, cx| cx.open_url(MICROPHONE_SETTINGS)),
                                ),
                                Recovery::Resume => this.when(can_start, |this| {
                                    let entity = entity.clone();
                                    this.child(
                                        Button::new("message-resume")
                                            .label(core(lang, keys::WORKSPACE_RESUME))
                                            .icon(IconName::Play)
                                            .outline()
                                            .xsmall()
                                            .on_click(move |_, _, cx| {
                                                entity.update(cx, |this, cx| {
                                                    this.press_band();
                                                    cx.notify();
                                                })
                                            }),
                                    )
                                }),
                                Recovery::Stability => this.child({
                                    let entity = entity.clone();
                                    Button::new("message-open-stability")
                                        .label(core(lang, keys::MUSIC_TRIAL_OPEN_SUGGESTIONS))
                                        .icon(IconName::ChevronRight)
                                        .outline()
                                        .xsmall()
                                        .on_click(move |_, window, cx| {
                                            entity.update(cx, |this, cx| {
                                                this.message = None;
                                                this.open_trial(window);
                                                cx.notify();
                                            })
                                        })
                                }),
                            }
                        })
                        .when(message.connect && live, |this| {
                            let entity = entity.clone();
                            this.child(
                                Button::new("message-connect")
                                    .label(core(lang, keys::OPEN_CONNECT))
                                    .icon(IconName::ChevronRight)
                                    .outline()
                                    .xsmall()
                                    .on_click(move |_, _, cx| {
                                        entity.update(cx, |this, cx| {
                                            this.message = None;
                                            this.open(Page::Connect);
                                            cx.notify();
                                        })
                                    }),
                            )
                        }),
                )
                .when(live, |this| {
                    this.child(
                        Button::new("message-close")
                            .icon(IconName::Close)
                            .ghost()
                            .small()
                            .tooltip(core(lang, keys::CLOSE))
                            .accessibility_label(core(lang, keys::CLOSE))
                            .on_click(move |_, _, cx| {
                                close.update(cx, |this, cx| {
                                    this.close_message();
                                    cx.notify();
                                })
                            }),
                    )
                }),
        )
}

/// 並びの中の位置（無ければ先頭）。
fn index_of<T: PartialEq>(all: &[T], item: T) -> usize {
    all.iter().position(|x| *x == item).unwrap_or(0)
}

/// 音づくりのスライダー：動かしている間は送るだけ、離したら送って保存する。
fn sound_command(event: &SliderEvent, change: impl Fn(f32) -> Change) -> Command {
    match event {
        SliderEvent::Change(value) => Command::PreviewSound(change(value.end())),
        SliderEvent::Release(value) => Command::SetSound(change(value.end())),
    }
}

/// ほかの画面を開く（ホームのカードから）。
fn goto(entity: &Entity<MainView>) -> crate::prep::OnGoto {
    let entity = entity.clone();
    Rc::new(move |goto, _, cx| {
        entity.update(cx, |this, cx| {
            match goto {
                Goto::Connect => this.open(Page::Connect),
                Goto::Sound(part) => this.open_sound_part(part),
                Goto::Settings(section) => this.open_settings(section),
            }
            cx.notify();
        })
    })
}

/// 入口・出口それぞれ個別の OS 端点状態から機器異常コードを特定する（片側の異常をもう片側へ流用しない）。
fn endpoint_issue_code(
    snap: &EnvironmentSnapshot,
    id: Option<&EndpointId>,
    name: Option<&str>,
    direction: EndpointDirection,
) -> Option<DiagnosticCode> {
    let ep = id
        .and_then(|target_id| {
            snap.endpoints
                .iter()
                .find(|ep| ep.direction == direction && ep.id == *target_id)
        })
        .or_else(|| {
            name.and_then(|target_name| {
                let plain = auralyn_core::routing::without_rate(target_name);
                snap.endpoints.iter().find(|ep| {
                    ep.direction == direction
                        && (ep.name.eq_ignore_ascii_case(target_name)
                            || ep.name.eq_ignore_ascii_case(plain))
                })
            })
        })?;
    match ep.state {
        EndpointState::Active => None,
        EndpointState::NotPresent | EndpointState::Unknown => {
            Some(DiagnosticCode::DeviceNotPresent)
        }
        EndpointState::Unplugged => Some(DiagnosticCode::DeviceUnplugged),
        EndpointState::Disabled => Some(DiagnosticCode::DeviceDisabled),
    }
}
